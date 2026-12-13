//! The write-side adapters, in a booted PHP: [`PhpWriteScope`] (`_wp_admin_rest_write()`), [`PhpBulkActions`]
//! (`wp_admin_bulk_in_screen()`) and [`PhpPrivacyStep`] (`_wp_admin_privacy_rest_step()`), and the users routes'
//! `PhpColorSchemes` (`$_wp_admin_css_colors`), `PhpProfilePage` (`IS_PROFILE_PAGE`) and `PhpFormHooks` (the user
//! forms' by-reference actions and filter swaps). Whatever the plugin code
//! inside does (die, redirect, throw, print, leave buffers open), the superglobals, filters, output buffers and the
//! current screen are as they were afterwards.
//!
//! PHP boots once per process, so this file has its own `main()` (`harness = false`).

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::process::ExitCode;
use std::rc::Rc;

use speedyspec_admin_contracts::{
    AdminCall, AdminError, BulkActions, BulkHandlers, BulkOutcome, BulkRun, PrivacyStep, RouteName,
    StepEnd, WriteScope,
};
use speedyspec_admin_php::{
    AdminArea, PhpBulkActions, PhpClassicEnvironment, PhpPrivacyStep, PhpShellHooks, PhpWriteScope,
};
use speedyspec_admin_shell::ShellHooks;
use speedyspec_container::Container;
use speedyspec_hooks::Value;
use speedyspec_hooks_memory::MemoryHooks;
use speedyspec_operation_contracts::Value as Neutral;
use speedyspec_php::{BootOptions, NativeArea, Php};
use speedyspec_php_serialize::PhpValue;
use speedyspec_rest_contracts::RestMethod;
use speedyspec_wp_hooks_memory::MemoryHookStore;
use speedyspec_wp_hooks_php::WpHooksArea;
use speedyspec_wp_posts_contracts::{
    Filter, MimeFilter, MimeType, Post, PostError, PostId, PostRef, PostStatusName, PostTypeArg,
    PostTypeName, Posts, Slug,
};
use speedyspec_wp_privacy_contracts::{
    PersonalDataPages, PortError, PrivacyError, RequestId, StepEnded, UserRequest, UserRequests,
};
use speedyspec_wp_screen_contracts::{ScreenInfo, Screens};

/// The WordPress functions the adapters call, as small stand-ins.
const WORDPRESS: &str = r#"
function __($text, $domain = 'default') { return $text; }
function admin_url($path = '') { return 'http://x.test/wp-admin/' . $path; }
function network_admin_url($path = '') { return 'http://x.test/wp-admin/network/' . $path; }
function user_admin_url($path = '') { return 'http://x.test/wp-admin/user/' . $path; }
function wp_parse_url($url, $component = -1) { return parse_url($url, $component); }
function post_type_exists($post_type) { return in_array($post_type, ['post', 'page'], true); }
function taxonomy_exists($taxonomy) { return false; }
function plugin_basename($file) { return trim($file, '/'); }
function wp_strip_all_tags($text) { return trim(strip_tags($text)); }
function __return_true() { return true; }
function wp_doing_ajax() { return apply_filters('wp_doing_ajax', false); }
function _default_wp_die_handler($message, $title = '', $args = array()) { echo 'died: ' . $message; }
function wp_die($message = '', $title = '', $args = array()) {
    $filter  = wp_doing_ajax() ? 'wp_die_ajax_handler' : 'wp_die_handler';
    $handler = apply_filters($filter, '_default_wp_die_handler');
    call_user_func($handler, $message, $title, $args);
    die();
}
function wp_send_json($response) {
    echo json_encode($response);
    if (wp_doing_ajax()) { wp_die('', '', array('response' => null)); } else { die; }
}
function wp_send_json_success($data = null) { wp_send_json(array('success' => true, 'data' => $data)); }
function wp_send_json_error($data = null) { wp_send_json(array('success' => false, 'data' => $data)); }
function wp_redirect($location, $status = 302) {
    $location = apply_filters('wp_redirect', $location, $status);
    if (!$location) { return false; }
    $GLOBALS['redirected'] = $location;
    return true;
}
/* Everything the adapters change and put back, as one comparable string. */
function test_state() {
    $globals = [];
    foreach (['current_screen', 'typenow', 'taxnow', 'pagenow', 'hook_suffix', 'redirected'] as $name) {
        $globals[$name] = $GLOBALS[$name] ?? '#unset';
    }
    $server = array_key_exists('REQUEST_URI', $_SERVER) ? $_SERVER['REQUEST_URI'] : '#unset';
    $filters = [];
    foreach (['wp_die_handler', 'wp_die_ajax_handler', 'wp_redirect', 'wp_doing_ajax'] as $hook) {
        $filters[$hook] = has_filter($hook);
    }
    return serialize([$globals, $_GET, $_POST, $_REQUEST, $server, ob_get_level(), $filters, wp_doing_ajax()]);
}
/* The request a route sees: a query, a posted body, a REST request URI. */
function test_request() {
    $GLOBALS['current_screen'] = 'old-screen';
    $GLOBALS['typenow'] = 'old';
    $GLOBALS['pagenow'] = 'rest.php';
    $_GET = ['rest_route' => '/ss-admin-api/v1/users'];
    $_POST = ['posted' => 'yes', 'role' => 'administrator'];
    $_REQUEST = $_GET + $_POST;
    $_SERVER['REQUEST_URI'] = '/wp-json/ss-admin-api/v1/users';
}
// A superset of the privacy steps' and the user forms' `WP_Error`, which this one precedes.
if (!class_exists('WP_Error')) {
    class WP_Error {
        public $errors = array();
        public $error_data = array();
        public function __construct($code = '', $message = '', $data = '') {
            if ('' !== $code) { $this->add($code, $message, $data); }
        }
        public function add($code, $message, $data = '') {
            $this->errors[$code][] = $message;
            if (!empty($data)) { $this->error_data[$code] = $data; }
        }
        public function get_error_codes() { return array_keys($this->errors); }
        public function get_error_code() { return $this->get_error_codes()[0] ?? ''; }
        public function get_error_messages($code = '') {
            if ('' !== $code) { return $this->errors[$code] ?? array(); }
            $all = array();
            foreach ($this->errors as $messages) { $all = array_merge($all, $messages); }
            return $all;
        }
        public function get_error_message($code = '') {
            return $this->errors['' !== $code ? $code : $this->get_error_code()][0] ?? '';
        }
        public function get_error_data($code = '') {
            return $this->error_data['' !== $code ? $code : $this->get_error_code()] ?? null;
        }
    }
}
if (!function_exists('is_wp_error')) { function is_wp_error($thing) { return $thing instanceof WP_Error; } }
"#;

/// The current screen: `set_current` fires `current_screen` in PHP.
#[derive(Default)]
struct FakeScreens {
    current: RefCell<Option<ScreenInfo>>,
}

impl Screens for FakeScreens {
    fn set_current(
        &self,
        screen_id: &str,
        _query: &BTreeMap<String, String>,
        _hook_suffix: &str,
    ) -> Result<ScreenInfo, String> {
        let info = ScreenInfo {
            id: screen_id.to_owned(),
            base: screen_id.to_owned(),
            post_type: String::new(),
            taxonomy: String::new(),
        };
        speedyspec_php::set_global("current_screen", &Value::Str(format!("screen:{screen_id}")))
            .map_err(|e| e.to_string())?;
        speedyspec_php::call_catching(
            &Value::Str("do_action".into()),
            &[
                Value::Str("current_screen".into()),
                Value::Str(screen_id.into()),
            ],
        )
        .map_err(|f| f.error.to_string())?;
        *self.current.borrow_mut() = Some(info.clone());
        Ok(info)
    }

    fn current(&self) -> Option<ScreenInfo> {
        self.current.borrow().clone()
    }

    fn restore(&self, previous: Option<ScreenInfo>) {
        *self.current.borrow_mut() = previous;
    }

    fn id_for_hook(&self, hook_suffix: &str) -> String {
        hook_suffix.to_owned()
    }
}

struct Env {
    screens: Rc<FakeScreens>,
    bulk: PhpBulkActions,
    admin: AdminArea,
    pages: Rc<Pages>,
}

// ---- The Dashboard (7D Task 6) --------------------------------------------------------------------------------------

/// `wp_dashboard_setup()` and the meta-box functions the test `DashboardSetup` adapter runs, shortened: four widgets
/// (core's Events and News, and three plugin widgets: one that dies, one that throws, one that prints and leaves two
/// buffers open, which has a control callback), and each box's callback captured on its own.
const DASHBOARD: &str = r#"
function acme_dies() { echo 'before'; wp_die('acme died'); }
function acme_throws() { echo 'before'; throw new RuntimeException('acme threw'); }
function acme_prints() { echo '<p>acme</p>'; ob_start(); echo '<i>1</i>'; ob_start(); echo '<i>2</i>'; }
function acme_control() {}
function test_dash_preserve() {
    $GLOBALS['test_dash_snapshot'][] = [
        array_key_exists('wp_meta_boxes', $GLOBALS) ? $GLOBALS['wp_meta_boxes'] : '#unset',
        array_key_exists('wp_dashboard_control_callbacks', $GLOBALS) ? $GLOBALS['wp_dashboard_control_callbacks'] : '#unset',
    ];
}
function test_dash_restore() {
    [$boxes, $controls] = array_pop($GLOBALS['test_dash_snapshot']);
    foreach (['wp_meta_boxes' => $boxes, 'wp_dashboard_control_callbacks' => $controls] as $name => $value) {
        if ('#unset' === $value) { unset($GLOBALS[$name]); } else { $GLOBALS[$name] = $value; }
    }
    // What the screen was when the boxes were restored: the screen is left first.
    $GLOBALS['test_dash_restored_in'] = $GLOBALS['current_screen'] ?? '#unset';
}
function test_dash_setup($screen) {
    $box = function ($id, $callback) { return ['id' => $id, 'title' => $id, 'callback' => $callback, 'args' => null]; };
    $GLOBALS['wp_meta_boxes'][$screen]['normal']['core'] = [
        'dashboard_primary' => $box('dashboard_primary', 'wp_dashboard_events_news'),
        'acme_dies' => $box('acme_dies', 'acme_dies'),
    ];
    $GLOBALS['wp_meta_boxes'][$screen]['side']['core'] = [
        'acme_throws' => $box('acme_throws', 'acme_throws'),
        'acme_prints' => $box('acme_prints', 'acme_prints'),
    ];
    $GLOBALS['wp_dashboard_control_callbacks']['acme_prints'] = 'acme_control';
}
function test_dash_contexts($screen) {
    $out = [];
    foreach ($GLOBALS['wp_meta_boxes'][$screen] ?? [] as $context => $priorities) {
        foreach ($priorities as $boxes) {
            foreach ($boxes as $box) {
                $out[$context][] = [$box['id'], is_string($box['callback']) ? $box['callback'] : null];
            }
        }
    }
    return json_encode($out);
}
function test_dash_throw_on_die() { return function ($message) { throw new RuntimeException((string) $message); }; }
function test_dash_capture($screen, $core) {
    $core = json_decode($core, true);
    $out  = [];
    foreach ($GLOBALS['wp_meta_boxes'][$screen] ?? [] as $priorities) {
        foreach ($priorities as $boxes) {
            foreach ($boxes as $box) {
                if (in_array($box['id'], $core, true)) { continue; }
                $level = ob_get_level();
                add_filter('wp_die_handler', 'test_dash_throw_on_die', PHP_INT_MAX);
                ob_start();
                $error = false;
                try {
                    call_user_func($box['callback'], '', $box);
                } catch (Throwable $e) {
                    $error = true;
                }
                $html = '';
                while (ob_get_level() > $level) { $html = ob_get_clean() . $html; }
                remove_filter('wp_die_handler', 'test_dash_throw_on_die', PHP_INT_MAX);
                $out[] = [$box['id'], $error ? '' : $html, $error, isset($GLOBALS['wp_dashboard_control_callbacks'][$box['id']])];
            }
        }
    }
    return json_encode($out);
}
"#;

