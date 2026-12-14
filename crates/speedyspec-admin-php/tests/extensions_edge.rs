//! The extension routes' PHP edge: the write runner (`_wp_admin_rest_write()`), the extension guard
//! (`_wp_admin_code_guarded()` and the answer guard), the request's files and the helpers, over embedded PHP. Every
//! case checks that the `wp_redirect` and `wp_die_*_handler` filters, `display_errors`, the output buffer level,
//! `$_POST` and `$_REQUEST` are as they were afterwards.
//!
//! PHP boots once per process, so this file has its own `main()` (`harness = false`).

use std::collections::BTreeMap;
use std::process::ExitCode;
use std::rc::Rc;

use speedyspec_admin_contracts::{
    AdminCall, AdminReply, ClassicEnvironment, RouteName, ScreenEntry,
};
use speedyspec_admin_extensions::{
    AnswerBuilders, BuilderEntry, BuilderFamily, BulkActions, BulkOutcome, ExtError,
    ExtensionGuard, ExtensionHelpers, ExtensionPorts, ExtensionPortsFactory, GuardContext,
    GuardEnding, GuardExitAnswer, Guarded, LoopbackCookies, PLUGINS_ACTIVATE, RequestFiles,
    WriteRunner, extensions_operations,
};
use speedyspec_admin_php::{
    AdminArea, PhpAnswerBuilders, PhpClassicEnvironment, PhpExtensionGuard, PhpExtensionHelpers,
    PhpLoopbackCookies, PhpMetadata, PhpNetworkOptions, PhpOptions, PhpPluginBulkActions,
    PhpRequestFiles, PhpShellHooks, PhpWriteRunner, thrown_error,
};
use speedyspec_container::Container;
use speedyspec_hooks::Value;
use speedyspec_hooks_memory::MemoryHooks;
use speedyspec_operation_contracts::Value as Neutral;
use speedyspec_php::native::NativeError;
use speedyspec_php::{BootOptions, NativeArea, Php};
use speedyspec_php_serialize::PhpValue;
use speedyspec_rest_contracts::RestMethod;
use speedyspec_wp_filesystem_contracts::Resolved;
use speedyspec_wp_hooks_memory::MemoryHookStore;
use speedyspec_wp_hooks_php::WpHooksArea;
use speedyspec_wp_plugins_contracts::{
    DeleteOutcome, PluginData, PluginError, PluginFile, Plugins,
};
use speedyspec_wp_users_contracts::Nonces;

/// The WordPress functions the edge calls, as small stand-ins.
const WORDPRESS: &str = r#"
function __($text, $domain = 'default') { return $text; }
function wp_strip_all_tags($text) { return trim(strip_tags($text)); }
function _default_wp_die_handler($message, $title = '', $args = array()) { echo 'died: ' . $message; }
/* As WordPress's wp_die() passes its arguments on: an integer $args is the response. */
function wp_die($message = '', $title = '', $args = array()) {
    if (is_int($args)) { $args = array('response' => $args); }
    $handler = apply_filters('wp_die_handler', '_default_wp_die_handler');
    call_user_func($handler, $message, $title, $args);
    die();
}
function wp_redirect($location, $status = 302) {
    $location = apply_filters('wp_redirect', $location, $status);
    if (!$location) { return false; }
    $GLOBALS['redirected'][] = $location;
    header("Location: $location", true, $status);
    return true;
}
function admin_url($path = '') { return 'https://site.test/wp-admin/' . ltrim($path, '/'); }
function wp_parse_url($url, $component = -1) { return parse_url($url, $component); }
function wp_validate_redirect($location, $default = '') { return 0 === strpos($location, 'https://site.test/') ? $location : $default; }
function wp_kses($html, $allowed) { return strip_tags($html, '<a><code><strong><em>'); }
function get_option($name, $default = false) { return $GLOBALS['options'][$name] ?? $default; }
function update_option($name, $value, $autoload = null) { $GLOBALS['options'][$name] = $value; return true; }
/* Runs a case's PHP as extension code does (a port calls it). */
function test_run($code) { return eval($code); }
/* What every case puts back, as one comparable string. */
function test_state() {
    $filters = [];
    foreach (['wp_redirect', 'wp_die_handler', 'wp_die_ajax_handler', 'wp_die_json_handler', 'wp_die_jsonp_handler', 'wp_die_xmlrpc_handler', 'wp_die_xml_handler'] as $hook) {
        $filters[$hook] = has_filter($hook);
    }
    return serialize([$filters, ini_get('display_errors'), ob_get_level(), $_POST, $_REQUEST]);
}
/* The request a route sees: a query and a posted body. */
function test_request() {
    $_GET = ['rest_route' => '/ss-admin-api/v1/plugins/activate'];
    $_POST = ['a' => '1'];
    $_REQUEST = $_GET + $_POST;
    ini_set('display_errors', '1');
}
"#;

fn run(php: &Php, code: &str) -> Result<Value, String> {
    php.eval("case", code).map_err(|e| e.to_string())
}

fn text(value: &Value) -> String {
    match &*value.read() {
        Value::Str(s) => s.clone(),
        other => format!("{other:?}"),
    }
}

fn check(ok: bool, why: impl FnOnce() -> String) -> Result<(), String> {
    if ok { Ok(()) } else { Err(why()) }
}

/// Runs `code` as extension code: a PHP throwable that escapes is the [`ExtError`] a port reports.
fn extension_code(code: &str) -> Result<Neutral, ExtError> {
    speedyspec_php::call_catching(
        &Value::Str("test_run".into()),
        &[Value::Str(code.to_owned())],
    )
    .map(|v| Neutral::from(text(&v)))
    .map_err(|failure| {
        thrown_error(&failure).unwrap_or_else(|| ExtError::new("not_thrown", "", 500))
    })
}

/// A fresh request with the stand-ins, then `case`; the state is checked to be as it was afterwards.
fn restored<T>(php: &Php, case: impl FnOnce() -> Result<T, String>) -> Result<T, String> {
    php.restart_request().map_err(|e| e.to_string())?;
    run(php, WORDPRESS)?;
    run(php, "test_request();")?;
    let before = run(php, "return test_state();")?;
    let result = case()?;
    let after = run(php, "return test_state();")?;
    check(before == after, || {
        format!("not restored\n  before {before:?}\n  after  {after:?}")
    })?;
    Ok(result)
}

type Case = fn(&Php) -> Result<(), String>;

