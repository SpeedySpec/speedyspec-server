//! The classic screen environment: entering a screen sets WordPress's globals and superglobals as the classic screen
//! has them, its hooks run with their output kept, and whatever a callback does (die, exit, redirect, throw, leave
//! buffers open) everything is put back when the scope drops.
//!
//! PHP boots once per process, so this file has its own `main()` (`harness = false`).

use std::cell::{Cell, RefCell};
use std::collections::BTreeMap;
use std::process::ExitCode;
use std::rc::Rc;

use speedyspec_admin_contracts::{
    AdminCall, AdminError, AdminPath, CapturedOutput, ClassicEnvironment, FormPost, Interrupted,
    PageData, PageRegistry, RouteName, ScreenEntry,
};
use speedyspec_admin_php::{
    AdminArea, AdminHosting, GuardedAllowedOptions, PhpClassicAdmin, PhpClassicEnvironment,
    PhpShellHelpers,
};
use speedyspec_admin_shell::{
    NOTICES, SCREEN_ASSETS, SCREENS_POST, SCREENS_RENDER, ScreenExitAnswer, SettingsError,
    ShellHelpers, ShellPorts, shell_operations,
};
use speedyspec_container::Container;
use speedyspec_hooks::Value;
use speedyspec_hooks_memory::MemoryHooks;
use speedyspec_php::{BootOptions, NativeArea, Php};
use speedyspec_wp_hooks_memory::MemoryHookStore;
use speedyspec_wp_hooks_php::WpHooksArea;
use speedyspec_wp_screen_contracts::{ScreenInfo, Screens};
use speedyspec_wp_scripts_contracts::{Dependencies, Dependency, DependencyKind};
use speedyspec_wp_settings::{RestRegistrations, WpAllowedOptions, WpSettingsErrors};
use speedyspec_wp_settings_contracts::{AllowedOptions, SettingsErrors};
use speedyspec_wp_settings_php::{PhpAllowedOptionsSite, PhpDeprecatedHook, PhpSettingsState};

/// The WordPress functions the environment calls, as small stand-ins.
const WORDPRESS: &str = r#"
function __($text, $domain = 'default') { return $text; }
function admin_url($path = '') { return apply_filters('admin_url', 'http://x.test/wp-admin/' . $path, $path, null, 'admin'); }
function network_admin_url($path = '') { return 'http://x.test/wp-admin/network/' . $path; }
function user_admin_url($path = '') { return 'http://x.test/wp-admin/user/' . $path; }
function site_url() { return 'http://x.test'; }
function home_url() { return 'http://x.test'; }
function wp_parse_url($url, $component = -1) { return parse_url($url, $component); }
function post_type_exists($post_type) { return in_array($post_type, ['post', 'page'], true); }
function taxonomy_exists($taxonomy) { return in_array($taxonomy, ['category'], true); }
function plugin_basename($file) { return trim($file, '/'); }
function wp_strip_all_tags($text) { return trim(strip_tags($text)); }
function add_query_arg($key, $value, $url) { return $url . (str_contains($url, '?') ? '&' : '?') . $key . '=' . $value; }
function _default_wp_die_handler($message, $title = '', $args = array()) { echo 'died: ' . $message; }
function wp_die($message = '', $title = '', $args = array()) {
    $handler = apply_filters('wp_die_handler', '_default_wp_die_handler');
    call_user_func($handler, $message, $title, $args);
    die();
}
function wp_redirect($location, $status = 302) {
    $location = apply_filters('wp_redirect', $location, $status);
    if (!$location) { return false; }
    $GLOBALS['redirected'] = $location;
    return true;
}
/* Everything the environment sets and puts back, as one comparable string. */
function test_state() {
    $globals = [];
    foreach (['title', 'parent_file', 'submenu_file', 'current_screen', 'typenow', 'taxnow', 'pagenow', 'hook_suffix', 'plugin_page', 'page_hook', 'action', 'wp_settings_errors'] as $name) {
        $globals[$name] = $GLOBALS[$name] ?? '#unset';
    }
    $server = [];
    foreach (['REQUEST_METHOD', 'REQUEST_URI', 'PHP_SELF'] as $key) {
        $server[$key] = array_key_exists($key, $_SERVER) ? $_SERVER[$key] : '#unset';
    }
    return serialize([$globals, $_GET, $_POST, $_REQUEST, $server, ob_get_level(), has_filter('wp_die_handler'), has_filter('wp_redirect')]);
}
/* The request as a plugin's screen sees it before the admin enters one. */
function test_request() {
    foreach (['title' => 'Old', 'parent_file' => 'old.php', 'submenu_file' => 'old-sub.php', 'current_screen' => 'old-screen', 'typenow' => 'old', 'taxnow' => 'old-tax', 'pagenow' => 'rest.php', 'hook_suffix' => 'rest', 'plugin_page' => 'old-page'] as $name => $value) {
        $GLOBALS[$name] = $value;
    }
    $_GET = ['rest_route' => '/ss-admin-api/v1/router', '_locale' => 'user'];
    $_POST = ['posted' => 'yes'];
    $_REQUEST = $_GET + $_POST;
    $_SERVER['REQUEST_METHOD'] = 'PUT';
    $_SERVER['REQUEST_URI'] = '/wp-json/ss-admin-api/v1/router';
    unset($_SERVER['PHP_SELF']);
}
"#;

/// The current screen: `set_current` fires `current_screen` in PHP and fails when a callback does.
#[derive(Default)]
struct FakeScreens {
    current: RefCell<Option<ScreenInfo>>,
    restored: Cell<u32>,
    /// `$typenow` as set_current found it (admin.php sets it before set_current_screen()).
    typenow_seen: RefCell<Option<Value>>,
    /// Whether `restore` sets `$current_screen` and `$typenow` as an adapter over PHP might.
    restore_writes_globals: Cell<bool>,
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
        *self.typenow_seen.borrow_mut() = speedyspec_php::global("typenow");
        // As set_current_screen(): `$typenow` is the screen's post type.
        speedyspec_php::set_global("typenow", &Value::Str(String::new()))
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
        self.restored.set(self.restored.get() + 1);
        if self.restore_writes_globals.get() {
            let _ = speedyspec_php::set_global("current_screen", &Value::Null);
            let _ = speedyspec_php::set_global("typenow", &Value::Str("restored".into()));
        }
        *self.current.borrow_mut() = previous;
    }

    fn id_for_hook(&self, hook_suffix: &str) -> String {
        hook_suffix.to_owned()
    }
}

/// A script registry whose queue the test changes.
struct FakeScripts {
    kind: DependencyKind,
    queue: RefCell<Vec<String>>,
    registered: Vec<Dependency>,
}

fn dependency(handle: &str, src: &str, deps: &[&str]) -> Dependency {
    Dependency {
        handle: handle.into(),
        src: src.into(),
        deps: deps.iter().map(|d| (*d).to_owned()).collect(),
        ver: Some("1".into()),
        media: String::new(),
        data: String::new(),
        before: Vec::new(),
        after: Vec::new(),
        translations_path: String::new(),
        conditional: String::new(),
        rtl_src: None,
        rtl_replace: false,
    }
}

thread_local! {
    /// Registry reads made while an exit was ending the script (an adapter over PHP would call into PHP there).
    static READS_AFTER_EXIT: Cell<u32> = const { Cell::new(0) };
}

/// Counts a read made while an `exit` is ending the script: PHP refuses to run then.
fn note_read() {
    if speedyspec_php::call(&Value::Str("ob_get_level".into()), &[]).is_err() {
        READS_AFTER_EXIT.with(|r| r.set(r.get() + 1));
    }
}

impl Dependencies for FakeScripts {
    fn kind(&self) -> DependencyKind {
        self.kind
    }

    fn queue(&self) -> Vec<String> {
        note_read();
        self.queue.borrow().clone()
    }

    fn registered(&self, handle: &str) -> Option<Dependency> {
        note_read();
        self.registered.iter().find(|d| d.handle == handle).cloned()
    }

    fn load_order(&self, handles: &[String]) -> Vec<String> {
        let mut order: Vec<String> = Vec::new();
        fn visit(this: &FakeScripts, handle: &str, order: &mut Vec<String>) {
            if order.iter().any(|h| h == handle) {
                return;
            }
            if let Some(dep) = this.registered(handle) {
                for d in &dep.deps {
                    visit(this, d, order);
                }
            }
            order.push(handle.to_owned());
        }
        for handle in handles {
            visit(self, handle, &mut order);
        }
        order
    }

    fn base_url(&self) -> String {
        "http://x.test".into()
    }

    fn content_url(&self) -> String {
        "http://x.test/wp-content".into()
    }

    fn translations(&self, _handle: &str) -> Option<String> {
        None
    }
}

struct Env {
    screens: Rc<FakeScreens>,
    scripts: Rc<FakeScripts>,
    styles: Rc<FakeScripts>,
    classic: PhpClassicEnvironment,
    pages: Rc<dyn PageRegistry>,
    helpers: Rc<PhpShellHelpers>,
    settings_allowed: Rc<dyn AllowedOptions>,
    settings_errors: Rc<dyn SettingsErrors>,
}

fn run(php: &Php, code: &str) -> Result<Value, String> {
    php.eval("case", code).map_err(|e| e.to_string())
}

fn state(php: &Php) -> Result<Value, String> {
    run(php, "return test_state();")
}

fn expect_php(php: &Php, code: &str, want: Value) -> Result<(), String> {
    let got = run(php, code)?;
    if got == want {
        Ok(())
    } else {
        Err(format!("{code}\n  got  {got:?}\n  want {want:?}"))
    }
}

fn check(ok: bool, why: impl FnOnce() -> String) -> Result<(), String> {
    if ok { Ok(()) } else { Err(why()) }
}

/// A fresh request with the stand-ins, and the request a plugin screen sees before one is entered.
fn reset(php: &Php) -> Result<(), String> {
    php.restart_request().map_err(|e| e.to_string())?;
    run(php, WORDPRESS)?;
    run(php, "test_request();")?;
    Ok(())
}

fn entry(screen_id: &str, query: &[(&str, &str)]) -> ScreenEntry {
    ScreenEntry {
        screen_id: screen_id.into(),
        query: query
            .iter()
            .map(|(k, v)| ((*k).to_owned(), (*v).to_owned()))
            .collect(),
        pagenow: None,
        hook_suffix: None,
        plugin_page: None,
        title: None,
        parent_file: None,
        submenu_file: None,
        typenow: None,
        page_hook: None,
    }
}

fn acme() -> ScreenEntry {
    ScreenEntry {
        title: Some("Acme".into()),
        parent_file: Some("options-general.php".into()),
        submenu_file: Some("acme".into()),
        typenow: Some("post".into()),
        ..entry("settings_page_acme", &[("page", "acme")])
    }
}

/// Runs `hook` with one callback (`body` is PHP) inside the acme screen; what `do_action` gave, and checks that the
/// state is back as it was afterwards.
fn run_in_screen(php: &Php, env: &Env, body: &str) -> Result<Result<String, Interrupted>, String> {
    reset(php)?;
    run(
        php,
        &format!("add_action('acme_hook', function () {{ {body} }});"),
    )?;
    let before = state(php)?;
    let result = {
        let scope = env
            .classic
            .enter_screen(&acme(), None)
            .map_err(|e| e.to_string())?;
        scope.do_action("acme_hook", &[])
    };
    let after = state(php)?;
    check(before == after, || {
        format!("state not restored after {body}\n  before {before:?}\n  after  {after:?}")
    })?;
    check(env.screens.current.borrow().is_none(), || {
        "previous screen not restored".into()
    })?;
    Ok(result)
}

type Case = fn(&Php, &Env) -> Result<(), String>;