/// A `DashboardSetup` over [`DASHBOARD`]'s functions, standing in for the lane that will bind the real one.
struct TestDashboardSetup;

/// The boxes saved by `test_dash_preserve()`; dropping it runs `test_dash_restore()`.
struct TestMemento;

impl speedyspec_wp_dashboard_contracts::DashboardMemento for TestMemento {}

impl Drop for TestMemento {
    fn drop(&mut self) {
        let _ = php_call("test_dash_restore", &[]);
    }
}

fn php_call(name: &str, args: &[Value]) -> Result<Value, String> {
    speedyspec_php::call_catching(&Value::Str(name.into()), args).map_err(|f| f.error.to_string())
}

fn php_json(name: &str, args: &[Value]) -> serde_json::Value {
    match php_call(name, args) {
        Ok(Value::Str(json)) => serde_json::from_str(&json).unwrap_or_default(),
        _ => serde_json::Value::Null,
    }
}

impl speedyspec_wp_dashboard_contracts::DashboardSetup for TestDashboardSetup {
    fn preserve(&self) -> Box<dyn speedyspec_wp_dashboard_contracts::DashboardMemento> {
        let _ = php_call("test_dash_preserve", &[]);
        Box::new(TestMemento)
    }
    fn set_up(
        &self,
        _: speedyspec_admin_contracts::AdminContext,
    ) -> Result<(), speedyspec_wp_dashboard_contracts::DashboardError> {
        php_call("test_dash_setup", &[Value::Str("dashboard".into())])
            .map(|_| ())
            .map_err(
                |detail| speedyspec_wp_dashboard_contracts::DashboardError::Failed {
                    label: "Dashboard setup".into(),
                    detail,
                },
            )
    }
    fn contexts(
        &self,
        screen_id: &str,
    ) -> Result<
        Vec<speedyspec_wp_dashboard_contracts::MetaBoxContext>,
        speedyspec_wp_dashboard_contracts::DashboardError,
    > {
        let got = php_json("test_dash_contexts", &[Value::Str(screen_id.into())]);
        let contexts = got.as_object().cloned().unwrap_or_default();
        Ok(contexts
            .into_iter()
            .map(
                |(context, entries)| speedyspec_wp_dashboard_contracts::MetaBoxContext {
                    context,
                    entries: entries
                        .as_array()
                        .cloned()
                        .unwrap_or_default()
                        .iter()
                        .map(|e| speedyspec_wp_dashboard_contracts::MetaBoxEntry {
                            id: e[0].as_str().unwrap_or_default().to_owned(),
                            callback: e[1].as_str().map(str::to_owned),
                        })
                        .collect(),
                },
            )
            .collect())
    }
    fn capture_boxes(
        &self,
        screen_id: &str,
        core_ids: &[String],
    ) -> Vec<speedyspec_wp_dashboard_contracts::CapturedBox> {
        let core = serde_json::to_string(core_ids).unwrap_or_default();
        let got = php_json(
            "test_dash_capture",
            &[Value::Str(screen_id.into()), Value::Str(core)],
        );
        got.as_array()
            .cloned()
            .unwrap_or_default()
            .iter()
            .map(|b| speedyspec_wp_dashboard_contracts::CapturedBox {
                id: b[0].as_str().unwrap_or_default().to_owned(),
                html: b[1].as_str().unwrap_or_default().to_owned(),
                error: b[2].as_bool().unwrap_or(false),
                configurable: b[3].as_bool().unwrap_or(false),
            })
            .collect()
    }
    fn dequeue_site_health(&self) {}
    fn layout(
        &self,
        _: &str,
    ) -> Result<
        speedyspec_wp_dashboard_contracts::MetaBoxLayout,
        speedyspec_wp_dashboard_contracts::DashboardError,
    > {
        Ok(speedyspec_wp_dashboard_contracts::MetaBoxLayout {
            contexts: Vec::new(),
            boxes: Vec::new(),
        })
    }
    fn layout_columns(
        &self,
    ) -> Result<
        Option<speedyspec_wp_dashboard_contracts::LayoutColumns>,
        speedyspec_wp_dashboard_contracts::DashboardError,
    > {
        Ok(None)
    }
    fn reordering_enabled(
        &self,
    ) -> Result<bool, speedyspec_wp_dashboard_contracts::DashboardError> {
        Ok(true)
    }
    fn show_screen_options(
        &self,
    ) -> Result<bool, speedyspec_wp_dashboard_contracts::DashboardError> {
        Ok(true)
    }
    fn screen_boxes(
        &self,
        _: &str,
    ) -> Result<
        speedyspec_wp_dashboard_contracts::ScreenBoxes,
        speedyspec_wp_dashboard_contracts::DashboardError,
    > {
        Ok(speedyspec_wp_dashboard_contracts::ScreenBoxes {
            registered: true,
            any: true,
            options: Vec::new(),
        })
    }
    fn has_received_comments(
        &self,
    ) -> Result<bool, speedyspec_wp_dashboard_contracts::DashboardError> {
        Ok(false)
    }
    fn on_this_day_posts(
        &self,
    ) -> Result<Vec<u64>, speedyspec_wp_dashboard_contracts::DashboardError> {
        Ok(Vec::new())
    }
    fn classic_html(
        &self,
        _: speedyspec_wp_dashboard_contracts::ClassicCall,
    ) -> Result<String, speedyspec_wp_dashboard_contracts::DashboardError> {
        Ok(String::new())
    }
}

/// Nobody may do anything: the Dashboard's data asks no capability itself.
struct Nobody;

impl speedyspec_operation_contracts::Identity for Nobody {
    fn can(&self, _: Option<u64>, _: &str, _: &[Neutral]) -> bool {
        false
    }
}

/// `$wp_meta_boxes`, `$wp_dashboard_control_callbacks` and what is left of the boxes' restore, as one string.
fn dashboard_globals(php: &Php) -> Result<Value, String> {
    run(
        php,
        "return serialize([$GLOBALS['wp_meta_boxes'] ?? '#unset', $GLOBALS['wp_dashboard_control_callbacks'] ?? '#unset', $GLOBALS['test_dash_snapshot'] ?? []]);",
    )
}

/// `GET dashboard`'s data with plugin widgets that die, throw, and print leaving two buffers open: each fails or is
/// captured alone, the core widget is answered, and afterwards `$wp_meta_boxes`, `$wp_dashboard_control_callbacks`,
/// `$_GET`, `$_POST`, `$_REQUEST`, `REQUEST_URI`, the current screen and the buffer level are what they were. The
/// screen is left before the boxes are restored (Review Focus 1).
fn case_dashboard_globals_restored(php: &Php, env: &Env) -> Result<(), String> {
    let before = reset(php)?;
    run(php, DASHBOARD)?;
    run(
        php,
        "$GLOBALS['wp_meta_boxes'] = ['post' => ['side' => []]]; $GLOBALS['wp_dashboard_control_callbacks'] = ['kept' => 'kept_cb'];",
    )?;
    let globals_before = dashboard_globals(php)?;
    let mut ports = env.admin.content_ports(
        Rc::new(Nobody),
        Rc::new(speedyspec_admin_php::PhpOptions),
        Rc::new(speedyspec_admin_php::PhpMetadata),
    );
    // The classic menu needs WordPress's own files: none here.
    ports.helpers = Rc::new(speedyspec_admin_php::PhpContentHelpers::new(
        speedyspec_admin_php::PhpShellHelpers::new(speedyspec_admin_php::AdminHosting::default()),
    ));
    ports.dashboard = Some(Rc::new(TestDashboardSetup));
    let call = AdminCall {
        route: RouteName::new("ss-admin-api/dashboard").unwrap(),
        method: RestMethod::Get,
        path_params: BTreeMap::new(),
        query: BTreeMap::new(),
        body: Neutral::Null,
        user: Some(1),
        headers: BTreeMap::new(),
        raw_body: Vec::new(),
    };
    let query = speedyspec_operation_contracts::Value::map([(
        "welcome",
        speedyspec_operation_contracts::Value::from("1"),
    )]);
    let got = speedyspec_admin_dashboard::dashboard::get_dashboard(
        &ports,
        &call,
        speedyspec_admin_contracts::AdminContext::Site,
        &query,
    )
    .map_err(|e| format!("{e:?}"))?;

    let plugin = |id: &str| got.get("pluginWidgets").and_then(|p| p.get(id)).cloned();
    let entry = |html: &str, error: bool, configurable: bool| {
        Neutral::map([
            ("html", Neutral::from(html)),
            ("error", Neutral::Bool(error)),
            ("configurable", Neutral::Bool(configurable)),
        ])
    };
    check(plugin("acme_dies") == Some(entry("", true, false)), || {
        format!("acme_dies: {got:?}")
    })?;
    check(
        plugin("acme_throws") == Some(entry("", true, false)),
        || format!("acme_throws: {got:?}"),
    )?;
    check(
        plugin("acme_prints") == Some(entry("<p>acme</p><i>1</i><i>2</i>", false, true)),
        || format!("acme_prints: {got:?}"),
    )?;
    check(
        got.get("widgets")
            .and_then(|w| w.get("dashboard_primary"))
            .is_some(),
        || format!("dashboard_primary: {got:?}"),
    )?;
    check(env.screens.current().is_none(), || {
        "the previous (no) screen is current again".into()
    })?;
    let restored_in = run(php, "return $GLOBALS['test_dash_restored_in'] ?? '#unset';")?;
    check(restored_in == Value::Str("old-screen".into()), || {
        format!("the boxes were restored in the screen: {restored_in:?}")
    })?;
    let globals_after = dashboard_globals(php)?;
    check(globals_after == globals_before, || {
        format!(
            "boxes not restored:
 before {globals_before:?}
 after  {globals_after:?}"
        )
    })?;
    run(
        php,
        "unset($GLOBALS['wp_meta_boxes'], $GLOBALS['wp_dashboard_control_callbacks'], $GLOBALS['test_dash_snapshot'], $GLOBALS['test_dash_restored_in']);",
    )?;
    restored(php, &before)
}

type Case = fn(&Php, &Env) -> Result<(), String>;

fn run(php: &Php, code: &str) -> Result<Value, String> {
    php.eval("case", code).map_err(|e| e.to_string())
}

fn state(php: &Php) -> Result<Value, String> {
    run(php, "return test_state();")
}

fn check(ok: bool, why: impl FnOnce() -> String) -> Result<(), String> {
    if ok { Ok(()) } else { Err(why()) }
}

fn reset(php: &Php) -> Result<Value, String> {
    php.restart_request().map_err(|e| e.to_string())?;
    run(php, WORDPRESS)?;
    run(php, "test_request();")?;
    state(php)
}

/// The state is `before` again.
fn restored(php: &Php, before: &Value) -> Result<(), String> {
    let after = state(php)?;
    check(&after == before, || {
        format!("not restored:\n before {before:?}\n after  {after:?}")
    })
}

fn php_failed(e: impl std::fmt::Display) -> AdminError {
    AdminError::Handler {
        code: "probe_php_failed".into(),
        message: e.to_string(),
        status: 599,
    }
}

