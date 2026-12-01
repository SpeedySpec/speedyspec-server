//! Boots PHP with the native areas the query classes run beside (the Hook API, `wpdb`, the object cache and the
//! options API), over a MySQL database of the test's own, and prepares the release they run over: the options
//! area's preparation, then this crate's, in one copy, as the runtime runs them.
//!
//! Two kinds of worker (decision 8): [`boot`] is the worker's own, with `WP_Query`, query.php and the `get_posts()`
//! family declared over the natives, over [`prepared`]'s copy (their release files stubbed); [`boot_stock_class`]
//! declares nothing of them (`QueryArea::without_wp_query()`), over [`prepared_stock`]'s copy, which keeps stock
//! WordPress's `class-wp-query.php`, `query.php` and `post.php`, for the differential tests that run stock's method
//! and the native on two objects of one class.
//!
//! Each test binary gets its own database (`<database>_<suffix>`, made when missing): compat/date-query/setup.php
//! empties `wp_options`.

#![allow(dead_code)]

use std::cell::Cell;
use std::collections::BTreeMap;
use std::path::PathBuf;
use std::rc::Rc;

use speedyspec_container::Container;
use speedyspec_container_php::ContainerArea;
use speedyspec_data::EngineConfig;
use speedyspec_data_mysql::MySqlEngineFactory;
use speedyspec_data_query::{EngineRegistry, parse_one};
use speedyspec_hooks_memory::MemoryHooks;
use speedyspec_php::{BootOptions, NativeArea, Php};
use speedyspec_php_ext::{Value, twins_area};
use speedyspec_wp_db::WpDbConfig;
use speedyspec_wp_db_php::WpDbArea;
use speedyspec_wp_hooks_memory::MemoryHookStore;
use speedyspec_wp_hooks_php::WpHooksArea;
use speedyspec_wp_meta_php::MetaArea;
use speedyspec_wp_object_cache_php::ObjectCacheArea;
use speedyspec_wp_options_php::OptionsArea;
use speedyspec_wp_query_php::QueryArea;
use speedyspec_wp_rewrite_php::{PhpRewriteOptions, RewriteArea};

/// `url` with its database replaced by `<database>_<suffix>`, which is made when missing.
fn own_database(url: &str, suffix: &str) -> String {
    let (base, name) = url.rsplit_once('/').expect("the URL names a database");
    let registry = EngineRegistry::new();
    registry.register_factory(Rc::new(MySqlEngineFactory));
    registry
        .configure(EngineConfig {
            name: "default".into(),
            url: url.to_owned(),
            options: BTreeMap::new(),
        })
        .expect("MySQL is reachable");
    let statement = parse_one(&format!("CREATE DATABASE IF NOT EXISTS {name}_{suffix}")).unwrap();
    registry
        .sql("default")
        .and_then(|sql| sql.execute(&statement))
        .expect("the test database is made");
    format!("{base}/{name}_{suffix}")
}

/// The MySQL URL of the test's own database, `None` (and a skip notice) without `SPEEDYSPEC_TEST_MYSQL_URL`.
pub fn mysql(suffix: &str) -> Option<String> {
    let Ok(url) = std::env::var("SPEEDYSPEC_TEST_MYSQL_URL") else {
        println!("skipped: needs MySQL: set SPEEDYSPEC_TEST_MYSQL_URL");
        return None;
    };
    let own = own_database(&url, suffix);
    // The compat setup files connect through this variable.
    // SAFETY: no other thread runs yet.
    unsafe { std::env::set_var("SPEEDYSPEC_TEST_MYSQL_URL", &own) };
    Some(own)
}

/// The pinned release.
pub fn release() -> PathBuf {
    speedyspec_compat::wordpress_release(&speedyspec_compat::area_wordpress("meta-query"))
        .expect("the pinned release")
}

/// The pinned release, prepared in `<release>-query-port` for the native options area and the declared query area:
/// the meta and date query classes, `WP_Query` and query.php stubbed, and `post.php` without the `get_posts()`
/// family.
pub fn prepared() -> PathBuf {
    let release = release();
    let out = release.with_file_name("wordpress-query-port");
    speedyspec_wp_options_php::prepare_release(&release, &out).expect("option.php prepares");
    speedyspec_wp_query_php::prepare_release(&release, &out).expect("the query classes prepare")
}