const CASES: &[(&str, Case)] = &[
    ("enter_and_restore_globals", case_enter_and_restore),
    ("restore_after_wp_die", case_restore_after_wp_die),
    ("restore_after_exit", case_restore_after_exit),
    ("restore_after_exception", case_restore_after_exception),
    ("redirect_is_interrupted", case_redirect_is_interrupted),
    ("ob_level_restored", case_ob_level_restored),
    (
        "current_screen_failure_restores",
        case_current_screen_failure,
    ),
    ("capture_action_per_callback", case_capture_action),
    ("capture_assets_queue_diff", case_capture_assets),
    ("form_post_slashed", case_form_post_slashed),
    ("screen_unbound_is_unavailable", case_screen_unbound),
    ("die_outside_a_screen_dies", case_die_outside_screen),
    ("capture_assets_styles_rtl_and_conditional", case_styles),
    ("snapshot_wins_over_screen_restore", case_snapshot_wins),
    (
        "screen_hook_output_discarded_failure_alone",
        case_screen_hook_captured,
    ),
    ("shell_helpers_assets_and_globals", case_shell_helpers),
    ("plugin_screen_as_admin_php", case_plugin_screen),
    ("plugin_screen_page_with_a_slash", case_plugin_screen_slash),
    ("plugin_screen_under_settings", case_plugin_screen_settings),
    (
        "plugin_screen_die_redirect_throw_restore",
        case_plugin_screen_interrupted,
    ),
    (
        "plugin_screen_forbidden_and_registered",
        case_plugin_screen_refused,
    ),
    (
        "options_post_saves_a_registered_setting",
        case_options_post_saves,
    ),
    (
        "options_post_forged_nonce_refused",
        case_options_post_forged_nonce,
    ),
    (
        "options_post_allowed_options_filter_dies",
        case_options_post_allowed_options_dies,
    ),
    (
        "options_post_allowed_options_filter_throws",
        case_options_post_allowed_options_throws,
    ),
    (
        "admin_post_runs_without_a_screen",
        case_admin_post_without_screen,
    ),
    (
        "admin_post_accepted_under_an_admin_base",
        case_admin_post_under_admin_base,
    ),
    (
        "posts_with_nonces_unbound_run_nothing",
        case_posts_nonces_unbound,
    ),
    ("shell_helpers_settings_api", case_settings_helpers),
    (
        "screen_unbound_runs_no_admin_init",
        case_screen_unbound_no_admin_init,
    ),
    // These serve web requests: no request is open afterwards, so they run last.
    (
        "exit_under_native_callback_answers_json",
        case_exit_under_native,
    ),
    (
        "exit_in_captured_action_keeps_one_part",
        case_exit_in_captured_action,
    ),
    ("data_callback_exit_answers_json", case_data_callback_exit),
    (
        "screen_hook_exit_answers_the_routes_shape",
        case_screen_hook_exit,
    ),
    (
        "notice_exit_answers_the_routes_shape",
        case_notice_exit_route_answer,
    ),
    (
        "real_notices_route_exit_answers_its_shape",
        case_real_notices_exit,
    ),
    (
        "real_screen_assets_route_exit_answers_its_shape",
        case_real_screen_assets_exit,
    ),
    (
        "real_routes_current_screen_exit_answer_their_shape",
        case_real_routes_current_screen_exit,
    ),
    (
        "plugin_screen_exit_answers_its_parts",
        case_plugin_screen_exit,
    ),
    (
        "plugin_screen_assets_root_relative_on_the_site_origin",
        case_plugin_screen_admin_origin,
    ),
];

/// The acme page's `screen_setup`, as registered.
fn screen_setup(env: &Env) -> Result<Rc<dyn speedyspec_admin_contracts::ScreenCallback>, String> {
    env.pages
        .get(&AdminPath::new("admin.php?page=acme").map_err(|e| e.to_string())?)
        .and_then(|page| page.screen_setup)
        .ok_or_else(|| "no screen_setup".to_owned())
}

/// A page's screen hook runs inside the scope with the screen's ID and query; what it prints is discarded, and one
/// that throws or dies fails alone, everything put back.
fn case_screen_hook_captured(php: &Php, env: &Env) -> Result<(), String> {
    for (body, fails) in [
        (
            "$GLOBALS['seen'] = [$id, $query, $GLOBALS['pagenow'] ?? null]; echo 'discarded';",
            false,
        ),
        (
            "echo 'half'; ob_start(); throw new RuntimeException('x');",
            true,
        ),
        ("wp_die('nope');", true),
    ] {
        reset(php)?;
        run(
            php,
            &format!(
                "unregister_admin_page('admin.php?page=acme');
                 register_admin_page('admin.php?page=acme', ['title' => 'Acme', 'capability' => 'read', 'component' => 'acme/main', 'module' => 'm.js', 'screen_setup' => function ($id, $query) {{ {body} }}]);"
            ),
        )?;
        let hook = screen_setup(env)?;
        let before = state(php)?;
        let (result, printed) = {
            let scope = env
                .classic
                .enter_screen(&acme(), None)
                .map_err(|e| e.to_string())?;
            let level = run(php, "ob_start(); return ob_get_level();")?;
            let result = hook.call("settings_page_acme", &acme().query);
            let printed = run(php, "return ob_get_level() . ':' . ob_get_clean();")?;
            drop(scope);
            (result, (level, printed))
        };
        check(result.is_err() == fails, || format!("{body}: {result:?}"))?;
        check(
            matches!(&printed, (Value::Int(l), Value::Str(p)) if *p == format!("{l}:")),
            || format!("{body}: printed {printed:?}"),
        )?;
        let after = state(php)?;
        check(before == after, || format!("{body}: state not restored"))?;
        if !fails {
            expect_php(
                php,
                "return serialize($GLOBALS['seen']);",
                Value::Str(
                    r#"a:3:{i:0;s:18:"settings_page_acme";i:1;a:1:{s:4:"page";s:4:"acme";}i:2;s:9:"admin.php";}"#
                        .into(),
                ),
            )?;
        }
    }
    Ok(())
}

