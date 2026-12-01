//! The compat/query-run recording as the run replays read it, and the run side's doubles.
//!
//! - The recording: the scenarios, the `defaults` scenario's baselines (the run's `query_vars` baseline
//!   `run_query_vars`, from which every step's `query_vars` differ), and the compact encoding setup.php's header
//!   documents: references (`"=request"`, `"=state.query_vars"`, `"=snapshots.request_at_pre_query"`, …), posts as
//!   `"WP_Post:<ids>"`, id lists as `"int:<ids>"`/`"str:<ids>"`, and a statement's cache-priming rows as a count and
//!   the md5 of their canonical rows ([`Recorded`], [`Statement`]).
//! - The doubles: [`ScriptedWpdb`] answers each recorded statement in order (asserting its bytes, and that all were
//!   consumed) with rows built from the seed (`support/site.rs`); [`RecordingCache`] keeps the object cache in memory
//!   and records every get, set and add; the registries, the clock, `microtime()`, `__()`, the nested query, the
//!   notices and the SQL text answer from the seed and note what they were asked ([`RunWorld`]); the comments
//!   ([`RunComments`]) are the seed's; [`HookEntry`] is what the `hooks-*` recorders keep; and the Rust twins of the
//!   scenario helpers on the hooks the replay runs ([`add_run_helper`]).

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use speedyspec_data::Statement as DataStatement;
use speedyspec_php_serialize::{PhpKey, PhpValue, from_hook_value};
use speedyspec_wp_db_contracts::{Field, QueryOutcome, WpDbError, WpRow, WpValue, Wpdb};
use speedyspec_wp_hooks_contracts::{HookValue, Key};
use speedyspec_wp_i18n_contracts::{LocaleStrings, PortError};
use speedyspec_wp_object_cache_contracts::{ObjectCache, ObjectCacheError};
use speedyspec_wp_posts_contracts::{
    Clock, PostError, PostQuery, PostStatusObject, PostStatuses, PostType, PostTypes,
};
use speedyspec_wp_query::{
    DateQueryApi, MetaQueryApi, NoComments, NoHookRegistry, NoMenuItems, NoMimeTypes,
    QueryParserApi, QueryRunnerApi, RunnerPorts, WpdbMetaTables,
};
use speedyspec_wp_query_contracts::{Notices, QueryClock, QueryError, SqlText};

use super::date::{TestDates, TestEscaper};
use super::parse::{Baselines, entries, field, record};
use super::replay::World;
use super::run_site::{RunDates, RunPosts, RunTaxQuery, RunTerms, RunUsers};
use super::site::{
    RUN_CLOCK, gmdate, run_post_by_id, run_post_row, run_post_statuses, run_post_types,
};
use super::{Scenario, TestWpdb, scenarios};

// ---- the recording ----

/// The scenarios of compat/query-run, in `scenarios.json` order, but `arrayAccess-*`: their `posts` are a live
/// `ArrayObject`, whose `count()` and offsets only PHP can run, so speedyspec-wp-query-php's run replay (both passes)
/// replays them.
pub fn run_scenarios() -> Vec<Scenario> {
    let mut scenarios = scenarios("query-run", false);
    scenarios.retain(|scenario| !scenario.name.starts_with("arrayAccess-"));
    scenarios
}

/// The run's baselines: a fresh query's properties, and `run_query_vars` (compat_run_vars_baseline()), the
/// `query_vars` every step's diff is against.
pub fn run_baselines(scenarios: &[Scenario]) -> Baselines {
    let defaults = scenarios
        .iter()
        .find(|sc| sc.name == "defaults")
        .expect("the defaults scenario");
    let recorded = record(&defaults.recorded[0]["returned"]);
    let parse = Baselines::recorded(scenarios);
    Baselines {
        props: parse.props,
        fill: entries(field(&recorded, "run_query_vars").expect("run_query_vars")).to_vec(),
    }
}

/// One step's report, with the references in it resolved against the report itself.
pub struct Recorded {
    /// The report as recorded.
    pub report: PhpValue,
    /// The step's rebuilt state: every property, `query_vars` in full.
    pub props: Vec<(String, PhpValue)>,
}

/// The text of a string value.
pub fn text_of(value: &PhpValue) -> Option<&str> {
    match value {
        PhpValue::Str(s) => std::str::from_utf8(s).ok(),
        _ => None,
    }
}

impl Recorded {
    /// The step's report, its state rebuilt from the baselines.
    pub fn new(baselines: &Baselines, report: PhpValue) -> Recorded {
        let props = field(&report, "state")
            .map(|state| baselines.state(&expanded(state)))
            .unwrap_or_default();
        Recorded { report, props }
    }

    /// The rebuilt property `name`.
    pub fn prop(&self, name: &str) -> Option<&PhpValue> {
        self.props.iter().find(|(n, _)| n == name).map(|(_, v)| v)
    }

    /// The value at a dotted path of the report (`snapshots.request_at_pre_query`), `state.query_vars` and
    /// `state.props.<name>` from the rebuilt state; a reference found there resolved in turn.
    pub fn at(&self, path: &str) -> Option<PhpValue> {
        let value = match path {
            "state.query_vars" => self.prop("query_vars").cloned(),
            other => match other.strip_prefix("state.props.") {
                Some(name) => self.prop(name).cloned(),
                None => {
                    let mut value = &self.report;
                    for part in other.split('.') {
                        value = field(value, part)?;
                    }
                    Some(value.clone())
                }
            },
        }?;
        Some(self.resolve(&value))
    }

    /// `value`, or what it refers to when it is a reference (`"=<path>"`).
    pub fn resolve(&self, value: &PhpValue) -> PhpValue {
        match text_of(value).and_then(|t| t.strip_prefix('=')) {
            Some(path) if !path.is_empty() && !path.contains(' ') => self
                .at(path)
                .unwrap_or_else(|| panic!("the reference ={path} has no target")),
            _ => value.clone(),
        }
    }

    /// `snapshots.cache_key_input`'s `( $args, $sql )`, where the step generated a key: `args` rebuilt from its diff
    /// (or the state's `query_vars` it refers to), `sql` as bytes (`None` for a recorded null).
    pub fn cache_key_input(&self, baselines: &Baselines) -> Option<(PhpValue, Option<Vec<u8>>)> {
        let input = field(field(&self.report, "snapshots")?, "cache_key_input")?;
        if matches!(input, PhpValue::Null) {
            return None;
        }
        let args = field(input, "args").expect("the cache key's args");
        let args = match text_of(args) {
            Some(_) => self.resolve(args),
            None => baselines.query_vars(&expanded(args)),
        };
        let sql = match self.resolve(field(input, "sql").expect("the cache key's sql")) {
            PhpValue::Str(bytes) => Some(bytes),
            _ => None,
        };
        Some((args, sql))
    }
}

/// A state or `query_vars` diff with its comma-separated key lists (`unset`, and `leading` and `removed`, nested
/// in `query_vars` too) as the lists the parse area's rebuild reads.
pub fn expanded(diff: &PhpValue) -> PhpValue {
    let PhpValue::Array(items) = diff else {
        return diff.clone();
    };
    PhpValue::Array(
        items
            .iter()
            .map(|(k, v)| {
                let name = matches!(k, PhpKey::Str(n) if matches!(n.as_slice(), b"unset" | b"leading" | b"removed"));
                let value = match (name, v) {
                    (true, PhpValue::Str(keys)) => super::list(
                        keys.split(|b| *b == b',')
                            .filter(|k| !k.is_empty())
                            .map(|k| PhpValue::Str(k.to_vec()))
                            .collect(),
                    ),
                    _ if matches!(k, PhpKey::Str(n) if n.as_slice() == b"query_vars") => expanded(v),
                    _ => v.clone(),
                };
                (k.clone(), value)
            })
            .collect(),
    )
}

/// `"WP_Post:<id>,<id>"` (or `WP_Comment`): the class and the ids.
pub fn objects_of(text: &str) -> Option<(&str, Vec<i64>)> {
    let (class, ids) = text.split_once(':')?;
    if !matches!(class, "WP_Post" | "WP_Comment") {
        return None;
    }
    Some((class, id_numbers(ids)))
}

/// `"int:<id>,.."` or `"str:<id>,.."`: the id list with its entries' PHP type.
pub fn id_list(text: &str) -> Option<PhpValue> {
    let (kind, ids) = text.split_once(':')?;
    let values: Vec<PhpValue> = id_numbers(ids)
        .into_iter()
        .map(|id| match kind {
            "int" => PhpValue::Int(id),
            "str" => PhpValue::Str(id.to_string().into_bytes()),
            _ => unreachable!(),
        })
        .collect();
    matches!(kind, "int" | "str").then(|| super::list(values))
}

/// Comma-separated ids.
fn id_numbers(ids: &str) -> Vec<i64> {
    ids.split(',')
        .filter(|s| !s.is_empty())
        .map(|s| s.parse().unwrap_or_else(|_| panic!("an id: {s}")))
        .collect()
}

/// Whether a recorded statement is one `get_posts()` runs itself through `$wpdb` (its own query, or the stickies'
/// nested one): a posts request (`FROM wp_posts` and `WHERE 1=1`: the single request, the split ID request, the
/// `id=>parent` request), the found rows (`SELECT FOUND_ROWS()`, or a `found_posts_query` answer such as `SELECT 7`),
/// or a comment feed's IDs. Every other statement is a port's (the cache priming, the options, users and terms the
/// parse reads, `get_page_by_path()`, `get_post()`), which the doubles stand for without SQL.
pub fn own_statement(sql: &[u8]) -> bool {
    let has = |needle: &[u8]| sql.windows(needle.len()).any(|w| w == needle);
    let numeric_select = sql
        .strip_prefix(b"SELECT ")
        .map(|rest| rest.strip_prefix(b"-").unwrap_or(rest))
        .is_some_and(|digits| !digits.is_empty() && digits.iter().all(u8::is_ascii_digit));
    (has(b"FROM wp_posts") && has(b"WHERE 1=1"))
        || sql == b"SELECT FOUND_ROWS()"
        || numeric_select
        || (sql.starts_with(b"SELECT ") && has(b".comment_ID FROM "))
}

/// A statement the step ran, with the answer it got.
#[derive(Clone, Debug, PartialEq)]
pub enum Answer {
    /// `ids`: a column of ids (the ID request, `SELECT FOUND_ROWS()`).
    Ids(Vec<i64>),
    /// `posts`: the seeded posts' rows (`SELECT wp_posts.*`), in the ids' order.
    Posts(Vec<i64>),
    /// `columns` and `rows`: `"<ID>:<post_parent>,.."` rows of the named columns.
    Rows(Vec<String>, Vec<Vec<String>>),
    /// `columns`, `count` and `md5`: cache-priming rows, by their digest.
    Digest {
        columns: Vec<String>,
        count: i64,
        md5: String,
    },
    /// `col`: one column's values.
    Col(Vec<PhpValue>),
    /// `affected`: a write.
    Affected(i64),
}