const CASES: &[(&str, Case)] = &[
    (
        "write_runner_empties_post_and_restores_it",
        case_empties_post,
    ),
    ("write_runner_turns_wp_die_into_write_died", case_write_died),
    (
        "write_runner_turns_a_throwable_into_write_failed",
        case_write_failed,
    ),
    (
        "write_runner_keeps_the_writes_own_answer",
        case_write_answer,
    ),
    (
        "guard_records_the_first_redirect_and_catches_errors",
        case_guard_fatal,
    ),
    (
        "guard_lets_exceptions_and_deactivation_errors_pass",
        case_guard_passes,
    ),
    ("request_files_read_single_files", case_files),
    (
        "loopback_cookie_is_minted_for_a_cookie_session_only",
        case_loopback_cookie,
    ),
    ("helpers_has_callbacks_except", case_has_callbacks_except),
    (
        "helpers_user_option_fires_its_filter",
        case_user_option_filter,
    ),
    (
        "answer_builders_keep_defaults_and_call_php_callables",
        case_answer_builders,
    ),
    (
        "activate_route_answers_a_thrown_error_as_its_fatal",
        case_activate_thrown,
    ),
    (
        "bulk_handlers_run_isolated_in_the_plugins_screen",
        case_bulk_isolated,
    ),
    ("bulk_inside_write_runner", case_bulk_inside_write_runner),
    (
        "guard_inside_write_runner_records_the_redirect_and_dies_as_the_write",
        case_guard_inside_write_runner,
    ),
    // These serve web requests: no request is open afterwards, so they run last.
    (
        "write_runner_drops_redirects_when_recording",
        case_drops_redirects,
    ),
    ("guard_reports_exit", case_guard_exit),
    ("guard_exit_inside_a_write", case_guard_exit_in_write),
    ("armed_answer_answers_a_fatal_error", case_armed_answer),
    ("unarmed_fatal_error_is_left_alone", case_unarmed_fatal),
    (
        "activate_route_answers_an_exit_with_the_recorded_redirect",
        case_activate_exit,
    ),
    (
        "activate_route_answers_a_fatal_error_ending_the_script",
        case_activate_fatal_ending,
    ),
    (
        "native_rest_server_answer_is_sent_once_after_a_normal_activate",
        case_native_server_answer_once,
    ),
    ("bulk_handler_exit_answers_at_shutdown", case_bulk_exit),
];

fn case_empties_post(php: &Php) -> Result<(), String> {
    let seen = restored(php, || {
        PhpWriteRunner
            .run("plugin", false, &mut || {
                extension_code("return serialize([$_POST, $_REQUEST === $_GET, $_REQUEST]);")
            })
            .map_err(|e| e.to_string())
    })?;
    check(
        seen == Neutral::from(
            r#"a:3:{i:0;a:0:{}i:1;b:1;i:2;a:1:{s:10:"rest_route";s:33:"/ss-admin-api/v1/plugins/activate";}}"#,
        ),
        || format!("inside the write: {seen:?}"),
    )
}

fn case_write_died(php: &Php) -> Result<(), String> {
    for (code, status) in [
        ("wp_die('<b>No</b>', '', ['response' => 403]);", 403),
        ("wp_die('<b>No</b>', '', 403);", 403),
        ("wp_die('<b>No</b>');", 500),
        ("wp_die('<b>No</b>', '', ['response' => 302]);", 500),
    ] {
        let answer = restored(php, || {
            Ok(PhpWriteRunner.run("plugin", false, &mut || {
                extension_code(&format!("echo 'printed'; ob_start(); {code}"))
            }))
        })?;
        check(
            answer == Err(ExtError::new("plugin_write_died", "No", status)),
            || format!("{code}: {answer:?}"),
        )?;
    }
    Ok(())
}

fn case_write_failed(php: &Php) -> Result<(), String> {
    for code in [
        "throw new RuntimeException('secret');",
        "undefined_function();",
    ] {
        let answer = restored(php, || {
            Ok(PhpWriteRunner.run("theme", true, &mut || extension_code(code)))
        })?;
        check(
            answer
                == Err(ExtError::new(
                    "theme_write_failed",
                    "An error has occurred. Please reload the page and try again.",
                    500,
                )),
            || format!("{code}: {answer:?}"),
        )?;
    }
    Ok(())
}

/// A write's own answer, an error it returns included, is the runner's.
fn case_write_answer(php: &Php) -> Result<(), String> {
    let answer = restored(php, || {
        Ok(PhpWriteRunner.run("plugin", true, &mut || {
            extension_code("echo 'discarded';")?;
            Err(ExtError::new(
                "plugin_not_found",
                "Plugin file does not exist.",
                404,
            ))
        }))
    })?;
    check(
        answer
            == Err(ExtError::new(
                "plugin_not_found",
                "Plugin file does not exist.",
                404,
            )),
        || format!("{answer:?}"),
    )
}

/// An exit answer that names how the request ended.
fn exit_answer() -> GuardExitAnswer {
    Rc::new(|ending| {
        let (ending, redirected) = match ending {
            GuardEnding::Fatal => ("fatal", None),
            GuardEnding::Exited { redirected } => ("exited", redirected.clone()),
        };
        Some((
            200,
            Neutral::map([
                ("ending", Neutral::from(ending)),
                (
                    "redirected",
                    redirected.map_or(Neutral::Null, Neutral::from),
                ),
            ]),
        ))
    })
}

fn case_guard_fatal(php: &Php) -> Result<(), String> {
    let guard = PhpExtensionGuard::new();
    let (result, level) = restored(php, || {
        let level = run(php, "return ob_get_level();")?;
        let result = guard.run(GuardContext::Activate, exit_answer(), &mut || {
            extension_code(
                "wp_redirect('a'); wp_redirect('b'); ob_start(); echo 'x'; throw new Error('boom');",
            )
        });
        let after = run(php, "return ob_get_level();")?;
        Ok((result, (level, after)))
    })?;
    check(
        result
            == Guarded::Fatal {
                message: "boom".into(),
                kind: 1,
            },
        || format!("{result:?}"),
    )?;
    check(guard.redirected() == Some("a".into()), || {
        format!("redirected {:?}", guard.redirected())
    })?;
    check(level.0 == level.1, || format!("buffer level {level:?}"))?;
    // Recorded, not sent.
    let sent = run(php, "return serialize($GLOBALS['redirected'] ?? null);")?;
    check(text(&sent) == "N;", || format!("sent {sent:?}"))
}

