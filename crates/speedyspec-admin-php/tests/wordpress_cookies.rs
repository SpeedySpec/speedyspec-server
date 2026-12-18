//! The JWT is the session: the admin API never gives out WordPress's login cookies, and never lets them decide who a
//! bearer request is for.
//!
//! - A password change on an admin API request (`wp_update_user()`'s auth cookie refresh, the users area's
//!   `AuthCookieRefresh` port) reads no cookie and sends none, whatever is bound at the port: a native
//!   `wp_set_auth_cookie()`, or a binding made later in the request. Off the admin API the refresh is WordPress's.
//! - A bearer request that also carries a WordPress login cookie, and no REST nonce, is the bearer's user: the stray
//!   cookie neither replaces the bearer nor sends the request through the cookie nonce check (which would make it
//!   user 0). A refused bearer is refused, cookie or not. Without a bearer, cookies work as in WordPress.
//!
//! PHP boots once per process, so this file has its own `main()` (`harness = false`).

use std::cell::RefCell;
use std::process::ExitCode;
use std::rc::Rc;

use speedyspec_admin_php::AdminArea;
use speedyspec_container::{Container, Lifetime};
use speedyspec_hooks::Value;
use speedyspec_hooks_memory::MemoryHooks;
use speedyspec_php::{BootOptions, NativeArea, Php};
use speedyspec_php_serialize::PhpValue;
use speedyspec_wp_hooks_memory::MemoryHookStore;
use speedyspec_wp_hooks_php::WpHooksArea;
use speedyspec_wp_users_contracts::{
    AUTH_COOKIE_REFRESH, AuthCookieRefresh, SESSION_TOKENS, SessionClaims, SessionMethod,
    SessionTokens, SignedIn, TokenIssueError, TokenRejected, UserError, UserId,
};

/// The bearer's user.
const BEARER_USER: i64 = 7;
/// A session token [`FakeTokens`] verifies, for [`BEARER_USER`].
const GOOD: &str = "jwt.7.verifier-7";
/// The user of the stray WordPress login cookie.
const COOKIE_USER: i64 = 9;

/// Verifies [`GOOD`]; refuses anything else.
struct FakeTokens;

impl SessionTokens for FakeTokens {
    fn issue(&self, _: &SignedIn, _: SessionMethod) -> Result<String, TokenIssueError> {
        Err(TokenIssueError::Random("not in this test".into()))
    }
    fn verify(&self, token: &str) -> Result<SessionClaims, TokenRejected> {
        if token != GOOD {
            return Err(TokenRejected::Signature);
        }
        Ok(SessionClaims {
            user: UserId(BEARER_USER),
            session: "verifier-7".into(),
            method: SessionMethod::Password,
            issued: 0,
            expires: i64::MAX,
            id: "token-1".into(),
        })
    }
}

/// An `AuthCookieRefresh` that records every call, as the native `wp_set_auth_cookie()` would send cookies.
#[derive(Default)]
struct Recorded {
    calls: RefCell<Vec<String>>,
}

impl AuthCookieRefresh for Recorded {
    fn logged_in_cookie(&self) -> Result<PhpValue, UserError> {
        self.calls.borrow_mut().push("logged_in_cookie".into());
        Ok(PhpValue::Int(1))
    }
    fn clear(&self) -> Result<(), UserError> {
        self.calls.borrow_mut().push("clear".into());
        Ok(())
    }
    fn set(&self, user_id: i64, remember: bool, _: &PhpValue) -> Result<(), UserError> {
        self.calls
            .borrow_mut()
            .push(format!("set {user_id} {remember}"));
        Ok(())
    }
}

/// How WordPress settles the current user and the REST authentication errors, with stand-ins for its cookie
/// authenticators: `wp_validate_auth_cookie` (at 10, before the bearer's 20) finds the login cookie in `$_COOKIE` and
/// notes it as `rest_cookie_collect_status()` does; `rest_cookie_check_errors` (at 100) makes a cookie request with
/// no nonce user 0. The REST route is `X-Probe-Route`, and `REST_REQUEST` is defined when there is one.
const PROBE: &str = r#"<?php
if ( ! class_exists( 'WP_Error' ) ) {
    class WP_Error {
        public function __construct( public $code = '', public $message = '', public $data = '' ) {}
    }
}
if ( ! function_exists( '__' ) ) { function __( $text, $domain = 'default' ) { return $text; } }
if ( ! empty( $_SERVER['HTTP_X_PROBE_COOKIE'] ) ) {
    $_COOKIE['wordpress_logged_in_hash'] = $_SERVER['HTTP_X_PROBE_COOKIE'];
}
function probe_auth_cookie( $user ) {
    if ( $user ) { return $user; }
    if ( 'logged-9' === ( $_COOKIE['wordpress_logged_in_hash'] ?? null ) ) {
        $GLOBALS['wp_rest_auth_cookie'] = true;
        return 9;
    }
    return $user;
}
function probe_cookie_check( $result ) {
    if ( ! empty( $result ) ) { return $result; }
    if ( true !== ( $GLOBALS['wp_rest_auth_cookie'] ?? null ) && $GLOBALS['probe_user'] ) { return $result; }
    // No nonce: "act as if it's an unauthenticated request".
    $GLOBALS['probe_user'] = 0;
    return true;
}
if ( ! empty( $_SERVER['HTTP_X_PROBE_ROUTE'] ) ) {
    $GLOBALS['wp'] = (object) [ 'query_vars' => [ 'rest_route' => $_SERVER['HTTP_X_PROBE_ROUTE'] ] ];
    define( 'REST_REQUEST', true );
}
add_filter( 'determine_current_user', 'probe_auth_cookie', 10 );
add_filter( 'rest_authentication_errors', 'probe_cookie_check', 100 );
$GLOBALS['probe_user'] = apply_filters( 'determine_current_user', false );
$errors = apply_filters( 'rest_authentication_errors', null );
if ( $errors instanceof WP_Error ) {
    $errors = [ 'code' => $errors->code, 'data' => $errors->data ];
}
echo json_encode( [ 'user' => $GLOBALS['probe_user'], 'errors' => $errors ] );
"#;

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