/// One recorded statement.
#[derive(Clone, Debug, PartialEq)]
pub struct Statement {
    pub sql: Vec<u8>,
    pub answer: Answer,
    /// `"order": "unstable"`: an unseeded `RAND()`'s ids, sorted.
    pub unstable: bool,
}

/// The step's `statements`, in order.
pub fn statements(report: &PhpValue) -> Vec<Statement> {
    let Some(list) = field(report, "statements") else {
        return Vec::new();
    };
    entries(list)
        .iter()
        .map(|(_, st)| {
            let get = |name: &str| field(st, name);
            let names = |name: &str| -> Vec<String> {
                get(name)
                    .and_then(text_of)
                    .map(|t| {
                        t.split(',')
                            .filter(|s| !s.is_empty())
                            .map(String::from)
                            .collect()
                    })
                    .unwrap_or_default()
            };
            let sql = match get("sql") {
                Some(PhpValue::Str(bytes)) => bytes.clone(),
                other => panic!("a statement's sql: {other:?}"),
            };
            let answer = if let Some(ids) = get("ids").and_then(text_of) {
                Answer::Ids(id_numbers(ids))
            } else if let Some(ids) = get("posts").and_then(text_of) {
                Answer::Posts(id_numbers(ids))
            } else if let Some(rows) = get("rows").and_then(text_of) {
                Answer::Rows(
                    names("columns"),
                    rows.split(',')
                        .filter(|r| !r.is_empty())
                        .map(|r| r.split(':').map(String::from).collect())
                        .collect(),
                )
            } else if let Some(md5) = get("md5").and_then(text_of) {
                Answer::Digest {
                    columns: names("columns"),
                    count: match get("count") {
                        Some(PhpValue::Int(n)) => *n,
                        other => panic!("a row count: {other:?}"),
                    },
                    md5: md5.to_owned(),
                }
            } else if let Some(col) = get("col") {
                Answer::Col(entries(col).iter().map(|(_, v)| v.clone()).collect())
            } else if let Some(PhpValue::Int(n)) = get("affected") {
                Answer::Affected(*n)
            } else {
                panic!("an unrecorded statement form: {st:?}")
            };
            Statement {
                sql,
                answer,
                unstable: get("order").and_then(text_of) == Some("unstable"),
            }
        })
        .collect()
}

/// `json_encode( $row )` of a list of strings, as PHP encodes it by default: `/` as `\/`, and every byte outside
/// printable ASCII as `\uXXXX` of its character.
fn php_json_list(values: &[String]) -> String {
    let mut out = String::from("[");
    for (i, value) in values.iter().enumerate() {
        if i > 0 {
            out.push(',');
        }
        out.push('"');
        for c in value.chars() {
            match c {
                '"' => out.push_str("\\\""),
                '\\' => out.push_str("\\\\"),
                '/' => out.push_str("\\/"),
                '\n' => out.push_str("\\n"),
                '\t' => out.push_str("\\t"),
                '\r' => out.push_str("\\r"),
                c if (c as u32) < 0x20 || (c as u32) > 0x7e => {
                    let mut units = [0u16; 2];
                    for unit in c.encode_utf16(&mut units) {
                        out.push_str(&format!("\\u{unit:04x}"));
                    }
                }
                c => out.push(c),
            }
        }
        out.push('"');
    }
    out.push(']');
    out
}