fn case_guard_passes(php: &Php) -> Result<(), String> {
    let guard = PhpExtensionGuard::new();
    let exception = restored(php, || {
        Ok(guard.run(GuardContext::Resume, exit_answer(), &mut || {
            extension_code("throw new RuntimeException('no');")
        }))
    })?;
    check(
        exception == Guarded::Done(Err(ExtError::php_exception("no"))),
        || format!("{exception:?}"),
    )?;
    let deactivating = restored(php, || {
        Ok(guard.run(GuardContext::Deactivate, exit_answer(), &mut || {
            extension_code("throw new TypeError('bad');")
        }))
    })?;
    check(
        deactivating == Guarded::Done(Err(ExtError::php_error("bad"))),
        || format!("{deactivating:?}"),
    )?;
    let done = restored(php, || {
        Ok(
            guard.run(GuardContext::ThemeResume, exit_answer(), &mut || {
                extension_code("return 'ok';")
            }),
        )
    })?;
    check(done == Guarded::Done(Ok(Neutral::from("ok"))), || {
        format!("{done:?}")
    })?;
    check(guard.redirected().is_none(), || "a redirect kept".into())
}

fn case_files(php: &Php) -> Result<(), String> {
    restored(php, || {
        run(
            php,
            "$_FILES = [
                'package' => ['name' => 'acme.zip', 'type' => 'application/zip', 'tmp_name' => '/tmp/php1', 'size' => 3, 'error' => 0],
                'many' => ['name' => ['a.zip'], 'tmp_name' => ['/tmp/php2'], 'size' => [1], 'error' => [0]],
                'text' => 'x',
            ];",
        )?;
        let files = PhpRequestFiles;
        let package = files.file("package");
        check(
            package.as_ref().is_some_and(|f| {
                f.name == "acme.zip"
                    && f.tmp_path == std::path::Path::new("/tmp/php1")
                    && f.size == 3
                    && f.error == 0
            }),
            || format!("{package:?}"),
        )?;
        for field in ["many", "text", "missing"] {
            check(files.file(field).is_none(), || format!("{field} read"))?;
        }
        Ok(())
    })
}

/// The file editor's loopback cookie, as `session_cookie()` mints it: the secure auth cookie of the current user's
/// own session for about two minutes; none for an application password, without a session token, or when the
/// `logged_in` cookie is someone else's. Its value never prints.
fn case_loopback_cookie(php: &Php) -> Result<(), String> {
    restored(php, || {
        run(
            php,
            r#"if (!defined('AUTH_COOKIE')) { define('AUTH_COOKIE', 'wordpress_abc'); define('SECURE_AUTH_COOKIE', 'wordpress_sec_abc'); }
            function get_current_user_id() { return $GLOBALS['lb']['user']; }
            function wp_get_session_token() { return $GLOBALS['lb']['token']; }
            function rest_get_authenticated_app_password() { return $GLOBALS['lb']['app']; }
            function wp_validate_auth_cookie($cookie = '', $scheme = '') { return 'logged_in' === $scheme ? $GLOBALS['lb']['cookie_user'] : false; }
            function wp_generate_auth_cookie($user, $expiration, $scheme = 'auth', $token = '') { $GLOBALS['lb']['minted'][] = $expiration - time(); return "$user|$scheme|$token"; }
            $GLOBALS['lb'] = ['user' => 7, 'token' => 'tok', 'app' => null, 'cookie_user' => 7, 'minted' => []];"#,
        )?;
        let cookies = PhpLoopbackCookies;
        let minted = cookies
            .mint()
            .ok_or_else(|| "no cookie for a cookie session".to_owned())?;
        check(minted.cookie_name == "wordpress_sec_abc", || {
            format!("named {}", minted.cookie_name)
        })?;
        check(minted.cookie_value.as_str() == "7|secure_auth|tok", || {
            "the session's secure auth cookie".into()
        })?;
        check(!format!("{minted:?}").contains("tok"), || {
            "the value printed".into()
        })?;
        let lifetime = text(&run(php, "return (string) $GLOBALS['lb']['minted'][0];")?);
        check(matches!(lifetime.as_str(), "119" | "120"), || {
            format!("lasts {lifetime}")
        })?;
        for (setting, why) in [
            (
                "$GLOBALS['lb']['app'] = 'b5e9c1d2';",
                "an application password",
            ),
            ("$GLOBALS['lb']['token'] = '';", "no session token"),
            (
                "$GLOBALS['lb']['cookie_user'] = false;",
                "no logged_in cookie",
            ),
            (
                "$GLOBALS['lb']['cookie_user'] = 8;",
                "someone else's cookie",
            ),
            ("$GLOBALS['lb']['user'] = 0;", "nobody signed in"),
        ] {
            run(
                php,
                &format!(
                    "$GLOBALS['lb'] = ['user' => 7, 'token' => 'tok', 'app' => null, 'cookie_user' => 7, 'minted' => []]; {setting}"
                ),
            )?;
            check(cookies.mint().is_none(), || format!("minted for {why}"))?;
        }
        run(php, "unset($GLOBALS['lb']);")?;
        Ok(())
    })
}

/// `user_option()` is `get_user_option()`: its `get_user_option_{$option}` filter changes the answer.
fn case_user_option_filter(php: &Php) -> Result<(), String> {
    restored(php, || {
        let helpers = PhpExtensionHelpers::new();
        run(
            php,
            "if (!function_exists('get_user_option')) { function get_user_option($option, $user = 0) { $stored = $GLOBALS['user_options'][$option] ?? false; return apply_filters(\"get_user_option_{$option}\", $stored, $option, (object) ['ID' => 7]); } }
             $GLOBALS['user_options'] = ['wporg_favorites' => 'jo'];
             function acme_favorites($result, $option, $user) { return $result . '-' . $option . '-' . $user->ID; }
             add_filter('get_user_option_wporg_favorites', 'acme_favorites', 10, 3);",
        )?;
        let user = helpers.user_option("wporg_favorites");
        run(
            php,
            "remove_filter('get_user_option_wporg_favorites', 'acme_favorites', 10); unset($GLOBALS['user_options']);",
        )?;
        check(user == "jo-wporg_favorites-7", || format!("got {user:?}"))?;
        check(helpers.user_option("missing").is_empty(), || {
            "false is an empty string".into()
        })
    })
}

fn case_has_callbacks_except(php: &Php) -> Result<(), String> {
    restored(php, || {
        let helpers = PhpExtensionHelpers::new();
        run(
            php,
            "function acme_known() {} function acme_other() {} class Acme { public static function run() {} } add_filter('acme_hook', 'acme_known', 10); add_filter('acme_hook', ['Acme', 'run'], 5);",
        )?;
        let known = [("acme_known", 10), ("Acme::run", 5)];
        check(!helpers.has_callbacks_except("acme_hook", &known), || {
            "only known callbacks".into()
        })?;
        check(
            helpers.has_callbacks_except("acme_hook", &[("acme_known", 10)]),
            || "the method is not excepted".into(),
        )?;
        check(
            helpers.has_callbacks_except("acme_hook", &[("acme_known", 9), ("Acme::run", 5)]),
            || "a known name at another priority".into(),
        )?;
        run(php, "add_filter('acme_hook', 'acme_other', 10);")?;
        check(helpers.has_callbacks_except("acme_hook", &known), || {
            "another callback".into()
        })?;
        check(!helpers.has_callbacks_except("acme_none", &known), || {
            "an empty hook".into()
        })?;
        check(helpers.take_failure().is_none(), || "a failure kept".into())
    })
}