/// The helpers the notices and screen assets routes read assets, the locale's number format and globals through.
fn case_shell_helpers(php: &Php, env: &Env) -> Result<(), String> {
    reset(php)?;
    let assets = env
        .helpers
        .captured_assets(DependencyKind::Scripts, &["inside".to_owned()]);
    let listed: Vec<(&str, &str)> = assets
        .iter()
        .map(|a| (a.handle.as_str(), a.src.as_str()))
        .collect();
    check(
        listed
            == [
                // No admin base: the admin is the site's own `/wp-admin/` (Ruling R5, Jacob 2026-12-10).
                ("dep", "/wp-includes/dep.js?ver=1"),
                ("inside", "https://cdn.test/inside.js?ver=1"),
            ],
        || format!("{assets:?}"),
    )?;
    check(env.helpers.ajax_url() == "/wp-admin/admin-ajax.php", || {
        env.helpers.ajax_url()
    })?;
    run(
        php,
        "$GLOBALS['wp_locale'] = (object) ['number_format' => ['thousands_sep' => '.', 'decimal_point' => ',']];",
    )?;
    check(
        env.helpers.number_format() == (".".into(), ",".into()),
        || format!("{:?}", env.helpers.number_format()),
    )?;
    run(
        php,
        "$GLOBALS['wp_meta_boxes'] = ['kept']; unset($GLOBALS['wp_dashboard_control_callbacks']);",
    )?;
    let restore = env
        .helpers
        .snapshot_globals(&["wp_meta_boxes", "wp_dashboard_control_callbacks"]);
    run(
        php,
        "$GLOBALS['wp_meta_boxes'] = ['changed']; $GLOBALS['wp_dashboard_control_callbacks'] = ['added'];",
    )?;
    restore();
    expect_php(
        php,
        "return serialize([$GLOBALS['wp_meta_boxes'], isset($GLOBALS['wp_dashboard_control_callbacks'])]);",
        Value::Str(r#"a:2:{i:0;a:1:{i:0;s:4:"kept";}i:1;b:0;}"#.into()),
    )?;
    // A loader filter that dies: the helper's failure, for the route to answer.
    run(
        php,
        "add_filter('script_loader_src', function () { wp_die('no scripts'); });",
    )?;
    env.helpers
        .captured_assets(DependencyKind::Scripts, &["dep".to_owned()]);
    check(
        matches!(
            env.helpers.take_failure(),
            Some(speedyspec_admin_shell::ShellFailure::Died { ref message, .. }) if message == "no scripts"
        ),
        || "the die is the helper's failure".into(),
    )
}

/// A screen hook that exits under the native callback: the route's answer, not the hook's output.
fn case_screen_hook_exit(php: &Php, _env: &Env) -> Result<(), String> {
    json_answer(
        serve(
            php,
            "register_admin_page('admin.php?page=acme', ['title' => 'Acme', 'capability' => 'read', 'component' => 'acme/main', 'module' => 'm.js', 'screen_setup' => function () { echo '<html>bye</html>'; exit; }]);
             test_screen_hook();
             echo 'unreached';",
        )?,
        r#"{"route":"shape"}"#,
    )
}

/// A notice callback that exits while a route set its answer: the route's answer, not the environment's.
fn case_notice_exit_route_answer(php: &Php, _env: &Env) -> Result<(), String> {
    json_answer(
        serve(
            php,
            "add_action('acme_notices', function () { echo 'a'; exit; });
             test_route_notices();
             echo 'unreached';",
        )?,
        r#"{"route":"shape"}"#,
    )
}

/// The real notices route, a notice callback exiting under the native callback: the answer is the route's shape with
/// the notices captured before the exit, and no registry is read once the exit is ending the script.
fn case_real_notices_exit(php: &Php, _env: &Env) -> Result<(), String> {
    READS_AFTER_EXIT.with(|r| r.set(0));
    json_answer(
        serve(
            php,
            &format!(
                "register_admin_page('admin.php?page=acme', ['title' => 'Acme', 'capability' => 'read', 'component' => 'acme/main', 'module' => 'm.js']);
                 add_action('admin_notices', function () {{ echo '<p>first</p>'; }});
                 add_action('admin_notices', function () {{ echo '<html>bye</html>'; exit; }});
                 add_action('all_admin_notices', function () {{ echo '<p>never</p>'; }});
                 test_real_route('{NOTICES}');
                 echo 'unreached';"
            ),
        )?,
        r#"{"notices":[{"html":"<p>first<\/p>","error":false},{"html":"","error":true}],"assets":{"scripts":[],"styles":[],"ajaxurl":"\/wp-admin\/admin-ajax.php","baseline":[]}}"#,
    )?;
    let reads = READS_AFTER_EXIT.with(Cell::get);
    check(reads == 0, || {
        format!("{reads} registry reads after the exit")
    })
}

/// The real screen assets route, an `admin_enqueue_scripts` callback exiting: the route's shape, nothing read after.
fn case_real_screen_assets_exit(php: &Php, _env: &Env) -> Result<(), String> {
    READS_AFTER_EXIT.with(|r| r.set(0));
    json_answer(
        serve(
            php,
            &format!(
                "register_admin_page('admin.php?page=acme', ['title' => 'Acme', 'capability' => 'read', 'component' => 'acme/main', 'module' => 'm.js', 'screen_render' => function () {{ echo 'never'; }}]);
                 add_action('admin_enqueue_scripts', function () {{ echo '<html>bye</html>'; exit; }});
                 test_real_route('{SCREEN_ASSETS}');
                 echo 'unreached';"
            ),
        )?,
        r#"{"scripts":[],"styles":[],"ajaxurl":"\/wp-admin\/admin-ajax.php","globals":null,"baseline":[],"pluginScripts":false}"#,
    )?;
    let reads = READS_AFTER_EXIT.with(Cell::get);
    check(reads == 0, || {
        format!("{reads} registry reads after the exit")
    })
}

/// A `current_screen` callback that exits while either real route enters the page's screen: the route's exit answer
/// (with the baseline, built by the shutdown function), and no registry read while the script was ending.
fn case_real_routes_current_screen_exit(php: &Php, _env: &Env) -> Result<(), String> {
    let ajax = r#""ajaxurl":"\/wp-admin\/admin-ajax.php""#;
    for (route, want) in [
        (
            NOTICES,
            format!(
                r#"{{"notices":[],"assets":{{"scripts":[],"styles":[],{ajax},"baseline":[]}}}}"#
            ),
        ),
        (
            SCREEN_ASSETS,
            format!(
                r#"{{"scripts":[],"styles":[],{ajax},"globals":null,"baseline":[],"pluginScripts":false}}"#
            ),
        ),
    ] {
        READS_AFTER_EXIT.with(|r| r.set(0));
        json_answer(
            serve(
                php,
                &format!(
                    "register_admin_page('admin.php?page=acme', ['title' => 'Acme', 'capability' => 'read', 'component' => 'acme/main', 'module' => 'm.js']);
                     add_action('current_screen', function () {{ echo '<html>bye</html>'; exit; }});
                     add_action('admin_notices', function () {{ echo 'never'; }});
                     test_real_route('{route}');
                     echo 'unreached';"
                ),
            )?,
            &want,
        )
        .map_err(|why| format!("{route}: {why}"))?;
        let reads = READS_AFTER_EXIT.with(Cell::get);
        check(reads == 0, || {
            format!("{route}: {reads} registry reads after the exit")
        })?;
    }
    Ok(())
}

fn case_enter_and_restore(php: &Php, env: &Env) -> Result<(), String> {
    reset(php)?;
    let before = state(php)?;
    {
        let scope = env
            .classic
            .enter_screen(&acme(), None)
            .map_err(|e| e.to_string())?;
        expect_php(
            php,
            "return serialize([$GLOBALS['pagenow'], $GLOBALS['hook_suffix'], $GLOBALS['plugin_page'], $GLOBALS['title'], $GLOBALS['parent_file'], $GLOBALS['submenu_file'], $GLOBALS['typenow'], $GLOBALS['current_screen']]);",
            Value::Str(
                r#"a:8:{i:0;s:9:"admin.php";i:1;s:18:"settings_page_acme";i:2;s:4:"acme";i:3;s:4:"Acme";i:4;s:19:"options-general.php";i:5;s:4:"acme";i:6;s:0:"";i:7;s:25:"screen:settings_page_acme";}"#
                    .into(),
            ),
        )?;
        expect_php(
            php,
            "return serialize([$_GET, $_POST, $_REQUEST, $_SERVER['REQUEST_METHOD'], $_SERVER['REQUEST_URI'], $_SERVER['PHP_SELF']]);",
            Value::Str(
                r#"a:6:{i:0;a:2:{s:4:"page";s:4:"acme";s:7:"_locale";s:4:"user";}i:1;a:0:{}i:2;a:2:{s:4:"page";s:4:"acme";s:7:"_locale";s:4:"user";}i:3;s:3:"GET";i:4;s:29:"/wp-admin/admin.php?page=acme";i:5;s:19:"/wp-admin/admin.php";}"#
                    .into(),
            ),
        )?;
        check(env.screens.current.borrow().is_some(), || {
            "no current screen".into()
        })?;
        // The entry's `$typenow` is set before the screen, which then sets its own (as admin.php and
        // set_current_screen() do).
        check(
            *env.screens.typenow_seen.borrow() == Some(Value::Str("post".into())),
            || format!("typenow seen {:?}", env.screens.typenow_seen.borrow()),
        )?;
        let _ = scope;
    }
    let after = state(php)?;
    check(before == after, || {
        format!("before {before:?}\n after {after:?}")
    })?;
    // Unset globals come back unset to isset().
    reset(php)?;
    run(php, "unset($GLOBALS['title']);")?;
    drop(
        env.classic
            .enter_screen(&acme(), None)
            .map_err(|e| e.to_string())?,
    );
    expect_php(php, "return isset($GLOBALS['title']);", Value::Bool(false))
}

fn case_restore_after_wp_die(php: &Php, env: &Env) -> Result<(), String> {
    let result = run_in_screen(
        php,
        env,
        "echo 'before'; wp_die('Nope <b>x</b>', '', ['response' => 403]);",
    )?;
    check(
        result
            == Err(Interrupted::Died {
                message: "Nope <b>x</b>".into(),
                status: 403,
            }),
        || format!("{result:?}"),
    )?;
    expect_php(
        php,
        "return has_filter('wp_die_handler');",
        Value::Bool(false),
    )
}

fn case_restore_after_exit(php: &Php, env: &Env) -> Result<(), String> {
    let result = run_in_screen(php, env, "echo 'leaving'; exit;")?;
    check(result == Err(Interrupted::Exited), || format!("{result:?}"))
}

fn case_restore_after_exception(php: &Php, env: &Env) -> Result<(), String> {
    let result = run_in_screen(
        php,
        env,
        "$_GET['changed'] = 1; $GLOBALS['title'] = 'Changed'; throw new RuntimeException('secret detail');",
    )?;
    check(
        result
            == Err(Interrupted::Died {
                message: String::new(),
                status: 500,
            }),
        || format!("{result:?}"),
    )
}

fn case_redirect_is_interrupted(php: &Php, env: &Env) -> Result<(), String> {
    let result = run_in_screen(
        php,
        env,
        "wp_redirect('http://x.test/wp-admin/welcome.php'); exit;",
    )?;
    check(
        result
            == Err(Interrupted::Redirect {
                location: "http://x.test/wp-admin/welcome.php".into(),
                status: 302,
            }),
        || format!("{result:?}"),
    )?;
    expect_php(
        php,
        "return isset($GLOBALS['redirected']);",
        Value::Bool(false),
    )?;
    // Outside a screen, wp_redirect() is left alone.
    expect_php(
        php,
        "return wp_redirect('http://x.test/a') && 'http://x.test/a' === $GLOBALS['redirected'];",
        Value::Bool(true),
    )
}

fn case_ob_level_restored(php: &Php, env: &Env) -> Result<(), String> {
    let result = run_in_screen(php, env, "ob_start(); ob_start(); echo 'x';")?;
    check(result == Ok("x".into()), || format!("{result:?}"))?;
    let result = run_in_screen(php, env, "ob_start(); ob_start(); echo 'x'; wp_die('no');")?;
    check(matches!(result, Err(Interrupted::Died { .. })), || {
        format!("{result:?}")
    })?;
    // Buffers a screen opens and leaves open are closed when it is left.
    reset(php)?;
    let before = state(php)?;
    {
        let scope = env
            .classic
            .enter_screen(&acme(), None)
            .map_err(|e| e.to_string())?;
        run(php, "ob_start(); ob_start(); echo 'leak';")?;
        let _ = scope;
    }
    let after = state(php)?;
    check(before == after, || {
        format!("before {before:?}\n after {after:?}")
    })
}

fn case_current_screen_failure(php: &Php, env: &Env) -> Result<(), String> {
    reset(php)?;
    run(
        php,
        "add_action('current_screen', function () { echo 'noise'; throw new RuntimeException('boom'); });",
    )?;
    let before = state(php)?;
    let result = env.classic.enter_screen(&acme(), None).map(|_| ());
    check(
        result
            == Err(AdminError::Handler {
                code: "ss_admin_screen_failed".into(),
                message: "A current_screen callback failed.".into(),
                status: 500,
            }),
        || format!("{result:?}"),
    )?;
    let after = state(php)?;
    check(before == after, || {
        format!("before {before:?}\n after {after:?}")
    })
}

fn case_capture_action(php: &Php, env: &Env) -> Result<(), String> {
    reset(php)?;
    run(
        php,
        "add_action('acme_notices', function () { echo 'a'; });
         function acme_skipped_notice() { echo 'skipped'; $GLOBALS['skipped_ran'] = true; }
         add_action('acme_notices', 'acme_skipped_notice');
         add_action('acme_notices', function () { echo 'half'; throw new RuntimeException('x'); });",
    )?;
    let captured = {
        let scope = env
            .classic
            .enter_screen(&acme(), None)
            .map_err(|e| e.to_string())?;
        // As _wp_admin_capture_action()'s $skip: a skipped callback does not run.
        scope.capture_action("acme_notices", &[], &["acme_skipped_notice"])
    };
    let want = vec![
        CapturedOutput {
            html: "a".into(),
            error: false,
        },
        CapturedOutput {
            html: String::new(),
            error: true,
        },
    ];
    check(captured == want, || format!("{captured:?}"))?;
    expect_php(php, "return did_action('acme_notices');", Value::Int(1))?;
    expect_php(
        php,
        "return isset($GLOBALS['skipped_ran']);",
        Value::Bool(false),
    )?;
    expect_php(php, "return ob_get_level();", Value::Int(0))
}

fn case_capture_assets(php: &Php, env: &Env) -> Result<(), String> {
    reset(php)?;
    *env.scripts.queue.borrow_mut() = vec!["before".into()];
    // Ruling R5: absolute when the admin is served from another origin.
    let elsewhere = env
        .classic
        .clone()
        .with_admin_origin(Some("https://admin.test".into()));
    let assets = {
        let scope = elsewhere
            .enter_screen(&acme(), None)
            .map_err(|e| e.to_string())?;
        let scripts = env.scripts.clone();
        scope.capture_assets(&mut || scripts.queue.borrow_mut().push("inside".into()))
    };
    let handles: Vec<(&str, &str, bool)> = assets
        .scripts
        .iter()
        .map(|a| (a.handle.as_str(), a.src.as_str(), a.same_origin))
        .collect();
    check(
        handles
            == [
                ("dep", "http://x.test/wp-includes/dep.js?ver=1", true),
                ("inside", "https://cdn.test/inside.js?ver=1", false),
            ],
        || format!("{assets:?}"),
    )?;
    check(
        assets.styles.is_empty() && assets.ajaxurl == "http://x.test/wp-admin/admin-ajax.php",
        || format!("{assets:?}"),
    )?;
    // Ruling R5: root-relative when the admin is served from the site's origin, and with no admin base (the site's
    // own `/wp-admin/`, Jacob 2026-12-10).
    for admin_origin in [Some("http://x.test".to_owned()), None] {
        reset(php)?;
        *env.scripts.queue.borrow_mut() = Vec::new();
        let same = env.classic.clone().with_admin_origin(admin_origin.clone());
        let assets = {
            let scope = same
                .enter_screen(&acme(), None)
                .map_err(|e| e.to_string())?;
            let scripts = env.scripts.clone();
            scope.capture_assets(&mut || scripts.queue.borrow_mut().push("inside".into()))
        };
        let srcs: Vec<&str> = assets.scripts.iter().map(|a| a.src.as_str()).collect();
        check(
            srcs == [
                "/wp-includes/dep.js?ver=1",
                "https://cdn.test/inside.js?ver=1",
            ] && assets.ajaxurl == "/wp-admin/admin-ajax.php",
            || format!("{admin_origin:?}: {assets:?}"),
        )?;
    }
    Ok(())
}

fn case_form_post_slashed(php: &Php, env: &Env) -> Result<(), String> {
    reset(php)?;
    let before = state(php)?;
    let form = FormPost {
        fields: vec![
            ("name".into(), "O'Brien".into()),
            ("list[]".into(), "a\\b".into()),
        ],
        query: BTreeMap::from([("action".to_owned(), "save".to_owned())]),
    };
    {
        let scope = env
            .classic
            .enter_screen(&acme(), Some(&form))
            .map_err(|e| e.to_string())?;
        expect_php(
            php,
            "return serialize([$_POST, array_keys($_REQUEST), $_REQUEST['name'], $_SERVER['REQUEST_METHOD'], $_GET['action']]);",
            Value::Str(
                r#"a:5:{i:0;a:2:{s:4:"name";s:8:"O\'Brien";s:4:"list";a:1:{i:0;s:4:"a\\b";}}i:1;a:5:{i:0;s:6:"action";i:1;s:4:"page";i:2;s:7:"_locale";i:3;s:4:"name";i:4;s:4:"list";}i:2;s:8:"O\'Brien";i:3;s:4:"POST";i:4;s:4:"save";}"#
                    .into(),
            ),
        )?;
        let _ = scope;
    }
    let after = state(php)?;
    check(before == after, || {
        format!("before {before:?}\n after {after:?}")
    })
}

fn case_screen_unbound(_php: &Php, _env: &Env) -> Result<(), String> {
    let unbound = PhpClassicEnvironment::new(None, None, None);
    let result = unbound.enter_screen(&acme(), None).map(|_| ());
    check(
        result
            == Err(AdminError::Unavailable {
                area: "screen".into(),
            }),
        || format!("{result:?}"),
    )
}

/// After a screen is left, `wp_die()` uses WordPress's own handler again.
fn case_die_outside_screen(php: &Php, env: &Env) -> Result<(), String> {
    reset(php)?;
    drop(
        env.classic
            .enter_screen(&acme(), None)
            .map_err(|e| e.to_string())?,
    );
    expect_php(
        php,
        "return apply_filters('wp_die_handler', '_default_wp_die_handler');",
        Value::Str("_default_wp_die_handler".into()),
    )
}

fn case_styles(php: &Php, env: &Env) -> Result<(), String> {
    reset(php)?;
    let assets = {
        let scope = env
            .classic
            .enter_screen(&acme(), None)
            .map_err(|e| e.to_string())?;
        let styles = env.styles.clone();
        scope.capture_assets(&mut || {
            styles.queue.borrow_mut().extend([
                "follows".to_owned(),
                "replaced".to_owned(),
                "conditional".to_owned(),
            ])
        })
    };
    let got: Vec<(&str, &str, &str, &str)> = assets
        .styles
        .iter()
        .map(|a| {
            (
                a.handle.as_str(),
                a.src.as_str(),
                a.after.as_str(),
                a.media.as_str(),
            )
        })
        .collect();
    check(
        got == [
            ("follows", "/f.css?ver=1", "", "all"),
            ("follows-rtl", "/f-rtl.css", ".f{}", "all"),
            ("replaced", "/r-rtl.css", "", "print"),
        ],
        || format!("{assets:?}"),
    )
}

/// A `Screens` adapter whose restore writes PHP globals does not override the snapshot.
fn case_snapshot_wins(php: &Php, env: &Env) -> Result<(), String> {
    reset(php)?;
    let before = state(php)?;
    env.screens.restore_writes_globals.set(true);
    drop(
        env.classic
            .enter_screen(&acme(), None)
            .map_err(|e| e.to_string())?,
    );
    env.screens.restore_writes_globals.set(false);
    let after = state(php)?;
    check(before == after, || {
        format!("before {before:?}\n after {after:?}")
    })
}

/// A web request's answer, collected.
#[derive(Default)]
struct Collected {
    status: u16,
    headers: Vec<String>,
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
    fn send_headers(&mut self, status: u16, headers: &[String]) -> bool {
        self.status = status;
        self.headers = headers.to_vec();
        true
    }
    fn write(&mut self, data: &[u8]) -> bool {
        self.body.extend_from_slice(data);
        true
    }
}

/// Runs the admin's PHP-facing work from native functions, as the admin API's REST callback does.
struct ScreenRoute {
    classic: PhpClassicEnvironment,
    classic_admin: PhpClassicAdmin,
    pages: Rc<dyn PageRegistry>,
    helpers: Rc<PhpShellHelpers>,
    screens: Rc<FakeScreens>,
    scripts: Rc<FakeScripts>,
    styles: Rc<FakeScripts>,
    /// The settings area as production binds it: `speedyspec-wp-settings` over WordPress's globals and helpers.
    settings_allowed: Rc<dyn AllowedOptions>,
    settings_errors: Rc<dyn SettingsErrors>,
}

/// User 7 may `read`.
struct Reader;

impl speedyspec_operation_contracts::Identity for Reader {
    fn can(
        &self,
        user: Option<u64>,
        capability: &str,
        _: &[speedyspec_operation_contracts::Value],
    ) -> bool {
        user == Some(7) && capability == "read"
    }
}

/// The classic menu, built already.
struct NoMenu;

impl speedyspec_admin_contracts::MenuSource for NoMenu {
    fn entries(
        &self,
        _: Option<u64>,
    ) -> Result<Vec<speedyspec_admin_contracts::MenuEntry>, AdminError> {
        Ok(Vec::new())
    }
}

/// What the routes never reach here.
struct Unreached;

impl speedyspec_admin_shell::DatabaseHealth for Unreached {
    fn answers(&self) -> bool {
        true
    }
}

impl speedyspec_wp_i18n_contracts::TranslationFileReader for Unreached {
    fn read(
        &self,
        _: &std::path::Path,
    ) -> Result<
        speedyspec_wp_i18n_contracts::RawTranslations,
        speedyspec_wp_i18n_contracts::ReadError,
    > {
        unreachable!("no screen route reads translation files")
    }
}

impl ScreenRoute {
    /// The shell's ports over this harness: the real classic environment and shell helpers, the fake registries.
    fn ports(&self) -> ShellPorts {
        ShellPorts {
            identity: Rc::new(Reader),
            pages: self.pages.clone(),
            routes: Rc::new(speedyspec_admin::MemoryRouteRegistry::new()),
            menu: Rc::new(NoMenu),
            options: Rc::new(speedyspec_admin_php::PhpOptions),
            meta: Rc::new(speedyspec_admin_php::PhpMetadata),
            users: None,
            profiles: None,
            capabilities: None,
            user_sites: None,
            auth: None,
            tokens: None,
            changes: None,
            nonces: None,
            sites: None,
            settings_allowed: None,
            settings_errors: None,
            text_domains: None,
            translation_files: Rc::new(Unreached),
            screens: Some(self.screens.clone()),
            scripts: Some(self.scripts.clone()),
            styles: Some(self.styles.clone()),
            modules: None,
            classic: Rc::new(self.classic.clone()),
            classic_admin: Rc::new(self.classic_admin.clone()),
            cookies: Rc::new(speedyspec_admin_php::PhpResponseCookies),
            helpers: self.helpers.clone(),
            hooks: Rc::new(speedyspec_admin_php::PhpShellHooks),
            multisite: false,
            runtime_version: "0.0.0-test",
            database: Rc::new(Unreached),
            members: None,
            token_scopes: None,
            read_only: Rc::new(|| false),
        }
    }
}

/// User 7 may `read` and `manage_options`.
struct Manager;

impl speedyspec_operation_contracts::Identity for Manager {
    fn can(
        &self,
        user: Option<u64>,
        capability: &str,
        _: &[speedyspec_operation_contracts::Value],
    ) -> bool {
        user == Some(7) && ["read", "manage_options"].contains(&capability)
    }
}

/// The nonces area: a nonce is valid for its action when it is `nonce-{action}`.
struct HarnessNonces;

impl speedyspec_wp_users_contracts::Nonces for HarnessNonces {
    fn create(&self, action: &str) -> String {
        format!("nonce-{action}")
    }
    fn verify(&self, nonce: &str, action: &str) -> Option<u8> {
        (nonce == format!("nonce-{action}")).then_some(1)
    }
}

impl ScreenRoute {
    /// The ports a screen post runs over: a user who may manage options, the nonces area when `nonces`, the screen
    /// area when `screens` (without it, the classic environment has no `Screens`).
    fn post_ports(&self, nonces: bool, screens: bool) -> ShellPorts {
        let mut ports = self.ports();
        ports.identity = Rc::new(Manager);
        ports.nonces =
            nonces.then(|| Rc::new(HarnessNonces) as Rc<dyn speedyspec_wp_users_contracts::Nonces>);
        // As `AdminArea::shell_ports` binds it: guarded by the same helpers the ports answer failures from.
        ports.settings_allowed = Some(Rc::new(GuardedAllowedOptions {
            inner: self.settings_allowed.clone(),
            helpers: self.helpers.clone(),
        }));
        ports.settings_errors = Some(self.settings_errors.clone());
        if !screens {
            ports.screens = None;
            ports.classic = Rc::new(PhpClassicEnvironment::new(
                None,
                Some(self.scripts.clone()),
                Some(self.styles.clone()),
            ));
        }
        ports
    }
}

/// A route's answer as `{status, body}`.
fn answer_json(
    answer: Result<speedyspec_admin_contracts::AdminReply, AdminError>,
) -> serde_json::Value {
    match answer {
        Ok(reply) => serde_json::json!({ "status": reply.status, "body": to_json(&reply.body) }),
        Err(AdminError::Handler {
            code,
            message,
            status,
        }) => serde_json::json!({ "status": status, "body": { "code": code, "message": message } }),
        Err(AdminError::Unavailable { area }) => {
            serde_json::json!({ "status": 501, "body": { "area": area } })
        }
        Err(other) => serde_json::json!({ "status": 0, "body": other.to_string() }),
    }
}

/// The answer a shell route sets before it runs a screen's hooks.
fn route_answer() -> ScreenExitAnswer {
    Rc::new(|_| {
        (
            200,
            speedyspec_operation_contracts::Value::map([(
                "route",
                speedyspec_operation_contracts::Value::from("shape"),
            )]),
        )
    })
}

fn native_error(e: impl std::fmt::Display) -> speedyspec_php::native::NativeError {
    speedyspec_php::native::NativeError::throw("Error", e.to_string())
}

impl NativeArea for ScreenRoute {
    fn functions(&self) -> Vec<speedyspec_php::ext_php_rs::builders::FunctionBuilder<'static>> {
        let classic = self.classic.clone();
        let render = speedyspec_php::native::function("test_render_screen", move |_| {
            let scope = classic.enter_screen(&acme(), None).map_err(native_error)?;
            let head = scope.do_action("acme_head", &[]);
            let body = scope.call_page("acme_hook");
            Ok(Value::Str(format!("{head:?} {body:?}")))
        });
        let classic = self.classic.clone();
        let notices = speedyspec_php::native::function("test_render_notices", move |_| {
            let scope = classic.enter_screen(&acme(), None).map_err(native_error)?;
            let captured = scope.capture_action("acme_notices", &[], &[]);
            Ok(Value::Str(format!("{captured:?}")))
        });
        let pages = self.pages.clone();
        let data = speedyspec_php::native::function("test_page_data", move |_| {
            let page = pages
                .get(&AdminPath::new("admin.php?page=acme").map_err(native_error)?)
                .ok_or_else(|| native_error("not registered"))?;
            let PageData::Source(source) = page.data else {
                return Err(native_error("no data source"));
            };
            let call = AdminCall {
                route: RouteName::new("ss-admin-api/router").map_err(native_error)?,
                method: speedyspec_rest_contracts::RestMethod::Get,
                path_params: Default::default(),
                query: BTreeMap::from([(
                    "path".to_owned(),
                    speedyspec_operation_contracts::Value::from("admin.php?page=acme"),
                )]),
                body: speedyspec_operation_contracts::Value::Null,
                user: Some(1),
                headers: Default::default(),
                raw_body: Vec::new(),
            };
            let reply = source.data(&call).map_err(native_error)?;
            Ok(Value::Str(format!("{reply:?}")))
        });
        let (classic, pages, helpers) = (
            self.classic.clone(),
            self.pages.clone(),
            self.helpers.clone(),
        );
        let screen_hook = speedyspec_php::native::function("test_screen_hook", move |_| {
            let hook = pages
                .get(&AdminPath::new("admin.php?page=acme").map_err(native_error)?)
                .and_then(|page| page.screen_setup)
                .ok_or_else(|| native_error("no screen_setup"))?;
            helpers.set_screen_exit_answer(Some(route_answer()));
            let scope = classic.enter_screen(&acme(), None).map_err(native_error)?;
            let result = hook.call("settings_page_acme", &acme().query);
            drop(scope);
            helpers.set_screen_exit_answer(None);
            Ok(Value::Str(format!("{result:?}")))
        });
        let (classic, helpers) = (self.classic.clone(), self.helpers.clone());
        let route_notices = speedyspec_php::native::function("test_route_notices", move |_| {
            helpers.set_screen_exit_answer(Some(route_answer()));
            let scope = classic.enter_screen(&acme(), None).map_err(native_error)?;
            let captured = scope.capture_action("acme_notices", &[], &[]);
            drop(scope);
            helpers.set_screen_exit_answer(None);
            Ok(Value::Str(format!("{captured:?}")))
        });
        let route = Rc::new(ScreenRoute {
            classic: self.classic.clone(),
            classic_admin: self.classic_admin.clone(),
            pages: self.pages.clone(),
            helpers: self.helpers.clone(),
            screens: self.screens.clone(),
            scripts: self.scripts.clone(),
            styles: self.styles.clone(),
            settings_allowed: self.settings_allowed.clone(),
            settings_errors: self.settings_errors.clone(),
        });
        let real = speedyspec_php::native::function("test_real_route", move |args| {
            let name = args
                .first()
                .map(|v| match v {
                    Value::Str(s) => s.clone(),
                    _ => String::new(),
                })
                .unwrap_or_default();
            let ports = route.clone();
            let operation = shell_operations(Rc::new(move || ports.ports()))
                .into_iter()
                .find(|o| o.spec.name.as_str() == name)
                .ok_or_else(|| native_error("no such operation"))?;
            let call = AdminCall {
                route: RouteName::new(&name).map_err(native_error)?,
                method: speedyspec_rest_contracts::RestMethod::Get,
                path_params: Default::default(),
                query: BTreeMap::from([(
                    "path".to_owned(),
                    speedyspec_operation_contracts::Value::from("admin.php?page=acme"),
                )]),
                body: speedyspec_operation_contracts::Value::Null,
                user: Some(7),
                headers: Default::default(),
                raw_body: Vec::new(),
            };
            let reply = operation.handler.handle(&call).map_err(native_error)?;
            Ok(Value::Str(format!("{reply:?}")))
        });
        let route = Rc::new(ScreenRoute {
            classic: self.classic.clone(),
            classic_admin: self.classic_admin.clone(),
            pages: self.pages.clone(),
            helpers: self.helpers.clone(),
            screens: self.screens.clone(),
            scripts: self.scripts.clone(),
            styles: self.styles.clone(),
            settings_allowed: self.settings_allowed.clone(),
            settings_errors: self.settings_errors.clone(),
        });
        let screen_route = speedyspec_php::native::function("test_screen_route", move |args| {
            let text = |at: usize| {
                args.get(at)
                    .map(|v| match v {
                        Value::Str(s) => s.clone(),
                        _ => String::new(),
                    })
                    .unwrap_or_default()
            };
            let ports = route.clone();
            // A third argument `noscreens`: no screen area is bound.
            let unbound = text(2) == "noscreens";
            let operation = shell_operations(Rc::new(move || {
                if unbound {
                    ports.post_ports(false, false)
                } else {
                    ports.ports()
                }
            }))
            .into_iter()
            .find(|o| o.spec.name.as_str() == SCREENS_RENDER)
            .ok_or_else(|| native_error("no such operation"))?;
            let query = text(1)
                .split('&')
                .filter(|pair| !pair.is_empty())
                .map(|pair| {
                    let (k, v) = pair.split_once('=').unwrap_or((pair, ""));
                    (k.to_owned(), speedyspec_operation_contracts::Value::from(v))
                })
                .collect();
            let call = AdminCall {
                route: RouteName::new(SCREENS_RENDER).map_err(native_error)?,
                method: speedyspec_rest_contracts::RestMethod::Get,
                path_params: BTreeMap::from([(
                    "page".to_owned(),
                    speedyspec_operation_contracts::Value::from(text(0)),
                )]),
                query,
                body: speedyspec_operation_contracts::Value::Null,
                user: Some(7),
                headers: Default::default(),
                raw_body: Vec::new(),
            };
            let answer = match operation.handler.handle(&call) {
                Ok(reply) => {
                    serde_json::json!({ "status": reply.status, "body": to_json(&reply.body) })
                }
                Err(AdminError::Handler {
                    code,
                    message,
                    status,
                }) => {
                    serde_json::json!({ "status": status, "body": { "code": code, "message": message } })
                }
                Err(other) => serde_json::json!({ "status": 0, "body": other.to_string() }),
            };
            Ok(Value::Str(answer.to_string()))
        });
        let route = Rc::new(ScreenRoute {
            classic: self.classic.clone(),
            classic_admin: self.classic_admin.clone(),
            pages: self.pages.clone(),
            helpers: self.helpers.clone(),
            screens: self.screens.clone(),
            scripts: self.scripts.clone(),
            styles: self.styles.clone(),
            settings_allowed: self.settings_allowed.clone(),
            settings_errors: self.settings_errors.clone(),
        });
        let screen_post = speedyspec_php::native::function("test_screen_post", move |args| {
            let text = |at: usize| match args.get(at) {
                Some(Value::Str(s)) => s.clone(),
                _ => String::new(),
            };
            let user = match args.get(3) {
                Some(Value::Int(user)) if *user > 0 => Some(*user as u64),
                _ => None,
            };
            let flags = text(4);
            let (nonces, screens) = (flags.contains("nonces"), flags.contains("screens"));
            let ports = route.clone();
            let operation = shell_operations(Rc::new(move || ports.post_ports(nonces, screens)))
                .into_iter()
                .find(|o| o.spec.name.as_str() == SCREENS_POST)
                .ok_or_else(|| native_error("no such operation"))?;
            let call = AdminCall {
                route: RouteName::new(SCREENS_POST).map_err(native_error)?,
                method: speedyspec_rest_contracts::RestMethod::Post,
                path_params: BTreeMap::from([(
                    "page".to_owned(),
                    speedyspec_operation_contracts::Value::from(text(0)),
                )]),
                query: BTreeMap::from([(
                    "action_url".to_owned(),
                    speedyspec_operation_contracts::Value::from(text(1)),
                )]),
                body: speedyspec_operation_contracts::Value::Null,
                user,
                headers: Default::default(),
                raw_body: text(2).into_bytes(),
            };
            Ok(Value::Str(
                answer_json(operation.handler.handle(&call)).to_string(),
            ))
        });
        let scripts = self.scripts.clone();
        let enqueue = speedyspec_php::native::function("test_enqueue", move |args| {
            if let Some(Value::Str(handle)) = args.first() {
                scripts.queue.borrow_mut().push(handle.clone());
            }
            Ok(Value::Null)
        });
        vec![
            render,
            notices,
            data,
            screen_hook,
            route_notices,
            real,
            screen_route,
            screen_post,
            enqueue,
        ]
    }
}