/// `compat_run_rows_md5()`: each row's JSON, sorted by bytes, joined by `\n`, then md5.
fn rows_md5(rows: &[Vec<String>]) -> String {
    use md5::{Digest, Md5};
    let mut encoded: Vec<String> = rows.iter().map(|r| php_json_list(r)).collect();
    encoded.sort();
    Md5::digest(encoded.join("\n").as_bytes())
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

/// The ids of the posts a step's report holds (`WP_Post:<ids>`, a list of ids, or of `stdClass` rows with an `ID`).
fn reported_ids(posts: &PhpValue) -> Vec<i64> {
    match posts {
        PhpValue::Str(_) => text_of(posts)
            .and_then(objects_of)
            .map(|(_, ids)| ids)
            .unwrap_or_default(),
        PhpValue::Array(items) => items
            .iter()
            .filter_map(|(_, v)| match v {
                PhpValue::Int(id) => Some(*id),
                PhpValue::Str(_) => text_of(v).and_then(|t| t.parse().ok()),
                PhpValue::Array(_) => field(v, "props")
                    .and_then(|p| field(p, "ID"))
                    .map(speedyspec_php_serialize::semantics::to_php_int),
                _ => None,
            })
            .collect(),
        _ => Vec::new(),
    }
}

/// `get_posts()`'s own statements whose rows the recorder digested (a filtered `fields` adds columns beyond the
/// posts' own, such as `1 AS test_post_fields`): the rows rebuilt from the posts the step reports, each column the
/// seed's (`ID`, a `wp_posts` column) or the statement's literal (`<n> AS <name>`), kept only where their digest is
/// the recorder's. The other statements are as recorded.
pub fn resolve_digests(statements: Vec<Statement>, recorded: &Recorded) -> Vec<Statement> {
    let ids = recorded.prop("posts").map(reported_ids).unwrap_or_default();
    statements
        .into_iter()
        .map(|statement| {
            let Answer::Digest {
                columns,
                count,
                md5,
            } = &statement.answer
            else {
                return statement;
            };
            if !own_statement(&statement.sql) || *count as usize != ids.len() {
                return statement;
            }
            let sql = String::from_utf8_lossy(&statement.sql).into_owned();
            let literal = |name: &str| {
                let marker = format!(" AS {name}");
                let at = sql.find(&marker)?;
                let digits: String = sql[..at]
                    .chars()
                    .rev()
                    .take_while(|c| c.is_ascii_digit())
                    .collect();
                (!digits.is_empty()).then(|| digits.chars().rev().collect::<String>())
            };
            let rows: Option<Vec<Vec<String>>> = ids
                .iter()
                .map(|id| {
                    let seeded = run_post_row(&run_post_by_id(*id));
                    columns
                        .iter()
                        .map(|c| {
                            seeded
                                .fields
                                .iter()
                                .find(|(name, _)| name == c)
                                .and_then(|(_, v)| v.clone())
                                .map(|v| String::from_utf8(v).unwrap())
                                .or_else(|| literal(c))
                        })
                        .collect()
                })
                .collect();
            match rows {
                Some(rows) if rows_md5(&rows) == *md5 => Statement {
                    answer: Answer::Rows(columns.clone(), rows),
                    ..statement
                },
                _ => statement,
            }
        })
        .collect()
}

/// `mine` matches `recorded` where `mine` holds the tax query's markers (`TAX_JOIN`, `TAX_WHERE`) for the SQL the
/// taxonomy port owns: the literal bytes between the markers match in order, and each marker's span in the recording
/// is `WP_Tax_Query`'s: its `where` never empty, starting ` AND ( ` (or ` AND 0 = 1` for a query with no matching
/// term); its `join` empty (a `NOT IN`, `AND` or `EXISTS` clause is a subquery in the `where`) or starting as a join.
pub fn matches_with_markers(mine: &[u8], recorded: &[u8]) -> bool {
    let markers = [
        super::run_site::TAX_JOIN.as_bytes(),
        super::run_site::TAX_WHERE.as_bytes(),
    ];
    let next_marker = |from: usize| -> Option<(usize, usize)> {
        markers
            .iter()
            .enumerate()
            .filter_map(|(m, token)| {
                mine[from..]
                    .windows(token.len())
                    .position(|w| w == *token)
                    .map(|at| (from + at, m))
            })
            .min()
    };
    let Some((first, _)) = next_marker(0) else {
        return mine == recorded;
    };
    if !recorded.starts_with(&mine[..first]) {
        return false;
    }
    let (mut at_mine, mut at_recorded) = (first, first);
    while let Some((marker_at, m)) = next_marker(at_mine) {
        let after = marker_at + markers[m].len();
        let literal_end = next_marker(after).map_or(mine.len(), |(next, _)| next);
        let literal = &mine[after..literal_end];
        let rest = &recorded[at_recorded..];
        let last = literal_end == mine.len();
        let found = if last {
            rest.ends_with(literal).then(|| rest.len() - literal.len())
        } else {
            (0..=rest.len().saturating_sub(literal.len()))
                .find(|&i| rest[i..].starts_with(literal) && span_is(m, &rest[..i]))
        };
        let Some(span_end) = found else {
            return false;
        };
        if !span_is(m, &rest[..span_end]) {
            return false;
        }
        at_recorded += span_end + literal.len();
        at_mine = literal_end;
        if last {
            return at_recorded == recorded.len();
        }
    }
    unreachable!("the last literal ends the walk")
}

/// Whether `span` is what `WP_Tax_Query` gives for marker `m` (0 the join, 1 the where).
fn span_is(m: usize, span: &[u8]) -> bool {
    if m == 1 {
        [b" AND ( \n".as_slice(), b" AND 0 = 1"]
            .iter()
            .any(|s| span.starts_with(s))
    } else {
        span.is_empty()
            || [
                b"\n\t\t\tLEFT JOIN ".as_slice(),
                b" LEFT JOIN ",
                b" INNER JOIN ",
                b"\n\t\t\tINNER JOIN ",
            ]
            .iter()
            .any(|s| span.starts_with(s))
    }
}

// ---- the doubles ----

/// A row of named text columns.
fn row(columns: &[(&str, String)]) -> WpRow {
    WpRow {
        fields: columns
            .iter()
            .map(|(name, value)| ((*name).to_owned(), Some(value.clone().into_bytes())))
            .collect(),
    }
}

/// The wpdb double of a replayed step: WordPress's own `prepare()` (the parse side's [`TestWpdb`], placeholder
/// escape `{placeholder}`), and each statement the step runs answered from [`ScriptedWpdb::expect`]'s script, in
/// order, its bytes asserted. A statement the script lacks, or one it holds that never ran
/// ([`ScriptedWpdb::assert_consumed`]), fails the test.
#[derive(Default)]
pub struct ScriptedWpdb {
    pub prepared: TestWpdb,
    script: RefCell<std::collections::VecDeque<Statement>>,
    /// The statements run, in order.
    pub ran: RefCell<Vec<Vec<u8>>>,
    /// Where set, a statement the script lacks or whose bytes differ is kept here (answered with no rows) rather
    /// than failing at once, so a replay can report it with its step.
    pub mismatched: RefCell<Option<Vec<Mismatch>>>,
    /// The scripted statements that were the ports' ([`own_statement`] false), passed over rather than run.
    pub ports: Cell<usize>,
    /// The statements run so far in the step, shared with the posts seam's double so each port call knows where it
    /// came among them.
    pub count: Rc<Cell<usize>>,
}

/// A statement the script lacked, or whose bytes differ: what ran, and what the script held there.
pub type Mismatch = (Vec<u8>, Option<Vec<u8>>);

impl Default for TestWpdb {
    fn default() -> Self {
        TestWpdb::new()
    }
}

impl ScriptedWpdb {
    /// The statements the step is to run, in order (replacing any left).
    pub fn expect(&self, statements: Vec<Statement>) {
        *self.script.borrow_mut() = statements.into();
    }

    /// The scripted statements of `get_posts()`'s own that have not run yet; the ports' left are counted in
    /// [`ports`](Self::ports).
    pub fn left(&self) -> Vec<Vec<u8>> {
        let script = self.script.borrow();
        let ports = script.iter().filter(|s| !own_statement(&s.sql)).count();
        self.ports.set(self.ports.get() + ports);
        script
            .iter()
            .filter(|s| own_statement(&s.sql))
            .map(|s| s.sql.clone())
            .collect()
    }

    /// The next scripted statement of `get_posts()`'s own, the ports' before it passed over and counted.
    fn next_own(&self) -> Option<Statement> {
        let mut script = self.script.borrow_mut();
        while let Some(next) = script.pop_front() {
            if own_statement(&next.sql) {
                return Some(next);
            }
            self.ports.set(self.ports.get() + 1);
        }
        None
    }

    /// Every scripted statement ran.
    pub fn assert_consumed(&self, context: &str) {
        let left = self.script.borrow();
        assert!(
            left.is_empty(),
            "{context}: statements never run: {:?}",
            left.iter()
                .map(|s| String::from_utf8_lossy(&s.sql).into_owned())
                .collect::<Vec<_>>()
        );
    }

    /// The rows of a recorded answer.
    fn rows(statement: &Statement) -> Vec<WpRow> {
        let found_rows = statement.sql.starts_with(b"SELECT FOUND_ROWS()");
        match &statement.answer {
            Answer::Ids(ids) => ids
                .iter()
                .map(|id| {
                    row(&[(
                        if found_rows { "FOUND_ROWS()" } else { "ID" },
                        id.to_string(),
                    )])
                })
                .collect(),
            Answer::Posts(ids) => ids
                .iter()
                .map(|id| run_post_row(&run_post_by_id(*id)))
                .collect(),
            Answer::Rows(columns, rows) => rows
                .iter()
                .map(|values| WpRow {
                    fields: columns
                        .iter()
                        .zip(values)
                        .map(|(c, v)| (c.clone(), Some(v.clone().into_bytes())))
                        .collect(),
                })
                .collect(),
            Answer::Col(values) => values
                .iter()
                .map(|v| WpRow {
                    fields: vec![(
                        "col".into(),
                        match v {
                            PhpValue::Null => None,
                            other => {
                                Some(speedyspec_php_serialize::semantics::to_php_string(other))
                            }
                        },
                    )],
                })
                .collect(),
            // No rows: the recorder found no columns to name.
            Answer::Digest { count: 0, .. } => Vec::new(),
            Answer::Digest { .. } | Answer::Affected(_) => {
                panic!(
                    "{:?} is not get_posts()'s own statement",
                    String::from_utf8_lossy(&statement.sql)
                )
            }
        }
    }
}

impl Wpdb for ScriptedWpdb {
    fn table_name(&self, logical: &str) -> String {
        self.prepared.table_name(logical)
    }

    fn query_statement(&self, _stmt: DataStatement) -> Result<QueryOutcome, WpDbError> {
        unimplemented!("get_posts() runs its SQL as text")
    }

    fn query_bytes(&self, sql: &[u8]) -> Result<QueryOutcome, WpDbError> {
        // `prepare()` hooks `remove_placeholder_escape()` on `query` at priority 0, so the statement the recorder saw
        // (on `query` at `PHP_INT_MAX`) has `%` back where the escape was.
        let sql = &RecorderSqlText
            .remove_placeholder_escape(sql)
            .expect("the escape removed");
        self.ran.borrow_mut().push(sql.to_vec());
        self.count.set(self.count.get() + 1);
        if let Some(mismatched) = self.mismatched.borrow_mut().as_mut() {
            let next = self.next_own();
            match next {
                Some(next) if next.sql == *sql || matches_with_markers(sql, &next.sql) => {
                    return Ok(QueryOutcome::Rows(Rc::new(Self::rows(&next))));
                }
                other => {
                    mismatched.push((sql.to_vec(), other.map(|s| s.sql)));
                    return Ok(QueryOutcome::Rows(Rc::new(Vec::new())));
                }
            }
        }
        let next =
            self.script.borrow_mut().pop_front().unwrap_or_else(|| {
                panic!("an unscripted statement: {}", String::from_utf8_lossy(sql))
            });
        assert_eq!(
            String::from_utf8_lossy(sql),
            String::from_utf8_lossy(&next.sql),
            "the statement's bytes"
        );
        Ok(match next.answer {
            Answer::Affected(n) => QueryOutcome::Affected {
                rows: n as u64,
                insert_id: 0,
            },
            _ => QueryOutcome::Rows(Rc::new(Self::rows(&next))),
        })
    }

    fn prepare(&self, query: Option<&[u8]>, args: &[WpValue]) -> Option<Vec<u8>> {
        self.prepared.prepare(query, args)
    }

    fn process_fields(
        &self,
        _table: &str,
        _data: &[(String, WpValue)],
        _format: Option<&[String]>,
    ) -> Result<Vec<Field>, WpDbError> {
        unimplemented!("get_posts() writes nothing")
    }

    fn insert(
        &self,
        _table: &str,
        _data: &[(String, WpValue)],
        _format: Option<&[String]>,
    ) -> Result<u64, WpDbError> {
        unimplemented!("get_posts() writes nothing")
    }

    fn update(
        &self,
        _table: &str,
        _data: &[(String, WpValue)],
        _conditions: &[(String, WpValue)],
        _format: Option<&[String]>,
        _where_format: Option<&[String]>,
    ) -> Result<u64, WpDbError> {
        unimplemented!("get_posts() writes nothing")
    }

    fn delete(
        &self,
        _table: &str,
        _conditions: &[(String, WpValue)],
        _where_format: Option<&[String]>,
    ) -> Result<u64, WpDbError> {
        unimplemented!("get_posts() writes nothing")
    }

    fn insert_id(&self) -> u64 {
        0
    }

    fn suppress_errors(&self, _suppress: bool) -> bool {
        false
    }

    fn charset(&self) -> String {
        "utf8mb4".into()
    }
}

/// One object-cache call the double saw.
#[derive(Clone, Debug, PartialEq)]
pub enum CacheCall {
    Get {
        group: String,
        key: String,
    },
    Set {
        group: String,
        key: String,
        value: PhpValue,
    },
    Add {
        group: String,
        key: String,
        value: PhpValue,
    },
}

/// A hook value's text, as a cache key or group (an int as its digits).
fn key_text(value: &HookValue) -> String {
    match value {
        HookValue::Str(s) => s.clone(),
        HookValue::Int(i) => i.to_string(),
        other => panic!("a cache key or group: {other:?}"),
    }
}

/// The object-cache double: one non-persistent store in memory, keyed by group and key, recording every get, set
/// and add in order.
#[derive(Default)]
pub struct RecordingCache {
    store: RefCell<Vec<((String, String), HookValue)>>,
    pub calls: RefCell<Vec<CacheCall>>,
    /// Each set and add's group, key and expiry, in order.
    pub expiries: RefCell<Vec<(String, String, i64)>>,
}

impl RecordingCache {
    /// The calls since the last take.
    pub fn take_calls(&self) -> Vec<CacheCall> {
        self.calls.take()
    }

    /// `wp_cache_delete( $key, $group )`, unrecorded.
    pub fn flush_key(&self, group: &str, key: &str) {
        self.store
            .borrow_mut()
            .retain(|((g, k), _)| !(g == group && k == key));
    }

    /// `wp_cache_flush()`: every entry gone.
    pub fn flush(&self) {
        self.store.borrow_mut().clear();
    }

    /// What the store holds at `group`/`key`, as PHP holds it.
    pub fn held(&self, group: &str, key: &str) -> Option<PhpValue> {
        self.store
            .borrow()
            .iter()
            .find(|((g, k), _)| g == group && k == key)
            .map(|(_, v)| from_hook_value(v).expect("a PHP value"))
    }

    fn lookup(&self, group: &str, key: &str) -> Option<HookValue> {
        self.store
            .borrow()
            .iter()
            .find(|((g, k), _)| g == group && k == key)
            .map(|(_, v)| v.clone())
    }

    fn put(&self, group: String, key: String, value: HookValue) {
        let mut store = self.store.borrow_mut();
        match store
            .iter_mut()
            .find(|((g, k), _)| *g == group && *k == key)
        {
            Some(slot) => slot.1 = value,
            None => store.push(((group, key), value)),
        }
    }
}

impl ObjectCache for RecordingCache {
    fn get(
        &self,
        key: &HookValue,
        group: &HookValue,
        _force: bool,
    ) -> Result<Option<HookValue>, ObjectCacheError> {
        let (group, key) = (key_text(group), key_text(key));
        self.calls.borrow_mut().push(CacheCall::Get {
            group: group.clone(),
            key: key.clone(),
        });
        Ok(self.lookup(&group, &key))
    }

    fn read_with(
        &self,
        key: &HookValue,
        group: &HookValue,
        force: bool,
        reader: &mut dyn FnMut(Option<&HookValue>),
    ) -> Result<(), ObjectCacheError> {
        let found = self.get(key, group, force)?;
        reader(found.as_ref());
        Ok(())
    }

    fn get_multiple(
        &self,
        keys: &[HookValue],
        group: &HookValue,
        force: bool,
    ) -> Result<Vec<(Key, HookValue)>, ObjectCacheError> {
        keys.iter()
            .map(|k| {
                let found = self.get(k, group, force)?.unwrap_or(HookValue::Bool(false));
                let key = match k {
                    HookValue::Int(i) => Key::Int(*i),
                    other => Key::Str(key_text(other)),
                };
                Ok((key, found))
            })
            .collect()
    }

    fn peek(&self, key: &HookValue, group: &HookValue) -> Option<HookValue> {
        self.lookup(&key_text(group), &key_text(key))
    }

    fn add(
        &self,
        key: &HookValue,
        data: HookValue,
        group: &HookValue,
        expire: i64,
    ) -> Result<bool, ObjectCacheError> {
        let (group, key) = (key_text(group), key_text(key));
        self.expiries
            .borrow_mut()
            .push((group.clone(), key.clone(), expire));
        self.calls.borrow_mut().push(CacheCall::Add {
            group: group.clone(),
            key: key.clone(),
            value: from_hook_value(&data).expect("a PHP value"),
        });
        if self.lookup(&group, &key).is_some() {
            return Ok(false);
        }
        self.put(group, key, data);
        Ok(true)
    }

    fn add_multiple(
        &self,
        data: Vec<(Key, HookValue)>,
        group: &HookValue,
        expire: i64,
    ) -> Result<Vec<(Key, bool)>, ObjectCacheError> {
        data.into_iter()
            .map(|(k, v)| {
                let key = match &k {
                    Key::Int(i) => HookValue::Int(*i),
                    Key::Str(s) => HookValue::Str(s.clone()),
                };
                Ok((k, self.add(&key, v, group, expire)?))
            })
            .collect()
    }

    fn set(
        &self,
        key: &HookValue,
        data: HookValue,
        group: &HookValue,
        expire: i64,
    ) -> Result<bool, ObjectCacheError> {
        let (group, key) = (key_text(group), key_text(key));
        self.expiries
            .borrow_mut()
            .push((group.clone(), key.clone(), expire));
        self.calls.borrow_mut().push(CacheCall::Set {
            group: group.clone(),
            key: key.clone(),
            value: from_hook_value(&data).expect("a PHP value"),
        });
        self.put(group, key, data);
        Ok(true)
    }

    fn set_multiple(
        &self,
        data: Vec<(Key, HookValue)>,
        group: &HookValue,
        expire: i64,
    ) -> Result<Vec<(Key, bool)>, ObjectCacheError> {
        data.into_iter()
            .map(|(k, v)| {
                let key = match &k {
                    Key::Int(i) => HookValue::Int(*i),
                    Key::Str(s) => HookValue::Str(s.clone()),
                };
                Ok((k, self.set(&key, v, group, expire)?))
            })
            .collect()
    }

    fn delete(&self, key: &HookValue, group: &HookValue) -> Result<bool, ObjectCacheError> {
        let (group, key) = (key_text(group), key_text(key));
        let mut store = self.store.borrow_mut();
        let before = store.len();
        store.retain(|((g, k), _)| !(*g == group && *k == key));
        Ok(store.len() != before)
    }

    fn delete_multiple(
        &self,
        keys: &[HookValue],
        group: &HookValue,
    ) -> Result<Vec<(Key, bool)>, ObjectCacheError> {
        keys.iter()
            .map(|k| Ok((Key::Str(key_text(k)), self.delete(k, group)?)))
            .collect()
    }

    fn add_global_groups(&self, _groups: &[HookValue]) {}

    fn is_persistent(&self) -> bool {
        false
    }
}

/// The registries of a site: post types and statuses in registration order (the seed's by default).
pub struct SiteRegistry {
    pub post_types: RefCell<Vec<PostType>>,
    pub statuses: RefCell<Vec<PostStatusObject>>,
}

impl Default for SiteRegistry {
    fn default() -> Self {
        SiteRegistry {
            post_types: RefCell::new(run_post_types()),
            statuses: RefCell::new(run_post_statuses()),
        }
    }
}

impl PostTypes for SiteRegistry {
    fn post_type(&self, name: &str) -> Option<PostType> {
        self.post_types
            .borrow()
            .iter()
            .find(|t| t.name().as_str() == name)
            .cloned()
    }

    fn post_types(&self) -> Vec<PostType> {
        self.post_types.borrow().clone()
    }
}

impl PostStatuses for SiteRegistry {
    fn status(&self, name: &str) -> Option<PostStatusObject> {
        self.statuses
            .borrow()
            .iter()
            .find(|s| s.name().as_str() == name)
            .cloned()
    }

    fn statuses(&self) -> Vec<PostStatusObject> {
        self.statuses.borrow().clone()
    }
}

/// The recorder's frozen clock (`compat_run_clock()`, moved on by whole minutes where a step says so): local time
/// is UTC, and `microtime()` is the frozen second with no fraction.
pub struct FrozenClock {
    pub now: Cell<i64>,
}

impl Default for FrozenClock {
    fn default() -> Self {
        FrozenClock {
            now: Cell::new(RUN_CLOCK),
        }
    }
}

impl Clock for FrozenClock {
    fn now_local(&self) -> Result<String, PostError> {
        Ok(gmdate(self.now.get()))
    }

    fn now_gmt(&self) -> String {
        gmdate(self.now.get())
    }

    fn date_from_gmt(&self, gmt: &[u8]) -> Result<Vec<u8>, PostError> {
        Ok(gmt.to_vec())
    }

    fn gmt_from_date(&self, local: &[u8]) -> Result<Vec<u8>, PostError> {
        Ok(local.to_vec())
    }

    /// `strtotime()` in UTC of a `Y-m-d H:i:s` date, as `time()` reads `now_gmt()` (the random-content pool).
    fn timestamp(&self, datetime: &[u8]) -> Option<i64> {
        let text = std::str::from_utf8(datetime).ok()?;
        let (date, time) = text.split_once(' ')?;
        let mut d = date.split('-').map(|p| p.parse::<i64>().ok());
        let (y, m, day) = (d.next()??, d.next()??, d.next()??);
        let mut t = time.split(':').map(|p| p.parse::<i64>().ok());
        let (h, min, s) = (t.next()??, t.next()??, t.next()??);
        // Howard Hinnant's days_from_civil.
        let y = if m <= 2 { y - 1 } else { y };
        let era = y.div_euclid(400);
        let yoe = y.rem_euclid(400);
        let doy = (153 * (if m > 2 { m - 3 } else { m + 9 }) + 2) / 5 + day - 1;
        let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
        let days = era * 146_097 + doe - 719_468;
        Some(days * 86_400 + h * 3600 + min * 60 + s)
    }
}

impl QueryClock for FrozenClock {
    fn microtime(&self) -> Vec<u8> {
        format!("0.00000000 {}", self.now.get()).into_bytes()
    }
}

/// `__()` of the recorder's setup.php: the text untranslated, through the `gettext` and `gettext_default` filters
/// `translate()` runs.
pub struct SetupStrings {
    pub hooks: Rc<speedyspec_wp_hooks::WpHookApi>,
}

impl LocaleStrings for SetupStrings {
    fn translate(&self, text: &str) -> Result<HookValue, PortError> {
        let mut translation = HookValue::Str(text.to_owned());
        for hook in ["gettext", "gettext_default"] {
            translation = self
                .hooks
                .apply_filters(
                    &speedyspec_wp_hooks_contracts::HookName::from(hook),
                    translation,
                    vec![
                        HookValue::Str(text.to_owned()),
                        HookValue::Str("default".into()),
                    ],
                )
                .map_err(|e| PortError::message(e.message))?;
        }
        Ok(translation)
    }

    fn translate_with_context(&self, text: &str, _context: &str) -> Result<HookValue, PortError> {
        Ok(HookValue::Str(text.to_owned()))
    }
}

/// `__()` with no filters: the text untranslated.
pub struct UntranslatedStrings;

impl LocaleStrings for UntranslatedStrings {
    fn translate(&self, text: &str) -> Result<HookValue, PortError> {
        Ok(HookValue::Str(text.to_owned()))
    }

    fn translate_with_context(&self, text: &str, _context: &str) -> Result<HookValue, PortError> {
        Ok(HookValue::Str(text.to_owned()))
    }
}

/// `$this` of the sticky posts' nested query, as the hooks it fires receive it (setup.php's recorders report it as
/// `"query": "other"`).
pub fn other_owner() -> HookValue {
    HookValue::Str("WP_Query#other".into())
}

/// The nested `get_posts()` (post.php L2678), run in Rust: post.php's defaults merged under the arguments
/// (`wp_parse_args( $args, $defaults )`, `array_merge()`), `post_status` and `posts_per_page` defaulted, then
/// `ignore_sticky_posts` and `no_found_rows` on, and `( new WP_Query() )->query( $parsed_args )` through the world's
/// own runner, on a fresh query exposed through its own object. Each call's arguments are noted.
#[derive(Default)]
pub struct NestedQueries {
    pub calls: RefCell<Vec<PhpValue>>,
    /// The run side the nested query runs on (the world's own).
    pub runner: RefCell<std::rc::Weak<QueryRunnerApi>>,
    /// A fresh `WP_Query`'s state (the recording's baselines), set by the replay.
    pub fresh: RefCell<Option<speedyspec_wp_query_contracts::QueryState>>,
    /// The object the nested query is exposed through.
    pub object: Rc<super::parse::TestObject>,
}

/// `$array[ $name ]` of a string key, where present.
fn entry_of<'a>(items: &'a [(PhpKey, PhpValue)], name: &str) -> Option<&'a PhpValue> {
    items
        .iter()
        .find(|(k, _)| *k == PhpKey::Str(name.as_bytes().to_vec()))
        .map(|(_, v)| v)
}