fn case_answer_builders(php: &Php) -> Result<(), String> {
    use std::collections::BTreeMap;

    restored(php, || {
        run(
            php,
            r#"
            function acme_import_part($item, $query) {
                echo 'printed';
                return ['acme' => $item, 'view' => $query['view']];
            }
            function acme_builders($builders) {
                $builders['acme-import'] = $builders['import'];
                $builders['import'] = 'acme_import_part';
                $builders['number'] = 42;
                $builders['nothing'] = 'no_such_function';
                $builders['other'] = 'ss-admin:theme/theme-install';
                $builders['throws'] = function ($item, $query) { throw new Error('secret'); };
                $builders['dies'] = function ($item, $query) { wp_die('<b>No</b>', '', 403); };
                $builders['text'] = function ($item, $query) { return 'x'; };
                $builders['nested'] = function ($item, $query) { return ['rows' => [], 'meta' => new stdClass()]; };
                return $builders;
            }
            add_filter('wp_admin_plugin_answer_builders', 'acme_builders');
            "#,
        )?;
        let filtered = PhpAnswerBuilders
            .filtered(BuilderFamily::Plugin, &["import"])
            .map_err(|failure| format!("{failure:?}"))?;
        let kinds: Vec<(String, String)> = filtered
            .iter()
            .map(|(screen, entry)| {
                let kind = match entry {
                    BuilderEntry::Default(name) => format!("default {name}"),
                    BuilderEntry::Callable(_) => "callable".to_owned(),
                };
                (screen.clone(), kind)
            })
            .collect();
        let want: Vec<(String, String)> = [
            ("import", "callable"),
            ("acme-import", "default import"),
            ("throws", "callable"),
            ("dies", "callable"),
            ("text", "callable"),
            ("nested", "callable"),
        ]
        .iter()
        .map(|(a, b)| ((*a).to_owned(), (*b).to_owned()))
        .collect();
        check(kinds == want, || format!("filtered: {kinds:?}"))?;
        let callable = |screen: &str| {
            filtered
                .iter()
                .find_map(|(listed, entry)| match entry {
                    BuilderEntry::Callable(builder) if listed == screen => Some(builder.clone()),
                    _ => None,
                })
                .expect("a callable")
        };
        let query = BTreeMap::from([("view".to_owned(), "all".to_owned())]);
        // A PHP callable replaces the default; what it prints is discarded.
        let part = callable("import").build("akismet/akismet.php", &query);
        let expected = indexmap::IndexMap::from([
            ("acme".to_owned(), Neutral::from("akismet/akismet.php")),
            ("view".to_owned(), Neutral::from("all")),
        ]);
        check(part == Ok(expected), || format!("import: {part:?}"))?;
        let thrown = callable("throws").build("x", &query);
        check(thrown == Err(ExtError::php_error("secret")), || {
            format!("throws: {thrown:?}")
        })?;
        let died = callable("dies").build("x", &query);
        check(
            died == Err(ExtError::new("wp_die", "<b>No</b>", 403)),
            || format!("dies: {died:?}"),
        )?;
        let text = callable("text").build("x", &query);
        let expected = indexmap::IndexMap::from([("0".to_owned(), Neutral::from("x"))]);
        check(text == Ok(expected), || format!("text: {text:?}"))?;
        // A nested empty array is `[]`, as `json_encode()` writes it; an empty `stdClass` stays `{}`.
        let nested = callable("nested").build("x", &query);
        let expected = indexmap::IndexMap::from([
            ("rows".to_owned(), Neutral::List(Vec::new())),
            ("meta".to_owned(), Neutral::Map(Default::default())),
        ]);
        check(nested == Ok(expected), || format!("nested: {nested:?}"))?;
        run(
            php,
            "remove_filter('wp_admin_plugin_answer_builders', 'acme_builders');",
        )?;
        // The theme filter, unfiltered, keeps its default.
        let themes = PhpAnswerBuilders
            .filtered(BuilderFamily::Theme, &["theme-install"])
            .map_err(|failure| format!("{failure:?}"))?;
        check(
            matches!(themes.as_slice(), [(screen, BuilderEntry::Default(name))] if screen == "theme-install" && name == "theme-install"),
            || "the theme default".into(),
        )
    })
}

// ---- Web requests ---------------------------------------------------------------------------------------------------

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

/// Serves `code` (after the stand-ins) as a web request: the status, the headers and the body.
fn serve(php: &Php, code: &str) -> Result<(u16, Vec<String>, String), String> {
    serve_ending(php, code, Ending::Normal)
}

/// How a served script is expected to end.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Ending {
    Normal,
    /// On a fatal error.
    Fatal,
    /// On an uncaught `Error`.
    Uncaught,
}

/// [`serve`], the script expected to end as `ending` says; the answer is still read.
fn serve_ending(
    php: &Php,
    code: &str,
    ending: Ending,
) -> Result<(u16, Vec<String>, String), String> {
    let dir = std::env::temp_dir().join(format!("ss-admin-extensions-{}", std::process::id()));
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
            ("REQUEST_METHOD".into(), "POST".into()),
            (
                "REQUEST_URI".into(),
                "/wp-json/ss-admin-api/v1/plugins/activate".into(),
            ),
        ],
        ..Collected::default()
    };
    let served = php.serve(&mut request, &script);
    let _ = std::fs::remove_dir_all(&dir);
    match served.result {
        Err(speedyspec_php::PhpError::Fatal { .. }) if ending == Ending::Fatal => {}
        Err(speedyspec_php::PhpError::Exception { class, .. })
            if ending == Ending::Uncaught && class == "Error" => {}
        other => {
            other.map_err(|e| e.to_string())?;
        }
    }
    Ok((
        request.status,
        request.headers,
        String::from_utf8_lossy(&request.body).into_owned(),
    ))
}