/// The pinned release, prepared in `<release>-query-stock` for [`boot_stock_class`]: the options area's
/// preparation, and the meta and date query classes stubbed (the area declares them in either worker); stock
/// WordPress's `class-wp-query.php`, `query.php` and `post.php` stay.
pub fn prepared_stock() -> PathBuf {
    let release = release();
    let out = release.with_file_name("wordpress-query-stock");
    speedyspec_wp_options_php::prepare_release(&release, &out).expect("option.php prepares");
    let mirror = speedyspec_compat::ReleaseMirror::new(&release, &out).expect("the copy mirrors");
    use speedyspec_wp_query_php::{
        DATE_QUERY_FILE, DATE_QUERY_STUB, META_QUERY_FILE, META_QUERY_STUB,
    };
    mirror
        .write(META_QUERY_FILE, META_QUERY_STUB)
        .expect("the meta query stub");
    mirror
        .write(DATE_QUERY_FILE, DATE_QUERY_STUB)
        .expect("the date query stub");
    out
}

pub struct Booted {
    pub php: Php,
    pub container: Rc<Container>,
    /// The object cache area's own (Rust) cache.
    pub cache: Rc<dyn speedyspec_wp_object_cache_contracts::ObjectCache>,
}

/// Boots PHP with the twins, the container, the Hook API, `wpdb`, the object cache, the options API and the query
/// area, over `url`: the worker's own, which declares `WP_Query`, query.php and the `get_posts()` family (run it
/// over [`prepared`]).
pub fn boot(url: &str) -> Booted {
    boot_areas(url, false, false, true, true, false)
}

/// As [`boot`], with nothing of `WP_Query`, query.php or the `get_posts()` family declared
/// (`QueryArea::without_wp_query()`): stock WordPress's class and functions load from [`prepared_stock`], and the
/// natives are called on its objects.
pub fn boot_stock_class(url: &str) -> Booted {
    boot_areas(url, false, false, true, false, false)
}

/// As [`boot_stock_class`], the object cache area's Rust cache bound but its PHP left out, so no `wp_cache_*()`
/// function is declared, as in a worker whose object cache was never loaded.
pub fn boot_without_cache_functions(url: &str) -> Booted {
    boot_areas(url, false, false, false, false, false)
}

/// As [`boot`], with the meta area beside the query area (its `get_meta_sql()` builds the native `WP_Meta_Query`)
/// and the Hook API's testing class (the snapshots WordPress's test case stand-in takes).
pub fn boot_with_meta(url: &str) -> Booted {
    boot_areas(url, true, true, true, true, false)
}

/// As [`boot_with_meta`], with the native rewrite API beside it (`WP_Rewrite`, rewrite.php's functions and
/// `speedyspec_rewrite_match()`, which the patched `WP::parse_request` resolves through), as the worker runs it.
pub fn boot_with_meta_and_rewrite(url: &str) -> Booted {
    boot_areas(url, true, true, true, true, true)
}