// ---- WriteScope -----------------------------------------------------------------------------------------------------

fn case_write_scope_empties_post_and_restores(php: &Php, _env: &Env) -> Result<(), String> {
    let before = reset(php)?;
    let seen = PhpWriteScope.run("user", &mut || {
        let got = run(php, "return serialize([$_POST, $_REQUEST]);").map_err(php_failed)?;
        // The write changes them; the scope puts the request's back anyway.
        run(php, "$_POST['changed'] = 1; $_REQUEST['changed'] = 1;").map_err(php_failed)?;
        Ok(match got {
            Value::Str(s) => Neutral::String(s),
            other => Neutral::String(format!("{other:?}")),
        })
    });
    let want = r#"a:2:{i:0;a:0:{}i:1;a:1:{s:10:"rest_route";s:22:"/ss-admin-api/v1/users";}}"#;
    check(seen == Ok(Neutral::String(want.into())), || {
        format!("{seen:?}")
    })?;
    restored(php, &before)?;
    // An error the write returns passes through unchanged.
    let refused = AdminError::Handler {
        code: "user_refused".into(),
        message: "No.".into(),
        status: 403,
    };
    let got = PhpWriteScope.run("user", &mut || Err(refused.clone()));
    check(got == Err(refused.clone()), || format!("{got:?}"))?;
    restored(php, &before)
}

fn case_write_scope_die_is_user_write_died(php: &Php, _env: &Env) -> Result<(), String> {
    let before = reset(php)?;
    let got = PhpWriteScope.run("user", &mut || {
        run(
            php,
            "ob_start(); echo 'noise'; wp_die('<b>Nope</b> here', '', ['response' => 403]);",
        )
        .map_err(php_failed)?;
        Ok(Neutral::Null)
    });
    check(
        got == Err(AdminError::Handler {
            code: "user_write_died".into(),
            message: "Nope here".into(),
            status: 403,
        }),
        || format!("{got:?}"),
    )?;
    restored(php, &before)?;
    // Without a status (or with one below 400) it is 500; a die inside a hook the route fires counts too.
    run(
        php,
        "add_action('acme_write', function () { wp_die('Stopped', '', ['response' => 302]); });",
    )?;
    let got = PhpWriteScope.run("privacy", &mut || {
        PhpShellHooks
            .do_action("acme_write", &[])
            .map_err(|f| php_failed(format!("{f:?}")))?;
        Ok(Neutral::Null)
    });
    check(
        got == Err(AdminError::Handler {
            code: "privacy_write_died".into(),
            message: "Stopped".into(),
            status: 500,
        }),
        || format!("{got:?}"),
    )?;
    run(php, "remove_all_actions('acme_write');")?;
    restored(php, &before)
}

fn case_write_scope_exception_is_write_failed(php: &Php, _env: &Env) -> Result<(), String> {
    let before = reset(php)?;
    run(
        php,
        "add_action('acme_write', function () { echo 'x'; throw new RuntimeException('secret detail'); });",
    )?;
    let got = PhpWriteScope.run("user", &mut || {
        PhpShellHooks
            .do_action("acme_write", &[])
            .map_err(|f| php_failed(format!("{f:?}")))?;
        Ok(Neutral::Int(1))
    });
    check(
        got == Err(AdminError::Handler {
            code: "user_write_failed".into(),
            message: "An error has occurred. Please reload the page and try again.".into(),
            status: 500,
        }),
        || format!("{got:?}"),
    )?;
    run(php, "remove_all_actions('acme_write');")?;
    restored(php, &before)?;
    // A `throw` the write's own PHP call reaches is caught by that call: the scope sees only the error the write
    // returns, and passes it through unchanged. Area handlers map such port errors through `text::write_failed`.
    let got = PhpWriteScope.run("user", &mut || {
        run(php, "throw new RuntimeException('direct');").map_err(|_| php_failed("direct"))?;
        Ok(Neutral::Int(3))
    });
    check(got == Err(php_failed("direct")), || format!("{got:?}"))?;
    let got = PhpWriteScope.run("user", &mut || {
        run(php, "throw new RuntimeException('direct');")
            .map_err(|_| speedyspec_admin::text::write_failed("user", "mapped"))?;
        Ok(Neutral::Int(3))
    });
    check(
        got == Err(AdminError::Handler {
            code: "user_write_failed".into(),
            message: "mapped".into(),
            status: 500,
        }),
        || format!("{got:?}"),
    )?;
    restored(php, &before)?;
    // A failure outside any scope is no one's: the next write is clean.
    let got = PhpWriteScope.run("user", &mut || Ok(Neutral::Int(2)));
    check(got == Ok(Neutral::Int(2)), || format!("{got:?}"))
}

fn case_without_posted_body_withholds_and_restores(php: &Php, _env: &Env) -> Result<(), String> {
    let before = reset(php)?;
    let seen = PhpWriteScope.without_posted_body(&mut || {
        // No die handler and no buffer of its own: only the posted body is withheld.
        let got = run(
            php,
            "return serialize([$_POST, $_REQUEST, has_filter('wp_die_handler'), ob_get_level()]);",
        )
        .map_err(php_failed)?;
        run(php, "$_POST['changed'] = 1; $_REQUEST['changed'] = 1;").map_err(php_failed)?;
        Ok(match got {
            Value::Str(s) => Neutral::String(s),
            other => Neutral::String(format!("{other:?}")),
        })
    });
    let level = run(php, "return ob_get_level();")?;
    let Value::Int(level) = level else {
        return Err(format!("{level:?}"));
    };
    let want = format!(
        r#"a:4:{{i:0;a:0:{{}}i:1;a:1:{{s:10:"rest_route";s:22:"/ss-admin-api/v1/users";}}i:2;b:0;i:3;i:{level};}}"#
    );
    check(seen == Ok(Neutral::String(want.clone())), || {
        format!("{seen:?}, want {want}")
    })?;
    restored(php, &before)?;
    // What the write answers, an error included, passes through unchanged; the body is put back after it too.
    let refused = AdminError::Handler {
        code: "post_refused".into(),
        message: "No.".into(),
        status: 403,
    };
    let got = PhpWriteScope.without_posted_body(&mut || Err(refused.clone()));
    check(got == Err(refused.clone()), || format!("{got:?}"))?;
    restored(php, &before)
}

// ---- BulkActions ----------------------------------------------------------------------------------------------------

fn bulk_args() -> Vec<Neutral> {
    vec![
        Neutral::String("http://x.test/wp-admin/edit.php?paged=1".into()),
        Neutral::String("acme".into()),
        Neutral::List(vec![Neutral::Int(1), Neutral::Int(2)]),
    ]
}

fn post_query() -> BTreeMap<String, String> {
    BTreeMap::from([("post_type".to_owned(), "post".to_owned())])
}

fn case_bulk_actions_captures_first_redirect(php: &Php, env: &Env) -> Result<(), String> {
    let before = reset(php)?;
    run(
        php,
        r#"
        add_filter('handle_bulk_actions-edit-post', function ($url, $action, $ids) {
            $GLOBALS['seen'][] = [$_SERVER['REQUEST_URI'], $action, $ids, $GLOBALS['current_screen'], (bool) has_filter('wp_redirect')];
            return $url . '&a=1';
        }, 10, 3);
        add_filter('handle_bulk_actions-edit-post', function ($url) {
            echo 'printed';
            wp_redirect('http://x.test/wp-admin/edit.php?first=1');
            exit;
        }, 11);
        add_filter('handle_bulk_actions-edit-post', function ($url) { throw new RuntimeException('boom'); }, 12);
        add_filter('handle_bulk_actions-edit-post', function ($url) {
            wp_redirect('http://x.test/wp-admin/edit.php?second=1');
            exit;
        }, 13);
        add_filter('handle_bulk_actions-edit-post', function ($url) { return $url . '&d=1'; }, 14, 1);
        "#,
    )?;
    run(php, "$GLOBALS['seen'] = [];")?;
    let got = env
        .bulk
        .run("edit-post", &post_query(), &bulk_args())
        .map_err(|e| format!("{e:?}"))?;
    let want = BulkOutcome {
        result: Neutral::String("http://x.test/wp-admin/edit.php?paged=1&a=1&d=1".into()),
        redirect: Some("http://x.test/wp-admin/edit.php?first=1".into()),
    };
    check(got == want, || format!("{got:?}"))?;
    // The handler ran in the classic screen, with its request URI and the redirect guard armed.
    let seen = run(
        php,
        "$s = $GLOBALS['seen']; unset($GLOBALS['seen']); return serialize($s);",
    )?;
    let want_seen = r#"a:1:{i:0;a:5:{i:0;s:33:"/wp-admin/edit.php?post_type=post";i:1;s:4:"acme";i:2;a:2:{i:0;i:1;i:1;i:2;}i:3;s:16:"screen:edit-post";i:4;b:1;}}"#;
    check(seen == Value::Str(want_seen.into()), || format!("{seen:?}"))?;
    check(env.screens.current().is_none(), || {
        "the previous (no) screen is current again".into()
    })?;
    run(php, "remove_all_filters('handle_bulk_actions-edit-post');")?;
    restored(php, &before)
}

fn case_bulk_actions_result_without_redirect(php: &Php, env: &Env) -> Result<(), String> {
    let before = reset(php)?;
    let got = env
        .bulk
        .run("edit-post", &post_query(), &bulk_args())
        .map_err(|e| format!("{e:?}"))?;
    let want = BulkOutcome {
        result: Neutral::String("http://x.test/wp-admin/edit.php?paged=1".into()),
        redirect: None,
    };
    check(got == want, || format!("{got:?}"))?;
    restored(php, &before)?;
    // A current_screen callback that fails is logged and its output discarded; the hook still runs (as the
    // reference's `_wp_admin_capture_value()`), in the screen's request, and everything is put back after.
    run(
        php,
        "add_action('current_screen', function () { echo 'noise'; throw new RuntimeException('no'); });
         add_filter('handle_bulk_actions-edit-post', function ($url) {
             $GLOBALS['ran_in'] = [$_SERVER['REQUEST_URI'], (bool) has_filter('wp_redirect')];
             wp_redirect('http://x.test/wp-admin/edit.php?handled=1');
             exit;
         });",
    )?;
    let got = env
        .bulk
        .run("edit-post", &post_query(), &bulk_args())
        .map_err(|e| format!("{e:?}"))?;
    let want = BulkOutcome {
        result: Neutral::String("http://x.test/wp-admin/edit.php?paged=1".into()),
        redirect: Some("http://x.test/wp-admin/edit.php?handled=1".into()),
    };
    check(got == want, || format!("{got:?}"))?;
    let ran_in = run(
        php,
        "$r = $GLOBALS['ran_in']; unset($GLOBALS['ran_in']); return serialize($r);",
    )?;
    let want_ran_in = r#"a:2:{i:0;s:33:"/wp-admin/edit.php?post_type=post";i:1;b:1;}"#;
    check(ran_in == Value::Str(want_ran_in.into()), || {
        format!("{ran_in:?}")
    })?;
    check(env.screens.current().is_none(), || {
        "the previous (no) screen is current again".into()
    })?;
    run(
        php,
        "remove_all_actions('current_screen'); remove_all_filters('handle_bulk_actions-edit-post');",
    )?;
    restored(php, &before)
}

fn as_text(value: Value) -> Neutral {
    match value {
        Value::Str(s) => Neutral::String(s),
        other => Neutral::String(format!("{other:?}")),
    }
}