/// The answer is `status` with the JSON `want`, and no `Location` header.
fn json_answer(served: (u16, Vec<String>, String), status: u16, want: &str) -> Result<(), String> {
    let (got, headers, body) = served;
    check(
        got == status
            && headers
                .iter()
                .any(|h| h.starts_with("Content-Type: application/json"))
            && !headers.iter().any(|h| h.starts_with("Location"))
            && body == want,
        || format!("{got} {headers:?}\n{body}"),
    )
}

/// `wp_redirect()` inside a write that records redirects returns `false` and sends nothing; without recording it goes
/// on.
fn case_drops_redirects(php: &Php) -> Result<(), String> {
    let (status, headers, body) = serve(
        php,
        "echo test_write_redirect(true), '|', serialize($GLOBALS['redirected'] ?? null), '|', test_state() === $GLOBALS['before'] ? 'restored' : 'changed';",
    )?;
    check(
        status == 200
            && !headers.iter().any(|h| h.starts_with("Location"))
            && body == "false|N;|restored",
        || format!("{status} {headers:?}\n{body}"),
    )?;
    let (_, headers, body) = serve(php, "echo test_write_redirect(false);")?;
    check(
        body == "true" && headers.iter().any(|h| h == "Location: /x"),
        || format!("unrecorded: {headers:?}\n{body}"),
    )
}

/// Extension code that echoes and exits under the native callback: the script ends, and the shutdown function answers
/// the route's exit answer with the recorded redirect; what was buffered (the route's buffer, which the write runner
/// opens) is discarded and the redirect is not sent.
fn case_guard_exit(php: &Php) -> Result<(), String> {
    json_answer(
        serve(
            php,
            "ob_start(); test_guard_exit(\"wp_redirect('/after'); wp_redirect('/later'); echo '<html>leaked</html>'; ob_start(); echo 'more'; exit;\");
             echo 'unreached';",
        )?,
        200,
        r#"{"ending":"exited","redirected":"\/after"}"#,
    )?;
    json_answer(
        serve(
            php,
            "ob_start(); test_guard_exit(\"echo '<html>leaked</html>'; exit;\"); echo 'unreached';",
        )?,
        200,
        r#"{"ending":"exited","redirected":null}"#,
    )
}

/// The same inside a write runner that records redirects (as a route runs it).
fn case_guard_exit_in_write(php: &Php) -> Result<(), String> {
    json_answer(
        serve(
            php,
            "test_write_guard_exit(\"wp_redirect('/inner'); echo 'leaked'; exit;\"); echo 'unreached';",
        )?,
        200,
        r#"{"ending":"exited","redirected":"\/inner"}"#,
    )
}

/// Armed, a request that ends before the REST server echoes its answer answers the armed JSON (no error text after
/// it): on a fatal error (a redeclaration, `E_COMPILE_ERROR`), and on an uncaught `Error` (one a later REST filter
/// throws), which this runtime does not record in `error_get_last()`.
fn case_armed_answer(php: &Php) -> Result<(), String> {
    let want =
        r#"{"code":"plugin_activation_fatal","message":"The plugin generated a fatal error."}"#;
    json_answer(
        serve_ending(
            php,
            "ini_set('log_errors', '0'); ob_start(); echo 'printed'; test_arm(); eval('function test_state() {}');",
            Ending::Fatal,
        )?,
        500,
        want,
    )?;
    json_answer(
        serve_ending(
            php,
            "ini_set('log_errors', '0'); ob_start(); echo 'printed'; test_arm(); apply_filters('rest_post_dispatch', null); undefined_function();",
            Ending::Uncaught,
        )?,
        500,
        want,
    )
}

/// Not armed, or closed once the REST server echoes or serves the answer, the request is left alone; arming turns
/// `display_errors` off.
fn case_unarmed_fatal(php: &Php) -> Result<(), String> {
    let (_, _, body) = serve(
        php,
        "test_arm(); apply_filters('rest_pre_echo_response', []); echo 'fine', ini_get('display_errors');",
    )?;
    check(body == "fine0", || format!("closed at the echo: {body}"))?;
    let (_, _, body) = serve(
        php,
        "test_arm(); apply_filters('rest_pre_serve_request', true, null, null, null); echo 'served';",
    )?;
    check(body == "served", || format!("closed as served: {body}"))?;
    let (_, headers, body) = serve_ending(
        php,
        "ini_set('log_errors', '0'); test_arm(); apply_filters('rest_pre_echo_response', []); echo 'x'; undefined_function();",
        Ending::Uncaught,
    )?;
    check(
        !headers
            .iter()
            .any(|h| h.starts_with("Content-Type: application/json")),
        || format!("an error after the echo: {headers:?}\n{body}"),
    )?;
    let (_, headers, body) = serve_ending(
        php,
        "ini_set('log_errors', '0'); ini_set('display_errors', '0'); echo 'x'; eval('function test_state() {}');",
        Ending::Fatal,
    )?;
    check(
        !headers
            .iter()
            .any(|h| h.starts_with("Content-Type: application/json")),
        || format!("unarmed: {headers:?}\n{body}"),
    )
}

// ---- plugins/activate over the PHP edge -------------------------------------------------------------------------

/// Everyone may do everything.
struct Everyone;

impl speedyspec_operation_contracts::Identity for Everyone {
    fn can(&self, _: Option<u64>, _: &str, _: &[Neutral]) -> bool {
        true
    }
}

/// `wp_create_nonce()`: `n-{action}`.
struct EdgeNonces;

impl Nonces for EdgeNonces {
    fn create(&self, action: &str) -> String {
        format!("n-{action}")
    }
    fn verify(&self, _: &str, _: &str) -> Option<u8> {
        None
    }
}

/// `hello/hello.php`, whose activation runs `code` as plugin code: a PHP throwable that escapes is reported with the
/// code [`thrown_error`] gives it.
struct EdgePlugins {
    code: String,
}

impl Plugins for EdgePlugins {
    fn all(&self) -> Vec<PluginData> {
        Vec::new()
    }
    fn in_folder(&self, _: &str) -> Vec<PluginData> {
        Vec::new()
    }
    fn data(&self, _: &PluginFile) -> PluginData {
        PluginData::default()
    }
    fn validate(&self, file: &str) -> Result<PluginFile, PluginError> {
        Ok(PluginFile::for_tests(file))
    }
    fn is_active(&self, _: &PluginFile) -> bool {
        false
    }
    fn is_active_for_network(&self, _: &PluginFile) -> bool {
        false
    }
    fn is_network_only(&self, _: &PluginFile) -> bool {
        false
    }
    fn activate(&self, _: &PluginFile, _: bool) -> Result<(), PluginError> {
        extension_code(&self.code)
            .map(drop)
            .map_err(|error| PluginError {
                code: error.code,
                message: error.message,
                data: PhpValue::Null,
            })
    }
    fn deactivate(&self, _: &[PluginFile], _: Option<bool>) {}
    fn resume(&self, _: &PluginFile) -> Result<(), PluginError> {
        Ok(())
    }
    fn delete(&self, _: &[PluginFile], _: &Resolved) -> DeleteOutcome {
        DeleteOutcome::Failed
    }
    fn clean_cache(&self, _: bool) {}
    fn files(&self, _: &PluginFile) -> Vec<String> {
        Vec::new()
    }
    fn editable_extensions(&self, _: &PluginFile) -> Vec<String> {
        Vec::new()
    }
}