fn boot_areas(
    url: &str,
    testing: bool,
    meta: bool,
    cache_functions: bool,
    declared: bool,
    rewrite: bool,
) -> Booted {
    let container = Rc::new(Container::new());
    let hooks = WpHooksArea::new(container.clone(), Rc::new(MemoryHookStore::new()));
    let hooks = if testing { hooks.with_testing() } else { hooks };
    let registry = Rc::new(EngineRegistry::new());
    registry.register_factory(Rc::new(MySqlEngineFactory));
    registry
        .configure(EngineConfig {
            name: "default".into(),
            url: url.to_owned(),
            options: BTreeMap::new(),
        })
        .unwrap();
    let rest = url.trim_start_matches("mysql://");
    let (auth, host_db) = rest.split_once('@').expect("user@host");
    let (user, password) = auth.split_once(':').unwrap_or((auth, ""));
    let (host, name) = host_db.split_once('/').expect("host/database");
    let config = WpDbConfig {
        user: user.into(),
        password: password.into(),
        name: name.into(),
        host: host.into(),
        charset: Some("utf8mb4".into()),
        collate: Some(String::new()),
        table_prefix: "wp_".into(),
    };
    let wpdb = WpDbArea::new(container.clone(), hooks.api(), registry, config);
    let cache = ObjectCacheArea::new(container.clone(), None);
    let object_cache: Rc<dyn speedyspec_wp_object_cache_contracts::ObjectCache> = cache.api();
    let options = OptionsArea::new(container.clone(), hooks.api(), cache.api(), wpdb.api());
    let query = QueryArea::new(container.clone(), hooks.api(), wpdb.api(), options.api());
    // The stock-class worker is a test hook; the tests that boot it require the feature.
    #[cfg(feature = "test-hooks")]
    let query = if declared {
        query
    } else {
        query.without_wp_query()
    };
    #[cfg(not(feature = "test-hooks"))]
    assert!(
        declared,
        "a stock-class worker needs the test-hooks feature"
    );
    let base = ContainerArea::new("tests", container.clone());
    let mut areas: Vec<Rc<dyn NativeArea>> = vec![twins_area()];
    if meta {
        areas.push(Rc::new(QueryArea::ports(MetaArea::ports(base))));
    } else {
        areas.push(Rc::new(QueryArea::ports(base)));
    }
    let meta_area =
        meta.then(|| MetaArea::new(container.clone(), hooks.api(), cache.api(), wpdb.api()));
    let rewrite_area = rewrite
        .then(|| RewriteArea::new(container.clone(), hooks.api(), Rc::new(PhpRewriteOptions)));
    areas.extend([Rc::new(hooks) as Rc<dyn NativeArea>, Rc::new(wpdb)]);
    if cache_functions {
        areas.push(Rc::new(cache));
    }
    if let Some(meta_area) = meta_area {
        areas.push(Rc::new(meta_area));
    }
    areas.extend([Rc::new(options) as Rc<dyn NativeArea>, Rc::new(query)]);
    if let Some(rewrite_area) = rewrite_area {
        areas.push(Rc::new(rewrite_area));
    }
    let php = Php::boot(BootOptions {
        hooks: Rc::new(MemoryHooks::new()),
        preload: &[],
        areas,
    })
    .expect("PHP boots");
    Booted {
        php,
        container,
        cache: object_cache,
    }
}

/// `text` as a PHP string literal.
pub fn literal(text: &str) -> String {
    format!("'{}'", text.replace('\\', "\\\\").replace('\'', "\\'"))
}

/// The code that loads `compat/<area>/setup.php` over `root`, single site or multisite.
pub fn setup_code(area: &str, root: &std::path::Path, multisite: bool) -> String {
    setup_code_with(area, root, multisite, false)
}

/// As [`setup_code`]; with `native_calls`, the setup's `compat_query_call()` calls the natives on stock
/// WordPress's own objects (`SPEEDYSPEC_COMPAT_NATIVE_CALLS`), as the phase-2 and phase-3 replays did.
pub fn setup_code_with(
    area: &str,
    root: &std::path::Path,
    multisite: bool,
    native_calls: bool,
) -> String {
    format!(
        "define('SPEEDYSPEC_COMPAT_WP_ROOT', {}); define('SPEEDYSPEC_COMPAT_PORT', true); \
         define('SPEEDYSPEC_COMPAT_NATIVE_CALLS', {native_calls}); \
         define('SPEEDYSPEC_COMPAT_MULTISITE', {multisite}); require {};",
        literal(&format!("{}/", root.display())),
        literal(
            &speedyspec_compat::compat_dir()
                .join(area)
                .join("setup.php")
                .display()
                .to_string()
        )
    )
}

/// The code that loads only stock `class-wp-query.php` from `root`: no taxonomy, user, pluggable, formatting, post or
/// l10n file, so each port to unported code meets its PHP target undeclared. The Hook API, `wpdb`, the object cache
/// and the options API are the booted native areas.
pub fn bare_code(root: &std::path::Path) -> String {
    format!(
        "define('ABSPATH', {}); define('WPINC', 'wp-includes'); \
         require ABSPATH . WPINC . '/class-wp-query.php'; \
         $GLOBALS['wpdb']->set_prefix('wp_'); wp_cache_init(); return true;",
        literal(&format!("{}/", root.display()))
    )
}

/// A runner of the scenarios through the native classes: those of `area`, single site while `multisite` holds
/// false.
pub fn runner(
    php: Php,
    root: PathBuf,
    area: Rc<Cell<&'static str>>,
    multisite: Rc<Cell<bool>>,
) -> speedyspec_compat::PhpRunner {
    runner_with(php, root, area, multisite, Rc::new(Cell::new(false)))
}

