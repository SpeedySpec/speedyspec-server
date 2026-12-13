//! A plugin code gateway PHP binds at `PLUGIN_CODE` (the `SpeedySpec\WpPlugins\PluginCode` twin) is the one
//! activation runs plugin code through, and it is held to the same rule as the default: once a callback threw before
//! the plugin's code (a `wp_redirect` filter, ruling R19), no plugin code runs, so the bound gateway is not called
//! at all and nothing is written. The same holds for an environment PHP binds at `PLUGIN_ENVIRONMENT`: once its own
//! `translate` threw, none of its methods that run callbacks or change state is called again, and
//! `validate_active_plugins()` writes nothing.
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

/// An environment that logs every call and refuses to translate, over WordPress's own functions otherwise.
const ENV_TWIN: &str = r#"
final class Bound_Plugin_Environment implements SpeedySpec\WpPlugins\PluginEnvironment {
    private function log($name) { $GLOBALS['bound_log'][] = $name; }
    public function dirs() { $this->log('dirs'); return array('plugins' => WP_PLUGIN_DIR, 'must_use' => WPMU_PLUGIN_DIR, 'content' => WP_CONTENT_DIR); }
    public function is_multisite() { $this->log('is_multisite'); return is_multisite(); }
    public function can_manage_network_plugins() { $this->log('can_manage_network_plugins'); return false; }
    public function wp_version() { $this->log('wp_version'); return wp_get_wp_version(); }
    public function bloginfo_version() { $this->log('bloginfo_version'); return get_bloginfo('version'); }
    public function php_version() { $this->log('php_version'); return PHP_VERSION; }
    public function redirect_on_error($redirect, $nonce_action) { $this->log('redirect_on_error'); }
    public function mark_network_request() { $this->log('mark_network_request'); }
    public function now() { $this->log('now'); return time(); }
    public function translate($text, $domain) { $this->log('translate'); throw new RuntimeException('twin refused'); }
    public function translate_with_context($text, $context, $domain) { $this->log('translate_with_context'); return $text; }
    public function translate_plural($single, $plural, $n, $domain) { $this->log('translate_plural'); return 1 == $n ? $single : $plural; }
    public function esc_url($url) { $this->log('esc_url'); return $url; }
    public function texturize($text) { $this->log('texturize'); return $text; }
    public function clear_update_cache() { $this->log('clear_update_cache'); }
    public function update_php_url() { $this->log('update_php_url'); return ''; }
    public function update_php_annotation() { $this->log('update_php_annotation'); return null; }
    public function plugins_admin_url() { $this->log('plugins_admin_url'); return ''; }
    public function network_plugins_admin_url() { $this->log('network_plugins_admin_url'); return ''; }
    public function list_item_separator() { $this->log('list_item_separator'); return ', '; }
}
function bound_validate_with_env_twin() {
    SpeedySpec\Container\Container::getInstance()->bind('SpeedySpec\WpPlugins\PluginEnvironment', fn () => new Bound_Plugin_Environment(), true);
    update_option('active_plugins', array('act-plain/act-plain.php', 'gone/gone.php', 'hello.php'));
    $GLOBALS['bound_log'] = array();
    try {
        $answer = validate_active_plugins();
    } catch (RuntimeException $e) {
        $answer = 'threw: ' . $e->getMessage();
    }
    $log = $GLOBALS['bound_log'];
    $after = array_slice($log, array_search('translate', $log, true) + 1);
    $reads = array('dirs', 'is_multisite', 'wp_version', 'bloginfo_version', 'php_version', 'now');
    return serialize(array($answer, array_values(array_diff($after, $reads)), get_option('active_plugins')));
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
{TWIN}
{ENV_TWIN}",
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

/// An environment bound at `PLUGIN_ENVIRONMENT` throws from its `translate` while `validate_active_plugins()`
/// validates the active plugins: the throw comes back, nothing but plain reads is asked of the twin after it, and
/// `active_plugins` is not written.
fn case_bound_environment_after_its_throw(php: &Php, root: &Path) -> Result<(), String> {
    prepare(php, root)?;
    let got = eval_text(php, "return bound_validate_with_env_twin();")?;
    let want = r#"a:3:{i:0;s:19:"threw: twin refused";i:1;a:0:{}i:2;a:3:{i:0;s:23:"act-plain/act-plain.php";i:1;s:13:"gone/gone.php";i:2;s:9:"hello.php";}}"#;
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
    (
        "a_bound_environment_is_not_asked_to_act_after_its_throw",
        case_bound_environment_after_its_throw,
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
