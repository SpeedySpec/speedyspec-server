//! Shared by the tests: the hook API over the memory store, the `Wpdb` test double whose `prepare()` is
//! WordPress's own (speedyspec-wp-db's port), the recorded compat/meta-query, compat/date-query and
//! compat/query-parse scenarios, the recorder's value encoding, and the Rust twins of the setup.php filter
//! callbacks. The date query's own doubles (options, notices, the date parser) are in [`date`]; the query-parse
//! recording's rebuild of each step's state is in [`parse`], and its site's port doubles in [`site`].

#![allow(dead_code)]

pub mod cursor;
pub mod date;
pub mod fn_replay;
pub mod fn_site;
pub mod loop_replay;
pub mod loop_site;
pub mod parse;
pub mod replay;
pub mod run;
pub mod run_replay;
pub mod run_site;
pub mod site;

use std::cell::RefCell;
use std::path::PathBuf;
use std::rc::Rc;

use speedyspec_data::Statement;
use speedyspec_php_serialize::semantics::{get, is_integer_key, isset};
use speedyspec_php_serialize::{PhpKey, PhpValue, from_hook_value, to_hook_value};
use speedyspec_wp_db::{DoingItWrong, PlaceholderEscape, Prepare};
use speedyspec_wp_db_contracts::{Field, QueryOutcome, WpDbError, WpValue, Wpdb};
use speedyspec_wp_hooks::{IgnoreDeprecations, WpHookApi};
use speedyspec_wp_hooks_contracts::{Callback, HookError, HookName, HookValue};
use speedyspec_wp_hooks_memory::MemoryHookStore;
use speedyspec_wp_query::{MetaQueryApi, WpdbMetaTables};

/// setup.php's world: the hooks, the wpdb, and the API over them, with the meta tables wpdb sets (the network
/// ones on multisite) and the plugin's `$wpdb->thingmeta = 'wp_thingmeta'`.
pub fn world(multisite: bool) -> (Rc<WpHookApi>, Rc<TestWpdb>, MetaQueryApi) {
    let hooks = hooks();
    let wpdb = Rc::new(TestWpdb::new());
    let mut tables = WpdbMetaTables::new(wpdb.clone(), multisite);
    tables.register("thing", "wp_thingmeta");
    let api = MetaQueryApi::new(hooks.clone(), wpdb.clone(), Rc::new(tables));
    (hooks, wpdb, api)
}

/// A fresh hook API over the memory store.
pub fn hooks() -> Rc<WpHookApi> {
    Rc::new(WpHookApi::new(
        Rc::new(MemoryHookStore::new()),
        Rc::new(IgnoreDeprecations),
    ))
}

/// The `Wpdb` test double: setup.php's `wpdb` (prefix `wp_`, blog 1), with
/// WordPress's own `prepare()`. Its placeholder escape is reported as `{placeholder}`, as the recorder reports
/// the random one, and each `_doing_it_wrong()` notice `prepare()` raises is kept for the step to report.
pub struct TestWpdb {
    escape: PlaceholderEscape,
    pub notices: RefCell<Vec<DoingItWrong>>,
}

impl TestWpdb {
    pub fn new() -> TestWpdb {
        TestWpdb {
            escape: PlaceholderEscape::new(None),
            notices: RefCell::new(Vec::new()),
        }
    }

    /// The notices since the last call, as setup.php's `compat_diagnostics()` lists them.
    pub fn take_notices(&self) -> PhpValue {
        let notices = std::mem::take(&mut *self.notices.borrow_mut());
        list(
            notices
                .into_iter()
                .map(|n| {
                    assoc(vec![
                        ("function", s(&n.function)),
                        ("message", s(&n.message)),
                        ("version", s(&n.version)),
                    ])
                })
                .collect(),
        )
    }
}

fn unused<T>() -> T {
    unimplemented!("meta queries only prepare")
}