/// `$array[ $name ] = $value`.
fn put_entry(items: &mut Vec<(PhpKey, PhpValue)>, name: &str, value: PhpValue) {
    speedyspec_php_serialize::semantics::set(items, name, value);
}

impl PostQuery for NestedQueries {
    fn query(&self, args: PhpValue) -> Result<PhpValue, PostError> {
        self.get_posts(args)
    }

    fn get_posts(&self, args: PhpValue) -> Result<PhpValue, PostError> {
        use speedyspec_php_serialize::semantics::is_empty;
        self.calls.borrow_mut().push(args.clone());
        let PhpValue::Array(given) = args else {
            panic!("the stickies' get_posts() is given an array");
        };
        let mut parsed: Vec<(PhpKey, PhpValue)> = vec![
            (PhpKey::Str(b"numberposts".to_vec()), PhpValue::Int(5)),
            (PhpKey::Str(b"category".to_vec()), PhpValue::Int(0)),
            (
                PhpKey::Str(b"orderby".to_vec()),
                PhpValue::Str(b"date".to_vec()),
            ),
            (
                PhpKey::Str(b"order".to_vec()),
                PhpValue::Str(b"DESC".to_vec()),
            ),
            (
                PhpKey::Str(b"include".to_vec()),
                PhpValue::Array(Vec::new()),
            ),
            (
                PhpKey::Str(b"exclude".to_vec()),
                PhpValue::Array(Vec::new()),
            ),
            (PhpKey::Str(b"meta_key".to_vec()), PhpValue::Str(Vec::new())),
            (
                PhpKey::Str(b"meta_value".to_vec()),
                PhpValue::Str(Vec::new()),
            ),
            (
                PhpKey::Str(b"post_type".to_vec()),
                PhpValue::Str(b"post".to_vec()),
            ),
            (
                PhpKey::Str(b"suppress_filters".to_vec()),
                PhpValue::Bool(true),
            ),
        ];
        for (k, v) in given {
            match parsed.iter_mut().find(|(pk, _)| *pk == k) {
                Some(slot) => slot.1 = v,
                None => parsed.push((k, v)),
            }
        }
        if entry_of(&parsed, "post_status").is_none_or(is_empty) {
            let status =
                if entry_of(&parsed, "post_type") == Some(&PhpValue::Str(b"attachment".to_vec())) {
                    "inherit"
                } else {
                    "publish"
                };
            put_entry(
                &mut parsed,
                "post_status",
                PhpValue::Str(status.as_bytes().to_vec()),
            );
        }
        if !entry_of(&parsed, "numberposts").is_none_or(is_empty)
            && entry_of(&parsed, "posts_per_page").is_none_or(is_empty)
        {
            let number = entry_of(&parsed, "numberposts").cloned().unwrap();
            put_entry(&mut parsed, "posts_per_page", number);
        }
        assert!(
            entry_of(&parsed, "category").is_none_or(is_empty)
                && entry_of(&parsed, "include").is_none_or(is_empty)
                && entry_of(&parsed, "exclude").is_none_or(is_empty),
            "the stickies' get_posts() passes no category, include or exclude"
        );
        put_entry(&mut parsed, "ignore_sticky_posts", PhpValue::Bool(true));
        put_entry(&mut parsed, "no_found_rows", PhpValue::Bool(true));
        let runner = self.runner.borrow().upgrade().expect("the world's runner");
        let mut state = self.fresh.borrow().clone().expect("a fresh query's state");
        let this = runner.native(other_owner()).exposed(&*self.object);
        runner
            .query_with(&this, &mut state, &PhpValue::Array(parsed))
            .map_err(|e| PostError::Db(e.to_string()))
    }
}