fn root() -> std::path::PathBuf {
    std::env::temp_dir().join(format!("ss-admin-wordpress-cookies-{}", std::process::id()))
}

struct Harness {
    php: Php,
    container: Rc<Container>,
    /// What the worker binds at `AUTH_COOKIE_REFRESH` (the users area's refresh, native once Authentication is).
    refresh: Rc<Recorded>,
}

impl Harness {
    /// Ends the request and starts the next, as the runtime does.
    fn next_request(&self) -> Result<(), String> {
        self.container.end_request();
        self.php.restart_request().map_err(|e| e.to_string())
    }

    /// Serves [`PROBE`] on REST route `route` with `headers` (`$_SERVER` names), the fake session tokens bound for
    /// the request.
    fn probe(&self, route: &str, headers: &[(&str, &str)]) -> Result<serde_json::Value, String> {
        {
            let _request = self.container.registering(Lifetime::Request);
            self.container
                .bind_port::<dyn SessionTokens>(SESSION_TOKENS, |_, _| Ok(Rc::new(FakeTokens)));
        }
        let script = root().join("cookie-probe.php");
        std::fs::write(&script, PROBE).map_err(|e| e.to_string())?;
        let uri = format!("/wp-json{route}");
        let mut request = Collected {
            params: [
                ("REQUEST_METHOD", "POST"),
                ("REQUEST_URI", uri.as_str()),
                ("SCRIPT_FILENAME", script.to_str().unwrap_or_default()),
                ("HTTP_X_PROBE_ROUTE", route),
            ]
            .iter()
            .chain(headers)
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .collect(),
            ..Collected::default()
        };
        let served = self.php.serve(&mut request, &script);
        let body = String::from_utf8_lossy(&request.body).into_owned();
        self.next_request()?;
        served.result.map_err(|e| format!("{e}: {body}"))?;
        serde_json::from_str(&body).map_err(|e| format!("{e}: {body}"))
    }

    /// In a fresh request on REST route `route`, runs what `wp_update_user()` runs when the current user changes
    /// their own password (user.php L2979-L3001) through the port the users area resolves, with `bind_later` bound at
    /// the port during the request when given. What `wp_parse_auth_cookie()` answered.
    fn change_own_password(
        &self,
        route: &str,
        bind_later: Option<Rc<Recorded>>,
    ) -> Result<PhpValue, String> {
        self.next_request()?;
        self.php
            .eval(
                "password-change",
                &format!(
                    "$GLOBALS['wp'] = (object) [ 'query_vars' => [ 'rest_route' => '{route}' ] ]; return true;"
                ),
            )
            .map_err(|e| e.to_string())?;
        if let Some(later) = bind_later {
            let _request = self.container.registering(Lifetime::Request);
            self.container
                .bind_port::<dyn AuthCookieRefresh>(AUTH_COOKIE_REFRESH, move |_, _| {
                    Ok(later.clone())
                });
        }
        let refresh = self
            .container
            .make_port::<dyn AuthCookieRefresh>(AUTH_COOKIE_REFRESH)
            .map_err(|e| e.to_string())?;
        let cookie = refresh.logged_in_cookie().map_err(|e| format!("{e:?}"))?;
        refresh.clear().map_err(|e| format!("{e:?}"))?;
        refresh
            .set(BEARER_USER, false, &PhpValue::Str(Vec::new()))
            .map_err(|e| format!("{e:?}"))?;
        self.next_request()?;
        Ok(cookie)
    }
}

fn check(ok: bool, why: impl FnOnce() -> String) -> Result<(), String> {
    if ok { Ok(()) } else { Err(why()) }
}

const USERS_ROUTE: &str = "/ss-admin-api/v1/users/7";