impl Wpdb for TestWpdb {
    /// `$wpdb->{logical}` as speedyspec-wp-db answers it: the prefixed name for any name, declared or not. Which
    /// meta tables exist is the `MetaTables` port's answer, not this one.
    fn table_name(&self, logical: &str) -> String {
        format!("wp_{logical}")
    }

    fn query_statement(&self, _stmt: Statement) -> Result<QueryOutcome, WpDbError> {
        unused()
    }

    fn query_bytes(&self, _sql: &[u8]) -> Result<QueryOutcome, WpDbError> {
        unused()
    }

    /// `wpdb::prepare()` as WordPress runs it (`allow_unsafe_unquoted_parameters` on, its default).
    fn prepare(&self, query: Option<&[u8]>, args: &[WpValue]) -> Option<Vec<u8>> {
        let outcome = Prepare {
            escape: &self.escape,
            allow_unsafe_unquoted_parameters: true,
        }
        .prepare(query, args);
        self.notices.borrow_mut().extend(outcome.notices);
        outcome.sql.map(|sql| {
            let placeholder = self.escape.placeholder().as_bytes();
            let mut out = Vec::with_capacity(sql.len());
            let mut i = 0;
            while i < sql.len() {
                if sql[i..].starts_with(placeholder) {
                    out.extend_from_slice(b"{placeholder}");
                    i += placeholder.len();
                } else {
                    out.push(sql[i]);
                    i += 1;
                }
            }
            out
        })
    }

    fn process_fields(
        &self,
        _table: &str,
        _data: &[(String, WpValue)],
        _format: Option<&[String]>,
    ) -> Result<Vec<Field>, WpDbError> {
        unused()
    }

    fn insert(
        &self,
        _table: &str,
        _data: &[(String, WpValue)],
        _format: Option<&[String]>,
    ) -> Result<u64, WpDbError> {
        unused()
    }

    fn update(
        &self,
        _table: &str,
        _data: &[(String, WpValue)],
        _conditions: &[(String, WpValue)],
        _format: Option<&[String]>,
        _where_format: Option<&[String]>,
    ) -> Result<u64, WpDbError> {
        unused()
    }

    fn delete(
        &self,
        _table: &str,
        _conditions: &[(String, WpValue)],
        _where_format: Option<&[String]>,
    ) -> Result<u64, WpDbError> {
        unused()
    }

    fn insert_id(&self) -> u64 {
        unused()
    }

    fn suppress_errors(&self, _suppress: bool) -> bool {
        unused()
    }

    fn charset(&self) -> String {
        "utf8mb4".into()
    }
}

// ---- values ----

/// A string value.
pub fn s(text: &str) -> PhpValue {
    PhpValue::Str(text.as_bytes().to_vec())
}

/// A PHP list.
pub fn list(values: Vec<PhpValue>) -> PhpValue {
    PhpValue::Array(
        values
            .into_iter()
            .enumerate()
            .map(|(i, v)| (PhpKey::Int(i as i64), v))
            .collect(),
    )
}

/// The values of an array, in order; nothing for anything else.
pub fn list_values(value: &PhpValue) -> Vec<PhpValue> {
    match value {
        PhpValue::Array(items) => items.iter().map(|(_, v)| v.clone()).collect(),
        _ => Vec::new(),
    }
}

/// An array with string keys, in order.
pub fn assoc(pairs: Vec<(&str, PhpValue)>) -> PhpValue {
    PhpValue::Array(pairs.into_iter().map(|(k, v)| (php_key(k), v)).collect())
}

/// A PHP array key as PHP stores a string key: canonical integers become int keys.
pub fn php_key(name: &str) -> PhpKey {
    if is_integer_key(name.as_bytes()) {
        PhpKey::Int(name.parse().unwrap())
    } else {
        PhpKey::Str(name.as_bytes().to_vec())
    }
}