/// One notice raised: `(kind, function, message or replacement, version)`.
pub type Raised = (String, String, Vec<u8>, String);

/// The notices raised, in order.
#[derive(Default)]
pub struct RunNotices {
    pub raised: RefCell<Vec<Raised>>,
}

impl Notices for RunNotices {
    fn doing_it_wrong(&self, function: &str, message: &[u8], version: &str) {
        self.raised.borrow_mut().push((
            "doing_it_wrong".into(),
            function.into(),
            message.to_vec(),
            version.into(),
        ));
    }

    fn query_deprecated_argument(
        &self,
        function: &str,
        version: &str,
        message: &[u8],
    ) -> Result<(), QueryError> {
        self.raised.borrow_mut().push((
            "deprecated_argument".into(),
            function.into(),
            message.to_vec(),
            version.into(),
        ));
        Ok(())
    }

    fn query_deprecated_function(
        &self,
        function: &str,
        version: &str,
        replacement: &[u8],
    ) -> Result<(), QueryError> {
        self.raised.borrow_mut().push((
            "deprecated_function".into(),
            function.into(),
            replacement.to_vec(),
            version.into(),
        ));
        Ok(())
    }
}

/// The recorder's SQL text: its fixed placeholder escape `{placeholder}` (the step reports wpdb's random one as
/// that), removed as wpdb removes its own, back to `%`.
pub struct RecorderSqlText;

impl SqlText for RecorderSqlText {
    fn placeholder_escape(&self) -> Vec<u8> {
        b"{placeholder}".to_vec()
    }

    fn remove_placeholder_escape(&self, text: &[u8]) -> Result<Vec<u8>, QueryError> {
        let placeholder = b"{placeholder}";
        let mut out = Vec::with_capacity(text.len());
        let mut i = 0;
        while i < text.len() {
            if text[i..].starts_with(placeholder) {
                out.push(b'%');
                i += placeholder.len();
            } else {
                out.push(text[i]);
                i += 1;
            }
        }
        Ok(out)
    }

    fn esc_sql(&self, data: &PhpValue) -> Result<PhpValue, QueryError> {
        speedyspec_wp_query::PlainSqlText.esc_sql(data)
    }
}

/// One run scenario's world: the parse side's doubles ([`World`]), and the run side's over them.
pub struct RunWorld {
    pub parse: World,
    /// The run seed's users, where the world is [`seeded`](RunWorld::seeded) with the run's site.
    pub users: Rc<RunUsers>,
    /// The run seed's posts seam, where the world is seeded.
    pub posts: Rc<RunPosts>,
    pub wpdb: Rc<ScriptedWpdb>,
    pub cache: Rc<RecordingCache>,
    pub registry: Rc<SiteRegistry>,
    pub clock: Rc<FrozenClock>,
    pub nested: Rc<NestedQueries>,
    pub notices: Rc<RunNotices>,
    /// What the `hooks-*` recorders and the helpers that report (`compat_global_mark`, `compat_hook_all`) kept for
    /// the running step, in order ([`HookEntry`]).
    pub hook_log: Rc<RefCell<Vec<HookEntry>>>,
    pub runner: Rc<QueryRunnerApi>,
}

impl RunWorld {
    /// The run side over the parse side's doubles (query-parse's site).
    pub fn new() -> RunWorld {
        RunWorld::build(false)
    }

    /// The run side over compat/query-run's site: its posts, post types, users, terms and options, and the tax query
    /// whose SQL is the replay's markers (`support::run_site`).
    pub fn seeded() -> RunWorld {
        RunWorld::build(true)
    }

    fn build(seeded: bool) -> RunWorld {
        let parse = World::new();
        let cache = Rc::new(RecordingCache::default());
        let hook_log: Rc<RefCell<Vec<HookEntry>>> = Rc::default();
        let count: Rc<Cell<usize>> = Rc::default();
        let posts = Rc::new(RunPosts {
            cache: Some(cache.clone()),
            log: Some(hook_log.clone()),
            position: Some(count.clone()),
            ..RunPosts::default()
        });
        let users = Rc::new(RunUsers {
            posts: Some(posts.clone()),
            ..RunUsers::default()
        });
        let wpdb = Rc::new(ScriptedWpdb {
            count,
            ..ScriptedWpdb::default()
        });
        let registry = Rc::new(SiteRegistry::default());
        let clock = Rc::new(FrozenClock::default());
        let nested = Rc::new(NestedQueries::default());
        let notices = Rc::new(RunNotices::default());
        let mut ports = parse.api.ports().clone();
        ports.wpdb = wpdb.clone();
        if seeded {
            ports.posts = posts.clone();
            ports.options = Rc::new(HookedOptions {
                options: parse.options.clone(),
                hooks: parse.hooks.clone(),
            });
            ports.users = users.clone();
            ports.terms = Rc::new(RunTerms::default());
            ports.tax_query = Rc::new(RunTaxQuery::default());
            for (name, value) in [
                ("posts_per_page", "5"),
                ("posts_per_rss", "4"),
                ("comments_per_page", "3"),
                ("show_on_front", "posts"),
            ] {
                parse.options.force(name, HookValue::Str(value.into()));
            }
            parse.options.force(
                "sticky_posts",
                speedyspec_php_serialize::to_hook_value(&super::list(vec![
                    PhpValue::Int(3),
                    PhpValue::Int(11),
                    PhpValue::Int(74),
                ])),
            );
        }
        let parser = Rc::new(QueryParserApi::new(ports.clone()));
        let meta = Rc::new(MetaQueryApi::new(
            ports.hooks.clone(),
            wpdb.clone(),
            Rc::new(WpdbMetaTables::new(wpdb.clone(), false)),
        ));
        let date = {
            let (hooks, wpdb, options) = (ports.hooks.clone(), wpdb.clone(), parse.options.clone());
            let notices = notices.clone();
            Rc::new(move || {
                let dates: Rc<dyn speedyspec_wp_query_contracts::DateParser> = if seeded {
                    Rc::new(RunDates)
                } else {
                    Rc::new(TestDates::new(Rc::new(Default::default())))
                };
                DateQueryApi::new(
                    hooks.clone(),
                    wpdb.clone(),
                    options.clone(),
                    dates,
                    Rc::new(TestEscaper::default()),
                    notices.clone(),
                    false,
                )
            }) as Rc<dyn Fn() -> DateQueryApi>
        };
        let runner = Rc::new(QueryRunnerApi::new(
            parser,
            RunnerPorts {
                parser: ports,
                cache: cache.clone(),
                comments: if seeded {
                    Rc::new(RunComments)
                } else {
                    Rc::new(NoComments)
                },
                post_types: registry.clone(),
                post_statuses: registry.clone(),
                clock: clock.clone(),
                stickies: nested.clone(),
                l10n: Rc::new(SetupStrings {
                    hooks: parse.hooks.clone(),
                }),
                mime_types: Rc::new(NoMimeTypes),
                sql: Rc::new(RecorderSqlText),
                microtime: clock.clone(),
                menus: Rc::new(NoMenuItems),
                registry_hooks: if seeded {
                    Rc::new(RunHookRegistry {
                        hooks: parse.hooks.clone(),
                    })
                } else {
                    Rc::new(NoHookRegistry)
                },
                notices: notices.clone(),
                meta,
                date,
            },
        ));
        *nested.runner.borrow_mut() = Rc::downgrade(&runner);
        RunWorld {
            parse,
            users,
            posts,
            wpdb,
            cache,
            registry,
            clock,
            nested,
            notices,
            hook_log,
            runner,
        }
    }
}

/// `remove_all_filters( $hook )` (plugin.php) on the world's hooks: every callback at every priority, the replay's
/// recorders included, as WordPress removes them.
pub struct RunHookRegistry {
    pub hooks: Rc<speedyspec_wp_hooks::WpHookApi>,
}

impl speedyspec_wp_query_contracts::HookRegistry for RunHookRegistry {
    fn remove_all_filters(&self, hook: &[u8]) -> Result<(), QueryError> {
        let name =
            speedyspec_wp_hooks_contracts::HookName::from(String::from_utf8_lossy(hook).as_ref());
        self.hooks
            .remove_all_filters(&name, None)
            .map(|_| ())
            .map_err(|e| QueryError::Hook(e.message))
    }
}

/// `get_option( $name, $default )` as option.php fires its filters around the stored value: `pre_option_{name}` and
/// `pre_option` (a value other than `false` answers), the stored value or `default_option_{name}`, then
/// `option_{name}`; each skipped when nothing is hooked.
pub struct HookedOptions {
    pub options: Rc<super::date::TestOptions>,
    pub hooks: Rc<speedyspec_wp_hooks::WpHookApi>,
}

