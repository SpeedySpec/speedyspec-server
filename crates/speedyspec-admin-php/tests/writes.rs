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
    AdminError, BulkActions, BulkOutcome, PrivacyStep, StepEnd, WriteScope,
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
use speedyspec_wp_hooks_memory::MemoryHookStore;
use speedyspec_wp_hooks_php::WpHooksArea;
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

fn case_color_schemes_include_core_and_plugin(php: &Php, _env: &Env) -> Result<(), String> {
    use speedyspec_admin_users::ColorSchemes;
    reset(php)?;
    run(php, COLOR_SCHEMES)?;
    // A plugin registers its scheme on `init`, before any route runs: core's are still registered.
    run(
        php,
        "wp_admin_css_color('acme', 'Acme', 'http://x.test/acme.css');",
    )?;
    let schemes = speedyspec_admin_php::PhpColorSchemes.registered();
    check(schemes.first().map(String::as_str) == Some("acme"), || {
        format!("{schemes:?}")
    })?;
    for key in ["fresh", "light", "midnight", "acme"] {
        check(schemes.iter().any(|s| s == key), || {
            format!("{key} missing: {schemes:?}")
        })?;
    }
    // Registered once: with `fresh` there, core's are not registered again.
    let again = speedyspec_admin_php::PhpColorSchemes.registered();
    check(again == schemes, || format!("{again:?}"))?;
    let count = run(php, "return $GLOBALS['core_registered'];")?;
    check(count == Value::Int(1), || {
        format!("registered {count:?} times")
    })?;
    // No scheme at all before: core's.
    reset(php)?;
    run(php, COLOR_SCHEMES)?;
    let core = speedyspec_admin_php::PhpColorSchemes.registered();
    check(core.len() == 9 && core[0] == "fresh", || {
        format!("{core:?}")
    })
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
        "color_schemes_include_core_and_plugin",
        case_color_schemes_include_core_and_plugin,
    ),
    (
        "profile_page_conflict_false",
        case_profile_page_conflict_false,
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
    let hooks = WpHooksArea::new(container.clone(), Rc::new(MemoryHookStore::new()));
    let admin = AdminArea::new(container.clone(), Rc::new(|_| Value::Null));
    let classic = PhpClassicEnvironment::from_container(&container);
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
        bulk: PhpBulkActions::new(Rc::new(classic)),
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