fn admin_api_password_change_sends_no_wordpress_cookie(h: &Harness) -> Result<(), String> {
    h.refresh.calls.borrow_mut().clear();
    let cookie = h.change_own_password(USERS_ROUTE, None)?;
    check(cookie == PhpValue::Bool(false), || {
        format!("read a cookie: {cookie:?}")
    })?;
    let calls = h.refresh.calls.borrow().clone();
    check(calls.is_empty(), || {
        format!("reached WordPress's: {calls:?}")
    })
}

fn a_later_binding_is_still_cookieless_on_the_admin_api(h: &Harness) -> Result<(), String> {
    let later = Rc::new(Recorded::default());
    h.change_own_password(USERS_ROUTE, Some(later.clone()))?;
    let calls = later.calls.borrow().clone();
    check(calls.is_empty(), || {
        format!("reached the later binding: {calls:?}")
    })
}

fn elsewhere_the_refresh_is_wordpress_own(h: &Harness) -> Result<(), String> {
    for route in ["/wp/v2/users/me", "/ss-admin-api/v10/users/7"] {
        h.refresh.calls.borrow_mut().clear();
        let cookie = h.change_own_password(route, None)?;
        let calls = h.refresh.calls.borrow().clone();
        check(
            cookie == PhpValue::Int(1) && calls == ["logged_in_cookie", "clear", "set 7 false"],
            || format!("{route}: {cookie:?} {calls:?}"),
        )?;
    }
    Ok(())
}

fn bearer_wins_over_a_stray_wordpress_cookie(h: &Harness) -> Result<(), String> {
    for route in ["/ss-admin-api/v1/router", "/wp/v2/users/me"] {
        let got = h.probe(
            route,
            &[
                ("HTTP_AUTHORIZATION", &format!("Bearer {GOOD}")),
                ("HTTP_X_PROBE_COOKIE", "logged-9"),
            ],
        )?;
        check(got["user"] == BEARER_USER && got["errors"] == true, || {
            format!("{route}: {got}")
        })?;
    }
    Ok(())
}

fn refused_bearer_with_a_cookie_is_refused(h: &Harness) -> Result<(), String> {
    let got = h.probe(
        "/ss-admin-api/v1/router",
        &[
            ("HTTP_AUTHORIZATION", "Bearer jwt.forged"),
            ("HTTP_X_PROBE_COOKIE", "logged-9"),
        ],
    )?;
    check(
        got["user"] != COOKIE_USER
            && got["errors"]["code"] == "ss_admin_invalid_session"
            && got["errors"]["data"]["status"] == 401,
        || format!("{got}"),
    )
}

fn cookie_without_bearer_is_wordpress_own(h: &Harness) -> Result<(), String> {
    // The cookie's user, then no nonce: user 0, as in WordPress.
    let got = h.probe(
        "/ss-admin-api/v1/router",
        &[("HTTP_X_PROBE_COOKIE", "logged-9")],
    )?;
    check(got["user"] == 0 && got["errors"] == true, || {
        format!("{got}")
    })
}

type Case = fn(&Harness) -> Result<(), String>;

const CASES: &[(&str, Case)] = &[
    (
        "admin_api_password_change_sends_no_wordpress_cookie",
        admin_api_password_change_sends_no_wordpress_cookie,
    ),
    (
        "a_later_binding_is_still_cookieless_on_the_admin_api",
        a_later_binding_is_still_cookieless_on_the_admin_api,
    ),
    (
        "elsewhere_the_refresh_is_wordpress_own",
        elsewhere_the_refresh_is_wordpress_own,
    ),
    (
        "bearer_wins_over_a_stray_wordpress_cookie",
        bearer_wins_over_a_stray_wordpress_cookie,
    ),
    (
        "refused_bearer_with_a_cookie_is_refused",
        refused_bearer_with_a_cookie_is_refused,
    ),
    (
        "cookie_without_bearer_is_wordpress_own",
        cookie_without_bearer_is_wordpress_own,
    ),
];

fn main() -> ExitCode {
    if let Err(err) = std::fs::create_dir_all(root()) {
        println!("FAILED: {err}");
        return ExitCode::FAILURE;
    }
    let container = Rc::new(Container::new());
    let refresh = Rc::new(Recorded::default());
    let bound = refresh.clone();
    container
        .bind_port::<dyn AuthCookieRefresh>(AUTH_COOKIE_REFRESH, move |_, _| Ok(bound.clone()));
    let hooks = WpHooksArea::new(container.clone(), Rc::new(MemoryHookStore::new()));
    let admin = AdminArea::new(container.clone(), Rc::new(|_| Value::Null));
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
    let harness = Harness {
        php,
        container,
        refresh,
    };
    let mut failed = 0;
    for (name, case) in CASES {
        match case(&harness) {
            Ok(()) => println!("ok: {name}"),
            Err(why) => {
                failed += 1;
                println!("FAILED: {name}: {why}");
            }
        }
    }
    drop(harness);
    let _ = std::fs::remove_dir_all(root());
    if failed == 0 {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}