/// As [`runner`]; with `native_calls`, through the natives on stock objects ([`setup_code_with`]).
pub fn runner_with(
    php: Php,
    root: PathBuf,
    area: Rc<Cell<&'static str>>,
    multisite: Rc<Cell<bool>>,
    native_calls: Rc<Cell<bool>>,
) -> speedyspec_compat::PhpRunner {
    speedyspec_compat::PhpRunner::new(php, move |php| {
        let code = setup_code_with(area.get(), &root, multisite.get(), native_calls.get());
        php.eval("speedyspec://compat/query-setup", &code)
            .map(|_| ())
            .map_err(|e| e.to_string())
    })
}

/// A step's `php_errors` lists, each under the path of the object that held it.
pub type PhpErrors = Vec<(String, Vec<serde_json::Value>)>;

/// `json` with every `php_errors` entry taken out, at any depth (a step's state carries its own): each list
/// taken, its entries in order, kept under the path of the object that held it.
fn take_php_errors(json: &mut serde_json::Value, path: &str, taken: &mut PhpErrors) {
    use serde_json::Value as J;
    match json {
        J::Object(map) => {
            if let Some(J::Array(entries)) = map.get_mut("array") {
                entries.retain(|entry| {
                    if entry.get(0).and_then(J::as_str) != Some("php_errors") {
                        return true;
                    }
                    let listed = entry
                        .get(1)
                        .and_then(|v| v.get("array"))
                        .and_then(J::as_array)
                        .map(|items| items.iter().filter_map(|i| i.get(1).cloned()).collect())
                        .unwrap_or_default();
                    taken.push((path.to_owned(), listed));
                    false
                });
            }
            for (key, value) in map.iter_mut() {
                take_php_errors(value, &format!("{path}/{key}"), taken);
            }
        }
        J::Array(items) => {
            for (i, item) in items.iter_mut().enumerate() {
                take_php_errors(item, &format!("{path}/{i}"), taken);
            }
        }
        _ => {}
    }
}

/// Whether the native step's engine diagnostics are the recording's, some left out (`compat/query-run/breaks.json`,
/// `query-run:engine-warnings-and-deprecations`): each list the native step holds is at a place the recording
/// holds one, and its entries are entries of that list, level and message, in the same order. A native may omit
/// PHP's engine diagnostics; it may not add or change any.
pub fn php_errors_within(native: &PhpErrors, recorded: &PhpErrors) -> bool {
    native.iter().all(|(path, entries)| {
        let Some((_, listed)) = recorded.iter().find(|(p, _)| p == path) else {
            return entries.is_empty();
        };
        let mut rest = listed.iter();
        entries.iter().all(|entry| rest.any(|l| l == entry))
    })
}

/// A recorded option name or value as option.php and the options area quote it: the SQL string literal at the start
/// of `text` (`'…'`, a backslash escaping the next byte, `''` a quote), as written, and the text after it.
fn sql_literal(text: &str) -> Option<(&str, &str)> {
    let body = text.strip_prefix('\'')?;
    let bytes = body.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        match bytes[i] {
            b'\\' => i += 2,
            b'\'' if bytes.get(i + 1) == Some(&b'\'') => i += 2,
            b'\'' => return Some((&body[..i], &body[i + 1..])),
            _ => i += 1,
        }
    }
    None
}

