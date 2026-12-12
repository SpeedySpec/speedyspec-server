//! A plugin code gateway PHP binds at `PLUGIN_CODE` (the `SpeedySpec\WpPlugins\PluginCode` twin) is the one
//! activation runs plugin code through, and it is held to the same rule as the default: once a callback threw before
//! the plugin's code (a `wp_redirect` filter, ruling R19), no plugin code runs, so the bound gateway is not called
//! at all and nothing is written.
//!
//! PHP boots once per process, so this file has its own `main()` (`harness = false`). Needs MySQL
//! (`SPEEDYSPEC_TEST_MYSQL_URL`); without it the test reports that it was skipped.

mod support;

use std::path::Path;

use speedyspec_php::Php;
use speedyspec_php_ext::Value;

/// The fixture directory the cases write into, under the temporary directory: their own.
const FIXTURE: &str = "speedyspec-wp-plugins-bound";

/// A gateway that only logs what it is asked, bound at `PLUGIN_CODE` for the request.
const TWIN: &str = r#"
final class Bound_Plugin_Code implements SpeedySpec\WpPlugins\PluginCode {
    public function start_capture() { $GLOBALS['bound_log'][] = 'start_capture'; }
    public function finish_capture() { $GLOBALS['bound_log'][] = 'finish_capture'; return ''; }
    public function discard_capture() { $GLOBALS['bound_log'][] = 'discard_capture'; }
    public function scrape($file) { $GLOBALS['bound_log'][] = "scrape $file"; }
    public function fire($hook, $args) { $GLOBALS['bound_log'][] = "fire $hook"; }
}
SpeedySpec\Container\Container::getInstance()->bind('SpeedySpec\WpPlugins\PluginCode', fn () => new Bound_Plugin_Code(), true);
function bound_redirect_thrower($location) { throw new RuntimeException('redirect refused'); }
function bound_activate($redirect) {
    $GLOBALS['bound_log'] = array();
    try {
        $answer = activate_plugin('act-plain/act-plain.php', $redirect);
    } catch (RuntimeException $e) {
        $answer = 'threw: ' . $e->getMessage();
    }
    return serialize(array($answer, $GLOBALS['bound_log'], get_option('active_plugins')));
}
"#;

/// A fresh request over the compat setup in [`FIXTURE`], with the activation fixtures and the twin bound.
fn prepare(php: &Php, root: &Path) -> Result<(), String> {
    php.restart_request().map_err(|e| e.to_string())?;
    let code = format!(
        "define('SPEEDYSPEC_PLUGINS_FIXTURE', '{FIXTURE}'); {}
speedyspec_compat_reads_options_table();
wp_cache_flush();
$GLOBALS['wp_plugin_paths'] = array();
$GLOBALS['speedyspec_compat_reads_log'] = array();
speedyspec_compat_act_remove();
compat_act_install();
{TWIN}",
        support::setup_code("plugins", root, false)
    );
    php.eval("bound-setup", &code)
        .map(drop)
        .map_err(|e| e.to_string())
}

fn eval_text(php: &Php, code: &str) -> Result<String, String> {
    match php.eval("bound-case", code).map_err(|e| e.to_string())? {
        Value::Str(s) => Ok(s),
        other => Err(format!("not a string: {other:?}")),
    }
}

fn check(ok: bool, why: impl FnOnce() -> String) -> Result<(), String> {
    if ok { Ok(()) } else { Err(why()) }
}

/// Without a throw, activation runs through the bound gateway (its own `scrape` loads nothing) and writes the option.
fn case_bound_gateway_runs(php: &Php, root: &Path) -> Result<(), String> {
    prepare(php, root)?;
    let got = eval_text(php, "return bound_activate('');")?;
    let want = r#"a:3:{i:0;N;i:1;a:6:{i:0;s:13:"start_capture";i:1;s:30:"scrape act-plain/act-plain.php";i:2;s:20:"fire activate_plugin";i:3;s:37:"fire activate_act-plain/act-plain.php";i:4;s:21:"fire activated_plugin";i:5;s:14:"finish_capture";}i:2;a:1:{i:0;s:23:"act-plain/act-plain.php";}}"#;
    check(got == want, || format!("got {got}"))
}

/// A `wp_redirect` filter throws before the plugin's code: the throw comes back, the bound gateway is never called,
/// and `active_plugins` is not written.
fn case_bound_gateway_after_a_kept_throw(php: &Php, root: &Path) -> Result<(), String> {
    prepare(php, root)?;
    let got = eval_text(
        php,
        "add_filter('wp_redirect', 'bound_redirect_thrower'); \
         return bound_activate('http://example.org/wp-admin/plugins.php?error=true');",
    )?;
    let want = r#"a:3:{i:0;s:23:"threw: redirect refused";i:1;a:0:{}i:2;b:0;}"#;
    check(got == want, || format!("got {got}"))
}

type Case = fn(&Php, &Path) -> Result<(), String>;

const CASES: &[(&str, Case)] = &[
    (
        "a_bound_plugin_code_gateway_runs_activation",
        case_bound_gateway_runs,
    ),
    (
        "a_bound_plugin_code_gateway_is_not_called_after_a_kept_throw",
        case_bound_gateway_after_a_kept_throw,
    ),
];

fn main() {
    let Some(url) = support::mysql("plugins_bound") else {
        return;
    };
    let root = support::prepared();
    let php = support::boot(&url, false);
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