fn case_bulk_in_screen_runs_core_then_handlers(php: &Php, env: &Env) -> Result<(), String> {
    let before = reset(php)?;
    run(
        php,
        r#"
        add_filter('handle_bulk_actions-edit-post', function ($url, $action, $ids) {
            $GLOBALS['seen'][] = [$_SERVER['REQUEST_URI'], $action, $ids, (bool) has_filter('wp_redirect')];
            return $url . '&a=1';
        }, 10, 3);
        add_filter('handle_bulk_actions-edit-post', function ($url) { throw new RuntimeException('boom'); }, 11);
        add_filter('handle_bulk_actions-edit-post', function ($url) {
            wp_redirect('http://x.test/wp-admin/edit.php?first=1');
            exit;
        }, 12);
        add_filter('handle_bulk_actions-edit-post', function ($url) {
            wp_redirect('http://x.test/wp-admin/edit.php?second=1');
            exit;
        }, 13);
        $GLOBALS['seen'] = [];
        "#,
    )?;
    let query = vec![
        ("z".to_owned(), "1".to_owned()),
        ("post_type".to_owned(), "post".to_owned()),
    ];
    let args: Vec<Neutral> = bulk_args();
    let got = env
        .bulk
        .in_screen("edit-post", &query, None, &mut |handlers: &dyn BulkHandlers| {
            // Core work runs in the screen (its request URI is the classic environment's, whose query is a sorted
            // map), outside the handlers' redirect guard.
            let core = run(
                php,
                "return serialize([$GLOBALS['current_screen'], $_SERVER['REQUEST_URI'], (bool) has_filter('wp_redirect')]);",
            )
            .map_err(php_failed)?;
            let filtered = handlers.apply(&args)?;
            Ok(Neutral::List(vec![as_text(core), filtered]))
        })
        .map_err(|e| format!("{e:?}"))?;
    let core = r#"a:3:{i:0;s:16:"screen:edit-post";i:1;s:37:"/wp-admin/edit.php?post_type=post&z=1";i:2;b:0;}"#;
    let want = BulkRun {
        result: Ok(Neutral::List(vec![
            Neutral::String(core.into()),
            Neutral::String("http://x.test/wp-admin/edit.php?paged=1&a=1".into()),
        ])),
        redirect: Some("http://x.test/wp-admin/edit.php?first=1".into()),
    };
    check(got == want, || format!("{got:?}"))?;
    // The handler saw the classic list's request URI, the query in the order given.
    let seen = run(
        php,
        "$s = $GLOBALS['seen']; unset($GLOBALS['seen']); return serialize($s);",
    )?;
    let want_seen = r#"a:1:{i:0;a:4:{i:0;s:37:"/wp-admin/edit.php?z=1&post_type=post";i:1;s:4:"acme";i:2;a:2:{i:0;i:1;i:1;i:2;}i:3;b:1;}}"#;
    check(seen == Value::Str(want_seen.into()), || format!("{seen:?}"))?;
    check(env.screens.current().is_none(), || {
        "the previous (no) screen is current again".into()
    })?;
    run(php, "remove_all_filters('handle_bulk_actions-edit-post');")?;
    restored(php, &before)?;
    // A run that never applies the filter runs no handler; what it answers comes back as it is, an error included.
    run(
        php,
        "add_filter('handle_bulk_actions-edit-post', function () { throw new LogicException('ran'); });",
    )?;
    let refused = AdminError::Handler {
        code: "core_refused".into(),
        message: "No.".into(),
        status: 403,
    };
    let got = env
        .bulk
        .in_screen("edit-post", &query, None, &mut |_| Err(refused.clone()))
        .map_err(|e| format!("{e:?}"))?;
    check(
        got == BulkRun {
            result: Err(refused.clone()),
            redirect: None,
        },
        || format!("{got:?}"),
    )?;
    run(php, "remove_all_filters('handle_bulk_actions-edit-post');")?;
    restored(php, &before)
}

fn case_bulk_in_screen_hook_name_and_wp_error(php: &Php, env: &Env) -> Result<(), String> {
    let before = reset(php)?;
    run(
        php,
        r#"
        add_filter('handle_bulk_actions-edit-post', function () { throw new LogicException('wrong hook'); });
        add_filter('handle_network_bulk_actions-edit-post', function ($url) {
            return new WP_Error('acme_bulk', 'Not <b>here</b>.', ['status' => 409]);
        });
        "#,
    )?;
    let got = env
        .bulk
        .in_screen(
            "edit-post",
            &[],
            Some("handle_network_bulk_actions-edit-post"),
            &mut |handlers: &dyn BulkHandlers| handlers.apply(&bulk_args()),
        )
        .map_err(|e| format!("{e:?}"))?;
    let want = BulkRun {
        result: Err(AdminError::Handler {
            code: "acme_bulk".into(),
            message: "Not <b>here</b>.".into(),
            status: 409,
        }),
        redirect: None,
    };
    check(got == want, || format!("{got:?}"))?;
    // Without a status in its data, a WP_Error is a 400, as `_wp_admin_rest_text_error()` answers it (the terms
    // controller; the other areas cast the filter's value, which throws).
    run(
        php,
        "remove_all_filters('handle_network_bulk_actions-edit-post');
         add_filter('handle_network_bulk_actions-edit-post', function () { return new WP_Error('acme_plain', 'Plain.'); });",
    )?;
    let got = env
        .bulk
        .in_screen(
            "edit-post",
            &[],
            Some("handle_network_bulk_actions-edit-post"),
            &mut |handlers: &dyn BulkHandlers| handlers.apply(&bulk_args()),
        )
        .map_err(|e| format!("{e:?}"))?;
    let want = BulkRun {
        result: Err(AdminError::Handler {
            code: "acme_plain".into(),
            message: "Plain.".into(),
            status: 400,
        }),
        redirect: None,
    };
    check(got == want, || format!("{got:?}"))?;
    run(
        php,
        "remove_all_filters('handle_bulk_actions-edit-post'); remove_all_filters('handle_network_bulk_actions-edit-post');",
    )?;
    restored(php, &before)
}

// ---- PrivacyStep ----------------------------------------------------------------------------------------------------

fn step_with(php: &Php, code: &str) -> Result<Result<StepEnd, AdminError>, String> {
    let code = code.to_owned();
    Ok(PhpPrivacyStep.run(&mut || {
        run(php, &code).map_err(|_| StepEnd::Died {
            message: "the step's own failure".into(),
        })?;
        Ok(Neutral::String("answered".into()))
    }))
}

fn case_privacy_step_sent_json_error(php: &Php, _env: &Env) -> Result<(), String> {
    let before = reset(php)?;
    let got = step_with(
        php,
        r#"echo 'Notice: {"success": not json'; wp_send_json_error('Bad <b>x</b>');"#,
    )?;
    let want = StepEnd::Sent {
        success: false,
        data: Neutral::String("Bad <b>x</b>".into()),
    };
    check(got == Ok(want), || format!("{got:?}"))?;
    restored(php, &before)
}

fn case_privacy_step_sent_json_success(php: &Php, _env: &Env) -> Result<(), String> {
    let before = reset(php)?;
    let got = step_with(
        php,
        "ob_start(); echo 'plugin noise'; wp_send_json_success(['done' => true, 'data' => [1]]);",
    )?;
    let want = StepEnd::Sent {
        success: true,
        data: Neutral::map([
            ("done", Neutral::Bool(true)),
            ("data", Neutral::List(vec![Neutral::Int(1)])),
        ]),
    };
    check(got == Ok(want), || format!("{got:?}"))?;
    restored(php, &before)?;
    // A success whose data is not an array is no answer: the step died.
    let got = step_with(php, "wp_send_json_success('text');")?;
    check(
        got == Ok(StepEnd::Died {
            message: String::new(),
        }),
        || format!("{got:?}"),
    )?;
    restored(php, &before)?;
    // An eraser page with nothing to say: `messages` is `[]`, as `json_encode()` writes `array()`.
    let got = step_with(
        php,
        "wp_send_json_success(['items_removed' => false, 'messages' => array(), 'done' => true]);",
    )?;
    let want = StepEnd::Sent {
        success: true,
        data: Neutral::map([
            ("items_removed", Neutral::Bool(false)),
            ("messages", Neutral::List(Vec::new())),
            ("done", Neutral::Bool(true)),
        ]),
    };
    check(got == Ok(want), || format!("{got:?}"))?;
    restored(php, &before)
}

fn case_privacy_step_other_die(php: &Php, _env: &Env) -> Result<(), String> {
    let before = reset(php)?;
    let got = step_with(php, "echo 'x'; wp_die('Gone <em>away</em>');")?;
    check(
        got == Ok(StepEnd::Died {
            message: "Gone <em>away</em>".into(),
        }),
        || format!("{got:?}"),
    )?;
    restored(php, &before)?;
    // Inside the step, it is an Ajax request.
    let got = step_with(
        php,
        "if (!wp_doing_ajax()) { throw new LogicException('not ajax'); }",
    )?;
    check(
        got == Ok(StepEnd::Answered(Neutral::String("answered".into()))),
        || format!("{got:?}"),
    )?;
    // What the step itself answers passes through.
    let refused = StepEnd::Refused {
        message: "No exporter.".into(),
        data: Neutral::Null,
    };
    let got = PhpPrivacyStep.run(&mut || Err(refused.clone()));
    check(got == Ok(refused.clone()), || format!("{got:?}"))?;
    restored(php, &before)
}

fn case_privacy_step_foreign_exception_rethrown(php: &Php, _env: &Env) -> Result<(), String> {
    let before = reset(php)?;
    run(
        php,
        "add_action('acme_exporter', function () { echo 'x'; throw new RuntimeException('secret'); });",
    )?;
    let got = PhpPrivacyStep.run(&mut || {
        PhpShellHooks
            .do_action("acme_exporter", &[])
            .map_err(|_| StepEnd::Died {
                message: String::new(),
            })?;
        Ok(Neutral::Null)
    });
    check(
        matches!(&got, Err(AdminError::Handler { status: 500, .. })),
        || format!("{got:?}"),
    )?;
    run(php, "remove_all_actions('acme_exporter');")?;
    restored(php, &before)
}

fn case_ob_level_and_doing_ajax_restored(php: &Php, _env: &Env) -> Result<(), String> {
    let before = reset(php)?;
    for code in [
        "ob_start(); ob_start(); echo 'left open';",
        "ob_start(); ob_start(); wp_send_json_success([]);",
        "ob_end_clean(); wp_die('closed the step buffer');",
        "throw new RuntimeException('own');",
    ] {
        step_with(php, code)?.ok();
        restored(php, &before).map_err(|e| format!("{code}: {e}"))?;
        let _ = PhpWriteScope.run("user", &mut || {
            run(php, code).map_err(php_failed)?;
            Ok(Neutral::Null)
        });
        restored(php, &before).map_err(|e| format!("write {code}: {e}"))?;
    }
    Ok(())
}

// ---- The users routes' adapters (Task 6) ----------------------------------------------------------------------------

/// WordPress's `wp_admin_css_color()` and `register_admin_color_schemes()` (general-template.php), shortened to what
/// the adapter relies on: each scheme is a key of `$_wp_admin_css_colors`; core's are `fresh` and the others.
const COLOR_SCHEMES: &str = r#"
function wp_admin_css_color($key, $name, $url, $colors = array(), $icons = array()) {
    global $_wp_admin_css_colors;
    if (!isset($_wp_admin_css_colors)) { $_wp_admin_css_colors = array(); }
    $_wp_admin_css_colors[$key] = (object) array('name' => $name, 'url' => $url, 'colors' => $colors, 'icon_colors' => $icons);
}
function register_admin_color_schemes() {
    $GLOBALS['core_registered'] = ($GLOBALS['core_registered'] ?? 0) + 1;
    wp_admin_css_color('fresh', 'Default', false);
    foreach (['light', 'modern', 'blue', 'coffee', 'ectoplasm', 'midnight', 'ocean', 'sunrise'] as $key) {
        wp_admin_css_color($key, ucfirst($key), "http://x.test/wp-admin/css/colors/$key/colors.css");
    }
}
"#;