/// `POST plugins/activate` for `hello/hello.php`, as the operation's handler answers it, over the PHP adapters, the
/// plugin's activation running `code`.
fn activate_route(code: String) -> AdminReply {
    let factory: ExtensionPortsFactory = Rc::new(move || ExtensionPorts {
        identity: Rc::new(Everyone),
        options: Rc::new(PhpOptions),
        network_options: Rc::new(PhpNetworkOptions),
        meta: Rc::new(PhpMetadata),
        hooks: Rc::new(PhpShellHooks),
        builders: Rc::new(PhpAnswerBuilders),
        helpers: Rc::new(PhpExtensionHelpers::new()),
        writes: Rc::new(PhpWriteRunner),
        guard: Rc::new(PhpExtensionGuard::new()),
        files: Rc::new(PhpRequestFiles),
        loopback: Rc::new(PhpLoopbackCookies),
        bulk: Rc::new(PhpPluginBulkActions),
        classic: Rc::new(PhpClassicEnvironment::new(None, None, None)),
        screens: None,
        nonces: Some(Rc::new(EdgeNonces)),
        plugins: Some(Rc::new(EdgePlugins { code: code.clone() })),
        themes: None,
        filesystem: None,
        file_editor: None,
        upgrader: None,
        packages: None,
        update_checks: None,
        auto_updates: None,
        directory: None,
        multisite: false,
    });
    let operation = extensions_operations(factory)
        .into_iter()
        .find(|o| o.spec.name.as_str() == PLUGINS_ACTIVATE)
        .expect("the activate operation");
    let call = AdminCall {
        route: RouteName::new(PLUGINS_ACTIVATE).expect("a route name"),
        method: RestMethod::Post,
        path_params: BTreeMap::new(),
        query: BTreeMap::new(),
        body: Neutral::map([("plugin", Neutral::from("hello/hello.php"))]),
        user: Some(1),
        headers: BTreeMap::new(),
        raw_body: Vec::new(),
    };
    operation.handler.handle(&call).expect("an answer")
}

/// The fatal error's JSON, as the route and the shutdown function answer it.
const ACTIVATION_FATAL: &str = r#"{"code":"plugin_activation_fatal","message":"Plugin could not be activated because it triggered a fatal error.","data":{"status":500,"redirect":"plugins.php?error=true&plugin=hello%2Fhello.php&plugin_status=all&paged=1&s&_error_nonce=n-plugin-activation-error_hello\/hello.php","location":null}}"#;

/// A plugin that redirects, prints and exits while it activates: the script ends, and the shutdown function answers
/// the redirect's target as JSON (the list's without one), with no `Location` header and nothing the plugin printed.
fn case_activate_exit(php: &Php) -> Result<(), String> {
    json_answer(
        serve(
            php,
            "test_activate(\"wp_redirect('https://site.test/wp-admin/options-general.php?page=hi'); echo '<html>leaked</html>'; exit;\");
             echo 'unreached';",
        )?,
        200,
        r#"{"redirect":"options-general.php?page=hi","location":null}"#,
    )?;
    json_answer(
        serve(php, "test_activate(\"echo 'x'; exit;\");")?,
        200,
        r#"{"redirect":"plugins.php?plugin_status=all&paged=1&s=","location":null}"#,
    )
}

/// A plugin that ends the script on a fatal error while it activates: the shutdown function answers the fatal error.
fn case_activate_fatal_ending(php: &Php) -> Result<(), String> {
    json_answer(
        serve_ending(
            php,
            "ini_set('log_errors', '0'); test_activate(\"echo 'printed'; eval('function test_state() {}');\"); echo 'unreached';",
            Ending::Fatal,
        )?,
        500,
        ACTIVATION_FATAL,
    )
}

/// A guarded activate that completes normally arms the answer guard with the route's reply. The native Rust REST
/// server then fires `rest_pre_serve_request` with `false` (`PhpRestHooks::pre_serve`) but never
/// `rest_pre_echo_response`, and sends its answer: the one `rest_post_dispatch` filtered, not the armed reply. That
/// answer, still in an output buffer when the script ends, is the only one sent: the guard closed when the serve filter
/// ran, so the shutdown function neither drops it nor sends the armed reply after it.
fn case_native_server_answer_once(php: &Php) -> Result<(), String> {
    let (status, headers, body) = serve(
        php,
        r#"test_activate("return;");
           $served = apply_filters('rest_pre_serve_request', false, null, null, null);
           ob_start();
           echo $served ? 'served' : '{"filtered":true}';"#,
    )?;
    check(
        status == 200
            && body == r#"{"filtered":true}"#
            && !headers
                .iter()
                .any(|h| h.starts_with("Content-Type: application/json")),
        || {
            format!(
                "{status} {headers:?}
{body}"
            )
        },
    )
}

/// A plugin that throws an `Error` while it activates: the route answers the fatal error itself, the error's message
/// never in it, and everything is put back but `display_errors`, which the armed answer guard turns off for the rest
/// of the request (nothing may follow the JSON answer).
fn case_activate_thrown(php: &Php) -> Result<(), String> {
    php.restart_request().map_err(|e| e.to_string())?;
    run(php, WORDPRESS)?;
    run(php, "test_request();")?;
    let state = "$s = unserialize(test_state()); unset($s[1]); return serialize($s);";
    let before = run(php, state)?;
    let reply = activate_route("echo 'printed'; throw new Error('boom');".into());
    // The REST server echoes the answer: the answer guard closes.
    run(php, "apply_filters('rest_pre_echo_response', []);")?;
    let after = run(php, state)?;
    check(before == after, || {
        format!("not restored\n  before {before:?}\n  after  {after:?}")
    })?;
    let display = run(php, "return ini_get('display_errors');")?;
    check(text(&display) == "0", || {
        format!("display_errors {display:?}")
    })?;
    check(
        reply.status == 500
            && reply.body.get("code") == Some(&Neutral::from("plugin_activation_fatal")),
        || format!("{reply:?}"),
    )?;
    check(!format!("{reply:?}").contains("boom"), || {
        "the error's message leaked".into()
    })
}

