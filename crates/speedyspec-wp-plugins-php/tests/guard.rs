//! The admin's extension guard over the bound plugin API: `PLUGINS`, resolved from the container as the admin's
//! routes resolve it, activates a plugin inside `PhpExtensionGuard::run(GuardContext::Activate, …)`. A plugin that
//! throws an `Error` while it loads is `Guarded::Fatal`; one that calls `exit` is `Guarded::Exited`; neither writes
//! `active_plugins`. `Plugins::deactivate` under `GuardContext::Deactivate` with a deactivation hook that exits is
//! `Guarded::Exited` too, though the method swallows its failures. And `deactivate_plugins()` stops at an `exit` in a plugin's `deactivate_{$plugin}` hook: the
//! Hook API does not swallow it, so no option is written after it, as in WordPress.
//!
//! Each case is served as a web request (an `exit` ends the script), over the compat setup in a fixture directory of
//! its own (removed afterwards); the
//! options are read afterwards in a request of their own. PHP boots once per process, so this file has its own
//! `main()` (`harness = false`). Needs MySQL (`SPEEDYSPEC_TEST_MYSQL_URL`); without it the test reports that it was
//! skipped.

mod support;

use std::cell::RefCell;
use std::path::Path;
use std::rc::Rc;

use speedyspec_admin_extensions::{
    ExtError, ExtensionGuard, GuardContext, GuardEnding, GuardExitAnswer, Guarded,
};
use speedyspec_admin_php::{AdminArea, PhpExtensionGuard};
use speedyspec_container::Container;
use speedyspec_operation_contracts::Value as Neutral;
use speedyspec_php::ext_php_rs::builders::FunctionBuilder;
use speedyspec_php::native::{self, NativeError};
use speedyspec_php::{NativeArea, Php};
use speedyspec_php_ext::Value;
use speedyspec_wp_plugins_contracts::{PHP_EXCEPTION_CODE, PLUGINS, PluginFile, Plugins};

thread_local! {
    static CONTAINER: RefCell<Option<Rc<Container>>> = const { RefCell::new(None) };
    static GUARDED: RefCell<Option<Guarded<Result<Neutral, ExtError>>>> = const { RefCell::new(None) };
}

/// An exit answer that names how the request ended.
fn exit_answer() -> GuardExitAnswer {
    Rc::new(|ending| {
        let ending = match ending {
            GuardEnding::Fatal => "fatal",
            GuardEnding::Exited { .. } => "exited",
        };
        Some((200, Neutral::map([("ending", Neutral::from(ending))])))
    })
}

/// `test_guard_activate( $plugin )`: resolves `PLUGINS` from the container and activates the plugin under the
/// extension guard, as the admin's activate route does; the guard's answer is kept for the case to read.
fn guard_activate(args: &[Value]) -> Result<Value, NativeError> {
    let file = match args.first() {
        Some(Value::Str(s)) => s.clone(),
        _ => return Err(NativeError::throw("Error", "a plugin path")),
    };
    let container = CONTAINER
        .with(|c| c.borrow().clone())
        .ok_or_else(|| NativeError::throw("Error", "no container"))?;
    let plugins = container
        .make_port::<dyn Plugins>(PLUGINS)
        .map_err(|e| NativeError::throw("Error", e.to_string()))?;
    let guard = PhpExtensionGuard::new();
    let guarded = guard.run(GuardContext::Activate, exit_answer(), &mut || {
        plugins
            .activate(&PluginFile::from_validated(file.clone()), false)
            .map(|()| Neutral::Null)
            .map_err(|e| {
                if e.code == PHP_EXCEPTION_CODE {
                    ExtError::php_exception(e.message)
                } else {
                    ExtError::php_error(e.message)
                }
            })
    });
    GUARDED.with(|g| *g.borrow_mut() = Some(guarded));
    Ok(Value::Null)
}

/// `test_guard_deactivate( $plugins )`: resolves `PLUGINS` from the container and deactivates the plugins under the
/// extension guard in its `Deactivate` context, as the admin's deactivate route does (`Plugins::deactivate`, whose
/// failures are swallowed); the guard's answer is kept for the case to read.
fn guard_deactivate(args: &[Value]) -> Result<Value, NativeError> {
    let files: Vec<PluginFile> = match args.first() {
        Some(Value::Array(items)) => items
            .iter()
            .filter_map(|(_, v)| match v {
                Value::Str(s) => Some(PluginFile::from_validated(s.clone())),
                _ => None,
            })
            .collect(),
        _ => return Err(NativeError::throw("Error", "a list of plugin paths")),
    };
    let container = CONTAINER
        .with(|c| c.borrow().clone())
        .ok_or_else(|| NativeError::throw("Error", "no container"))?;
    let plugins = container
        .make_port::<dyn Plugins>(PLUGINS)
        .map_err(|e| NativeError::throw("Error", e.to_string()))?;
    let guard = PhpExtensionGuard::new();
    let guarded = guard.run(GuardContext::Deactivate, exit_answer(), &mut || {
        plugins.deactivate(&files, Some(false));
        Ok(Neutral::Null)
    });
    GUARDED.with(|g| *g.borrow_mut() = Some(guarded));
    Ok(Value::Null)
}