/// The schemes over fresh helpers, which keep a failure while core's are registered.
fn color_schemes() -> (
    Rc<speedyspec_admin_php::PhpShellHelpers>,
    speedyspec_admin_php::PhpColorSchemes,
) {
    use speedyspec_admin_php::{AdminHosting, PhpColorSchemes, PhpShellHelpers};
    let helpers = Rc::new(PhpShellHelpers::new(AdminHosting::default()));
    (helpers.clone(), PhpColorSchemes::new(helpers))
}

fn case_color_schemes_include_core_and_plugin(php: &Php, _env: &Env) -> Result<(), String> {
    use speedyspec_admin_users::ColorSchemes;
    let (_, schemes_port) = color_schemes();
    reset(php)?;
    run(php, COLOR_SCHEMES)?;
    // A plugin registers its scheme on `init`, before any route runs: core's are still registered.
    run(
        php,
        "wp_admin_css_color('acme', 'Acme', 'http://x.test/acme.css');",
    )?;
    let schemes = schemes_port.registered();
    check(schemes.first().map(String::as_str) == Some("acme"), || {
        format!("{schemes:?}")
    })?;
    for key in ["fresh", "light", "midnight", "acme"] {
        check(schemes.iter().any(|s| s == key), || {
            format!("{key} missing: {schemes:?}")
        })?;
    }
    // Registered once: with `fresh` there, core's are not registered again.
    let again = schemes_port.registered();
    check(again == schemes, || format!("{again:?}"))?;
    let count = run(php, "return $GLOBALS['core_registered'];")?;
    check(count == Value::Int(1), || {
        format!("registered {count:?} times")
    })?;
    // No scheme at all before: core's.
    reset(php)?;
    run(php, COLOR_SCHEMES)?;
    let core = schemes_port.registered();
    check(core.len() == 9 && core[0] == "fresh", || {
        format!("{core:?}")
    })
}

/// A plugin's code that dies while core's schemes are registered: the failure is kept for `take_failure`, so the
/// write running it stops before it stores the scheme (I1).
fn case_color_schemes_registration_die_kept(php: &Php, _env: &Env) -> Result<(), String> {
    use speedyspec_admin_shell::{ShellFailure, ShellHelpers};
    use speedyspec_admin_users::ColorSchemes;
    let (helpers, schemes_port) = color_schemes();
    reset(php)?;
    run(
        php,
        r#"
function register_admin_color_schemes() {
    wp_die( 'Schemes stopped.', '', array( 'response' => 409 ) );
}
"#,
    )?;
    let _ = schemes_port.registered();
    match helpers.take_failure() {
        Some(ShellFailure::Died { message, status }) => check(
            message.contains("Schemes stopped.") && status == 409,
            || format!("{message:?} {status}"),
        ),
        other => Err(format!("no die kept: {other:?}")),
    }
}

fn case_profile_page_conflict_false(php: &Php, _env: &Env) -> Result<(), String> {
    use speedyspec_admin_users::ProfilePage;
    reset(php)?;
    let page = speedyspec_admin_php::PhpProfilePage;
    check(page.define(true), || "the first definition".into())?;
    check(page.define(true), || "the same value agrees".into())?;
    check(!page.define(false), || "the other value conflicts".into())?;
    let defined = run(php, "return IS_PROFILE_PAGE;")?;
    check(defined == Value::Bool(true), || format!("{defined:?}"))?;
    // A new request decides again.
    reset(php)?;
    check(page.define(false), || "a new request".into())?;
    check(!page.define(true), || "conflicts the other way".into())
}

// ---- The privacy steps (Task 12): the export and erase routes over the PHP adapters ----------------------------------

/// What the steps call beyond the stand-ins above: a `WP_Error` (a superset of the forms' one, which it may precede),
/// `esc_html()`, `is_email()`, `wp_kses()` keeping the elements allowed, core's user exporter, and a plugin's
/// exporter and eraser whose behaviour `$GLOBALS['acme_mode']` picks.
const PRIVACY_PLUGIN: &str = r#"
if (!class_exists('WP_Error')) {
    class WP_Error {
        public $errors = array();
        public $error_data = array();
        public function __construct($code = '', $message = '') { if ('' !== $code) { $this->errors[$code][] = $message; } }
        public function add($code, $message, $data = '') {
            $this->errors[$code][] = $message;
            if (!empty($data)) { $this->error_data[$code] = $data; }
        }
        public function get_error_codes() { return array_keys($this->errors); }
        public function get_error_messages($code = '') {
            if ('' !== $code) { return $this->errors[$code] ?? array(); }
            $all = array();
            foreach ($this->errors as $messages) { $all = array_merge($all, $messages); }
            return $all;
        }
        public function get_error_data($code) { return $this->error_data[$code] ?? null; }
    }
}
if (!function_exists('is_wp_error')) { function is_wp_error($thing) { return $thing instanceof WP_Error; } }
function esc_html($text) { return htmlspecialchars((string) $text, ENT_QUOTES); }
function is_email($email) { return false !== strpos($email, '@') ? $email : false; }
function wp_kses($html, $allowed) { return strip_tags($html, array_keys($allowed)); }
function test_core_user_exporter($email, $page) { return array('data' => array(), 'done' => true); }
function test_core_comments_exporter($email, $page) { return array('data' => array(), 'done' => true); }
function test_core_media_exporter($email, $page) { return array('data' => array(), 'done' => true); }
function test_core_comments_eraser($email, $page) {
    return array('items_removed' => false, 'items_retained' => false, 'messages' => array(), 'done' => true);
}
function acme_exporter($email, $page) {
    switch ($GLOBALS['acme_mode'] ?? 'ok') {
        case 'json_error': echo 'noise'; wp_send_json_error('Acme <em>failed</em><script>x</script>');
        case 'json_success': wp_send_json_success(array('done' => true, 'url' => 'https://x.test/export.zip'));
        case 'die': ob_start(); echo 'half'; wp_die('Acme <em>died</em>');
        case 'throw': echo 'half'; throw new RuntimeException('secret detail');
        case 'wp_error': return new WP_Error('acme', 'Acme refused.');
        case 'object': return (object) array('data' => array(), 'done' => true);
        case 'object_data': return array('data' => (object) array('a' => 1), 'done' => true);
        case 'object_messages': return array('data' => array(), 'done' => true, 'messages' => (object) array('a' => 'x'));
        case 'redirect': echo 'half'; wp_redirect('https://x.test/elsewhere'); exit;
        default: return array('data' => array(array('group_id' => 'acme', 'item_id' => $email)), 'done' => $page > 1);
    }
}
function acme_eraser($email, $page) {
    switch ($GLOBALS['acme_mode'] ?? 'ok') {
        case 'object': return (object) array('items_removed' => 1, 'items_retained' => 0, 'messages' => array(), 'done' => true);
        case 'object_messages': return array('items_removed' => 1, 'items_retained' => 0, 'messages' => (object) array('a' => 'x'), 'done' => true);
        case 'object_data': return array('items_removed' => 1, 'items_retained' => 0, 'messages' => array(), 'done' => true, 'data' => (object) array('a' => 'x'));
    }
    return array('items_removed' => 1, 'items_retained' => 0, 'messages' => array('Kept <em>one</em>'), 'done' => true);
}
add_filter('wp_privacy_personal_data_exporters', function ($exporters) {
    $exporters['acme'] = array('exporter_friendly_name' => 'Acme', 'callback' => 'acme_exporter');
    return $exporters;
});
/* A plugin's page filter at the default priority: on the last page it adds a row to the file. */
add_filter('wp_privacy_personal_data_export_page', function ($response) {
    if (!empty($GLOBALS['acme_rows']) && !empty($response['done'])) {
        $response['data'][] = array('group_id' => 'plugin-row');
    }
    return $response;
});
add_filter('wp_privacy_personal_data_erasers', function ($erasers) {
    $erasers['acme'] = array('eraser_friendly_name' => 'Acme', 'callback' => 'acme_eraser');
    return $erasers;
});
"#;

/// Every capability, for a signed-in caller.
struct Everyone;

impl speedyspec_operation_contracts::Identity for Everyone {
    fn can(&self, user: Option<u64>, _: &str, _: &[Neutral]) -> bool {
        user.is_some()
    }
}

/// `get_post()`: export request 7 and erase request 8.
struct RequestPosts;

impl Posts for RequestPosts {
    fn get(&self, id: PostRef, _: Filter) -> Result<Option<Post>, PostError> {
        let PostRef::Id(PostId(id)) = id else {
            return Ok(None);
        };
        let name = match id {
            7 => "export_personal_data",
            8 => "remove_personal_data",
            _ => return Ok(None),
        };
        Ok(Some(Post {
            id: PostId(id),
            post_type: PostTypeName::new("user_request"),
            name: Slug::from(name),
            ..Post::default()
        }))
    }
    fn field(&self, _: &str, _: PostRef, _: Filter) -> Result<PhpValue, PostError> {
        unimplemented!()
    }
    fn status(&self, _: PostRef) -> Result<Option<PostStatusName>, PostError> {
        unimplemented!()
    }
    fn post_type(&self, _: PostRef) -> Result<Option<PostTypeName>, PostError> {
        unimplemented!()
    }
    fn mime_type(&self, _: PostRef) -> Result<Option<MimeType>, PostError> {
        unimplemented!()
    }
    fn ancestors(&self, _: PostRef) -> Result<Vec<PostId>, PostError> {
        unimplemented!()
    }
    fn parent_id(&self, _: PostRef) -> Result<Option<PostId>, PostError> {
        unimplemented!()
    }
    fn page_by_path(&self, _: &str, _: &PostTypeArg) -> Result<Option<Post>, PostError> {
        unimplemented!()
    }
    fn page_uri(&self, _: PostRef) -> Result<Option<Vec<u8>>, PostError> {
        unimplemented!()
    }
    fn all_page_ids(&self) -> Result<Vec<PostId>, PostError> {
        unimplemented!()
    }
    fn count_posts(&self, _: &PostTypeName, _: &str) -> Result<PhpValue, PostError> {
        unimplemented!()
    }
    fn count_attachments(&self, _: Option<&MimeFilter>) -> Result<PhpValue, PostError> {
        unimplemented!()
    }
    fn last_post_date(&self, _: &str, _: &PostTypeName) -> Result<PhpValue, PostError> {
        unimplemented!()
    }
    fn last_post_modified(&self, _: &str, _: &PostTypeName) -> Result<PhpValue, PostError> {
        unimplemented!()
    }
    fn available_mime_types(&self, _: &PostTypeName) -> Result<Vec<MimeType>, PostError> {
        unimplemented!()
    }
    fn update_cache(&self, _: &[Post]) -> Result<(), PostError> {
        unimplemented!()
    }
    fn clean_cache(&self, _: PostId) -> Result<(), PostError> {
        unimplemented!()
    }
    fn prime_caches(&self, _: &[PostId], _: bool, _: bool) -> Result<(), PostError> {
        unimplemented!()
    }
    fn prime_parent_caches(&self, _: &[PostId]) -> Result<(), PostError> {
        unimplemented!()
    }
}