/// What the options API itself runs on `wp_options`, told by its shape: option.php's statements (identifier quotes
/// and all) and the native options area's (`compat/query-run/breaks.json`, `query-run:options-statement-text`), as
/// `get_option()`, `wp_load_alloptions()`, `add_option()`, `update_option()` and `delete_option()` issue them.
/// Identifier quotes are dropped; the marker keeps what the statement is, the option it names and, for a write, the
/// value and autoload it writes, each literal as written. `None` for any other statement, a `WP_Query` request
/// joining `wp_options` included.
pub fn options_statement(sql: &str) -> Option<String> {
    let plain = sql.replace('`', "");
    if let Some(rest) =
        plain.strip_prefix("SELECT option_value FROM wp_options WHERE option_name = ")
    {
        let (name, rest) = sql_literal(rest)?;
        return (rest == " LIMIT 1").then(|| format!("{{options read {name}}}"));
    }
    if let Some(rest) = plain.strip_prefix("SELECT autoload FROM wp_options WHERE option_name = ") {
        let (name, rest) = sql_literal(rest)?;
        return ["", " LIMIT 1"]
            .contains(&rest)
            .then(|| format!("{{options autoload {name}}}"));
    }
    if plain.starts_with("SELECT option_name, option_value FROM wp_options WHERE autoload IN (")
        && plain.ends_with(')')
        && !plain.contains(" JOIN ")
    {
        return Some("{options alloptions}".into());
    }
    if let Some(rest) =
        plain.strip_prefix("INSERT INTO wp_options (option_name, option_value, autoload) VALUES (")
    {
        let (name, rest) = sql_literal(rest)?;
        let (value, rest) = sql_literal(rest.strip_prefix(", ")?)?;
        let (autoload, rest) = sql_literal(rest.strip_prefix(", ")?)?;
        return (rest
            == ") ON DUPLICATE KEY UPDATE option_name = VALUES(option_name), option_value = \
                VALUES(option_value), autoload = VALUES(autoload)")
            .then(|| format!("{{options add {name} '{value}' '{autoload}'}}"));
    }
    if let Some(rest) = plain.strip_prefix("UPDATE wp_options SET option_value = ") {
        let (value, mut rest) = sql_literal(rest)?;
        let mut autoload = String::new();
        if let Some(after) = rest.strip_prefix(", autoload = ") {
            let (given, after) = sql_literal(after)?;
            autoload = format!(" '{given}'");
            rest = after;
        }
        let (name, rest) = sql_literal(rest.strip_prefix(" WHERE option_name = ")?)?;
        return rest
            .is_empty()
            .then(|| format!("{{options update {name} '{value}'{autoload}}}"));
    }
    if let Some(rest) = plain.strip_prefix("DELETE FROM wp_options WHERE option_name = ") {
        let (name, rest) = sql_literal(rest)?;
        return rest
            .is_empty()
            .then(|| format!("{{options delete {name}}}"));
    }
    None
}

/// How much of a step's statement logs the options mask reaches ([`without_options_text`]).
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum OptionsText {
    /// Every statement compared byte for byte.
    Kept,
    /// The step's own log (the top-level `statements` entry of what it returned): query-run's steps.
    StepLog,
    /// Every statement log the step reports, outside the hook records: the step's own and each call's (query-loop's
    /// `calls`, query-functions' nested reports).
    EveryLog,
}

/// Each statement of one log (`{"array": [[i, {"array": [["sql", …], …]}], …]}`) the options API ran replaced by its
/// marker ([`options_statement`]).
fn mask_log(log: &mut serde_json::Value) {
    use serde_json::Value as J;
    let Some(J::Array(statements)) = log.get_mut("array") else {
        return;
    };
    for statement in statements.iter_mut() {
        let Some(J::Array(fields)) = statement.get_mut(1).and_then(|s| s.get_mut("array")) else {
            continue;
        };
        for field in fields.iter_mut() {
            let J::Array(kv) = field else { continue };
            if kv.first().and_then(J::as_str) != Some("sql") {
                continue;
            }
            if let Some(marker) = kv.get(1).and_then(J::as_str).and_then(options_statement) {
                kv[1] = J::String(marker);
            }
        }
    }
}

/// Every `statements` log under `json` (a reported array, `{"array": [[key, value], …]}`), the hook records
/// (`hooks`, `snapshots`) left as they are.
fn mask_every_log(json: &mut serde_json::Value) {
    use serde_json::Value as J;
    let Some(J::Array(entries)) = json.get_mut("array") else {
        return;
    };
    for entry in entries.iter_mut() {
        let J::Array(pair) = entry else { continue };
        let key = pair.first().and_then(J::as_str).map(str::to_owned);
        let Some(value) = pair.get_mut(1) else {
            continue;
        };
        match key.as_deref() {
            Some("statements") => mask_log(value),
            Some("hooks" | "snapshots") => {}
            _ => mask_every_log(value),
        }
    }
}

/// The step with each statement the options API ran replaced by its marker ([`options_statement`]), in the logs
/// `reach` names. Nothing else is touched: the hook records' copies, the requests and every other statement stay as
/// they are, compared byte for byte.
fn without_options_text(json: &mut serde_json::Value, reach: OptionsText) {
    use serde_json::Value as J;
    let Some(returned) = json.get_mut("returned") else {
        return;
    };
    match reach {
        OptionsText::Kept => {}
        OptionsText::EveryLog => mask_every_log(returned),
        OptionsText::StepLog => {
            let Some(J::Array(entries)) = returned.get_mut("array") else {
                return;
            };
            for entry in entries.iter_mut() {
                let J::Array(pair) = entry else { continue };
                if pair.first().and_then(J::as_str) == Some("statements")
                    && let Some(log) = pair.get_mut(1)
                {
                    mask_log(log);
                }
            }
        }
    }
}