/// A value in the scenario and recorder encodings: `{"array": [[k, v], …]}` for arrays (string keys stored as PHP
/// stores them), a JSON list for a PHP list, `{"float": x}` for a float, scalars as they are.
pub fn decode(value: &serde_json::Value) -> PhpValue {
    match value {
        serde_json::Value::Null => PhpValue::Null,
        serde_json::Value::Bool(b) => PhpValue::Bool(*b),
        serde_json::Value::Number(n) => match n.as_i64() {
            Some(i) => PhpValue::Int(i),
            None => PhpValue::Float(n.as_f64().unwrap()),
        },
        serde_json::Value::String(text) => s(text),
        serde_json::Value::Array(items) => list(items.iter().map(decode).collect()),
        serde_json::Value::Object(map) if map.contains_key("array") => PhpValue::Array(
            map["array"]
                .as_array()
                .unwrap()
                .iter()
                .map(|pair| {
                    let key = match &pair[0] {
                        serde_json::Value::Number(n) => PhpKey::Int(n.as_i64().unwrap()),
                        serde_json::Value::String(k) => php_key(k),
                        other => panic!("an unrecorded key form {other}"),
                    };
                    (key, decode(&pair[1]))
                })
                .collect(),
        ),
        serde_json::Value::Object(map) if map.contains_key("float") => {
            // A fixture writes the floats JSON cannot hold by name.
            PhpValue::Float(match map["float"].as_str() {
                Some("NAN") => f64::NAN,
                Some("INF") => f64::INFINITY,
                Some("-INF") => f64::NEG_INFINITY,
                _ => map["float"].as_f64().unwrap(),
            })
        }
        other => panic!("an unrecorded value form {other}"),
    }
}

// ---- the recordings ----

fn compat(area: &str, file: &str) -> serde_json::Value {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../compat")
        .join(area)
        .join(file);
    serde_json::from_str(&std::fs::read_to_string(&path).expect("the recording")).unwrap()
}

/// One scenario: its name, whether it runs on multisite, its steps and the recorded results in step order.
pub struct Scenario {
    pub name: String,
    pub multisite: bool,
    pub steps: Vec<serde_json::Value>,
    pub recorded: Vec<serde_json::Value>,
}

/// The scenarios an area's recording holds (`meta-query`, `date-query`), in `scenarios.json` order:
/// `wordpress-7.2-RC2.json` for the single-site ones, `wordpress-7.2-RC2-multisite.json` for the multisite ones.
pub fn scenarios(area: &str, multisite: bool) -> Vec<Scenario> {
    let defined = compat(area, "scenarios.json");
    let recorded = compat(
        area,
        if multisite {
            "wordpress-7.2-RC2-multisite.json"
        } else {
            "wordpress-7.2-RC2.json"
        },
    );
    defined["scenarios"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|sc| sc["multisite"].as_bool().unwrap_or(false) == multisite)
        .map(|sc| {
            let name = sc["name"].as_str().unwrap().to_owned();
            let results = recorded["results"][&name]
                .as_array()
                .unwrap_or_else(|| panic!("{name} is recorded"))
                .clone();
            Scenario {
                name,
                multisite,
                steps: sc["steps"].as_array().unwrap().clone(),
                recorded: results,
            }
        })
        .collect()
}

// ---- setup.php's filter callbacks ----

/// One run of a filter callback: its name and the arguments it received.
pub type Calls = Rc<RefCell<Vec<(String, Vec<PhpValue>)>>>;

fn php(value: &HookValue) -> PhpValue {
    from_hook_value(value).unwrap_or(PhpValue::Null)
}

/// `get_debug_type( $value )` for the values the scenarios pass.
fn debug_type(value: &HookValue) -> String {
    match value {
        HookValue::Null => "null".into(),
        HookValue::Bool(_) => "bool".into(),
        HookValue::Int(_) => "int".into(),
        HookValue::Float(_) => "float".into(),
        HookValue::Str(_) | HookValue::Bytes(_) => "string".into(),
        HookValue::Array(_) => "array".into(),
        HookValue::Opaque(_) => "object".into(),
    }
}

/// `compat_filter_alias()`: a clause keyed `force` gets the alias `forced.alias`.
fn filter_alias(args: &[HookValue]) -> Result<HookValue, HookError> {
    let clause = php(&args[1]);
    if let PhpValue::Array(items) = &clause
        && isset(items, "key").is_some_and(|k| *k == s("force"))
    {
        return Ok(HookValue::Str("forced.alias".into()));
    }
    Ok(args[0].clone())
}