/// `wp_get_user_request()`: requests 7 (export) and 8 (erase) of `jane@x.test`.
struct Requests;

impl UserRequests for Requests {
    fn action_types(&self) -> Vec<String> {
        vec!["export_personal_data".into(), "remove_personal_data".into()]
    }
    fn create(
        &self,
        _: &str,
        _: &str,
        _: &str,
    ) -> Result<Result<Option<RequestId>, PrivacyError>, PortError> {
        unimplemented!()
    }
    fn send(&self, _: RequestId) -> Result<Result<(), PrivacyError>, PortError> {
        unimplemented!()
    }
    fn resend(&self, _: RequestId) -> Result<Result<(), PrivacyError>, PortError> {
        unimplemented!()
    }
    fn complete(&self, _: RequestId) -> Result<Result<(), PrivacyError>, PortError> {
        unimplemented!()
    }
    fn get(&self, id: RequestId) -> Result<Option<UserRequest>, PortError> {
        let action = match id.0 {
            7 => "export_personal_data",
            8 => "remove_personal_data",
            _ => return Ok(None),
        };
        Ok(Some(UserRequest {
            id,
            user_id: 0,
            email: "jane@x.test".into(),
            action_name: action.into(),
            status: "request-confirmed".into(),
            created: 0,
            modified: 0,
            confirmed: 0,
            completed: 0,
        }))
    }
    fn cleanup(&self) -> Result<(), PortError> {
        unimplemented!()
    }
}

/// One export step call core's step was given: index, email, page, request, send as email, key.
type ExportCall = (i64, String, i64, u64, bool, String);

/// A step route's answer: `(status, body)`, or its error as `(status, code, message)`.
type StepReply = Result<(u16, Neutral), (u16, String, String)>;

/// Core's steps: the page passed on with `core` set (and each call kept); `end_with` makes the export step end the
/// request with `wp_send_json_error( data )`; core's exporters are the user, comments and media ones, its eraser the
/// comments one.
#[derive(Default)]
struct Pages {
    calls: RefCell<Vec<ExportCall>>,
    /// The page each export step was given.
    responses: RefCell<Vec<serde_json::Value>>,
    end_with: RefCell<Option<serde_json::Value>>,
}

impl PersonalDataPages for Pages {
    fn export_page(
        &self,
        response: serde_json::Value,
        exporter_index: i64,
        email: &str,
        page: i64,
        request: RequestId,
        send_as_email: bool,
        exporter_key: &str,
    ) -> Result<Result<serde_json::Value, StepEnded>, PortError> {
        self.responses.borrow_mut().push(response.clone());
        self.calls.borrow_mut().push((
            exporter_index,
            email.to_owned(),
            page,
            request.0,
            send_as_email,
            exporter_key.to_owned(),
        ));
        if let Some(data) = self.end_with.borrow().clone() {
            return Ok(Err(StepEnded { data }));
        }
        let mut response = response;
        response["core"] = serde_json::Value::Bool(true);
        Ok(Ok(response))
    }
    fn erasure_page(
        &self,
        response: serde_json::Value,
        _: i64,
        _: &str,
        _: i64,
        _: RequestId,
    ) -> Result<Result<serde_json::Value, StepEnded>, PortError> {
        Ok(Ok(response))
    }
    fn default_exporters(&self) -> serde_json::Value {
        // A JSON object sorts its keys: the adapter must put them in default-filters.php's order.
        serde_json::json!({
            "wordpress-comments": { "exporter_friendly_name": "WordPress Comments", "callback": "test_core_comments_exporter" },
            "wordpress-media": { "exporter_friendly_name": "WordPress Media", "callback": "test_core_media_exporter" },
            "wordpress-user": { "exporter_friendly_name": "WordPress User", "callback": "test_core_user_exporter" }
        })
    }
    fn default_erasers(&self) -> serde_json::Value {
        serde_json::json!({
            "wordpress-comments": { "eraser_friendly_name": "WordPress Comments", "callback": "test_core_comments_eraser" }
        })
    }
}

/// Calls step route `name` on request `id` as a signed-in user, with `body`; an error answered as `(status, code,
/// message)`.
fn call_step(env: &Env, name: &str, id: i64, body: &[(&str, Neutral)]) -> StepReply {
    let admin = env.admin.clone();
    let factory: speedyspec_admin_privacy::PrivacyPortsFactory =
        Rc::new(move || admin.privacy_ports(Rc::new(Everyone), Some(Rc::new(RequestPosts)), None));
    let operation = speedyspec_admin_privacy::privacy_operations(factory)
        .into_iter()
        .find(|o| o.spec.name.as_str() == name)
        .expect("the step operation");
    let call = AdminCall {
        route: RouteName::new(name).unwrap(),
        method: RestMethod::Post,
        path_params: BTreeMap::from([("id".to_owned(), Neutral::Int(id))]),
        query: BTreeMap::new(),
        body: Neutral::Map(
            body.iter()
                .map(|(k, v)| ((*k).to_owned(), v.clone()))
                .collect(),
        ),
        user: Some(1),
        headers: BTreeMap::new(),
        raw_body: Vec::new(),
    };
    match operation.handler.handle(&call) {
        Ok(reply) => Ok((reply.status, reply.body)),
        Err(AdminError::Handler {
            code,
            message,
            status,
        }) => Err((status, code, message)),
        Err(other) => Err((0, format!("{other:?}"), String::new())),
    }
}

/// Exporter 2 (`acme`, after core's) page 1 in `mode`, the state checked restored afterwards.
fn export_acme(php: &Php, env: &Env, mode: &str) -> Result<StepReply, String> {
    export_with(php, env, mode, ACME, "")
}

/// `acme`'s index: after core's user, comments and media exporters.
const ACME: i64 = 4;

/// Exporter `exporter` page 1 with `acme` in `mode`, after `setup`; the state checked restored afterwards, and the
/// registration array the step kept gone.
fn export_with(
    php: &Php,
    env: &Env,
    mode: &str,
    exporter: i64,
    setup: &str,
) -> Result<StepReply, String> {
    let before = reset(php)?;
    run(php, PRIVACY_PLUGIN)?;
    run(php, &format!("$GLOBALS['acme_mode'] = '{mode}'; {setup}"))?;
    let got = call_step(
        env,
        "ss-admin-api/privacy-export",
        7,
        &[
            ("exporter", Neutral::Int(exporter)),
            ("page", Neutral::Int(1)),
        ],
    );
    let kept = run(
        php,
        "return isset($GLOBALS['_ss_admin_privacy_registered']) || has_filter('wp_privacy_personal_data_export_page', '_ss_admin_privacy_export_page');",
    )?;
    run(php, CLEAN_PRIVACY)?;
    check(kept == Value::Bool(false), || {
        format!("{mode}: the step left its registrations or core's page filter")
    })?;
    restored(php, &before).map_err(|e| format!("{mode}: {e}"))?;
    Ok(got)
}

/// Removes what [`PRIVACY_PLUGIN`] and a case added.
const CLEAN_PRIVACY: &str = "remove_all_filters('wp_privacy_personal_data_exporters'); remove_all_filters('wp_privacy_personal_data_erasers'); remove_all_filters('wp_privacy_personal_data_export_page'); unset($GLOBALS['acme_mode'], $GLOBALS['acme_rows']);";

/// A plugin's exporter answering: core's step (natively at 10) gets the page and the seven arguments; the answer
/// is the filtered page. Core's exporter, registered natively, comes first.
fn case_privacy_export_plugin_answers(php: &Php, env: &Env) -> Result<(), String> {
    env.pages.calls.borrow_mut().clear();
    let got = export_acme(php, env, "ok")?;
    let want = Neutral::map([
        (
            "data",
            Neutral::List(vec![Neutral::map([
                ("group_id", Neutral::from("acme")),
                ("item_id", Neutral::from("jane@x.test")),
            ])]),
        ),
        ("done", Neutral::Bool(false)),
        ("core", Neutral::Bool(true)),
    ]);
    check(got == Ok((200, want)), || format!("{got:?}"))?;
    let calls = env.pages.calls.borrow().clone();
    check(
        calls == vec![(ACME, "jane@x.test".into(), 1, 7, false, "acme".into())],
        || format!("{calls:?}"),
    )?;
    // Exporter 1 is core's own.
    let before = reset(php)?;
    run(php, PRIVACY_PLUGIN)?;
    let got = call_step(
        env,
        "ss-admin-api/privacy-export",
        7,
        &[("exporter", Neutral::Int(1)), ("page", Neutral::Int(1))],
    );
    run(php, CLEAN_PRIVACY)?;
    check(
        matches!(&got, Ok((200, body)) if body.get("done") == Some(&Neutral::Bool(true))),
        || format!("core's exporter: {got:?}"),
    )?;
    check(
        env.pages.calls.borrow().last().map(|c| c.5.clone()) == Some("wordpress-user".into()),
        || format!("{:?}", env.pages.calls.borrow()),
    )?;
    restored(php, &before)
}

/// `wp_send_json_error()` in the exporter: 400 with its text, the noise before it ignored.
fn case_privacy_export_plugin_json_error(php: &Php, env: &Env) -> Result<(), String> {
    let got = export_acme(php, env, "json_error")?;
    let want = Err((
        400,
        "privacy_step_failed".into(),
        "Acme <em>failed</em>x".into(),
    ));
    check(got == want, || format!("{got:?}"))
}

/// `wp_send_json_success()` in the exporter: 200 with its data.
fn case_privacy_export_plugin_json_success(php: &Php, env: &Env) -> Result<(), String> {
    let got = export_acme(php, env, "json_success")?;
    let want = Ok((
        200,
        Neutral::map([
            ("done", Neutral::Bool(true)),
            ("url", Neutral::from("https://x.test/export.zip")),
        ]),
    ));
    check(got == want, || format!("{got:?}"))
}

/// Any other `wp_die()`, a buffer left open: 500 with its message; `wp_doing_ajax`, the buffers and the request as
/// they were.
fn case_plugin_exporter_dies_restored(php: &Php, env: &Env) -> Result<(), String> {
    let got = export_acme(php, env, "die")?;
    let want = Err((500, "privacy_step_died".into(), "Acme <em>died</em>".into()));
    check(got == want, || format!("{got:?}"))
}

/// A foreign exception: the write fails, its detail never shown.
fn case_privacy_export_plugin_throws(php: &Php, env: &Env) -> Result<(), String> {
    let got = export_acme(php, env, "throw")?;
    check(
        matches!(&got, Err((500, code, message)) if code == "privacy_write_failed" && !message.contains("secret")),
        || format!("{got:?}"),
    )?;
    let got = export_acme(php, env, "wp_error")?;
    check(
        got == Err((400, "privacy_step_failed".into(), "Acme refused.".into())),
        || format!("{got:?}"),
    )
}

/// An exporter that answers an object, or whose `data` is an object: `is_array()` refuses each
/// (privacy-actions.php:449-467), though `json_encode()` would write it as a map.
fn case_privacy_export_object_refused(php: &Php, env: &Env) -> Result<(), String> {
    let got = export_acme(php, env, "object")?;
    check(
        got == Err((
            400,
            "privacy_step_failed".into(),
            "Expected response as an array from exporter: Acme.".into(),
        )),
        || format!("object: {got:?}"),
    )?;
    let got = export_acme(php, env, "object_data")?;
    check(
        got == Err((
            400,
            "privacy_step_failed".into(),
            "Expected data array in response array from exporter: Acme.".into(),
        )),
        || format!("object_data: {got:?}"),
    )
}