// ---- The plugins' bulk handlers ------------------------------------------------------------------------------------

/// The classic `plugins` screen, as `plugins/bulk` enters it, its query the list's.
fn plugins_entry() -> ScreenEntry {
    ScreenEntry {
        screen_id: "plugins".into(),
        query: BTreeMap::from([("plugin_status".to_owned(), "active".to_owned())]),
        pagenow: Some("plugins.php".into()),
        hook_suffix: Some("plugins.php".into()),
        plugin_page: None,
        title: None,
        parent_file: None,
        submenu_file: None,
        typenow: None,
        page_hook: None,
    }
}

/// Runs the bulk handlers in the classic `plugins` screen (entered without a screen area: the handlers need none).
fn run_bulk(action: &str) -> Result<BulkOutcome, String> {
    let classic = PhpClassicEnvironment::new(None, None, None);
    let scope = classic
        .enter(&plugins_entry(), None)
        .map_err(|e| e.to_string())?;
    Ok(PhpPluginBulkActions.run(
        scope.as_ref(),
        "https://site.test/wp-admin/plugins.php?x=1",
        action,
        &["a/a.php".into(), "b/b.php".into()],
        exit_answer(),
    ))
}

/// Each handler runs on its own, in the screen's request: what it returns passes on; one that throws or dies passes
/// the value on unchanged; the first redirect is kept and stops its handler, nothing is sent; what they print is
/// discarded; and the filters, the buffers, `$_POST`, `$_REQUEST` and the request URI are put back.
fn case_bulk_isolated(php: &Php) -> Result<(), String> {
    let (outcome, uri) = restored(php, || {
        run(
            php,
            r#"
            $_SERVER['REQUEST_URI'] = '/wp-json/ss-admin-api/v1/plugins/bulk';
            add_filter('handle_bulk_actions-plugins', function ($url, $action, $plugins) {
                echo 'printed';
                return $url . '&a=' . $action . '&n=' . count($plugins) . '&uri=' . urlencode($_SERVER['REQUEST_URI']);
            }, 10, 3);
            add_filter('handle_bulk_actions-plugins', function ($url) { ob_start(); echo 'x'; throw new Error('boom'); }, 11);
            add_filter('handle_bulk_actions-plugins', function ($url) { wp_die('no'); }, 12);
            add_filter('handle_bulk_actions-plugins', function ($url) { wp_redirect('https://site.test/wp-admin/admin.php?page=mine'); exit; }, 13);
            add_filter('handle_bulk_actions-plugins', function ($url) { wp_redirect('/second'); return 'never'; }, 14);
            add_filter('handle_bulk_actions-plugins', function ($url) { return $url . '&last=1'; }, 15);
            "#,
        )?;
        let outcome = run_bulk("mine")?;
        let uri = run(php, "return $_SERVER['REQUEST_URI'];")?;
        Ok((outcome, text(&uri)))
    })?;
    let want = BulkOutcome {
        location: Some(
            "https://site.test/wp-admin/plugins.php?x=1&a=mine&n=2&uri=%2Fwp-admin%2Fplugins.php%3Fplugin_status%3Dactive&last=1"
                .into(),
        ),
        redirect: Some("https://site.test/wp-admin/admin.php?page=mine".into()),
        exited: false,
    };
    check(outcome == want, || format!("{outcome:?}"))?;
    check(uri == "/wp-json/ss-admin-api/v1/plugins/bulk", || {
        format!("request URI {uri}")
    })?;
    let sent = run(php, "return serialize($GLOBALS['redirected'] ?? null);")?;
    check(text(&sent) == "N;", || format!("sent {sent:?}"))?;
    // A handler that leaves no string, and no handler at all.
    let outcome = restored(php, || {
        run(
            php,
            "add_filter('handle_bulk_actions-plugins', function () { return false; });",
        )?;
        run_bulk("mine")
    })?;
    check(
        outcome.location.is_none() && outcome.redirect.is_none(),
        || format!("{outcome:?}"),
    )?;
    let outcome = restored(php, || run_bulk("mine"))?;
    check(
        outcome.location.as_deref() == Some("https://site.test/wp-admin/plugins.php?x=1"),
        || format!("{outcome:?}"),
    )
}

/// As `plugins/bulk` runs them: inside the write runner (dies only, redirects passed on), in the classic screen, each
/// handler isolated. A handler's `wp_die()`, its `wp_redirect()` + `exit` and its throw each fail that handler alone:
/// the others run, the write is neither `plugin_write_died` nor `plugin_write_failed`, nothing is sent, and the write
/// runner still takes a `wp_die()` once the handlers are done (the nested interceptions left its slot innermost).
/// Afterwards the die and redirect filters, the buffers, `$_POST` and `$_REQUEST` are as they were, and a later
/// recording write records its redirect (the redirect filter's users are back to none).
fn case_bulk_inside_write_runner(php: &Php) -> Result<(), String> {
    let (answer, outcome, ran) = restored(php, || {
        run(
            php,
            r#"
            add_filter('handle_bulk_actions-plugins', function ($url) { $GLOBALS['ran'][] = 'die'; wp_die('no'); }, 10);
            add_filter('handle_bulk_actions-plugins', function ($url) { $GLOBALS['ran'][] = 'redirect'; wp_redirect('https://site.test/wp-admin/admin.php?page=mine'); exit; }, 11);
            add_filter('handle_bulk_actions-plugins', function ($url) { $GLOBALS['ran'][] = 'throw'; throw new RuntimeException('boom'); }, 12);
            add_filter('handle_bulk_actions-plugins', function ($url) { $GLOBALS['ran'][] = 'last'; return $url . '&last=1'; }, 13);
            "#,
        )?;
        let mut outcome = None;
        let answer = PhpWriteRunner.run("plugin", false, &mut || {
            let ran = run_bulk("mine").map_err(|why| ExtError::new("not_run", why, 500))?;
            outcome = Some(ran);
            Ok(Neutral::Null)
        });
        let ran = run(php, "return implode(',', $GLOBALS['ran'] ?? []);")?;
        Ok((answer, outcome, text(&ran)))
    })?;
    check(answer == Ok(Neutral::Null), || {
        format!("the write: {answer:?}")
    })?;
    check(ran == "die,redirect,throw,last", || format!("ran {ran}"))?;
    let want = BulkOutcome {
        location: Some("https://site.test/wp-admin/plugins.php?x=1&last=1".into()),
        redirect: Some("https://site.test/wp-admin/admin.php?page=mine".into()),
        exited: false,
    };
    check(outcome.as_ref() == Some(&want), || format!("{outcome:?}"))?;
    let sent = run(php, "return serialize($GLOBALS['redirected'] ?? null);")?;
    check(text(&sent) == "N;", || format!("sent {sent:?}"))?;

    // The write runner's own slot is innermost again once the handlers are done.
    let answer = restored(php, || {
        Ok(PhpWriteRunner.run("plugin", false, &mut || {
            run_bulk("mine").map_err(|why| ExtError::new("not_run", why, 500))?;
            extension_code("wp_die('after');")
        }))
    })?;
    check(
        answer == Err(ExtError::new("plugin_write_died", "after", 500)),
        || format!("a die after the handlers: {answer:?}"),
    )?;

    // The redirect filter's users are back to none: a recording write adds it again and records.
    let answer = restored(php, || {
        Ok(PhpWriteRunner.run("plugin", true, &mut || {
            extension_code("return var_export(wp_redirect('/x'), true);")
        }))
    })?;
    check(answer == Ok(Neutral::from("false")), || {
        format!("a later recording write: {answer:?}")
    })?;
    let sent = run(php, "return serialize($GLOBALS['redirected'] ?? null);")?;
    check(text(&sent) == "N;", || format!("sent {sent:?}"))
}

