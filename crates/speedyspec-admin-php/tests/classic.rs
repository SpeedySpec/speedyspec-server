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
    AdminError, CapturedOutput, ClassicEnvironment, FormPost, Interrupted, ScreenEntry,
};
use speedyspec_admin_php::{AdminArea, PhpClassicEnvironment};
use speedyspec_container::Container;
use speedyspec_hooks::Value;
use speedyspec_hooks_memory::MemoryHooks;
use speedyspec_php::{BootOptions, NativeArea, Php};
use speedyspec_wp_hooks_memory::MemoryHookStore;
use speedyspec_wp_hooks_php::WpHooksArea;
use speedyspec_wp_screen_contracts::{ScreenInfo, Screens};
use speedyspec_wp_scripts_contracts::{Dependencies, Dependency, DependencyKind};

/// The WordPress functions the environment calls, as small stand-ins.
const WORDPRESS: &str = r#"
function __($text, $domain = 'default') { return $text; }
function admin_url($path = '') { return 'http://x.test/wp-admin/' . $path; }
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
    foreach (['title', 'parent_file', 'submenu_file', 'current_screen', 'typenow', 'taxnow', 'pagenow', 'hook_suffix', 'plugin_page'] as $name) {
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
        *self.current.borrow_mut() = previous;
    }

    fn id_for_hook(&self, hook_suffix: &str) -> String {
        hook_suffix.to_owned()
    }
}

/// A script registry whose queue the test changes.
struct FakeScripts {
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
    }
}

impl Dependencies for FakeScripts {
    fn kind(&self) -> DependencyKind {
        DependencyKind::Scripts
    }

    fn queue(&self) -> Vec<String> {
        self.queue.borrow().clone()
    }

    fn registered(&self, handle: &str) -> Option<Dependency> {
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
    classic: PhpClassicEnvironment,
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
];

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
         add_action('acme_notices', function () { echo 'half'; throw new RuntimeException('x'); });",
    )?;
    let captured = {
        let scope = env
            .classic
            .enter_screen(&acme(), None)
            .map_err(|e| e.to_string())?;
        scope.capture_action("acme_notices", &[])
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
    expect_php(php, "return ob_get_level();", Value::Int(0))
}

fn case_capture_assets(php: &Php, env: &Env) -> Result<(), String> {
    reset(php)?;
    *env.scripts.queue.borrow_mut() = vec!["before".into()];
    let assets = {
        let scope = env
            .classic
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
    // Ruling R5: root-relative when the admin is served from the site's origin.
    reset(php)?;
    *env.scripts.queue.borrow_mut() = Vec::new();
    let same = env
        .classic
        .clone()
        .with_admin_origin(Some("http://x.test".into()));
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
        || format!("{assets:?}"),
    )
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

fn main() -> ExitCode {
    let container = Rc::new(Container::new());
    let screens = Rc::new(FakeScreens::default());
    let scripts = Rc::new(FakeScripts {
        queue: RefCell::new(Vec::new()),
        registered: vec![
            dependency("before", "/wp-includes/before.js", &[]),
            dependency("dep", "/wp-includes/dep.js", &[]),
            dependency("inside", "https://cdn.test/inside.js", &["dep"]),
        ],
    });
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
    let admin = AdminArea::new(container.clone(), Rc::new(|_| Value::Null));
    let areas: Vec<Rc<dyn NativeArea>> = vec![Rc::new(hooks), Rc::new(admin)];
    let php = match Php::boot(BootOptions {
        hooks: Rc::new(MemoryHooks::new()),
        preload: &[],
        areas,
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
        classic: PhpClassicEnvironment::from_container(&container),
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