/// An eraser that answers an object, or whose `messages` is an object: `is_array()` refuses each
/// (privacy-actions.php:627-636, and the `messages` check after it).
fn case_privacy_erase_object_refused(php: &Php, env: &Env) -> Result<(), String> {
    for (mode, want) in [
        (
            "object",
            "Did not receive array from Acme eraser (index 2).",
        ),
        (
            "object_messages",
            "Expected messages key to reference an array in response array from Acme eraser (index 2).",
        ),
    ] {
        let before = reset(php)?;
        run(php, PRIVACY_PLUGIN)?;
        run(php, &format!("$GLOBALS['acme_mode'] = '{mode}';"))?;
        let got = call_step(
            env,
            "ss-admin-api/privacy-erase",
            8,
            &[("eraser", Neutral::Int(2)), ("page", Neutral::Int(1))],
        );
        run(php, CLEAN_PRIVACY)?;
        check(
            got == Err((400, "privacy_step_failed".into(), want.into())),
            || format!("{mode}: {got:?}"),
        )?;
        restored(php, &before)?;
    }
    Ok(())
}

/// A key the step does not check with `is_array()` reaches the page filter with its values, an object included: an
/// exporter's `messages` (only `data` is checked) and an eraser's `data` (only `messages` is checked).
fn case_privacy_unchecked_object_passes(php: &Php, env: &Env) -> Result<(), String> {
    for (mode, route, id, index, hook, key) in [
        (
            "object_messages",
            "ss-admin-api/privacy-export",
            7,
            ("exporter", ACME),
            "wp_privacy_personal_data_export_page",
            "messages",
        ),
        (
            "object_data",
            "ss-admin-api/privacy-erase",
            8,
            ("eraser", 2),
            "wp_privacy_personal_data_erasure_page",
            "data",
        ),
    ] {
        let before = reset(php)?;
        run(php, PRIVACY_PLUGIN)?;
        run(
            php,
            &format!(
                "$GLOBALS['acme_mode'] = '{mode}'; add_filter('{hook}', function ($response) {{ $GLOBALS['acme_seen'] = json_encode($response['{key}'] ?? null); return $response; }}, 5);"
            ),
        )?;
        let got = call_step(
            env,
            route,
            id,
            &[(index.0, Neutral::Int(index.1)), ("page", Neutral::Int(1))],
        );
        let seen = run(
            php,
            "$seen = $GLOBALS['acme_seen'] ?? null; unset($GLOBALS['acme_seen']); return $seen;",
        )?;
        run(php, &format!("remove_all_filters('{hook}');"))?;
        run(php, CLEAN_PRIVACY)?;
        check(matches!(got, Ok((200, _))), || format!("{mode}: {got:?}"))?;
        check(seen == Value::Str(r#"{"a":"x"}"#.into()), || {
            format!("{mode}: the page filter saw {seen:?}")
        })?;
        restored(php, &before)?;
    }
    Ok(())
}

/// `wp_admin_privacy_rest_erase_page()`: `is_array( $response ) ? $response : array()`. A page filter that answers an
/// object gives every flag false and no messages.
fn case_privacy_erase_page_object(php: &Php, env: &Env) -> Result<(), String> {
    let before = reset(php)?;
    run(php, PRIVACY_PLUGIN)?;
    run(
        php,
        "add_filter('wp_privacy_personal_data_erasure_page', function ($response) { return (object) array('items_removed' => true, 'items_retained' => true, 'messages' => array('x'), 'done' => true); }, 20);",
    )?;
    let got = call_step(
        env,
        "ss-admin-api/privacy-erase",
        8,
        &[("eraser", Neutral::Int(2)), ("page", Neutral::Int(1))],
    );
    run(php, CLEAN_PRIVACY)?;
    run(
        php,
        "remove_all_filters('wp_privacy_personal_data_erasure_page');",
    )?;
    let want = Ok((
        200,
        Neutral::map([
            ("items_removed", Neutral::Bool(false)),
            ("items_retained", Neutral::Bool(false)),
            ("messages", Neutral::List(Vec::new())),
            ("done", Neutral::Bool(false)),
        ]),
    ));
    check(got == want, || format!("{got:?}"))?;
    restored(php, &before)
}

/// Core's step ending the request (`wp_send_json_error()` from the native filter): 400 with its text.
fn case_privacy_export_core_step_ends(php: &Php, env: &Env) -> Result<(), String> {
    *env.pages.end_with.borrow_mut() = Some(serde_json::json!(
        "Unable to open personal data export file (archive) for writing."
    ));
    let got = export_acme(php, env, "ok");
    *env.pages.end_with.borrow_mut() = None;
    let got = got?;
    check(
        got == Err((
            400,
            "privacy_step_failed".into(),
            "Unable to open personal data export file (archive) for writing.".into(),
        )),
        || format!("{got:?}"),
    )
}

/// Core's exporters and erasers are registered as default-filters.php does: the user exporter at 1, comments and
/// media at 10 in that order, the comments eraser at 10; a plugin's at 5 comes between, one at 10 after.
fn case_privacy_core_registrations_in_reference_order(php: &Php, _env: &Env) -> Result<(), String> {
    reset(php)?;
    run(php, PRIVACY_PLUGIN)?;
    run(
        php,
        "add_filter('wp_privacy_personal_data_exporters', function ($e) { $e['early'] = array('exporter_friendly_name' => 'Early', 'callback' => 'acme_exporter'); return $e; }, 5);",
    )?;
    let got = run(
        php,
        "return implode(',', array_keys(apply_filters('wp_privacy_personal_data_exporters', array()))) . '|' . implode(',', array_keys(apply_filters('wp_privacy_personal_data_erasers', array())));",
    )?;
    run(php, CLEAN_PRIVACY)?;
    let want =
        "wordpress-user,early,wordpress-comments,wordpress-media,acme|wordpress-comments,acme";
    check(got == Value::Str(want.into()), || format!("{got:?}"))
}

/// A plugin's page filter at 10 runs before core's step, which sees the rows it added (admin-filters.php attaches
/// core's step after the plugins); core's step is not left attached.
fn case_privacy_plugin_page_filter_before_core(php: &Php, env: &Env) -> Result<(), String> {
    env.pages.responses.borrow_mut().clear();
    // Page 2: acme is done.
    let before = reset(php)?;
    run(php, PRIVACY_PLUGIN)?;
    run(php, "$GLOBALS['acme_rows'] = 1;")?;
    let got = call_step(
        env,
        "ss-admin-api/privacy-export",
        7,
        &[("exporter", Neutral::Int(ACME)), ("page", Neutral::Int(2))],
    );
    let attached = run(
        php,
        "return has_filter('wp_privacy_personal_data_export_page', '_ss_admin_privacy_export_page');",
    )?;
    run(php, CLEAN_PRIVACY)?;
    check(attached == Value::Bool(false), || {
        "core's step left attached".into()
    })?;
    let seen = env.pages.responses.borrow().clone();
    let rows = seen.last().and_then(|r| r["data"].as_array()).map(|rows| {
        rows.iter()
            .filter(|r| r["group_id"] == "plugin-row")
            .count()
    });
    check(rows == Some(1), || format!("core's step saw {seen:?}"))?;
    check(
        matches!(&got, Ok((200, body)) if body.get("core") == Some(&Neutral::Bool(true))),
        || format!("{got:?}"),
    )?;
    restored(php, &before)
}

/// A step refused before the callback (an index out of range) still forgets the registration array.
fn case_privacy_refused_step_forgets_registrations(php: &Php, env: &Env) -> Result<(), String> {
    let got = export_with(php, env, "ok", 9, "")?;
    check(
        got == Err((
            400,
            "privacy_step_failed".into(),
            "Exporter index is out of range.".into(),
        )),
        || format!("{got:?}"),
    )
}

/// An exporter that redirects and exits: the redirect is caught before the `exit`, the write fails, nothing is
/// redirected, and the request is as it was.
fn case_privacy_exporter_redirect_exit_restored(php: &Php, env: &Env) -> Result<(), String> {
    let got = export_with(php, env, "redirect", ACME, "")?;
    check(
        got == Err((
            500,
            "privacy_write_failed".into(),
            "An error has occurred. Please reload the page and try again.".into(),
        )),
        || format!("{got:?}"),
    )
}

/// A plugin's eraser: the normalised answer, through the native erasure step.
fn case_privacy_erase_plugin_normalised(php: &Php, env: &Env) -> Result<(), String> {
    let before = reset(php)?;
    run(php, PRIVACY_PLUGIN)?;
    let got = call_step(
        env,
        "ss-admin-api/privacy-erase",
        8,
        &[("eraser", Neutral::Int(2)), ("page", Neutral::Int(1))],
    );
    run(php, CLEAN_PRIVACY)?;
    let want = Ok((
        200,
        Neutral::map([
            ("items_removed", Neutral::Bool(true)),
            ("items_retained", Neutral::Bool(false)),
            (
                "messages",
                Neutral::List(vec![Neutral::from("Kept <em>one</em>")]),
            ),
            ("done", Neutral::Bool(true)),
        ]),
    ));
    check(got == want, || format!("{got:?}"))?;
    restored(php, &before)
}

// ---- The user forms' hooks ------------------------------------------------------------------------------------------

/// A `WP_Error` as small as the snippet needs, and a plugin's callbacks of the user forms' hooks.
const FORM_PLUGIN: &str = r#"
if (!class_exists('WP_Error')) {
    class WP_Error {
        public $errors = array();
        public $error_data = array();
        public function add($code, $message, $data = '') {
            $this->errors[$code][] = $message;
            if (!empty($data)) { $this->error_data[$code] = $data; }
        }
        public function get_error_codes() { return array_keys($this->errors); }
        public function get_error_messages($code) { return $this->errors[$code] ?? array(); }
        public function get_error_data($code) { return $this->error_data[$code] ?? null; }
    }
    function is_wp_error($thing) { return $thing instanceof WP_Error; }
}
if (!function_exists('__return_false')) { function __return_false() { return false; } }
function test_check_passwords($login, &$pass1, &$pass2) { $pass2 = $pass1 . '-' . $login; }
function test_profile_errors(&$errors, $update, &$user) {
    $errors->add('plugin', 'No <em>way</em>', array('form-field' => 'nickname'));
    $user->nickname = 'changed-' . ($update ? 'update' : 'insert');
}
"#;

/// The adapter reads the passwords back as PHP's own `do_action_ref_array()` leaves them for a caller. (With the
/// Hook API port this workspace locks, a scalar passed by reference is not written back even for PHP code; the
/// adapter must answer exactly what PHP code would see.)
fn case_form_hooks_check_passwords_by_reference(php: &Php, _env: &Env) -> Result<(), String> {
    use speedyspec_admin_users::FormHooks;
    use speedyspec_wp_users_contracts::Redacted;
    reset(php)?;
    run(php, FORM_PLUGIN)?;
    run(
        php,
        "add_action('check_passwords', 'test_check_passwords', 10, 3);",
    )?;
    let direct = run(
        php,
        "$p1 = 's3cret'; $p2 = 's3cret'; do_action_ref_array('check_passwords', array('bob', &$p1, &$p2)); return array($p1, $p2);",
    )?;
    let hooks = speedyspec_admin_php::PhpFormHooks;
    let (one, two) = hooks
        .check_passwords("bob", &Redacted::new("s3cret"), &Redacted::new("s3cret"))
        .map_err(|f| format!("{f:?}"))?;
    run(
        php,
        "remove_action('check_passwords', 'test_check_passwords', 10);",
    )?;
    let text = |r: &Redacted| Value::Str(String::from_utf8_lossy(r.expose()).into_owned());
    let adapter = Value::Array(vec![
        (speedyspec_hooks::Key::Int(0), text(&one)),
        (speedyspec_hooks::Key::Int(1), text(&two)),
    ]);
    check(adapter == direct, || {
        format!("the adapter read back {adapter:?}, PHP code sees {direct:?}")
    })?;
    let left = run(php, "return isset($GLOBALS['_ss_admin_form_hook']);")?;
    check(left == Value::Bool(false), || {
        "the input global is unset".into()
    })
}