/// The extension guard inside the write runner, as `plugins/activate` runs it: the guard records the first redirect
/// (nothing is sent, the code goes on), and a `wp_die()` after it is the write runner's (`plugin_write_died`), since
/// the guard takes no dies. Everything is put back afterwards.
fn case_guard_inside_write_runner(php: &Php) -> Result<(), String> {
    let guard = PhpExtensionGuard::new();
    let answer = restored(php, || {
        Ok(PhpWriteRunner.run("plugin", true, &mut || match guard.run(
            GuardContext::Activate,
            exit_answer(),
            &mut || {
                extension_code(
                    "$GLOBALS['went_on'] = wp_redirect('https://site.test/a'); wp_die('<b>No</b>', '', 403);",
                )
            },
        ) {
            Guarded::Done(result) => result,
            other => Ok(Neutral::from(format!("{other:?}"))),
        }))
    })?;
    check(
        answer == Err(ExtError::new("plugin_write_died", "No", 403)),
        || format!("{answer:?}"),
    )?;
    check(
        guard.redirected() == Some("https://site.test/a".into()),
        || format!("redirected {:?}", guard.redirected()),
    )?;
    let went_on = run(php, "return var_export($GLOBALS['went_on'] ?? null, true);")?;
    check(text(&went_on) == "false", || {
        format!("wp_redirect gave {went_on:?}")
    })?;
    let sent = run(php, "return serialize($GLOBALS['redirected'] ?? null);")?;
    check(text(&sent) == "N;", || format!("sent {sent:?}"))
}

/// A handler that prints and exits under the native callback: the script ends, and the shutdown function answers the
/// exit answer as JSON, with nothing the handler printed.
fn case_bulk_exit(php: &Php) -> Result<(), String> {
    json_answer(
        serve(
            php,
            "add_filter('handle_bulk_actions-plugins', function ($url) { echo '<html>leaked</html>'; exit; });
             test_bulk(); echo 'unreached';",
        )?,
        200,
        r#"{"ending":"exited","redirected":null}"#,
    )
}

/// Runs the edge from native functions, as the admin API's REST callback does.
struct Edge;

fn arg_text(args: &[Value], at: usize) -> String {
    args.get(at).map(text).unwrap_or_default()
}

impl NativeArea for Edge {
    fn functions(&self) -> Vec<speedyspec_php::ext_php_rs::builders::FunctionBuilder<'static>> {
        let write_redirect = speedyspec_php::native::function("test_write_redirect", |args| {
            let record = matches!(args.first(), Some(Value::Bool(true)));
            let _ = speedyspec_php::set_global(
                "before",
                &speedyspec_php::call(&Value::Str("test_state".into()), &[])
                    .map_err(|e| NativeError::throw("Error", e.to_string()))?,
            );
            let answer = PhpWriteRunner.run("plugin", record, &mut || {
                extension_code("return var_export(wp_redirect('/x'), true);")
            });
            Ok(Value::Str(match answer {
                Ok(Neutral::String(value)) => value,
                Ok(other) => format!("{other:?}"),
                Err(error) => error.to_string(),
            }))
        });
        let guard_exit = speedyspec_php::native::function("test_guard_exit", |args| {
            let code = arg_text(args, 0);
            let result =
                PhpExtensionGuard::new().run(GuardContext::Activate, exit_answer(), &mut || {
                    extension_code(&code)
                });
            Ok(Value::Str(format!("{result:?}")))
        });
        let write_guard_exit = speedyspec_php::native::function("test_write_guard_exit", |args| {
            let code = arg_text(args, 0);
            let guard = PhpExtensionGuard::new();
            let answer = PhpWriteRunner.run("plugin", true, &mut || match guard.run(
                GuardContext::Activate,
                exit_answer(),
                &mut || extension_code(&code),
            ) {
                Guarded::Done(result) => result,
                other => Ok(Neutral::from(format!("{other:?}"))),
            });
            Ok(Value::Str(format!("{answer:?}")))
        });
        let arm = speedyspec_php::native::function("test_arm", |_| {
            PhpExtensionGuard::new().arm_answer(
                500,
                &Neutral::map([
                    ("code", Neutral::from("plugin_activation_fatal")),
                    (
                        "message",
                        Neutral::from("The plugin generated a fatal error."),
                    ),
                ]),
            );
            Ok(Value::Null)
        });
        let activate = speedyspec_php::native::function("test_activate", |args| {
            let reply = activate_route(arg_text(args, 0));
            Ok(Value::Str(format!("{} {:?}", reply.status, reply.body)))
        });
        let bulk = speedyspec_php::native::function("test_bulk", |_| {
            let outcome = run_bulk("mine").map_err(|e| NativeError::throw("Error", e))?;
            Ok(Value::Str(format!("{outcome:?}")))
        });
        vec![
            write_redirect,
            guard_exit,
            write_guard_exit,
            arm,
            activate,
            bulk,
        ]
    }
}

fn main() -> ExitCode {
    let container = Rc::new(Container::new());
    let hooks = WpHooksArea::new(container.clone(), Rc::new(MemoryHookStore::new()));
    let admin = AdminArea::new(container.clone(), Rc::new(|_| Value::Null));
    let areas: Vec<Rc<dyn NativeArea>> = vec![Rc::new(hooks), Rc::new(admin), Rc::new(Edge)];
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
    let mut failed = 0;
    for (name, case) in CASES {
        match case(&php) {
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
