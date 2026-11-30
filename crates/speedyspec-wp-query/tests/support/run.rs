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

/// The scenarios of compat/query-run, in `scenarios.json` order.
pub fn run_scenarios() -> Vec<Scenario> {
    scenarios("query-run", false)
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

    /// The scripted statements that have not run yet.
    pub fn left(&self) -> Vec<Vec<u8>> {
        self.script.borrow().iter().map(|s| s.sql.clone()).collect()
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
        if let Some(mismatched) = self.mismatched.borrow_mut().as_mut() {
            let next = self.script.borrow_mut().pop_front();
            match next {
                Some(next) if next.sql == *sql => {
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
}

impl RecordingCache {
    /// The calls since the last take.
    pub fn take_calls(&self) -> Vec<CacheCall> {
        self.calls.take()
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
        _expire: i64,
    ) -> Result<bool, ObjectCacheError> {
        let (group, key) = (key_text(group), key_text(key));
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
        _expire: i64,
    ) -> Result<bool, ObjectCacheError> {
        let (group, key) = (key_text(group), key_text(key));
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

    fn timestamp(&self, _datetime: &[u8]) -> Option<i64> {
        unimplemented!("get_posts() reads no timestamp")
    }
}

impl QueryClock for FrozenClock {
    fn microtime(&self) -> Vec<u8> {
        format!("0.00000000 {}", self.now.get()).into_bytes()
    }
}

/// `__()` of the recorder's setup.php: the text untranslated.
pub struct UntranslatedStrings;

impl LocaleStrings for UntranslatedStrings {
    fn translate(&self, text: &str) -> Result<HookValue, PortError> {
        Ok(HookValue::Str(text.to_owned()))
    }

    fn translate_with_context(&self, text: &str, _context: &str) -> Result<HookValue, PortError> {
        Ok(HookValue::Str(text.to_owned()))
    }
}

/// The nested `get_posts()` double: each call's arguments noted, answered from what the test sets.
#[derive(Default)]
pub struct NestedQueries {
    pub calls: RefCell<Vec<PhpValue>>,
    pub answers: RefCell<std::collections::VecDeque<PhpValue>>,
}

impl PostQuery for NestedQueries {
    fn query(&self, args: PhpValue) -> Result<PhpValue, PostError> {
        self.get_posts(args)
    }

    fn get_posts(&self, args: PhpValue) -> Result<PhpValue, PostError> {
        self.calls.borrow_mut().push(args);
        Ok(self
            .answers
            .borrow_mut()
            .pop_front()
            .unwrap_or(PhpValue::Array(Vec::new())))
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
    pub wpdb: Rc<ScriptedWpdb>,
    pub cache: Rc<RecordingCache>,
    pub registry: Rc<SiteRegistry>,
    pub clock: Rc<FrozenClock>,
    pub nested: Rc<NestedQueries>,
    pub notices: Rc<RunNotices>,
    /// What the `hooks-*` recorders and the helpers that report (`compat_global_mark`, `compat_hook_all`) kept for
    /// the running step, in order ([`HookEntry`]).
    pub hook_log: Rc<RefCell<Vec<HookEntry>>>,
    pub runner: QueryRunnerApi,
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
        let users = Rc::new(RunUsers::default());
        let wpdb = Rc::new(ScriptedWpdb::default());
        let cache = Rc::new(RecordingCache::default());
        let registry = Rc::new(SiteRegistry::default());
        let clock = Rc::new(FrozenClock::default());
        let nested = Rc::new(NestedQueries::default());
        let notices = Rc::new(RunNotices::default());
        let hook_log = Rc::default();
        let mut ports = parse.api.ports().clone();
        ports.wpdb = wpdb.clone();
        if seeded {
            ports.posts = Rc::new(RunPosts);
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
        let runner = QueryRunnerApi::new(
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
                l10n: Rc::new(UntranslatedStrings),
                mime_types: Rc::new(NoMimeTypes),
                sql: Rc::new(RecorderSqlText),
                microtime: clock.clone(),
                menus: Rc::new(NoMenuItems),
                registry_hooks: Rc::new(NoHookRegistry),
                notices: notices.clone(),
                meta,
                date,
            },
        );
        RunWorld {
            parse,
            users,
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

/// When a hook a run scenario's filter is on fires, against what the replay runs ([`early_hook`]).
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Firing {
    /// At or before the `WHERE`, on the path Task 4 ports: the replay hooks the helper's Rust twin.
    Early,
    /// From `posts_where` through `posts_request` (Task 5): the comment feed's filters and its
    /// `wp_cache_set_last_changed`, the clause filters, `posts_selection` and `posts_request`; the replay hooks the
    /// helper's Rust twin.
    Request,
    /// After `posts_request` (Task 6): the callback cannot change what the replay compares.
    Late,
}

/// When `hook` fires, in RC2's order (L1928-L3236): `parse_query` (and the parse filters it runs), `pre_get_posts`,
/// `wp_allow_query_attachment_by_filename`, the meta query's `get_meta_sql`, the search's `post_search_columns`,
/// `wp_search_stopwords`, `wp_query_search_exclusion_prefix` and `posts_search`, `sanitize_title` (every slug),
/// `posts_search_orderby`, the options read before the request, and `all`; then the request's hooks from
/// `posts_where` to `posts_request`. Everything else (`posts_pre_query`, `the_preview`, `split_the_query`,
/// `posts_request_ids`, `posts_results`, `the_posts`, `found_posts*`, `option_sticky_posts`, …) fires after.
pub fn early_hook(hook: &str) -> Firing {
    const OPTIONS: [&str; 6] = [
        "posts_per_page",
        "posts_per_rss",
        "comments_per_page",
        "show_on_front",
        "page_on_front",
        "page_for_posts",
    ];
    let option = ["pre_option_", "option_", "default_option_"]
        .iter()
        .find_map(|prefix| hook.strip_prefix(prefix));
    match hook {
        "all"
        | "parse_query"
        | "parse_tax_query"
        | "pre_get_posts"
        | "sanitize_key"
        | "wp_parse_str"
        | "wp_allow_query_attachment_by_filename"
        | "get_meta_sql"
        | "post_search_columns"
        | "wp_search_stopwords"
        | "wp_query_search_exclusion_prefix"
        | "posts_search"
        | "sanitize_title"
        | "posts_search_orderby"
        | "gettext"
        | "gettext_with_context" => Firing::Early,
        "posts_where"
        | "posts_join"
        | "comment_feed_join"
        | "comment_feed_where"
        | "comment_feed_groupby"
        | "comment_feed_orderby"
        | "comment_feed_limits"
        | "wp_cache_set_last_changed"
        | "posts_where_paged"
        | "posts_groupby"
        | "posts_join_paged"
        | "posts_orderby"
        | "posts_distinct"
        | "post_limits"
        | "posts_fields"
        | "posts_clauses"
        | "posts_selection"
        | "posts_where_request"
        | "posts_groupby_request"
        | "posts_join_request"
        | "posts_orderby_request"
        | "posts_distinct_request"
        | "posts_fields_request"
        | "post_limits_request"
        | "posts_clauses_request"
        | "posts_request" => Firing::Request,
        _ if option.is_some_and(|name| OPTIONS.contains(&name)) => Firing::Early,
        _ => Firing::Late,
    }
}

/// The Rust twin of a run scenario's helper on a hook the replay runs, added to `world`'s hooks at `priority`
/// (removed again by [`remove_helper`](super::parse::remove_helper)). The twins of the helpers that change the query
/// change the state `world.parse.object` holds while the hook runs; `global` is whether `$GLOBALS['wp_query']` is
/// the step's query (`compat_global_mark` reports it to [`RunWorld::hook_log`] and writes `compat_mark` there).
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
    let with_vars = move |change: &dyn Fn(&mut Pairs)| {
        let mut held = object.state.borrow_mut();
        if let Some(PhpValue::Array(vars)) = held.as_mut().and_then(|s| s.query_vars.as_mut()) {
            change(vars);
        }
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
            with_vars(&|vars| put(vars, "s", PhpValue::Str(Vec::new())));
            first(args)
        }),
        "compat_action_pre_get_posts_change" => {
            let object = world.parse.object.clone();
            Box::new(move |args| {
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
            with_vars(&|vars| put(vars, "ignore_sticky_posts", PhpValue::Bool(true)));
            first(args)
        }),
        "compat_action_not_in_sticky" => Box::new(move |args| {
            with_vars(&|vars| put(vars, "post__not_in", super::list(vec![PhpValue::Int(11)])));
            first(args)
        }),
        "compat_filter_where_set_ppp" => Box::new(move |args| {
            with_vars(&|vars| put(vars, "posts_per_page", PhpValue::Int(2)));
            first(args)
        }),
        "compat_filter_search_columns_alias" => Box::new(move |args| {
            with_vars(&|vars| put(vars, "posts_per_page", PhpValue::Int(1)));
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
        "compat_global_mark" if hook != "sanitize_title" => {
            let name = hook.to_owned();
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
                    with_vars(&|vars| {
                        put(
                            vars,
                            "compat_mark",
                            PhpValue::Str(name.clone().into_bytes()),
                        )
                    });
                }
                first(args)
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