struct GuardNatives;

impl NativeArea for GuardNatives {
    fn functions(&self) -> Vec<FunctionBuilder<'static>> {
        vec![
            native::function("test_guard_activate", guard_activate),
            native::function("test_guard_deactivate", guard_deactivate),
        ]
    }
}

/// A web request's answer, collected.
#[derive(Default)]
struct Collected {
    body: Vec<u8>,
    params: Vec<(String, String)>,
}

impl speedyspec_php::WebRequest for Collected {
    fn params(&self) -> &[(String, String)] {
        &self.params
    }
    fn read_body(&mut self, _buf: &mut [u8]) -> usize {
        0
    }
    fn send_headers(&mut self, _status: u16, _headers: &[String]) -> bool {
        true
    }
    fn write(&mut self, data: &[u8]) -> bool {
        self.body.extend_from_slice(data);
        true
    }
}

/// The fixture directory the cases write into, under the temporary directory: their own, so the compat replay's is
/// left as its scenarios expect.
const FIXTURE: &str = "speedyspec-wp-plugins-guard";

/// The compat setup over `root`, in [`FIXTURE`].
fn setup(root: &Path) -> String {
    format!(
        "define('SPEEDYSPEC_PLUGINS_FIXTURE', '{FIXTURE}'); {}",
        support::setup_code("plugins", root, false)
    )
}

/// The compat setup over `root` with a fresh `wp_options`, the activation fixtures, `guard-exit` (it exits as it
/// loads) and `guard-deact` (it exits in its deactivation hook), and `active_plugins` set to `active`.
fn prepare(root: &Path, active: &str) -> String {
    format!(
        r#"{setup}
speedyspec_compat_reads_options_table();
wp_cache_flush();
$GLOBALS['wp_plugin_paths'] = array();
$GLOBALS['speedyspec_compat_reads_log'] = array();
speedyspec_compat_act_remove();
compat_act_install();
$base = speedyspec_compat_reads_base() . '/content/plugins';
@mkdir("$base/guard-exit");
file_put_contents("$base/guard-exit/guard-exit.php", "<?php\n/**\n * Plugin Name: Guard Exit\n */\necho 'leaving';\nexit;\n");
@mkdir("$base/guard-deact");
file_put_contents("$base/guard-deact/guard-deact.php", "<?php\n/**\n * Plugin Name: Guard Deactivate\n */\nregister_deactivation_hook(__FILE__, 'guard_deact_exit');\nfunction guard_deact_exit() {{ echo 'deactivating'; exit; }}\n");
wp_cache_delete('plugins', 'plugins');
update_option('active_plugins', {active});
"#,
        setup = setup(root),
    )
}

/// Serves `code` as a web request: the body.
fn serve(php: &Php, code: &str) -> Result<String, String> {
    let dir = std::env::temp_dir().join(format!("ss-plugins-guard-{}", std::process::id()));
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let script = dir.join("index.php");
    std::fs::write(&script, format!("<?php\n{code}")).map_err(|e| e.to_string())?;
    let mut request = Collected {
        params: vec![
            ("SCRIPT_FILENAME".into(), script.display().to_string()),
            ("REQUEST_METHOD".into(), "POST".into()),
            ("REQUEST_URI".into(), "/wp-admin/plugins.php".into()),
        ],
        ..Collected::default()
    };
    let served = php.serve(&mut request, &script);
    let _ = std::fs::remove_dir_all(&dir);
    served.result.map_err(|e| e.to_string())?;
    Ok(String::from_utf8_lossy(&request.body).into_owned())
}

/// `active_plugins` as stored, serialized, read in a request of its own.
fn active_plugins(php: &Php, root: &Path) -> Result<String, String> {
    php.restart_request().map_err(|e| e.to_string())?;
    let code = format!(
        "{}\nwp_cache_flush(); return serialize(get_option('active_plugins'));",
        setup(root)
    );
    match php.eval("guard-read", &code).map_err(|e| e.to_string())? {
        Value::Str(s) => Ok(s),
        other => Err(format!("not a string: {other:?}")),
    }
}

fn check(ok: bool, why: impl FnOnce() -> String) -> Result<(), String> {
    if ok { Ok(()) } else { Err(why()) }
}

fn take_guarded() -> Option<Guarded<Result<Neutral, ExtError>>> {
    GUARDED.with(|g| g.borrow_mut().take())
}

const HELLO: &str = r#"a:1:{i:0;s:9:"hello.php";}"#;