impl HookedOptions {
    fn filter(
        &self,
        hook: &str,
        value: HookValue,
        args: Vec<HookValue>,
    ) -> Result<HookValue, speedyspec_wp_options_contracts::OptionsError> {
        use speedyspec_wp_hooks_contracts::{Count, HookName};
        let name = HookName::from(hook);
        if self.hooks.skip_if_empty(&name, Count::Filters).unwrap() {
            return Ok(value);
        }
        Ok(self.hooks.apply_filters(&name, value, args).unwrap())
    }
}

impl speedyspec_wp_options_contracts::Options for HookedOptions {
    fn get_option(
        &self,
        name: &str,
        default: Option<HookValue>,
    ) -> Result<HookValue, speedyspec_wp_options_contracts::OptionsError> {
        let named = HookValue::Str(name.to_owned());
        let passed = default.clone().unwrap_or(HookValue::Bool(false));
        let pre = self.filter(
            &format!("pre_option_{name}"),
            HookValue::Bool(false),
            vec![named.clone(), passed.clone()],
        )?;
        let pre = self.filter("pre_option", pre, vec![named.clone(), passed.clone()])?;
        if pre != HookValue::Bool(false) {
            return Ok(pre);
        }
        let stored = self.options.get_option(name, Some(HookValue::Null))?;
        let value = if stored == HookValue::Null {
            self.filter(
                &format!("default_option_{name}"),
                passed.clone(),
                vec![named.clone(), HookValue::Bool(default.is_some())],
            )?
        } else {
            stored
        };
        self.filter(&format!("option_{name}"), value, vec![named])
    }

    fn add_option(
        &self,
        name: &str,
        value: HookValue,
        deprecated: HookValue,
        autoload: HookValue,
    ) -> Result<bool, speedyspec_wp_options_contracts::OptionsError> {
        self.options.add_option(name, value, deprecated, autoload)
    }

    fn update_option(
        &self,
        name: &str,
        value: HookValue,
        autoload: HookValue,
    ) -> Result<bool, speedyspec_wp_options_contracts::OptionsError> {
        self.options.update_option(name, value, autoload)
    }

    fn delete_option(
        &self,
        name: &str,
    ) -> Result<bool, speedyspec_wp_options_contracts::OptionsError> {
        self.options.delete_option(name)
    }
}

/// The seed's comments (setup.php's header): 1-9 on post 1, 10 and 11 on post 2, 12-14 on page 30, plus the ones
/// the cache scenarios insert (20 on post 3, 21 on attachment 40, 22 on post 3).
fn comment_post(id: i64) -> Option<i64> {
    match id {
        1..=9 => Some(1),
        10 | 11 => Some(2),
        12..=14 => Some(30),
        20 | 22 => Some(3),
        21 => Some(40),
        _ => None,
    }
}

/// `_prime_comment_caches()` and `array_map( 'get_comment' )` over the seed: a `WP_Comment` with its `comment_ID`
/// and `comment_post_ID` as the strings PHP holds, or null for an id the seed lacks.
pub struct RunComments;

impl speedyspec_wp_query_contracts::Comments for RunComments {
    fn feed_comments(&self, ids: &[PhpValue]) -> Result<Vec<PhpValue>, QueryError> {
        Ok(ids
            .iter()
            .map(|id| {
                let id = speedyspec_php_serialize::semantics::to_php_int(id);
                comment_post(id).map_or(PhpValue::Null, |post| PhpValue::Object {
                    class: "WP_Comment".into(),
                    properties: vec![
                        (
                            PhpKey::Str(b"comment_ID".to_vec()),
                            PhpValue::Str(id.to_string().into_bytes()),
                        ),
                        (
                            PhpKey::Str(b"comment_post_ID".to_vec()),
                            PhpValue::Str(post.to_string().into_bytes()),
                        ),
                    ],
                })
            })
            .collect())
    }
}

/// What a recorder kept of one hook argument: the step's query as the object held it then, or a value.
#[derive(Clone, Debug)]
pub enum Seen {
    /// `$this`: the state the object held (`None` where it held none).
    This(Option<Box<speedyspec_wp_query_contracts::QueryState>>),
    /// Any other argument.
    Value(PhpValue),
}