/// Serves `code` (after the stand-ins) as a web request: the status, the headers and the body.
fn serve(php: &Php, code: &str) -> Result<(u16, Vec<String>, String), String> {
    serve_with(php, code, &[])
}

/// [`serve`] with more request parameters (`HTTP_*` headers).
fn serve_with(
    php: &Php,
    code: &str,
    extra: &[(&str, &str)],
) -> Result<(u16, Vec<String>, String), String> {
    let dir = std::env::temp_dir().join(format!("ss-admin-classic-{}", std::process::id()));
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let script = dir.join("index.php");
    std::fs::write(
        &script,
        format!("<?php\n{WORDPRESS}\ntest_request();\n{code}"),
    )
    .map_err(|e| e.to_string())?;
    let mut request = Collected {
        params: vec![
            ("SCRIPT_FILENAME".into(), script.display().to_string()),
            ("REQUEST_METHOD".into(), "GET".into()),
            (
                "REQUEST_URI".into(),
                "/wp-json/ss-admin-api/v1/router".into(),
            ),
        ]
        .into_iter()
        .chain(
            extra
                .iter()
                .map(|(k, v)| ((*k).to_owned(), (*v).to_owned())),
        )
        .collect(),
        ..Collected::default()
    };
    let served = php.serve(&mut request, &script);
    let _ = std::fs::remove_dir_all(&dir);
    served.result.map_err(|e| e.to_string())?;
    Ok((
        request.status,
        request.headers,
        String::from_utf8_lossy(&request.body).into_owned(),
    ))
}