/// `compat_filter_meta_sql()`: marks the join with the filter's other arguments and adds `AND 1 = 1` to the
/// where.
fn filter_meta_sql(args: &[HookValue]) -> Result<HookValue, HookError> {
    let PhpValue::Array(mut sql) = php(&args[0]) else {
        panic!("the SQL is an array");
    };
    let text = |v: &HookValue| {
        String::from_utf8_lossy(&speedyspec_php_serialize::semantics::to_php_string(&php(v)))
            .into_owned()
    };
    let context = if matches!(args[5], HookValue::Null) {
        "no-context".to_owned()
    } else {
        debug_type(&args[5])
    };
    let mark = format!(
        " /* filtered {} {}.{} {context} */",
        text(&args[2]),
        text(&args[3]),
        text(&args[4])
    );
    let append = |sql: &mut Vec<(PhpKey, PhpValue)>, name: &str, tail: &str| {
        let mut value = speedyspec_php_serialize::semantics::to_php_string(get(sql, name).unwrap());
        value.extend_from_slice(tail.as_bytes());
        speedyspec_php_serialize::semantics::set(sql, name, PhpValue::Str(value));
    };
    append(&mut sql, "join", &mark);
    append(&mut sql, "where", " AND 1 = 1");
    Ok(to_hook_value(&PhpValue::Array(sql)))
}

/// `compat_filter_date_columns()` (compat/date-query/setup.php): allows `custom_date` and `registered`.
fn filter_date_columns(args: &[HookValue]) -> Result<HookValue, HookError> {
    let PhpValue::Array(mut columns) = php(&args[0]) else {
        panic!("the columns are an array");
    };
    for column in ["custom_date", "registered"] {
        let next = columns
            .iter()
            .filter_map(|(k, _)| match k {
                PhpKey::Int(i) => Some(i + 1),
                PhpKey::Str(_) => None,
            })
            .max()
            .unwrap_or(0);
        columns.push((PhpKey::Int(next), s(column)));
    }
    Ok(to_hook_value(&PhpValue::Array(columns)))
}

/// `compat_filter_date_sql()` (compat/date-query/setup.php): marks the where with the query's `column` property.
fn filter_date_sql(args: &[HookValue]) -> Result<HookValue, HookError> {
    let text = |v: &PhpValue| {
        String::from_utf8_lossy(&speedyspec_php_serialize::semantics::to_php_string(v)).into_owned()
    };
    let PhpValue::Object { properties, .. } = php(&args[1]) else {
        panic!("the owner is the WP_Date_Query object");
    };
    let column = get(&properties, "column").expect("a column property");
    Ok(HookValue::Str(format!(
        "{} /* filtered {} */",
        text(&php(&args[0])),
        text(column)
    )))
}

/// `add_filter( $hook, $callback, $priority, $accepted_args )` for setup.php's named callbacks, each run logged.
pub fn add_named_filter(
    hooks: &WpHookApi,
    calls: &Calls,
    hook: &str,
    callback: &str,
    priority: i64,
    accepted_args: i64,
) -> bool {
    let run: fn(&[HookValue]) -> Result<HookValue, HookError> = match callback {
        "compat_filter_alias" => filter_alias,
        "compat_filter_meta_sql" => filter_meta_sql,
        "compat_filter_date_columns" => filter_date_columns,
        "compat_filter_date_sql" => filter_date_sql,
        other => panic!("no Rust twin of {other}"),
    };
    let log = calls.clone();
    let name = callback.to_owned();
    let callback = Callback::rust(callback, move |args: &[HookValue]| {
        log.borrow_mut()
            .push((name.clone(), args.iter().map(php).collect()));
        run(args)
    });
    hooks
        .add_filter(
            &HookName::from(hook),
            callback,
            &HookValue::Int(priority),
            accepted_args,
        )
        .unwrap()
}
