//! Shared by the tests: the hook API over the memory store, the `Wpdb` test double whose `prepare()` is
//! WordPress's own (speedyspec-wp-db's port), the recorded compat/meta-query scenarios, the recorder's value
//! encoding, and the Rust twins of setup.php's two filter callbacks.

#![allow(dead_code)]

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

/// A fresh hook API over the memory store.
pub fn hooks() -> Rc<WpHookApi> {
    Rc::new(WpHookApi::new(
        Rc::new(MemoryHookStore::new()),
        Rc::new(IgnoreDeprecations),
    ))
}

/// The `Wpdb` test double: setup.php's `wpdb` (prefix `wp_`, blog 1, and the plugin's `thingmeta`), with
/// WordPress's own `prepare()`. Its placeholder escape is reported as `{placeholder}`, as the recorder reports
/// the random one, and each `_doing_it_wrong()` notice `prepare()` raises is kept for the step to report.
pub struct TestWpdb {
    escape: PlaceholderEscape,
    multisite: bool,
    pub notices: RefCell<Vec<DoingItWrong>>,
}

impl TestWpdb {
    pub fn new(multisite: bool) -> TestWpdb {
        TestWpdb {
            escape: PlaceholderEscape::new(None),
            multisite,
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
    /// `$wpdb->{logical}`: the blog tables and `users`/`usermeta`; `blogmeta` and `sitemeta` only on multisite,
    /// where wpdb sets the global multisite tables; the plugin's `thingmeta`; empty for any other name.
    fn table_name(&self, logical: &str) -> String {
        let blog = [
            "posts",
            "postmeta",
            "comments",
            "commentmeta",
            "terms",
            "termmeta",
            "users",
            "usermeta",
            "options",
            "links",
            "term_taxonomy",
            "term_relationships",
        ];
        let network = [
            "blogs",
            "blogmeta",
            "site",
            "sitemeta",
            "signups",
            "registration_log",
            "blog_versions",
        ];
        if blog.contains(&logical) || (self.multisite && network.contains(&logical)) {
            format!("wp_{logical}")
        } else if logical == "thingmeta" {
            "wp_thingmeta".into()
        } else {
            String::new()
        }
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
            PhpValue::Float(map["float"].as_f64().unwrap())
        }
        other => panic!("an unrecorded value form {other}"),
    }
}

// ---- the recordings ----

fn compat(file: &str) -> serde_json::Value {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../compat/meta-query")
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

/// The scenarios a recording holds, in `scenarios.json` order: `wordpress-7.2-RC2.json` for the single-site ones,
/// `wordpress-7.2-RC2-multisite.json` for the multisite ones.
pub fn scenarios(multisite: bool) -> Vec<Scenario> {
    let defined = compat("scenarios.json");
    let recorded = compat(if multisite {
        "wordpress-7.2-RC2-multisite.json"
    } else {
        "wordpress-7.2-RC2.json"
    });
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