/// One entry of a step's `hooks` report.
#[derive(Clone, Debug)]
pub enum HookEntry {
    /// `compat_hook_in()` and `compat_hook_out()`: the hook, its arguments, and the callbacks' answer.
    Hook {
        hook: String,
        args: Vec<Seen>,
        returned: Option<Seen>,
    },
    /// `compat_global_mark()`: the hook, and `$GLOBALS['wp_query']` where it is the step's query.
    Global {
        hook: String,
        global: Option<Box<speedyspec_wp_query_contracts::QueryState>>,
    },
    /// `compat_hook_all()`: a hook `all` saw.
    All(String),
    /// `compat_hook_in()` of a hook given another query (the stickies' nested one): its name only.
    Other(String),
    /// Where a port call began (the posts seam's cache priming, `get_post_status()`, the lazy loader): the hooks
    /// the port's own code fires (the term query's, the meta cache's) are the recording's, not `get_posts()`'s.
    Port(&'static str),
}

/// The hooks `compat_hook_all()` leaves out: the options API's and `query`.
pub fn options_or_query_hook(hook: &str) -> bool {
    hook.starts_with("pre_option")
        || hook.starts_with("default_option_")
        || hook.starts_with("option_")
        || matches!(
            hook,
            "pre_wp_load_alloptions"
                | "wp_autoload_values_to_autoload"
                | "pre_cache_alloptions"
                | "alloptions"
                | "query"
        )
}

/// A hook value as PHP holds it.
pub fn php(value: &HookValue) -> PhpValue {
    from_hook_value(value).expect("a PHP value")
}

/// A key's text.
pub fn key_name(key: &PhpKey) -> String {
    match key {
        PhpKey::Int(i) => i.to_string(),
        PhpKey::Str(s) => String::from_utf8_lossy(s).into_owned(),
    }
}

/// A compat/query-run scenario argument as the driver hands it to setup.php: the driver reads scenarios.json with
/// serde_json, so a JSON object reaches PHP with its keys sorted (a numeric key then an int one, as PHP stores it);
/// a list is a list; and the special forms (`compat_object`, `compat_stringable`, `int`, `bytes`, `float`) are as
/// [`arg`](super::parse::arg) reads them, as setup.php's `compat_value()` makes them.
pub fn run_arg(value: &serde_json::Value) -> PhpValue {
    match value {
        serde_json::Value::Object(map) if map.len() == 1 && map.contains_key("compat_object") => {
            let PhpValue::Array(properties) = run_arg(&map["compat_object"]) else {
                panic!("an object's fields are an array");
            };
            PhpValue::Object {
                class: "stdClass".into(),
                properties,
            }
        }
        serde_json::Value::Object(map)
            if map.len() == 1
                && ["compat_stringable", "int", "bytes", "float", "array"]
                    .iter()
                    .any(|k| map.contains_key(*k)) =>
        {
            super::parse::arg(value)
        }
        serde_json::Value::Object(map) => PhpValue::Array(
            map.iter()
                .map(|(k, v)| (super::php_key(k), run_arg(v)))
                .collect(),
        ),
        serde_json::Value::Array(items) => PhpValue::Array(
            items
                .iter()
                .enumerate()
                .map(|(i, v)| (PhpKey::Int(i as i64), run_arg(v)))
                .collect(),
        ),
        other => super::parse::arg(other),
    }
}

/// An array's entries.
type Pairs = Vec<(PhpKey, PhpValue)>;

/// The Rust twin of a run scenario's helper, added to `world`'s hooks at `priority` (removed again by
/// [`remove_helper`](super::parse::remove_helper)). The twins of the helpers that change the query they are given
/// change the state its object holds while the hook runs (`world.parse.object` for the step's query,
/// `world.nested.object` for the stickies' nested one); `global` is whether `$GLOBALS['wp_query']` is the step's
/// query (`compat_global_mark` reports it to [`RunWorld::hook_log`] and writes `compat_mark` there).
/// Answers false for a helper without a twin, or one whose hook the port does not yet hand the state across
/// (`sanitize_title`, behind the formatting port, is a decision-4 boundary only once Task 7's `Boundary` wraps the
/// PHP adapter).
pub fn add_run_helper(
    world: &RunWorld,
    hook: &str,
    helper: &str,
    priority: i64,
    accepted_args: i64,
    global: bool,
) -> bool {
    use speedyspec_wp_hooks_contracts::{Callback, HookError, HookName};
    type Twin = dyn Fn(&[HookValue]) -> Result<HookValue, HookError>;
    let object = world.parse.object.clone();
    let nested = world.nested.object.clone();
    let post_objects = world.posts.clone();
    let posts = world.wpdb.table_name("posts");
    let postmeta = world.wpdb.table_name("postmeta");
    let comments = world.wpdb.table_name("comments");
    let commentmeta = world.wpdb.table_name("commentmeta");
    let log = world.hook_log.clone();
    // `$value . $suffix` of the filter's first argument.
    let append = |suffix: String| {
        move |args: &[HookValue]| {
            let value = speedyspec_php_serialize::semantics::to_php_string(&php(&args[0]));
            Ok::<HookValue, HookError>(HookValue::Bytes(
                [value.as_slice(), suffix.as_bytes()].concat(),
            ))
        }
    };
    // The `posts_clauses` answer `change` makes of the clauses it is given.
    let clauses = |change: fn(Pairs) -> PhpValue| {
        move |args: &[HookValue]| {
            let PhpValue::Array(given) = php(&args[0]) else {
                panic!("posts_clauses is given an array");
            };
            Ok::<HookValue, HookError>(speedyspec_php_serialize::to_hook_value(&change(given)))
        }
    };
    // The object of the query a hook is given: the nested one's where it is among the arguments.
    let held_by = move |args: &[HookValue]| {
        if args.contains(&other_owner()) {
            nested.clone()
        } else {
            object.clone()
        }
    };
    let held = held_by.clone();
    let with_vars = move |args: &[HookValue], change: &dyn Fn(&mut Pairs)| {
        let object = held(args);
        let mut held = object.state.borrow_mut();
        if let Some(PhpValue::Array(vars)) = held.as_mut().and_then(|s| s.query_vars.as_mut()) {
            change(vars);
        }
    };
    let get_post = move |id: i64| {
        use speedyspec_wp_query_contracts::PostObjects;
        post_objects.get_post(&PhpValue::Int(id)).unwrap()
    };
    let hook_value = speedyspec_php_serialize::to_hook_value;
    // `array_reverse( $posts )` / `array_slice( $posts, 0, 1 )` of an array (int keys renumbered), else unchanged.
    let renumbered = |items: Vec<(PhpKey, PhpValue)>| {
        let mut next = 0;
        PhpValue::Array(
            items
                .into_iter()
                .map(|(k, v)| match k {
                    PhpKey::Int(_) => {
                        next += 1;
                        (PhpKey::Int(next - 1), v)
                    }
                    other => (other, v),
                })
                .collect(),
        )
    };
    let put = |vars: &mut Pairs, name: &str, value: PhpValue| {
        speedyspec_php_serialize::semantics::set(vars, name, value);
    };
    let first = |args: &[HookValue]| Ok(args.first().cloned().unwrap_or(HookValue::Null));
    let text = |t: String| Ok::<HookValue, HookError>(HookValue::Str(t));
    let run: Box<Twin> = match helper {
        "__return_true" => Box::new(|_| Ok(HookValue::Bool(true))),
        "__return_false" => Box::new(|_| Ok(HookValue::Bool(false))),
        "__return_empty_array" => Box::new(|_| {
            Ok(speedyspec_php_serialize::to_hook_value(&PhpValue::Array(
                Vec::new(),
            )))
        }),
        "compat_hook_noop" => Box::new(first),
        "compat_hook_all" => {
            let log = log.clone();
            Box::new(move |args| {
                if let Ok(PhpValue::Str(fired)) = from_hook_value(&args[0]) {
                    let fired = String::from_utf8_lossy(&fired).into_owned();
                    if !options_or_query_hook(&fired) {
                        log.borrow_mut().push(HookEntry::All(fired));
                    }
                }
                first(args)
            })
        }
        "compat_filter_comment_feed_groupby" => {
            Box::new(move |_| text(format!("{comments}.comment_ID")))
        }
        "compat_filter_comment_feed_join" => Box::new(append(format!(
            " LEFT JOIN {commentmeta} AS compat_cm ON ( {comments}.comment_ID = compat_cm.comment_id )"
        ))),
        "compat_filter_comment_feed_where" => {
            Box::new(append(format!(" AND {comments}.comment_ID > 1")))
        }
        "compat_filter_comment_feed_limits" => Box::new(move |_| text("LIMIT 2".into())),
        "compat_filter_comment_feed_orderby" => Box::new(move |_| text("comment_ID ASC".into())),
        "compat_filter_empty_string" => Box::new(move |_| text(String::new())),
        "compat_filter_limits_two" => Box::new(move |_| text("LIMIT 0, 2".into())),
        "compat_filter_distinct" => Box::new(move |_| text("DISTINCT".into())),
        "compat_filter_fields_extra" => Box::new(append(", 1 AS test_post_fields".into())),
        "compat_filter_fields_replace" => {
            Box::new(move |_| text(format!("{posts}.ID, {posts}.post_title")))
        }
        "compat_filter_fields_all" => Box::new(move |_| text(format!("{posts}.*"))),
        "compat_filter_request_space" => Box::new(append(" ".into())),
        "compat_filter_where_append" => {
            Box::new(append(format!(" AND {posts}.post_author IN (1, 3)")))
        }
        "compat_filter_where_array" => Box::new(|args| {
            Ok(speedyspec_php_serialize::to_hook_value(&super::list(vec![
                php(&args[0]),
            ])))
        }),
        "compat_filter_clauses_array_where" => Box::new(clauses(|mut c| {
            speedyspec_php_serialize::semantics::set(
                &mut c,
                "where",
                super::list(vec![PhpValue::Str(b" AND 1=1".to_vec())]),
            );
            PhpValue::Array(c)
        })),
        "compat_filter_clauses_empty" => Box::new(clauses(|_| PhpValue::Array(Vec::new()))),
        "compat_filter_clauses_extra" => Box::new(clauses(|mut c| {
            let fields = c
                .iter()
                .find(|(k, _)| *k == PhpKey::Str(b"fields".to_vec()))
                .map(|(_, v)| speedyspec_php_serialize::semantics::to_php_string(v))
                .unwrap_or_default();
            speedyspec_php_serialize::semantics::set(
                &mut c,
                "fields",
                PhpValue::Str([fields.as_slice(), b", 2 AS test_post_clauses"].concat()),
            );
            PhpValue::Array(c)
        })),
        "compat_filter_clauses_missing" => Box::new(clauses(|c| {
            let get = |name: &str| {
                c.iter()
                    .find(|(k, _)| *k == PhpKey::Str(name.as_bytes().to_vec()))
                    .map_or(PhpValue::Null, |(_, v)| v.clone())
            };
            PhpValue::Array(vec![
                (PhpKey::Str(b"where".to_vec()), get("where")),
                (PhpKey::Str(b"fields".to_vec()), get("fields")),
            ])
        })),
        "compat_filter_clauses_object" => Box::new(clauses(|c| PhpValue::Object {
            class: "stdClass".into(),
            properties: c,
        })),
        "compat_filter_clauses_string" => Box::new(move |_| text("x".into())),
        "compat_filter_clauses_stringable_limits" => Box::new(clauses(|mut c| {
            speedyspec_php_serialize::semantics::set(
                &mut c,
                "limits",
                super::parse::stringable("LIMIT 0, 3"),
            );
            PhpValue::Array(c)
        })),
        "compat_filter_search_fixed" => Box::new(move |_| text(" AND 1=1".into())),
        "compat_filter_search_orderby" => {
            Box::new(move |_| text(format!("{posts}.post_title DESC")))
        }
        "compat_filter_exclusion_prefix_hash" => Box::new(move |_| text("#".into())),
        "compat_filter_join_meta" => Box::new(move |args| {
            let join = speedyspec_php_serialize::semantics::to_php_string(&php(&args[0]));
            Ok(HookValue::Bytes(
                [
                    join.as_slice(),
                    format!(
                        " LEFT JOIN {postmeta} AS compat_pm ON ( {posts}.ID = compat_pm.post_id AND compat_pm.meta_key = 'color' )"
                    )
                    .as_bytes(),
                ]
                .concat(),
            ))
        }),
        "compat_filter_groupby_id" => Box::new(move |_| text(format!("{posts}.ID"))),
        "compat_filter_orderby_title" => Box::new(move |_| text(format!("{posts}.post_title ASC"))),
        "compat_action_pre_get_posts_empty_s" => Box::new(move |args| {
            with_vars(args, &|vars| put(vars, "s", PhpValue::Str(Vec::new())));
            first(args)
        }),
        "compat_action_pre_get_posts_change" => {
            let held_by = held_by.clone();
            Box::new(move |args| {
                let object = held_by(args);
                let mut held = object.state.borrow_mut();
                if let Some(state) = held.as_mut() {
                    if let Some(PhpValue::Array(vars)) = state.query_vars.as_mut() {
                        vars.retain(|(k, _)| {
                            ![b"posts_per_page".as_slice(), b"fields", b"m"]
                                .iter()
                                .any(|n| *k == PhpKey::Str(n.to_vec()))
                        });
                        speedyspec_php_serialize::semantics::set(
                            vars,
                            "post_type",
                            PhpValue::Str(b"page".to_vec()),
                        );
                    }
                    state.query_vars_changed = Some(PhpValue::Bool(false));
                }
                first(args)
            })
        }
        "compat_action_ignore_sticky" => Box::new(move |args| {
            with_vars(args, &|vars| {
                put(vars, "ignore_sticky_posts", PhpValue::Bool(true))
            });
            first(args)
        }),
        "compat_action_not_in_sticky" => Box::new(move |args| {
            with_vars(args, &|vars| {
                put(vars, "post__not_in", super::list(vec![PhpValue::Int(11)]))
            });
            first(args)
        }),
        "compat_filter_where_set_ppp" => Box::new(move |args| {
            with_vars(args, &|vars| put(vars, "posts_per_page", PhpValue::Int(2)));
            first(args)
        }),
        "compat_filter_search_columns_alias" => Box::new(move |args| {
            with_vars(args, &|vars| put(vars, "posts_per_page", PhpValue::Int(1)));
            first(args)
        }),
        "compat_filter_search_columns_content"
        | "compat_filter_search_columns_bogus"
        | "compat_filter_search_columns_only_bogus" => {
            let columns: &'static [&'static str] = match helper {
                "compat_filter_search_columns_content" => &["post_content"],
                "compat_filter_search_columns_bogus" => &["post_title", "post_bogus"],
                _ => &["post_bogus"],
            };
            Box::new(move |_| {
                Ok(speedyspec_php_serialize::to_hook_value(&super::list(
                    columns
                        .iter()
                        .map(|c| PhpValue::Str(c.as_bytes().to_vec()))
                        .collect(),
                )))
            })
        }
        "compat_filter_pre_query_null" => Box::new(|_| Ok(HookValue::Null)),
        "compat_filter_pre_query_empty" => Box::new(move |_| Ok(hook_value(&super::list(vec![])))),
        "compat_filter_pre_query_ids" => Box::new(move |_| {
            Ok(hook_value(&super::list(vec![
                PhpValue::Int(3),
                PhpValue::Int(1),
                PhpValue::Int(2),
            ])))
        }),
        "compat_filter_pre_query_objects" => {
            Box::new(move |_| Ok(hook_value(&super::list(vec![get_post(2), get_post(1)]))))
        }
        "compat_filter_pre_query_rows" => Box::new(move |_| {
            let row = |id: &str, parent: &str| PhpValue::Object {
                class: "stdClass".into(),
                properties: vec![
                    (
                        PhpKey::Str(b"ID".to_vec()),
                        PhpValue::Str(id.as_bytes().to_vec()),
                    ),
                    (
                        PhpKey::Str(b"post_parent".to_vec()),
                        PhpValue::Str(parent.as_bytes().to_vec()),
                    ),
                ],
            };
            Ok(hook_value(&super::list(vec![
                row("31", "30"),
                row("30", "0"),
            ])))
        }),
        "compat_filter_pre_query_missing" => Box::new(move |_| {
            Ok(hook_value(&super::list(vec![
                PhpValue::Int(999),
                PhpValue::Int(998),
            ])))
        }),
        "compat_filter_pre_query_x" => Box::new(move |_| text("x".into())),
        "compat_filter_pre_query_found" => {
            let held_by = held_by.clone();
            Box::new(move |args| {
                let object = held_by(args);
                if let Some(state) = object.state.borrow_mut().as_mut() {
                    state.found_posts = Some(PhpValue::Int(9));
                    state.max_num_pages = Some(PhpValue::Int(4));
                }
                Ok(hook_value(&super::list(vec![
                    PhpValue::Int(1),
                    PhpValue::Int(2),
                ])))
            })
        }
        "compat_filter_split_true" => Box::new(|_| Ok(HookValue::Bool(true))),
        "compat_filter_split_false" => Box::new(|_| Ok(HookValue::Bool(false))),
        "compat_filter_found_posts_query" => Box::new(move |_| text("SELECT 7".into())),
        "compat_filter_found_posts_query_negative" => Box::new(move |_| text("SELECT -5".into())),
        "compat_filter_found_posts_negative" => Box::new(|_| Ok(HookValue::Int(-3))),
        "compat_filter_found_posts_string" => Box::new(move |_| text("4".into())),
        "compat_filter_found_posts_float" => Box::new(|_| Ok(HookValue::Float(2.7))),
        "compat_filter_posts_reverse" => Box::new(move |args| match php(&args[0]) {
            PhpValue::Array(mut items) => {
                items.reverse();
                Ok(hook_value(&renumbered(items)))
            }
            _ => first(args),
        }),
        "compat_filter_posts_first" => Box::new(move |args| match php(&args[0]) {
            PhpValue::Array(items) => {
                Ok(hook_value(&renumbered(items.into_iter().take(1).collect())))
            }
            _ => first(args),
        }),
        "compat_filter_posts_replace" => {
            Box::new(move |_| Ok(hook_value(&super::list(vec![get_post(1)]))))
        }
        "compat_filter_the_preview" => Box::new(|_| Ok(HookValue::Int(1))),
        "compat_filter_request_ids_space" => Box::new(append(" ".into())),
        "compat_filter_sticky_string" => Box::new(move |_| {
            Ok(hook_value(&super::list(vec![PhpValue::Str(
                b"11".to_vec(),
            )])))
        }),
        "compat_filter_sticky_scalar" => Box::new(move |_| text("3".into())),
        "compat_global_mark" | "compat_filter_gettext_global" if hook != "sanitize_title" => {
            let name = hook.to_owned();
            let marked = helper == "compat_filter_gettext_global";
            let (object, log) = (world.parse.object.clone(), log.clone());
            Box::new(move |args| {
                let seen = global
                    .then(|| object.state.borrow().clone().map(Box::new))
                    .flatten();
                log.borrow_mut().push(HookEntry::Global {
                    hook: name.clone(),
                    global: seen,
                });
                if global {
                    with_vars(&[super::parse::owner()], &|vars| {
                        put(
                            vars,
                            "compat_mark",
                            PhpValue::Str(name.clone().into_bytes()),
                        )
                    });
                }
                match args.first() {
                    // `'translated: ' . $translation`.
                    Some(HookValue::Str(translation)) if marked => {
                        text(format!("translated: {translation}"))
                    }
                    _ => first(args),
                }
            })
        }
        _ => return false,
    };
    world
        .parse
        .hooks
        .add_filter(
            &HookName::from(hook),
            Callback::rust(helper, move |args: &[HookValue]| run(args)),
            &HookValue::Int(priority),
            accepted_args,
        )
        .unwrap();
    true
}