/// A plugin that throws an `Error` as it loads: `Guarded::Fatal`, `active_plugins` unchanged.
fn case_fatal(php: &Php, root: &Path) -> Result<(), String> {
    serve(
        php,
        &format!(
            "{}\ntest_guard_activate('act-error/act-error.php');",
            prepare(root, "array('hello.php')")
        ),
    )?;
    let guarded = take_guarded();
    check(
        guarded
            == Some(Guarded::Fatal {
                message: "Call to undefined function speedyspec_compat_act_no_such_function()"
                    .into(),
                kind: 1,
            }),
        || format!("guarded {guarded:?}"),
    )?;
    let stored = active_plugins(php, root)?;
    check(stored == HELLO, || format!("active_plugins {stored}"))
}

/// A plugin that calls `exit` as it loads: `Guarded::Exited`, the script ends, `active_plugins` unchanged.
fn case_exit(php: &Php, root: &Path) -> Result<(), String> {
    let body = serve(
        php,
        &format!(
            "{}\ntest_guard_activate('guard-exit/guard-exit.php'); echo 'unreached';",
            prepare(root, "array('hello.php')")
        ),
    )?;
    let guarded = take_guarded();
    check(
        guarded == Some(Guarded::Exited { redirected: None }),
        || format!("guarded {guarded:?}"),
    )?;
    check(!body.contains("unreached"), || format!("body {body}"))?;
    let stored = active_plugins(php, root)?;
    check(stored == HELLO, || format!("active_plugins {stored}"))
}

/// `deactivate_plugins()` with a `deactivate_{$plugin}` callback that exits: the script ends there and no option is
/// written, as WordPress stops before its `update_option()`.
fn case_deactivate_exit(php: &Php, root: &Path) -> Result<(), String> {
    let active = r#"a:2:{i:0;s:27:"guard-deact/guard-deact.php";i:1;s:9:"hello.php";}"#;
    let body = serve(
        php,
        &format!(
            "{}\nplugin_sandbox_scrape('guard-deact/guard-deact.php');\
             deactivate_plugins(array('hello.php', 'guard-deact/guard-deact.php')); echo 'unreached';",
            prepare(root, "array('guard-deact/guard-deact.php', 'hello.php')")
        ),
    )?;
    check(
        body.contains("deactivating") && !body.contains("unreached"),
        || format!("body {body}"),
    )?;
    let stored = active_plugins(php, root)?;
    check(stored == active, || format!("active_plugins {stored}"))
}

/// `Plugins::deactivate` under the guard's `Deactivate` context, a `deactivate_{$plugin}` callback exiting: the
/// method swallows its failure, yet the guard reads the `exit` from PHP's state (`Guarded::Exited`), the script ends
/// there, and no option is written.
fn case_rust_deactivate_exit(php: &Php, root: &Path) -> Result<(), String> {
    let active = r#"a:2:{i:0;s:27:"guard-deact/guard-deact.php";i:1;s:9:"hello.php";}"#;
    let body = serve(
        php,
        &format!(
            "{}\nplugin_sandbox_scrape('guard-deact/guard-deact.php');\
             test_guard_deactivate(array('hello.php', 'guard-deact/guard-deact.php')); echo 'unreached';",
            prepare(root, "array('guard-deact/guard-deact.php', 'hello.php')")
        ),
    )?;
    let guarded = take_guarded();
    check(
        guarded == Some(Guarded::Exited { redirected: None }),
        || format!("guarded {guarded:?}"),
    )?;
    check(
        body.contains("deactivating") && !body.contains("unreached"),
        || format!("body {body}"),
    )?;
    let stored = active_plugins(php, root)?;
    check(stored == active, || format!("active_plugins {stored}"))
}

type Case = fn(&Php, &Path) -> Result<(), String>;

const CASES: &[(&str, Case)] = &[
    (
        "guarded_activation_error_is_fatal_and_writes_nothing",
        case_fatal,
    ),
    (
        "guarded_activation_exit_is_exited_and_writes_nothing",
        case_exit,
    ),
    (
        "an_exit_in_a_deactivation_hook_stops_deactivate_plugins",
        case_deactivate_exit,
    ),
    (
        "guarded_rust_deactivate_exit_is_exited_and_writes_nothing",
        case_rust_deactivate_exit,
    ),
];

fn main() {
    let Some(url) = support::mysql("plugins_guard") else {
        return;
    };
    let root = support::prepared();
    let php = support::boot_with(&url, false, |container| {
        CONTAINER.with(|c| *c.borrow_mut() = Some(container.clone()));
        let admin = AdminArea::new(container.clone(), Rc::new(|_| Value::Null));
        vec![Rc::new(admin), Rc::new(GuardNatives)]
    });
    let mut failed = 0;
    for (name, case) in CASES {
        match case(&php, &root) {
            Ok(()) => println!("ok: {name}"),
            Err(why) => {
                failed += 1;
                println!("FAILED: {name}: {why}");
            }
        }
    }
    drop(php);
    let _ = std::fs::remove_dir_all(std::env::temp_dir().join(FIXTURE));
    if failed > 0 {
        std::process::exit(1);
    }
}
