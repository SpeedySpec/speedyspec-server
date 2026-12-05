//! The write-side adapters, in a booted PHP: [`PhpWriteScope`] (`_wp_admin_rest_write()`), [`PhpBulkActions`]
//! (`wp_admin_bulk_in_screen()`) and [`PhpPrivacyStep`] (`_wp_admin_privacy_rest_step()`). Whatever the plugin code
//! inside does (die, redirect, throw, print, leave buffers open), the superglobals, filters, output buffers and the
//! current screen are as they were afterwards.
//!
//! PHP boots once per process, so this file has its own `main()` (`harness = false`).

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::process::ExitCode;
use std::rc::Rc;

use speedyspec_admin_contracts::{
    AdminError, BulkActions, BulkHandlers, BulkOutcome, BulkRun, PrivacyStep, StepEnd, WriteScope,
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
if (!class_exists('WP_Error')) {
    class WP_Error {
        public function __construct(private $code = '', private $message = '', private $data = '') {}
        public function get_error_code() { return $this->code; }
        public function get_error_message() { return $this->message; }
        public function get_error_data() { return $this->data; }
    }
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
    // Without a status in its data, a WP_Error is a 500.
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
            status: 500,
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

const CASES: &[(&str, Case)] = &[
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