/// Replays `compat/<area>` (single site) through the declared `WP_Query` ([`boot`]), over MySQL database
/// `<database>_<suffix>`: every recorded step must be equal in every field, its `php_errors` (the engine's own
/// warnings) aside, and those the native step holds must be within the recording's ([`php_errors_within`]). Exits
/// non-zero when any step differs; reports a skip without MySQL.
pub fn replay(area: &'static str, suffix: &str) {
    replay_with(area, suffix, OptionsText::Kept)
}

/// As [`replay`], the options area's statement text left out of the logs `options_text` names (see
/// [`without_options_text`]).
pub fn replay_with(area: &'static str, suffix: &str, options_text: OptionsText) {
    let Some(url) = mysql(suffix) else {
        return;
    };
    if !replay_in(&url, area, options_text, false) {
        std::process::exit(1);
    }
}

/// The variable that makes a test process the stock-object pass of [`replay_and_native_calls`].
const STOCK_PASS: &str = "SPEEDYSPEC_QUERY_STOCK_PASS";

/// As [`replay_with`], then decision 8's stock-object variant: each step's `WP_Query` calls made through the natives
/// on stock WordPress's own objects (`SPEEDYSPEC_COMPAT_NATIVE_CALLS`), in a worker that declares nothing of
/// `WP_Query` ([`boot_stock_class`] over [`prepared_stock`]). PHP boots once per process, so that pass runs in a
/// child process of this same test binary (with `SPEEDYSPEC_QUERY_STOCK_PASS` set), its output passed through.
pub fn replay_and_native_calls(area: &'static str, suffix: &str, options_text: OptionsText) {
    // The child derives its own database from the URL as given, not from this process's.
    let given = std::env::var_os("SPEEDYSPEC_TEST_MYSQL_URL");
    let Some(url) = mysql(suffix) else {
        return;
    };
    if std::env::var_os(STOCK_PASS).is_some() {
        if !replay_in(&url, area, options_text, true) {
            std::process::exit(1);
        }
        return;
    }
    let declared = replay_in(&url, area, options_text, false);
    let stock = std::process::Command::new(std::env::current_exe().expect("the test binary"))
        .env(STOCK_PASS, "1")
        .env("SPEEDYSPEC_TEST_MYSQL_URL", given.unwrap_or_default())
        .status()
        .expect("the stock-object pass runs");
    if !declared || !stock.success() {
        std::process::exit(1);
    }
}

/// One replay of `area` over `url` in this process: through the declared class, or with `native_calls` through the
/// natives on stock's objects in a stock-class worker. Whether every step was equal.
fn replay_in(url: &str, area: &'static str, options_text: OptionsText, native_calls: bool) -> bool {
    let (booted, root) = if native_calls {
        (boot_stock_class(url), prepared_stock())
    } else {
        (boot(url), prepared())
    };
    // The worker is the one the pass names: the area's own WP_Query and have_posts(), or none of either.
    booted.php.restart_request().expect("a request starts");
    let declared = booted.php.eval(
        "speedyspec://query/which-class",
        "return array(class_exists('WP_Query', false) \
             ? (string) (new ReflectionClass('WP_Query'))->getFileName() : '', \
             function_exists('have_posts') ? (string) (new ReflectionFunction('have_posts'))->getFileName() : '');",
    );
    let want = if native_calls {
        "[\"\",\"\"]".to_owned()
    } else {
        "[\"speedyspec://wp-query-class\",\"speedyspec://wp-query-functions\"]".to_owned()
    };
    let got = declared
        .as_ref()
        .map(|v| serde_json::to_string(&json_of(v)).unwrap_or_default())
        .unwrap_or_else(|e| e.to_string());
    if got != want {
        eprintln!("FAIL: {area}: the worker declares {got}, not {want}");
        return false;
    }
    let mut runner = runner_with(
        booted.php,
        root,
        Rc::new(Cell::new(area)),
        Rc::new(Cell::new(false)),
        Rc::new(Cell::new(native_calls)),
    );
    replay_pass(&mut runner, area, options_text, native_calls)
}