/// The answer is `want`, as JSON with status 200.
fn json_answer(served: (u16, Vec<String>, String), want: &str) -> Result<(), String> {
    let (status, headers, body) = served;
    check(
        status == 200
            && headers
                .iter()
                .any(|h| h.starts_with("Content-Type: application/json"))
            && body == want,
        || format!("{status} {headers:?}\n{body}"),
    )
}

/// Under a native callback an `exit` cannot come back as `Interrupted`: the script ends, and the shutdown function
/// answers with the screen's JSON (the parts so far, the interrupted hook's partial output last), not its HTML.
fn case_exit_under_native(php: &Php, _env: &Env) -> Result<(), String> {
    json_answer(
        serve(
            php,
            "add_action('acme_head', function () { echo '<style>h</style>'; });
             add_action('acme_hook', function () { ob_start(); echo '<p>half</p>'; exit; });
             test_render_screen();
             echo 'unreached';",
        )?,
        r#"{"exited":true,"parts":[{"hook":"acme_head","html":"<style>h<\/style>"},{"hook":"acme_hook","html":"<p>half<\/p>"}]}"#,
    )
}

/// A callback of a captured action that exits: its hook is one part, the earlier callbacks' output then its own.
fn case_exit_in_captured_action(php: &Php, _env: &Env) -> Result<(), String> {
    json_answer(
        serve(
            php,
            "add_action('acme_notices', function () { echo 'a'; });
             add_action('acme_notices', function () { echo 'b'; exit; });
             test_render_notices();
             echo 'unreached';",
        )?,
        r#"{"exited":true,"parts":[{"hook":"acme_notices","html":"ab"}]}"#,
    )
}

/// A page's data callback that exits under the native callback answers as a failed data callback, `{}`, not with its
/// output.
fn case_data_callback_exit(php: &Php, _env: &Env) -> Result<(), String> {
    json_answer(
        serve(
            php,
            "register_admin_page('admin.php?page=acme', ['title' => 'Acme', 'capability' => 'read', 'component' => 'acme/main', 'module' => 'm.js', 'data_callback' => function ($request) { echo '<html>welcome</html>'; exit; }]);
             test_page_data();
             echo 'unreached';",
        )?,
        "{}",
    )
}