// ---- the runner conformance suite's factory ----

/// The `wpdb` double `query_runner_suite` asks for: WordPress's own `prepare()` (the `wp_` prefix, an empty
/// placeholder escape), and each statement answered from the suite's script in order, its bytes asserted; every
/// statement must have run when the runner is dropped.
pub struct ReplyWpdb {
    pub prepared: TestWpdb,
    script: RefCell<
        std::collections::VecDeque<(String, speedyspec_wp_query_contracts::conformance::Reply)>,
    >,
}

impl ReplyWpdb {
    pub fn new(statements: &[(&str, speedyspec_wp_query_contracts::conformance::Reply)]) -> Self {
        ReplyWpdb {
            prepared: TestWpdb::new(),
            script: RefCell::new(
                statements
                    .iter()
                    .map(|(sql, reply)| ((*sql).to_owned(), reply.clone()))
                    .collect(),
            ),
        }
    }
}

impl Drop for ReplyWpdb {
    fn drop(&mut self) {
        if !std::thread::panicking() {
            let left = self.script.borrow();
            assert!(
                left.is_empty(),
                "statements never run: {:?}",
                left.iter().map(|(s, _)| s).collect::<Vec<_>>()
            );
        }
    }
}

impl Wpdb for ReplyWpdb {
    fn table_name(&self, logical: &str) -> String {
        self.prepared.table_name(logical)
    }

    fn query_statement(&self, _stmt: DataStatement) -> Result<QueryOutcome, WpDbError> {
        unimplemented!("get_posts() runs its SQL as text")
    }

    fn query_bytes(&self, sql: &[u8]) -> Result<QueryOutcome, WpDbError> {
        use speedyspec_wp_query_contracts::conformance::Reply;
        let (expected, reply) =
            self.script.borrow_mut().pop_front().unwrap_or_else(|| {
                panic!("an unscripted statement: {}", String::from_utf8_lossy(sql))
            });
        assert_eq!(
            String::from_utf8_lossy(sql),
            expected,
            "the statement's bytes"
        );
        let text = |v: &PhpValue| match v {
            PhpValue::Null => None,
            other => Some(speedyspec_php_serialize::semantics::to_php_string(other)),
        };
        let rows = match reply {
            Reply::Col(values) => values
                .iter()
                .map(|v| WpRow {
                    fields: vec![("col".into(), text(v))],
                })
                .collect(),
            Reply::Var(value) => vec![WpRow {
                fields: vec![("var".into(), text(&value))],
            }],
            Reply::Rows(rows) => rows
                .iter()
                .map(|row| match row {
                    PhpValue::Object { properties, .. } => WpRow {
                        fields: properties
                            .iter()
                            .map(|(k, v)| (super::run::key_name(k), text(v)))
                            .collect(),
                    },
                    other => panic!("a row is an object, not {other:?}"),
                })
                .collect(),
        };
        Ok(QueryOutcome::Rows(Rc::new(rows)))
    }

    fn prepare(&self, query: Option<&[u8]>, args: &[WpValue]) -> Option<Vec<u8>> {
        self.prepared.prepare(query, args)
    }

    fn process_fields(
        &self,
        _table: &str,
        _data: &[(String, WpValue)],
        _format: Option<&[String]>,
    ) -> Result<Vec<Field>, WpDbError> {
        unimplemented!("get_posts() writes nothing")
    }

    fn insert(
        &self,
        _table: &str,
        _data: &[(String, WpValue)],
        _format: Option<&[String]>,
    ) -> Result<u64, WpDbError> {
        unimplemented!("get_posts() writes nothing")
    }

    fn update(
        &self,
        _table: &str,
        _data: &[(String, WpValue)],
        _conditions: &[(String, WpValue)],
        _format: Option<&[String]>,
        _where_format: Option<&[String]>,
    ) -> Result<u64, WpDbError> {
        unimplemented!("get_posts() writes nothing")
    }

    fn delete(
        &self,
        _table: &str,
        _conditions: &[(String, WpValue)],
        _where_format: Option<&[String]>,
    ) -> Result<u64, WpDbError> {
        unimplemented!("get_posts() writes nothing")
    }

    fn insert_id(&self) -> u64 {
        0
    }

    fn suppress_errors(&self, _suppress: bool) -> bool {
        false
    }

    fn charset(&self) -> String {
        "utf8mb4".into()
    }
}

/// A runner over every port's neutral answer (nothing hooked, no options, no post types or statuses, no taxonomy,
/// nobody logged in, the empty placeholder escape, a cache kept for the runner's life), `wp_parse_args()` parsing a
/// query string as `wp_parse_str()` does, and `wpdb` scripted with `statements`: what `query_runner_suite` asks of
/// its factory.
pub fn neutral_runner(
    statements: &[(&str, speedyspec_wp_query_contracts::conformance::Reply)],
) -> Box<dyn speedyspec_wp_query_contracts::QueryRunner> {
    use speedyspec_wp_query::{
        NoMenuItems, NoPostObjects, NoPostStatuses, NoPostTypes, NoRequest, NoStickies,
        NoTaxonomies, NoTerms, NoTranslations, NobodyLoggedIn, ParserPorts, PlainObjects,
        PlainSqlText, SystemMicrotime, UtcClock,
    };
    let hooks = super::hooks();
    let wpdb = Rc::new(ReplyWpdb::new(statements));
    let options = Rc::new(super::date::TestOptions::default());
    let notices = Rc::new(RunNotices::default());
    let ports = ParserPorts {
        hooks: hooks.clone(),
        wpdb: wpdb.clone(),
        options: options.clone(),
        tax_query: Rc::new(NoTaxonomies),
        terms: Rc::new(NoTerms),
        users: Rc::new(NobodyLoggedIn),
        posts: Rc::new(NoPostObjects),
        request: Rc::new(NoRequest),
        formatting: Rc::new(super::site::SiteFormatting {
            hooks: hooks.clone(),
        }),
        translator: Rc::new(NoTranslations),
        objects: Rc::new(PlainObjects),
        strings: Rc::new(speedyspec_wp_query::NoObjectStrings),
    };
    let meta = Rc::new(MetaQueryApi::new(
        hooks.clone(),
        wpdb.clone(),
        Rc::new(WpdbMetaTables::new(wpdb.clone(), false)),
    ));
    let date = {
        let (hooks, wpdb, options, notices) = (
            hooks.clone(),
            wpdb.clone(),
            options.clone(),
            notices.clone(),
        );
        Rc::new(move || {
            DateQueryApi::new(
                hooks.clone(),
                wpdb.clone(),
                options.clone(),
                Rc::new(TestDates::new(Rc::new(Default::default()))),
                Rc::new(TestEscaper::default()),
                notices.clone(),
                false,
            )
        }) as Rc<dyn Fn() -> DateQueryApi>
    };
    let parser = Rc::new(QueryParserApi::new(ports.clone()));
    Box::new(QueryRunnerApi::new(
        parser,
        RunnerPorts {
            parser: ports,
            cache: Rc::new(RecordingCache::default()),
            comments: Rc::new(NoComments),
            post_types: Rc::new(NoPostTypes),
            post_statuses: Rc::new(NoPostStatuses),
            clock: Rc::new(UtcClock),
            stickies: Rc::new(NoStickies),
            l10n: Rc::new(UntranslatedStrings),
            mime_types: Rc::new(NoMimeTypes),
            sql: Rc::new(PlainSqlText),
            microtime: Rc::new(SystemMicrotime),
            menus: Rc::new(NoMenuItems),
            registry_hooks: Rc::new(NoHookRegistry),
            notices,
            meta,
            date,
        },
    ))
}