/// A PHP list of strings as JSON, for [`replay_in`]'s check.
fn json_of(value: &Value) -> serde_json::Value {
    match value {
        Value::Str(text) => serde_json::Value::String(text.clone()),
        Value::Array(entries) => {
            serde_json::Value::Array(entries.iter().map(|(_, v)| json_of(v)).collect())
        }
        other => serde_json::Value::String(format!("{other:?}")),
    }
}

/// One pass of [`replay_in`]: whether every step was equal.
fn replay_pass(
    runner: &mut speedyspec_compat::PhpRunner,
    area: &'static str,
    options_text: OptionsText,
    native_calls: bool,
) -> bool {
    let label = if native_calls {
        " (native calls, stock class)"
    } else {
        " (declared class)"
    };
    let only = std::env::var("SPEEDYSPEC_COMPAT_ONLY").ok();
    let (catalogue, fixture, _breaks) =
        speedyspec_compat::load_for(area, false).expect("the compat files load");
    let json = |step: &speedyspec_compat::StepResult| {
        let mut json = serde_json::to_value(step).unwrap_or_default();
        let mut errors = Vec::new();
        take_php_errors(&mut json, "", &mut errors);
        without_options_text(&mut json, options_text);
        (json, errors)
    };
    let (mut steps, mut equal, mut failed) = (0, 0, 0);
    for scenario in catalogue
        .scenarios
        .iter()
        .filter(|s| only.as_ref().is_none_or(|o| *o == s.name))
    {
        let expected = fixture
            .results
            .get(&scenario.name)
            .unwrap_or_else(|| panic!("{area}: no recording of {}", scenario.name));
        let actual = match speedyspec_compat::ScenarioRunner::run(runner, scenario) {
            Ok(actual) => actual,
            Err(why) => {
                eprintln!(
                    "MISMATCH {area} {}: the runner failed: {why}",
                    scenario.name
                );
                steps += expected.len();
                failed += 1;
                continue;
            }
        };
        for (i, want) in expected.iter().enumerate() {
            steps += 1;
            let (want, recorded_errors) = json(want);
            let got = actual.get(i).map(json);
            if let Some((got, errors)) = &got
                && *got == want
            {
                if php_errors_within(errors, &recorded_errors) {
                    equal += 1;
                } else {
                    failed += 1;
                    eprintln!("MISMATCH {area} {} step {i}: php_errors", scenario.name);
                    eprintln!("  recorded: {recorded_errors:?}");
                    eprintln!("  native:   {errors:?}");
                }
                continue;
            }
            let got = got.map(|(got, _)| got);
            failed += 1;
            eprintln!("MISMATCH {area} {} step {i}", scenario.name);
            eprintln!("  expected: {want}");
            eprintln!(
                "  actual:   {}",
                got.map(|g| g.to_string())
                    .unwrap_or_else(|| "nothing".into())
            );
        }
        if actual.len() > expected.len() {
            eprintln!(
                "MISMATCH {area} {}: the port ran {} steps WordPress did not",
                scenario.name,
                actual.len() - expected.len()
            );
            failed += 1;
        }
    }
    println!("{area}{label}: {equal}/{steps} steps equal");
    if failed > 0 {
        eprintln!("FAIL: {area}_replay_matches{label}: {failed} steps differ");
        return false;
    }
    println!("ok: {area}_replay_matches{label}");
    true
}

/// Reports one check; the test fails at the end when any did.
pub fn check(failures: &mut usize, name: &str, ok: bool, detail: impl std::fmt::Debug) {
    if ok {
        println!("ok: {name}");
    } else {
        eprintln!("FAIL: {name}: {detail:?}");
        *failures += 1;
    }
}

/// Runs `code` in a fresh request with `setup` loaded; passes when it returns `true`.
pub fn yes(php: &Php, setup: &str, failures: &mut usize, name: &str, code: &str) {
    php.restart_request().unwrap();
    if let Err(e) = php.eval("speedyspec://query/setup", setup) {
        check(failures, name, false, e);
        return;
    }
    let r = php.eval("speedyspec://query/case", code);
    check(failures, name, matches!(r, Ok(Value::Bool(true))), r);
}

/// Ends the test: exits non-zero when any check failed.
pub fn finish(failures: usize) {
    if failures > 0 {
        eprintln!("{failures} checks failed");
        std::process::exit(1);
    }
}