fn main() -> ExitCode {
    let container = Rc::new(Container::new());
    let screens = Rc::new(FakeScreens::default());
    let scripts = Rc::new(FakeScripts {
        kind: DependencyKind::Scripts,
        queue: RefCell::new(Vec::new()),
        registered: vec![
            dependency("before", "/wp-includes/before.js", &[]),
            dependency("dep", "/wp-includes/dep.js", &[]),
            dependency("inside", "https://cdn.test/inside.js", &["dep"]),
        ],
    });
    let style = |handle: &str, src: &str| Dependency {
        media: "all".into(),
        ver: None,
        ..dependency(handle, src, &[])
    };
    let styles = Rc::new(FakeScripts {
        kind: DependencyKind::Styles,
        queue: RefCell::new(Vec::new()),
        registered: vec![
            Dependency {
                ver: Some("1".into()),
                after: vec![".f{}".into()],
                rtl_src: Some("http://x.test/f-rtl.css".into()),
                ..style("follows", "/f.css")
            },
            Dependency {
                media: "print".into(),
                rtl_src: Some("http://x.test/r-rtl.css".into()),
                rtl_replace: true,
                ..style("replaced", "/r.css")
            },
            Dependency {
                conditional: "lt IE 9".into(),
                ..style("conditional", "/c.css")
            },
        ],
    });
    let bound_styles: Rc<dyn Dependencies> = styles.clone();
    container.singleton_port::<dyn Dependencies>(
        speedyspec_wp_scripts_contracts::keys::STYLES,
        move |_, _| Ok(bound_styles.clone()),
    );
    let bound_screens: Rc<dyn Screens> = screens.clone();
    container.singleton_port::<dyn Screens>(
        speedyspec_wp_screen_contracts::keys::SCREENS,
        move |_, _| Ok(bound_screens.clone()),
    );
    let bound_scripts: Rc<dyn Dependencies> = scripts.clone();
    container.singleton_port::<dyn Dependencies>(
        speedyspec_wp_scripts_contracts::keys::SCRIPTS,
        move |_, _| Ok(bound_scripts.clone()),
    );
    let hooks = WpHooksArea::new(container.clone(), Rc::new(MemoryHookStore::new()));
    // The settings ports as `speedyspec-wp-settings-php` builds them (its PHP functions are not declared here: the
    // harness keeps its own Settings API stand-ins, which share the same globals).
    let settings_state = Rc::new(PhpSettingsState);
    let settings_allowed: Rc<dyn AllowedOptions> = Rc::new(WpAllowedOptions {
        state: settings_state.clone(),
        hooks: hooks.api(),
        site: Rc::new(PhpAllowedOptionsSite),
        deprecated_hook: Rc::new(PhpDeprecatedHook { hooks: hooks.api() }),
        rest: Rc::new(RestRegistrations::default()),
    });
    let settings_errors: Rc<dyn SettingsErrors> = Rc::new(WpSettingsErrors {
        state: settings_state,
    });
    let admin = AdminArea::new(container.clone(), Rc::new(|_| Value::Null));
    let classic = PhpClassicEnvironment::from_container(&container);
    let pages = admin.pages();
    let classic_admin = admin.classic_admin();
    // The admin may be served from the site's own origin or from another (Ruling R5 cases).
    admin.set_hosting(
        AdminHosting::from_env(&[(
            "SPEEDYSPEC_ADMIN_ORIGINS".to_owned(),
            "http://x.test, https://admin.test".to_owned(),
        )])
        .expect("the allow list")
        .with_admin_base(),
    );
    let helpers = Rc::new(
        PhpShellHelpers::new(AdminHosting::from_env(&[]).expect("no allow list"))
            .with_dependencies(Some(scripts.clone()), Some(styles.clone())),
    );
    let areas: Vec<Rc<dyn NativeArea>> = vec![
        Rc::new(hooks),
        Rc::new(admin),
        Rc::new(ScreenRoute {
            classic: classic.clone(),
            classic_admin,
            pages: pages.clone(),
            helpers: helpers.clone(),
            screens: screens.clone(),
            scripts: scripts.clone(),
            styles: styles.clone(),
            settings_allowed: settings_allowed.clone(),
            settings_errors: settings_errors.clone(),
        }),
    ];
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
        scripts,
        styles,
        classic,
        pages,
        helpers,
        settings_allowed,
        settings_errors,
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

// ---- Plugin screens -------------------------------------------------------------------------------------------------

/// A plugin with a classic page (`add_menu_page()` on `admin_menu`, the menu then built), a signed-in user 7 who may
/// `manage_options`, the WordPress functions the screen run calls, and a callback on every hook `admin.php` fires that
/// notes it in `$GLOBALS['log']`.
const ACME_PLUGIN: &str = r#"
$GLOBALS['caps'] = ['read', 'manage_options'];
function current_user_can($cap) { return in_array($cap, $GLOBALS['caps'], true); }
function get_current_user_id() { return 7; }
function is_user_logged_in() { return true; }
function sanitize_title($title) { return strtolower(preg_replace('/[^A-Za-z0-9]+/', '-', strip_tags($title))); }
function wp_kses_post($html) { return preg_replace('#<script\b.*?</script>#s', '', $html); }
function get_post_types() { return ['post' => 'post', 'page' => 'page']; }
function wp_validate_redirect($location, $fallback = '') { return 'x.test' === parse_url($location, PHP_URL_HOST) ? $location : $fallback; }
function acme_render() {
    $GLOBALS['log'][] = 'toplevel_page_acme';
    echo '<h1>Acme</h1>', implode('|', [$_GET['tab'] ?? '', $GLOBALS['pagenow'], $GLOBALS['plugin_page'], $GLOBALS['hook_suffix'], $GLOBALS['page_hook'], $GLOBALS['title'], $GLOBALS['parent_file'], $GLOBALS['typenow'], $_SERVER['REQUEST_URI']]);
}
add_action('admin_menu', function () { add_menu_page('Acme', 'Acme', 'manage_options', 'acme', 'acme_render'); });
do_action('admin_menu', '');
$GLOBALS['log'] = [];
foreach (['current_screen', 'admin_init', 'load-toplevel_page_acme', 'admin_enqueue_scripts', 'admin_print_styles-toplevel_page_acme', 'admin_print_styles', 'admin_print_scripts-toplevel_page_acme', 'admin_print_scripts', 'admin_head-toplevel_page_acme', 'admin_head', 'admin_notices', 'all_admin_notices', 'admin_footer', 'admin_print_footer_scripts-toplevel_page_acme', 'admin_print_footer_scripts', 'admin_footer-toplevel_page_acme'] as $hook) {
    add_action($hook, function () use ($hook) { $GLOBALS['log'][] = $hook; });
}
add_action('admin_head', function () { echo '<style>.acme{}</style>'; });
add_action('admin_notices', function () { echo '<div class="notice">Saved.</div>'; });
add_action('admin_footer', function () { echo '<script>acme()</script>'; });
add_action('admin_footer-toplevel_page_acme', function () { echo '<script>page()</script>'; });
function sanitize_text_field($text) { return trim(strip_tags($text)); }
function add_settings_error($setting, $code, $message, $type = 'error') { $GLOBALS['wp_settings_errors'][] = ['setting' => $setting, 'code' => $code, 'message' => $message, 'type' => $type]; }
function settings_errors() { foreach ($GLOBALS['wp_settings_errors'] ?? [] as $error) { echo "<div id='setting-error-{$error['code']}' class='notice notice-{$error['type']}'><p>{$error['message']}</p></div>"; } }
"#;

/// The neutral value as JSON.
fn to_json(value: &speedyspec_operation_contracts::Value) -> serde_json::Value {
    use speedyspec_operation_contracts::Value as V;
    match value {
        V::Null => serde_json::Value::Null,
        V::Bool(b) => serde_json::json!(b),
        V::Int(i) => serde_json::json!(i),
        V::Float(f) => serde_json::json!(f),
        V::String(s) => serde_json::json!(s),
        V::List(items) => serde_json::Value::Array(items.iter().map(to_json).collect()),
        V::Map(map) => {
            serde_json::Value::Object(map.iter().map(|(k, v)| (k.clone(), to_json(v))).collect())
        }
        other => serde_json::json!(format!("{other:?}")),
    }
}

/// `test_screen_route( $segment, $query )` in the request: `{status, body}`.
fn screen_route(php: &Php, segment: &str, query: &str) -> Result<serde_json::Value, String> {
    let Value::Str(answer) = run(
        php,
        &format!("return test_screen_route('{segment}', '{query}');"),
    )?
    else {
        return Err("no answer".into());
    };
    serde_json::from_str(&answer).map_err(|e| format!("{e}: {answer}"))
}

/// The plugin's page as `wp-admin/admin.php?page=acme` renders it: each hook in admin.php's order (`admin_init`, then
/// `current_screen` as the screen is set), each part on its own, the classic globals and `$_GET` as admin.php sets them inside the
/// page, and everything back as it was afterwards.
fn case_plugin_screen(php: &Php, env: &Env) -> Result<(), String> {
    reset(php)?;
    run(php, ACME_PLUGIN)?;
    let before = state(php)?;
    let got = screen_route(php, "acme", "tab=2")?;
    let after = state(php)?;
    check(before == after, || {
        format!("state not restored\n  before {before:?}\n  after  {after:?}")
    })?;
    check(env.screens.current.borrow().is_none(), || {
        "previous screen not restored".into()
    })?;
    let want = serde_json::json!({
        "status": 200,
        "body": {
            "title": "Acme",
            "body": "<h1>Acme</h1>2|admin.php|acme|toplevel_page_acme|toplevel_page_acme|Acme|acme||/wp-admin/admin.php?page=acme&tab=2",
            "head": "<style>.acme{}</style>",
            "footer": "<script>acme()</script><script>page()</script>",
            "notices": [{"html": "<div class=\"notice\">Saved.</div>", "error": false}],
            "scripts": [],
            "styles": [],
            "screen": "toplevel_page_acme",
        },
    });
    check(got == want, || format!("got  {got}\nwant {want}"))?;
    expect_php(
        php,
        "return implode(',', $GLOBALS['log']);",
        Value::Str(
            [
                "admin_init",
                "current_screen",
                "load-toplevel_page_acme",
                "admin_enqueue_scripts",
                "admin_print_styles-toplevel_page_acme",
                "admin_print_styles",
                "admin_print_scripts-toplevel_page_acme",
                "admin_print_scripts",
                "admin_head-toplevel_page_acme",
                "admin_head",
                "admin_notices",
                "all_admin_notices",
                "toplevel_page_acme",
                "admin_footer",
                "admin_print_footer_scripts-toplevel_page_acme",
                "admin_print_footer_scripts",
                "admin_footer-toplevel_page_acme",
            ]
            .join(","),
        ),
    )
}

/// A page whose slug has a `/` comes as one path segment, `%2F` for the slash.
fn case_plugin_screen_slash(php: &Php, _env: &Env) -> Result<(), String> {
    reset(php)?;
    run(php, ACME_PLUGIN)?;
    run(
        php,
        "add_menu_page('Acme Tools', 'Acme Tools', 'manage_options', 'acme/tools.php', function () { echo 'tools:', $GLOBALS['plugin_page']; });",
    )?;
    let got = screen_route(php, "acme%2Ftools.php", "")?;
    check(
        got["status"] == 200 && got["body"]["body"] == "tools:acme/tools.php",
        || got.to_string(),
    )
}

/// A page that dies, redirects or throws: the die's error (its message through `wp_kses_post()`), the redirect's
/// target, the generic error; and the request's globals, superglobals, buffers and filters as they were.
fn case_plugin_screen_interrupted(php: &Php, env: &Env) -> Result<(), String> {
    let cases = [
        (
            "add_action('toplevel_page_acme', function () { echo 'half'; wp_die('<p>No.</p><script>steal()</script>', '', ['response' => 403]); }, 5);",
            serde_json::json!({"status": 403, "body": {"code": "wp_die", "message": "<p>No.</p>"}}),
        ),
        (
            "add_action('load-toplevel_page_acme', function () { wp_redirect(admin_url('admin.php?page=acme&updated=1')); exit; });",
            serde_json::json!({"status": 200, "body": {"redirect": "admin.php?page=acme&updated=1", "location": null}}),
        ),
        (
            "add_action('admin_head', function () { $_GET['changed'] = 1; $GLOBALS['title'] = 'Changed'; ob_start(); throw new RuntimeException('secret detail'); });",
            serde_json::json!({"status": 500, "body": {"code": "internal_server_error", "message": "There has been a critical error on this website."}}),
        ),
        (
            "add_action('admin_notices', function () { echo '<p>first</p>'; wp_die('Stop.', '', ['response' => 409]); });",
            serde_json::json!({"status": 409, "body": {"code": "wp_die", "message": "Stop."}}),
        ),
        (
            "add_action('all_admin_notices', function () { wp_redirect(admin_url('admin.php?page=acme&welcome=1')); exit; });",
            serde_json::json!({"status": 200, "body": {"redirect": "admin.php?page=acme&welcome=1", "location": null}}),
        ),
    ];
    for (plugin, want) in cases {
        reset(php)?;
        run(php, ACME_PLUGIN)?;
        run(php, plugin)?;
        let before = state(php)?;
        let got = screen_route(php, "acme", "")?;
        let after = state(php)?;
        check(got == want, || {
            format!("{plugin}\n  got  {got}\n  want {want}")
        })?;
        check(before == after, || {
            format!("{plugin}: state not restored\n  before {before:?}\n  after  {after:?}")
        })?;
        check(env.screens.current.borrow().is_none(), || {
            format!("{plugin}: previous screen not restored")
        })?;
        // Nothing after the step that stopped.
        expect_php(
            php,
            "return in_array('admin_footer', $GLOBALS['log'], true);",
            Value::Bool(false),
        )?;
    }
    Ok(())
}

/// A user without the page's capability gets 403 and nothing of the page runs; a page the detached admin renders
/// itself (`register_admin_page()`) is no plugin screen.
fn case_plugin_screen_refused(php: &Php, _env: &Env) -> Result<(), String> {
    reset(php)?;
    run(php, ACME_PLUGIN)?;
    run(php, "$GLOBALS['caps'] = ['read'];")?;
    let got = screen_route(php, "acme", "")?;
    check(
        got["status"] == 403 && got["body"]["code"] == "rest_forbidden",
        || got.to_string(),
    )?;
    expect_php(php, "return count($GLOBALS['log']);", Value::Int(0))?;

    reset(php)?;
    run(php, ACME_PLUGIN)?;
    run(
        php,
        "register_admin_page('admin.php?page=acme', ['title' => 'Acme', 'capability' => 'read', 'component' => 'acme/main', 'module' => 'm.js']);",
    )?;
    let got = screen_route(php, "acme", "")?;
    check(
        got["status"] == 404 && got["body"]["code"] == "rest_admin_page_not_found",
        || got.to_string(),
    )?;
    let got = screen_route(php, "nope", "")?;
    check(got["status"] == 404, || got.to_string())?;
    expect_php(php, "return count($GLOBALS['log']);", Value::Int(0))
}

/// The JSON answer of a served request.
fn served_json(served: (u16, Vec<String>, String)) -> Result<serde_json::Value, String> {
    let (status, headers, body) = served;
    check(
        status == 200
            && headers
                .iter()
                .any(|h| h.starts_with("Content-Type: application/json")),
        || format!("{status} {headers:?}\n{body}"),
    )?;
    serde_json::from_str(&body).map_err(|e| format!("{e}: {body}"))
}

/// The page's callback exits under the native callback, as under the REST server: the shutdown function answers with
/// the parts printed before the exit (the page's partial output included), not the page's HTML.
fn case_plugin_screen_exit(php: &Php, _env: &Env) -> Result<(), String> {
    READS_AFTER_EXIT.with(|r| r.set(0));
    let got = served_json(serve(
        php,
        &format!(
            "{ACME_PLUGIN}
             add_action('toplevel_page_acme', function () {{ echo '<p>half'; exit; }}, 5);
             test_screen_route('acme', '');
             echo 'unreached';"
        ),
    )?)?;
    let want = serde_json::json!({
        "title": "Acme",
        "body": "<p>half",
        "head": "<style>.acme{}</style>",
        "footer": "",
        "notices": [{"html": "<div class=\"notice\">Saved.</div>", "error": false}],
        "scripts": [],
        "styles": [],
        "screen": "toplevel_page_acme",
    });
    check(got == want, || format!("got  {got}\nwant {want}"))?;
    let reads = READS_AFTER_EXIT.with(Cell::get);
    check(reads == 0, || {
        format!("{reads} registry reads after the exit")
    })
}

/// Ruling R5 through a served request's `X-SS-Admin-Base`: the page's assets on the site's origin are root-relative
/// when the admin is served from the site's origin or the request names no admin base, absolute when it is served
/// from another.
fn case_plugin_screen_admin_origin(php: &Php, env: &Env) -> Result<(), String> {
    let plugin = format!(
        "{ACME_PLUGIN}
         add_action('admin_enqueue_scripts', function () {{ test_enqueue('inside'); }});
         echo test_screen_route('acme', '');"
    );
    for (base, dep) in [
        (Some("http://x.test/wp-admin/"), "/wp-includes/dep.js?ver=1"),
        (
            Some("https://admin.test/"),
            "http://x.test/wp-includes/dep.js?ver=1",
        ),
        (None, "/wp-includes/dep.js?ver=1"),
    ] {
        env.scripts.queue.borrow_mut().clear();
        let extra: Vec<(&str, &str)> = base
            .map(|b| ("HTTP_X_SS_ADMIN_BASE", b))
            .into_iter()
            .collect();
        let (status, _, body) = serve_with(php, &plugin, &extra)?;
        let got: serde_json::Value =
            serde_json::from_str(&body).map_err(|e| format!("{base:?}: {e}: {body}"))?;
        let scripts = &got["body"]["scripts"];
        check(
            status == 200
                && scripts[0]["handle"] == "dep"
                && scripts[0]["src"] == dep
                && scripts[1]["handle"] == "inside"
                && scripts[1]["src"] == "https://cdn.test/inside.js?ver=1",
            || format!("{base:?}: {got}"),
        )?;
    }
    env.scripts.queue.borrow_mut().clear();
    Ok(())
}

/// A page under Settings (`add_options_page()`): options-head.php's settings errors after the notices ("Settings
/// saved." for a request with `updated`), and `$action` and the settings errors put back afterwards.
fn case_plugin_screen_settings(php: &Php, _env: &Env) -> Result<(), String> {
    reset(php)?;
    run(php, ACME_PLUGIN)?;
    run(
        php,
        "add_submenu_page('options-general.php', 'Acme Options', 'Acme Options', 'manage_options', 'acme-options', function () { echo 'options:', $GLOBALS['action']; });",
    )?;
    let before = state(php)?;
    let got = screen_route(php, "acme-options", "updated=1&action=update")?;
    let after = state(php)?;
    check(before == after, || {
        format!("state not restored\n  before {before:?}\n  after  {after:?}")
    })?;
    check(
        got["status"] == 200
            && got["body"]["body"] == "options:update"
            && got["body"]["notices"]
                == serde_json::json!([
                    {"html": "<div class=\"notice\">Saved.</div>", "error": false},
                    {"html": "<div id='setting-error-settings_updated' class='notice notice-success'><p>Settings saved.</p></div>", "error": false},
                ]),
        || got.to_string(),
    )?;
    // Not for a page elsewhere.
    let got = screen_route(php, "acme", "updated=1")?;
    check(
        got["body"]["notices"]
            == serde_json::json!([{"html": "<div class=\"notice\">Saved.</div>", "error": false}]),
        || got.to_string(),
    )
}

// ---- Plugin screen posts --------------------------------------------------------------------------------------------

/// The Settings API and the functions options.php's save calls, as WordPress has them (reduced to what the save
/// reaches), and `acme_color` registered in group `acme` with `sanitize_hex_color()` as its sanitize callback.
const SETTINGS_PLUGIN: &str = r#"
$GLOBALS['options'] = [];
$GLOBALS['transients'] = [];
$GLOBALS['deprecated'] = [];
function wp_unslash($value) { return is_array($value) ? array_map('wp_unslash', $value) : stripslashes($value); }
function get_option($option, $default = false) { return array_key_exists($option, $GLOBALS['options']) ? $GLOBALS['options'][$option] : $default; }
function update_option($option, $value, $autoload = null) {
    $value = apply_filters("sanitize_option_{$option}", $value, $option, $value);
    $GLOBALS['options'][$option] = $value;
    return true;
}
function register_setting($option_group, $option_name, $args = array()) {
    $GLOBALS['new_allowed_options'][$option_group][] = $option_name;
    if (!empty($args['sanitize_callback'])) { add_filter("sanitize_option_{$option_name}", $args['sanitize_callback']); }
}
function get_site_option($option, $default = false) { return $default; }
// wp-includes/admin/admin-filters.php hooks option_update_filter() on allowed_options (reduced to its merge).
function option_update_filter($options) {
    foreach ($GLOBALS['new_allowed_options'] ?? [] as $group => $names) {
        foreach ($names as $name) { if (!in_array($name, $options[$group] ?? [], true)) { $options[$group][] = $name; } }
    }
    return $options;
}
add_filter('allowed_options', 'option_update_filter');
function sanitize_hex_color($color) {
    if ('' === $color) { return ''; }
    if (preg_match('|^#([A-Fa-f0-9]{3}){1,2}$|', $color)) { return $color; }
}
function set_transient($transient, $value, $expiration = 0) { $GLOBALS['transients'][$transient] = [$value, $expiration]; return true; }
function get_settings_errors($setting = '', $sanitize = false) { return $GLOBALS['wp_settings_errors'] ?? []; }
function _deprecated_argument($function_name, $version, $message) { $GLOBALS['deprecated'][] = "$function_name $version $message"; }
function load_default_textdomain($locale = null) { return true; }
function wp_get_raw_referer() {
    if (!empty($_REQUEST['_wp_http_referer'])) { return wp_unslash($_REQUEST['_wp_http_referer']); }
    if (!empty($_SERVER['HTTP_REFERER'])) { return wp_unslash($_SERVER['HTTP_REFERER']); }
    return false;
}
function wp_get_referer() {
    $ref = wp_get_raw_referer();
    if ($ref && wp_unslash($_SERVER['REQUEST_URI']) !== $ref && home_url() . wp_unslash($_SERVER['REQUEST_URI']) !== $ref) {
        return wp_validate_redirect($ref, false);
    }
    return false;
}
function remove_query_arg($keys, $url) {
    foreach ((array) $keys as $key) { $url = preg_replace('/([?&])' . preg_quote($key, '/') . '=[^&]*(&|$)/', '$1', $url); }
    return rtrim($url, '?&');
}
function sanitize_url($url) { return $url; }
function esc_url($url) { return str_replace('&', '&#038;', $url); }
add_action('check_admin_referer', function ($action, $result) { $GLOBALS['log'][] = 'check_admin_referer ' . $action . ' ' . json_encode($result); }, 10, 2);
register_setting('acme', 'acme_color', ['sanitize_callback' => 'sanitize_hex_color']);
"#;

const REFERER: &str = "http%3A%2F%2Fx.test%2Fwp-admin%2Foptions-general.php%3Fpage%3Dacme";

/// `test_screen_post( $page, $action_url, $body, $user, $flags )` in the request: `{status, body}`.
fn screen_post(
    php: &Php,
    action_url: &str,
    body: &str,
    user: i64,
    flags: &str,
) -> Result<serde_json::Value, String> {
    let Value::Str(answer) = run(
        php,
        &format!("return test_screen_post('acme', '{action_url}', '{body}', {user}, '{flags}');"),
    )?
    else {
        return Err("no answer".into());
    };
    serde_json::from_str(&answer).map_err(|e| format!("{e}: {answer}"))
}

/// A Settings API form posted to options.php with a valid nonce: the registered setting saved trimmed and through its
/// sanitize callback, "Settings saved." in the transient, the redirect back to the referer with
/// `settings-updated=true`, and everything put back.
fn case_options_post_saves(php: &Php, env: &Env) -> Result<(), String> {
    reset(php)?;
    run(php, ACME_PLUGIN)?;
    run(php, SETTINGS_PLUGIN)?;
    let before = state(php)?;
    let got = screen_post(
        php,
        "options.php",
        &format!(
            "option_page=acme&action=update&_wpnonce=nonce-acme-options&_wp_http_referer={REFERER}&acme_color=%23ABCDEF+"
        ),
        7,
        "nonces,screens",
    )?;
    let after = state(php)?;
    check(before == after, || {
        format!("state not restored\n  before {before:?}\n  after  {after:?}")
    })?;
    check(env.screens.current.borrow().is_none(), || {
        "previous screen not restored".into()
    })?;
    let want = serde_json::json!({"status": 200, "body": {"redirect": "options-general.php?page=acme&settings-updated=true", "location": null}});
    check(got == want, || format!("got  {got}\nwant {want}"))?;
    expect_php(
        php,
        "return serialize([$GLOBALS['options'], $GLOBALS['transients'], $GLOBALS['deprecated']]);",
        Value::Str(
            r##"a:3:{i:0;a:1:{s:10:"acme_color";s:7:"#ABCDEF";}i:1;a:1:{s:15:"settings_errors";a:2:{i:0;a:1:{i:0;a:4:{s:7:"setting";s:7:"general";s:4:"code";s:16:"settings_updated";s:7:"message";s:15:"Settings saved.";s:4:"type";s:7:"success";}}i:1;i:30;}}i:2;a:0:{}}"##
                .into(),
        ),
    )?;
    expect_php(
        php,
        "return implode(',', array_slice($GLOBALS['log'], 0, 3));",
        Value::Str("admin_init,current_screen,check_admin_referer acme-options 1".into()),
    )?;
    // A value the sanitize callback refuses is saved as it returns it.
    run(php, "$GLOBALS['options'] = [];")?;
    let got = screen_post(
        php,
        "options.php",
        &format!(
            "option_page=acme&action=update&_wpnonce=nonce-acme-options&_wp_http_referer={REFERER}&acme_color=red"
        ),
        7,
        "nonces,screens",
    )?;
    check(got["status"] == 200, || got.to_string())?;
    expect_php(
        php,
        "return serialize($GLOBALS['options']);",
        Value::Str(r#"a:1:{s:10:"acme_color";N;}"#.into()),
    )
}

/// A forged nonce: `wp_nonce_ays()`'s 403, with the referer as the way back, and nothing written.
fn case_options_post_forged_nonce(php: &Php, _env: &Env) -> Result<(), String> {
    reset(php)?;
    run(php, ACME_PLUGIN)?;
    run(php, SETTINGS_PLUGIN)?;
    let before = state(php)?;
    let got = screen_post(
        php,
        "options.php",
        &format!(
            "option_page=acme&action=update&_wpnonce=forged&_wp_http_referer={REFERER}%26updated%3D1%26tab%3Dx&acme_color=%23fff"
        ),
        7,
        "nonces,screens",
    )?;
    let after = state(php)?;
    check(before == after, || {
        format!("state not restored\n  before {before:?}\n  after  {after:?}")
    })?;
    let want = serde_json::json!({"status": 403, "body": {"code": "wp_die", "data": {"status": 403}, "message": "The link you followed has expired.</p><p><a href=\"http://x.test/wp-admin/options-general.php?page=acme&#038;tab=x\">Please try again.</a>"}});
    check(got == want, || format!("got  {got}\nwant {want}"))?;
    expect_php(
        php,
        "return serialize([$GLOBALS['options'], $GLOBALS['transients'], in_array('check_admin_referer acme-options false', $GLOBALS['log'], true)]);",
        Value::Str("a:3:{i:0;a:0:{}i:1;a:0:{}i:2;b:1;}".into()),
    )
}

/// A plugin's `allowed_options` filter (run by the settings area through the Hook API) calls `wp_die()` during an
/// options.php save: answered as the shell answers a dying helper (its message and status), nothing written.
fn case_options_post_allowed_options_dies(php: &Php, _env: &Env) -> Result<(), String> {
    reset(php)?;
    run(php, ACME_PLUGIN)?;
    run(php, SETTINGS_PLUGIN)?;
    run(
        php,
        "add_filter('allowed_options', function ($allowed) { wp_die('Not today.', '', 403); });",
    )?;
    let got = screen_post(
        php,
        "options.php",
        &format!(
            "option_page=acme&action=update&_wpnonce=nonce-acme-options&_wp_http_referer={REFERER}&acme_color=%23fff"
        ),
        7,
        "nonces,screens",
    )?;
    let want = serde_json::json!({"status": 403, "body": {"code": "wp_die", "data": {"status": 403}, "message": "Not today."}});
    check(got == want, || format!("got  {got}\nwant {want}"))?;
    expect_php(
        php,
        "return serialize([$GLOBALS['options'], $GLOBALS['transients']]);",
        Value::Str("a:2:{i:0;a:0:{}i:1;a:0:{}}".into()),
    )
}

/// The same filter throwing: WordPress's fatal error (500), nothing written.
fn case_options_post_allowed_options_throws(php: &Php, _env: &Env) -> Result<(), String> {
    reset(php)?;
    run(php, ACME_PLUGIN)?;
    run(php, SETTINGS_PLUGIN)?;
    run(
        php,
        "add_filter('allowed_options', function ($allowed) { throw new RuntimeException('broken'); });",
    )?;
    let got = screen_post(
        php,
        "options.php",
        &format!(
            "option_page=acme&action=update&_wpnonce=nonce-acme-options&_wp_http_referer={REFERER}&acme_color=%23fff"
        ),
        7,
        "nonces,screens",
    )?;
    check(got["status"] == 500, || format!("got {got}"))?;
    check(got["body"]["code"] == "internal_server_error", || {
        format!("got {got}")
    })?;
    expect_php(
        php,
        "return serialize([$GLOBALS['options'], $GLOBALS['transients']]);",
        Value::Str("a:2:{i:0;a:0:{}i:1;a:0:{}}".into()),
    )
}

/// admin-post.php with no screen area: `admin_init`, then the signed-in or signed-out action, its redirect answered.
fn case_admin_post_without_screen(php: &Php, _env: &Env) -> Result<(), String> {
    reset(php)?;
    run(php, ACME_PLUGIN)?;
    run(php, SETTINGS_PLUGIN)?;
    run(
        php,
        "add_action('admin_post_acme_save', function () { $GLOBALS['log'][] = 'admin_post_acme_save ' . $_POST['acme_color'] . ' ' . $GLOBALS['pagenow']; update_option('acme_color', $_POST['acme_color']); wp_redirect(admin_url('admin.php?page=acme&saved=1')); exit; });
         add_action('admin_post_nopriv_acme_save', function () { $GLOBALS['log'][] = 'admin_post_nopriv_acme_save'; });",
    )?;
    let before = state(php)?;
    let got = screen_post(
        php,
        "admin-post.php",
        "action=acme_save&acme_color=%23abc",
        7,
        "nonces",
    )?;
    let after = state(php)?;
    check(before == after, || {
        format!("state not restored\n  before {before:?}\n  after  {after:?}")
    })?;
    let want = serde_json::json!({"status": 200, "body": {"redirect": "admin.php?page=acme&saved=1", "location": null}});
    check(got == want, || format!("got  {got}\nwant {want}"))?;
    expect_php(
        php,
        "return implode(',', $GLOBALS['log']) . '|' . serialize($GLOBALS['options']);",
        Value::Str(
            r##"admin_init,admin_post_acme_save #abc admin-post.php|a:1:{s:10:"acme_color";s:4:"#abc";}"##.into(),
        ),
    )?;
    let got = screen_post(php, "admin-post.php", "action=acme_save", 0, "nonces")?;
    check(
        got == serde_json::json!({"status": 204, "body": null}),
        || got.to_string(),
    )?;
    expect_php(
        php,
        "return end($GLOBALS['log']);",
        Value::Str("admin_post_nopriv_acme_save".into()),
    )
}

/// A served request whose `X-SS-Admin-Base` moved `admin_url()` to the static admin: a form printed with
/// `admin_url( 'admin-post.php' )` (which stays on the site) posts there and runs; one outside the site's `wp-admin/`
/// is still refused.
fn case_admin_post_under_admin_base(php: &Php, _env: &Env) -> Result<(), String> {
    let plugin = format!(
        "{ACME_PLUGIN}
         {SETTINGS_PLUGIN}
         add_action('admin_post_acme_save', function () {{ $GLOBALS['log'][] = 'admin_post_acme_save ' . $_POST['acme_color']; }});
         $GLOBALS['log'] = [];
         $answers = [];
         foreach ([admin_url('admin-post.php'), 'http://x.test/elsewhere/admin-post.php', 'https://evil.test/wp-admin/admin-post.php'] as $action) {{
             $answers[] = json_decode(test_screen_post('acme', $action, 'action=acme_save&acme_color=%23abc', 7, 'nonces'), true);
         }}
         echo json_encode(['admin' => admin_url(), 'post' => admin_url('admin-post.php'), 'answers' => $answers, 'log' => $GLOBALS['log']]);"
    );
    let (status, _, body) = serve_with(
        php,
        &plugin,
        &[("HTTP_X_SS_ADMIN_BASE", "https://admin.test/app/")],
    )?;
    let got: serde_json::Value = serde_json::from_str(&body).map_err(|e| format!("{e}: {body}"))?;
    let invalid = |at: usize| {
        got["answers"][at]["status"] == 400
            && got["answers"][at]["body"]["code"] == "ss_admin_invalid_action"
    };
    check(
        status == 200
            && got["admin"] == "https://admin.test/app/"
            && got["post"] == "http://x.test/wp-admin/admin-post.php"
            && got["answers"][0]["status"] == 204
            && invalid(1)
            && invalid(2)
            && got["log"] == serde_json::json!(["admin_init", "admin_post_acme_save #abc"]),
        || got.to_string(),
    )
}

/// With no nonces area, a post answers 501 before any plugin code runs, whatever its target: a plugin's own
/// `check_admin_referer()` is never reached.
fn case_posts_nonces_unbound(php: &Php, _env: &Env) -> Result<(), String> {
    reset(php)?;
    run(php, ACME_PLUGIN)?;
    run(php, SETTINGS_PLUGIN)?;
    run(
        php,
        "add_action('admin_post_acme_save', function () { $GLOBALS['log'][] = 'admin_post_acme_save'; });
         add_action('admin_post_nopriv_acme_save', function () { $GLOBALS['log'][] = 'admin_post_nopriv_acme_save'; });
         $GLOBALS['log'] = [];",
    )?;
    for (action, user) in [
        ("", 7),
        ("admin.php?page=acme", 7),
        ("options.php", 7),
        ("admin-post.php", 7),
        ("admin-post.php", 0),
    ] {
        let got = screen_post(
            php,
            action,
            "option_page=acme&action=acme_save&_wpnonce=nonce-acme-options&acme_color=%23fff",
            user,
            "screens",
        )?;
        check(
            got == serde_json::json!({"status": 501, "body": {"area": "nonces"}}),
            || format!("{action}: {got}"),
        )?;
    }
    expect_php(
        php,
        "return serialize([$GLOBALS['log'], $GLOBALS['options'], did_action('admin_init')]);",
        Value::Str("a:3:{i:0;a:0:{}i:1;a:0:{}i:2;i:0;}".into()),
    )
}

/// The Settings API helpers over PHP: the allowed options read group by group, the settings errors' fields,
/// `has_action()`, and `wp_get_referer()` from the entered screen's `$_REQUEST`.
fn case_settings_helpers(php: &Php, env: &Env) -> Result<(), String> {
    reset(php)?;
    run(php, ACME_PLUGIN)?;
    run(php, SETTINGS_PLUGIN)?;
    run(
        php,
        "register_setting('acme', 'acme_size'); register_setting('other', 'other_one');
         add_filter('allowed_options', function ($allowed) { $allowed['filtered'] = ['f1', 'f2']; return $allowed; });
         add_settings_error('acme', 'bad', 'Bad <b>value</b>.', 'warning');",
    )?;
    let helpers = env.helpers.as_ref();
    // The settings area as production binds it: the core list and the site's conditions, then the plugins'
    // registrations (option_update_filter) and filters.
    let allowed = env
        .settings_allowed
        .allowed_options()
        .map_err(|e| e.to_string())?;
    let group = |name: &str| {
        allowed
            .iter()
            .find(|(g, _)| g == name)
            .map(|(_, names)| names.clone())
    };
    let general = group("general").unwrap_or_default();
    check(
        ["blogname", "siteurl", "home", "default_role"]
            .iter()
            .all(|o| general.iter().any(|n| n == o)),
        || format!("general: {general:?}"),
    )?;
    let tail: Vec<(String, Vec<String>)> = allowed.iter().rev().take(3).rev().cloned().collect();
    let want = [
        ("acme", vec!["acme_color", "acme_size"]),
        ("other", vec!["other_one"]),
        ("filtered", vec!["f1", "f2"]),
    ]
    .map(|(group, names)| {
        (
            group.to_owned(),
            names.into_iter().map(str::to_owned).collect::<Vec<_>>(),
        )
    });
    check(tail == want, || format!("{allowed:?}"))?;
    // The settings errors share $wp_settings_errors with PHP's add_settings_error() and get_settings_errors().
    let errors = env.settings_errors.all();
    check(
        errors
            == [SettingsError {
                setting: "acme".into(),
                code: "bad".into(),
                message: "Bad <b>value</b>.".into(),
                kind: "warning".into(),
            }],
        || format!("{errors:?}"),
    )?;
    env.settings_errors.add(SettingsError {
        setting: "general".into(),
        code: "settings_updated".into(),
        message: "Saved.".into(),
        kind: "success".into(),
    });
    expect_php(
        php,
        "return count(get_settings_errors()) . ' ' . get_settings_errors()[1]['type'];",
        Value::Str("2 success".into()),
    )?;
    check(helpers.has_action("check_admin_referer"), || {
        "has_action( check_admin_referer )".into()
    })?;
    check(!helpers.has_action("admin_post_nobody"), || {
        "has_action( admin_post_nobody )".into()
    })?;
    let form = |referer: &str| FormPost {
        fields: vec![("_wp_http_referer".into(), referer.into())],
        query: BTreeMap::new(),
    };
    let referer = {
        let _scope = env
            .classic
            .enter(&acme(), Some(&form("http://x.test/wp-admin/tools.php?x=1")))
            .map_err(|e| e.to_string())?;
        helpers.wp_get_referer()
    };
    check(
        referer.as_deref() == Some("http://x.test/wp-admin/tools.php?x=1"),
        || format!("{referer:?}"),
    )?;
    // Another host, or the request's own URL: false.
    for other in [
        "http://evil.test/",
        "http://x.test/wp-admin/admin.php?page=acme",
    ] {
        let referer = {
            let _scope = env
                .classic
                .enter(&acme(), Some(&form(other)))
                .map_err(|e| e.to_string())?;
            helpers.wp_get_referer()
        };
        check(referer.is_none(), || format!("{other}: {referer:?}"))?;
    }
    check(helpers.take_failure().is_none(), || {
        "a helper failed".into()
    })
}

/// With no screen area, a plugin page (GET) and an options.php post are refused before the environment is entered:
/// nothing of them runs, not even `admin_init`, and nothing is saved.
fn case_screen_unbound_no_admin_init(php: &Php, _env: &Env) -> Result<(), String> {
    reset(php)?;
    run(php, ACME_PLUGIN)?;
    run(php, SETTINGS_PLUGIN)?;
    let before = state(php)?;
    let Value::Str(answer) = run(php, "return test_screen_route('acme', '', 'noscreens');")? else {
        return Err("no answer".into());
    };
    let got: serde_json::Value =
        serde_json::from_str(&answer).map_err(|e| format!("{e}: {answer}"))?;
    check(
        got["status"] == 200 && got["body"]["unavailable"] == serde_json::json!(["screen"]),
        || got.to_string(),
    )?;
    let got = screen_post(
        php,
        "options.php",
        &format!(
            "option_page=acme&action=update&_wpnonce=nonce-acme-options&_wp_http_referer={REFERER}&acme_color=%23fff"
        ),
        7,
        "nonces",
    )?;
    check(
        got == serde_json::json!({"status": 501, "body": {"code": "ss_admin_unavailable", "message": got["body"]["message"], "data": {"status": 501, "area": "screen"}}}),
        || got.to_string(),
    )?;
    let after = state(php)?;
    check(before == after, || {
        format!("state not restored\n  before {before:?}\n  after  {after:?}")
    })?;
    expect_php(
        php,
        "return serialize([$GLOBALS['log'], $GLOBALS['options'], $GLOBALS['transients'], did_action('admin_init')]);",
        Value::Str("a:4:{i:0;a:0:{}i:1;a:0:{}i:2;a:0:{}i:3;i:0;}".into()),
    )
}