fn case_form_hooks_profile_update_errors_by_reference(php: &Php, _env: &Env) -> Result<(), String> {
    use speedyspec_admin_users::{FormErrors, FormHooks};
    use speedyspec_php_serialize::{PhpKey, PhpValue};
    reset(php)?;
    run(php, FORM_PLUGIN)?;
    run(
        php,
        "add_action('user_profile_update_errors', 'test_profile_errors', 10, 3);",
    )?;
    let mut errors = FormErrors::default();
    errors.add("pass", "<strong>Error:</strong> One".into(), Some("pass1"));
    errors.add("user_login", "Two".into(), None);
    errors.add("pass", "Three".into(), None);
    let user = PhpValue::Array(vec![
        (PhpKey::Str(b"ID".to_vec()), PhpValue::Int(2)),
        (
            PhpKey::Str(b"nickname".to_vec()),
            PhpValue::Str(b"Ed".to_vec()),
        ),
    ]);
    let hooks = speedyspec_admin_php::PhpFormHooks;
    let (back, user) = hooks
        .profile_update_errors(&errors, true, &user)
        .map_err(|f| format!("{f:?}"))?;
    run(
        php,
        "remove_action('user_profile_update_errors', 'test_profile_errors', 10);",
    )?;
    let codes: Vec<(String, Option<String>)> = back
        .0
        .iter()
        .map(|e| (e.code.clone(), e.field.clone()))
        .collect();
    check(
        codes
            == vec![
                ("pass".into(), Some("pass1".into())),
                ("pass".into(), Some("pass1".into())),
                ("user_login".into(), None),
                ("plugin".into(), Some("nickname".into())),
            ],
        || format!("errors grouped by code, the plugin's added: {codes:?}"),
    )?;
    let PhpValue::Array(fields) = &user else {
        return Err(format!("the user: {user:?}"));
    };
    let nickname = fields
        .iter()
        .find(|(k, _)| *k == PhpKey::Str(b"nickname".to_vec()))
        .map(|(_, v)| v.clone());
    check(
        matches!(&nickname, Some(PhpValue::Str(n)) if n == b"changed-update"),
        || format!("the user read back: {nickname:?}"),
    )
}

fn case_form_hooks_filter_swaps(php: &Php, _env: &Env) -> Result<(), String> {
    use speedyspec_admin_users::{FormFilter, FormHooks};
    reset(php)?;
    run(php, FORM_PLUGIN)?;
    let hooks = speedyspec_admin_php::PhpFormHooks;
    let email = "wpmu_signup_user_notification_email";
    let text = FormFilter::Text("You are invited".into());
    hooks.add_filter(email, &text);
    let swapped = run(php, &format!("return apply_filters('{email}', 'core');"))?;
    check(swapped == Value::Str("You are invited".into()), || {
        format!("the text filter: {swapped:?}")
    })?;
    hooks.remove_filter(email, &text);
    let back = run(php, &format!("return apply_filters('{email}', 'core');"))?;
    check(back == Value::Str("core".into()), || {
        format!("removed: {back:?}")
    })?;

    let signup = "wpmu_signup_user_notification";
    check(!hooks.has_filter(signup, "__return_false"), || {
        "not hooked yet".into()
    })?;
    hooks.add_filter(signup, &FormFilter::ReturnFalse);
    check(hooks.has_filter(signup, "__return_false"), || {
        "hooked".into()
    })?;
    let muted = run(php, &format!("return apply_filters('{signup}', true);"))?;
    check(muted == Value::Bool(false), || format!("muted: {muted:?}"))?;
    hooks.remove_filter(signup, &FormFilter::ReturnFalse);
    check(!hooks.has_filter(signup, "__return_false"), || {
        "removed".into()
    })
}

/// `wp_specialchars_decode()` as formatting.php has it, for the cases below (no WordPress is loaded).
const SPECIALCHARS_DECODE: &str = r#"
if ( ! function_exists( 'wp_specialchars_decode' ) ) {
    function wp_specialchars_decode( $text, $quote_style = ENT_NOQUOTES ) {
        return htmlspecialchars_decode( (string) $text, ENT_QUOTES === $quote_style ? ENT_QUOTES : ENT_NOQUOTES );
    }
}
"#;

fn case_people_site_name_decodes_quotes(php: &Php, _env: &Env) -> Result<(), String> {
    use speedyspec_admin_php::{AdminHosting, PhpPeopleHelpers, PhpShellHelpers};
    use speedyspec_admin_users::PeopleHelpers;
    reset(php)?;
    run(php, SPECIALCHARS_DECODE)?;
    let people = PhpPeopleHelpers::new(Rc::new(PhpShellHelpers::new(AdminHosting::default())));
    let name = people.wp_specialchars_decode_quotes("Ann&#039;s &quot;Site&quot; &amp; Co");
    check(name == "Ann's \"Site\" & Co", || format!("{name:?}"))?;
    // Without ENT_QUOTES the quotes stay encoded (a role's name is decoded so).
    let role = people.wp_specialchars_decode("Ann&#039;s &amp; Co");
    check(role == "Ann&#039;s & Co", || format!("{role:?}"))
}

const CASES: &[(&str, Case)] = &[
    (
        "people_site_name_decodes_quotes",
        case_people_site_name_decodes_quotes,
    ),
    (
        "write_scope_empties_post_and_restores",
        case_write_scope_empties_post_and_restores,
    ),
    (
        "write_scope_die_is_user_write_died",
        case_write_scope_die_is_user_write_died,
    ),
    (
        "write_scope_exception_is_write_failed",
        case_write_scope_exception_is_write_failed,
    ),
    (
        "bulk_actions_captures_first_redirect_and_restores_screen",
        case_bulk_actions_captures_first_redirect,
    ),
    (
        "bulk_actions_result_without_redirect",
        case_bulk_actions_result_without_redirect,
    ),
    (
        "without_posted_body_withholds_and_restores",
        case_without_posted_body_withholds_and_restores,
    ),
    (
        "bulk_in_screen_runs_core_then_handlers",
        case_bulk_in_screen_runs_core_then_handlers,
    ),
    (
        "bulk_in_screen_hook_name_and_wp_error",
        case_bulk_in_screen_hook_name_and_wp_error,
    ),
    (
        "privacy_step_sent_json_error",
        case_privacy_step_sent_json_error,
    ),
    (
        "privacy_step_sent_json_success",
        case_privacy_step_sent_json_success,
    ),
    ("privacy_step_other_die", case_privacy_step_other_die),
    (
        "privacy_step_foreign_exception_rethrown",
        case_privacy_step_foreign_exception_rethrown,
    ),
    (
        "ob_level_and_doing_ajax_restored",
        case_ob_level_and_doing_ajax_restored,
    ),
    (
        "dashboard_globals_restored",
        case_dashboard_globals_restored,
    ),
    (
        "color_schemes_include_core_and_plugin",
        case_color_schemes_include_core_and_plugin,
    ),
    (
        "color_schemes_registration_die_kept",
        case_color_schemes_registration_die_kept,
    ),
    (
        "profile_page_conflict_false",
        case_profile_page_conflict_false,
    ),
    (
        "privacy_export_plugin_answers",
        case_privacy_export_plugin_answers,
    ),
    (
        "privacy_export_plugin_json_error",
        case_privacy_export_plugin_json_error,
    ),
    (
        "privacy_export_plugin_json_success",
        case_privacy_export_plugin_json_success,
    ),
    (
        "plugin_exporter_dies_restored",
        case_plugin_exporter_dies_restored,
    ),
    (
        "privacy_export_plugin_throws",
        case_privacy_export_plugin_throws,
    ),
    (
        "privacy_export_core_step_ends",
        case_privacy_export_core_step_ends,
    ),
    (
        "privacy_export_object_refused",
        case_privacy_export_object_refused,
    ),
    (
        "privacy_erase_object_refused",
        case_privacy_erase_object_refused,
    ),
    (
        "privacy_unchecked_object_passes",
        case_privacy_unchecked_object_passes,
    ),
    ("privacy_erase_page_object", case_privacy_erase_page_object),
    (
        "privacy_core_registrations_in_reference_order",
        case_privacy_core_registrations_in_reference_order,
    ),
    (
        "privacy_plugin_page_filter_before_core",
        case_privacy_plugin_page_filter_before_core,
    ),
    (
        "privacy_refused_step_forgets_registrations",
        case_privacy_refused_step_forgets_registrations,
    ),
    (
        "privacy_exporter_redirect_exit_restored",
        case_privacy_exporter_redirect_exit_restored,
    ),
    (
        "privacy_erase_plugin_normalised",
        case_privacy_erase_plugin_normalised,
    ),
    (
        "form_hooks_check_passwords_by_reference",
        case_form_hooks_check_passwords_by_reference,
    ),
    (
        "form_hooks_profile_update_errors_by_reference",
        case_form_hooks_profile_update_errors_by_reference,
    ),
    ("form_hooks_filter_swaps", case_form_hooks_filter_swaps),
];

fn main() -> ExitCode {
    let container = Rc::new(Container::new());
    let screens = Rc::new(FakeScreens::default());
    let bound_screens: Rc<dyn Screens> = screens.clone();
    container.singleton_port::<dyn Screens>(
        speedyspec_wp_screen_contracts::keys::SCREENS,
        move |_, _| Ok(bound_screens.clone()),
    );
    // The privacy area: the requests, and core's steps, which the admin area attaches natively while bound.
    let pages = Rc::new(Pages::default());
    let bound_pages: Rc<dyn PersonalDataPages> = pages.clone();
    container.singleton_port::<dyn PersonalDataPages>(
        speedyspec_wp_privacy_contracts::PERSONAL_DATA_PAGES,
        move |_, _| Ok(bound_pages.clone()),
    );
    container.singleton_port::<dyn UserRequests>(
        speedyspec_wp_privacy_contracts::USER_REQUESTS,
        |_, _| Ok(Rc::new(Requests) as Rc<dyn UserRequests>),
    );
    let hooks = WpHooksArea::new(container.clone(), Rc::new(MemoryHookStore::new()));
    let admin = AdminArea::new(container.clone(), Rc::new(|_| Value::Null));
    let admin_handle = admin.clone();
    let classic = PhpClassicEnvironment::from_container(&container);
    let areas: Vec<Rc<dyn NativeArea>> = vec![Rc::new(hooks), Rc::new(admin)];
    let php = match Php::boot(BootOptions {
        hooks: Rc::new(MemoryHooks::new()),
        preload: &[],
        areas,
        strip_native_under: Vec::new(),
    }) {
        Ok(php) => php,
        Err(err) => {
            println!("FAILED: boot: {err}");
            return ExitCode::FAILURE;
        }
    };
    let env = Env {
        screens,
        bulk: PhpBulkActions::new(Rc::new(classic)),
        admin: admin_handle,
        pages,
    };
    let mut failed = 0;
    for (name, case) in CASES {
        match case(&php, &env) {
            Ok(()) => println!("ok: {name}"),
            Err(why) => {
                failed += 1;
                println!("FAILED: {name}: {why}");
            }
        }
    }
    drop(php);
    if failed == 0 {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}
