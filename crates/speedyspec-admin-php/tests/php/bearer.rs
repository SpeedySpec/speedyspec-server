//! The bearer authenticator: an API request's `Authorization: Bearer` token, verified by the bound `SessionTokens`,
//! makes its user the current user; a refused one, or any bearer while `SessionTokens` is unbound, answers 401
//! `ss_admin_invalid_session`; a request WordPress does not treat as an API request is never authenticated.
//!
//! Each case binds a fake `SessionTokens` for its request only ([`Lifetime::Request`]) and ends it after.

use std::cell::RefCell;
use std::rc::Rc;

use speedyspec_admin_php::AdminArea;
use speedyspec_container::{Container, Lifetime};
use speedyspec_php::{NativeArea, Php};
use speedyspec_wp_users_contracts::{
    SESSION_TOKENS, SessionClaims, SessionMethod, SessionTokens, SignedIn, TokenIssueError,
    TokenRejected, UserId,
};

use super::{admin_root, check, reset};

thread_local! {
    static CONTAINER: RefCell<Option<Rc<Container>>> = const { RefCell::new(None) };
}

/// The test area's container, for the cases to bind in.
pub fn set_container(container: Rc<Container>) {
    CONTAINER.with(|c| *c.borrow_mut() = Some(container));
}

fn container() -> Rc<Container> {
    CONTAINER.with(|c| c.borrow().clone().expect("set_container ran"))
}

const GOOD: &str = "header.payload.signature";
const USER: i64 = 42;

/// Verifies [`GOOD`] only.
struct FakeTokens;

impl SessionTokens for FakeTokens {
    fn issue(&self, _: &SignedIn, _: SessionMethod) -> Result<String, TokenIssueError> {
        Ok(GOOD.to_owned())
    }
    fn verify(&self, token: &str) -> Result<SessionClaims, TokenRejected> {
        if token != GOOD {
            return Err(TokenRejected::Signature);
        }
        Ok(SessionClaims {
            user: UserId(USER),
            session: "verifier".into(),
            method: SessionMethod::Password,
            issued: 0,
            expires: i64::MAX,
            id: "jti".into(),
        })
    }
}

/// How WordPress settles the current user and then the REST authentication errors, with a stand-in for
/// `rest_cookie_check_errors` (at 100) that wants a nonce from anyone signed in, as it does from a cookie user.
const PROBE: &str = r#"<?php
if ( ! class_exists( 'WP_Error' ) ) {
    class WP_Error {
        public function __construct( public $code = '', public $message = '', public $data = '' ) {}
    }
}
if ( ! function_exists( '__' ) ) { function __( $text, $domain = 'default' ) { return $text; } }
if ( ! function_exists( '__return_true' ) ) { function __return_true() { return true; } }
if ( ! defined( 'COOKIEHASH' ) ) { define( 'COOKIEHASH', 'hash' ); }
function probe_earlier_user( $user ) { return empty( $_SERVER['HTTP_X_PROBE_USER'] ) ? $user : 5; }
function apply_auth_probe() {
    if ( ! empty( $_SERVER['HTTP_X_PROBE_REST'] ) ) { define( 'REST_REQUEST', true ); }
    if ( ! empty( $_SERVER['HTTP_X_PROBE_API'] ) ) { add_filter( 'application_password_is_api_request', '__return_true' ); }
    add_filter( 'rest_authentication_errors', 'probe_cookie_check', 100 );
    add_filter( 'determine_current_user', 'probe_earlier_user', 10 );
    $user   = apply_filters( 'determine_current_user', false );
    $errors = apply_filters( 'rest_authentication_errors', null );
    if ( $errors instanceof WP_Error ) {
        $errors = [ 'code' => $errors->code, 'message' => $errors->message, 'data' => $errors->data ];
    }
    echo json_encode( [ 'user' => $user, 'errors' => $errors ] );
}
function probe_cookie_check( $result ) {
    if ( ! empty( $result ) ) { return $result; }
    return new WP_Error( 'rest_cookie_invalid_nonce', 'Cookie check failed', [ 'status' => 403 ] );
}
apply_auth_probe();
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

/// Serves [`PROBE`] with `headers` (`$_SERVER` names), as a REST request when `rest`, with the fake `SessionTokens`
/// bound for this request when `bound`.
fn probe(
    php: &Php,
    rest: bool,
    bound: bool,
    headers: &[(&str, &str)],
) -> Result<serde_json::Value, String> {
    let container = container();
    if bound {
        let _request = container.registering(Lifetime::Request);
        container.bind_port::<dyn SessionTokens>(SESSION_TOKENS, |_, _| Ok(Rc::new(FakeTokens)));
    }
    let script = admin_root().join("bearer-probe.php");
    std::fs::write(&script, PROBE).map_err(|e| e.to_string())?;
    let rest_flag = if rest { "1" } else { "" };
    let mut request = Collected {
        params: [
            ("REQUEST_METHOD", "GET"),
            ("REQUEST_URI", "/wp-json/wp/v2/posts"),
            ("SCRIPT_FILENAME", script.to_str().unwrap_or_default()),
            ("HTTP_X_PROBE_REST", rest_flag),
        ]
        .iter()
        .chain(headers)
        .map(|(k, v)| (k.to_string(), v.to_string()))
        .collect(),
        ..Collected::default()
    };
    let served = php.serve(&mut request, &script);
    let body = String::from_utf8_lossy(&request.body).into_owned();
    container.end_request();
    reset(php)?;
    served.result.map_err(|e| format!("{e}: {body}"))?;
    serde_json::from_str(&body).map_err(|e| format!("{e}: {body}"))
}

fn authorization(value: &str) -> [(&'static str, &str); 1] {
    [("HTTP_AUTHORIZATION", value)]
}

fn cookie(value: &str) -> [(&'static str, &str); 1] {
    [("HTTP_COOKIE", value)]
}

/// The carrier cookie's name with the probe's `COOKIEHASH`.
const CARRIER: &str = "ss_admin_session_hash";

fn invalid_session(got: &serde_json::Value) -> bool {
    got["user"] == false
        && got["errors"]["code"] == "ss_admin_invalid_session"
        && got["errors"]["message"]
            == "Your session has expired. Please log in to continue where you left off."
        && got["errors"]["data"]["status"] == 401
}

pub fn bearer_sets_user_on_rest(php: &Php, _: &AdminArea) -> Result<(), String> {
    for header in [
        format!("Bearer {GOOD}"),
        format!("bearer {GOOD}"),
        format!("BEARER  {GOOD} "),
    ] {
        let got = probe(php, true, true, &authorization(&header))?;
        check(got["user"] == USER && got["errors"] == true, || {
            format!("{header}: {got}")
        })?;
    }
    Ok(())
}

pub fn bearer_ignored_off_rest(php: &Php, _: &AdminArea) -> Result<(), String> {
    // Neither a good nor a bad bearer does anything outside an API request.
    for token in [GOOD, "forged"] {
        let got = probe(php, false, true, &authorization(&format!("Bearer {token}")))?;
        check(
            got["user"] == false && got["errors"]["code"] == "rest_cookie_invalid_nonce",
            || format!("{token}: {got}"),
        )?;
    }
    // A plugin may widen what counts as an API request, as for application passwords.
    let got = probe(
        php,
        false,
        true,
        &[
            ("HTTP_AUTHORIZATION", &format!("Bearer {GOOD}")),
            ("HTTP_X_PROBE_API", "1"),
        ],
    )?;
    check(got["user"] == USER && got["errors"] == true, || {
        format!("{got}")
    })
}

pub fn bad_bearer_401_invalid_session(php: &Php, _: &AdminArea) -> Result<(), String> {
    for header in [
        "Bearer forged.token.here",
        "Bearer",
        "Bearer a\"b",
        "Bearer header.payload.signaturf",
    ] {
        let got = probe(php, true, true, &authorization(header))?;
        check(invalid_session(&got), || format!("{header}: {got}"))?;
    }
    // Not a bearer: left to the other authenticators.
    let got = probe(php, true, true, &authorization("Basic dXNlcjpwYXNz"))?;
    check(
        got["user"] == false && got["errors"]["code"] == "rest_cookie_invalid_nonce",
        || format!("{got}"),
    )
}

pub fn bearer_needs_no_nonce(php: &Php, _: &AdminArea) -> Result<(), String> {
    // No X-WP-Nonce, and the stand-in cookie check would refuse anyone without one: the bearer's `true` skips it.
    let got = probe(php, true, true, &authorization(&format!("Bearer {GOOD}")))?;
    check(got["user"] == USER && got["errors"] == true, || {
        format!("{got}")
    })?;
    // Without a bearer the cookie check still runs.
    let got = probe(php, true, true, &[])?;
    check(
        got["user"] == false && got["errors"]["code"] == "rest_cookie_invalid_nonce",
        || format!("{got}"),
    )
}

pub fn bearer_with_tokens_unbound_401(php: &Php, _: &AdminArea) -> Result<(), String> {
    check(!container().has(SESSION_TOKENS), || {
        "SessionTokens is bound outside the cases".to_owned()
    })?;
    let got = probe(php, true, false, &authorization(&format!("Bearer {GOOD}")))?;
    check(invalid_session(&got), || format!("{got}"))
}

pub fn bearer_from_redirect_header(php: &Php, _: &AdminArea) -> Result<(), String> {
    // CGI behind a rewrite passes the header as REDIRECT_HTTP_AUTHORIZATION, as WordPress reads it too.
    let got = probe(
        php,
        true,
        true,
        &[("REDIRECT_HTTP_AUTHORIZATION", &format!("Bearer {GOOD}"))],
    )?;
    check(got["user"] == USER && got["errors"] == true, || {
        format!("{got}")
    })?;
    let got = probe(
        php,
        true,
        true,
        &[("REDIRECT_HTTP_AUTHORIZATION", "Bearer forged")],
    )?;
    check(invalid_session(&got), || format!("{got}"))
}

/// A request whose `request_end` never ran (a panic in teardown) leaves nothing behind: the next request, with no
/// bearer, does not answer `true` and so still meets the cookie nonce check.
pub fn bearer_status_never_carries_over(php: &Php, admin: &AdminArea) -> Result<(), String> {
    let container = container();
    {
        let _request = container.registering(Lifetime::Request);
        container.bind_port::<dyn SessionTokens>(SESSION_TOKENS, |_, _| Ok(Rc::new(FakeTokens)));
    }
    let authenticated = php
        .eval(
            "bearer-carry",
            &format!(
                "$_SERVER['HTTP_AUTHORIZATION'] = 'Bearer {GOOD}'; define( 'REST_REQUEST', true ); \
                 return apply_filters( 'determine_current_user', false );"
            ),
        )
        .map_err(|e| e.to_string());
    container.end_request();
    let authenticated = authenticated?;
    // The next request starts without the last one ending.
    admin.request_start();
    let next = php
        .eval(
            "bearer-carry",
            "unset( $_SERVER['HTTP_AUTHORIZATION'] ); return apply_filters( 'rest_authentication_errors', null );",
        )
        .map_err(|e| e.to_string());
    super::reset(php)?;
    check(authenticated == speedyspec_hooks::Value::Int(USER), || {
        format!("the first request did not authenticate: {authenticated:?}")
    })?;
    let next = next?;
    check(next == speedyspec_hooks::Value::Null, || {
        format!("the bearer status carried over: {next:?}")
    })
}

/// Outside an API request the carrier cookie's verified JWT signs its user in; a bearer header there is still ignored.
pub fn carrier_signs_in_off_api(php: &Php, _: &AdminArea) -> Result<(), String> {
    let carrier = format!("other=1; {CARRIER}={GOOD}");
    let got = probe(php, false, true, &cookie(&carrier))?;
    check(got["user"] == USER, || format!("{got}"))?;
    let got = probe(
        php,
        false,
        true,
        &[
            ("HTTP_COOKIE", &carrier),
            ("HTTP_AUTHORIZATION", "Bearer forged"),
        ],
    )?;
    check(got["user"] == USER, || format!("with a bearer: {got}"))
}

/// An API request never reads the carrier cookie: it is an ambient credential.
pub fn carrier_ignored_on_api(php: &Php, _: &AdminArea) -> Result<(), String> {
    let carrier = format!("{CARRIER}={GOOD}");
    let got = probe(php, true, true, &cookie(&carrier))?;
    check(got["user"] == false && got["errors"] != true, || {
        format!("REST: {got}")
    })?;
    let got = probe(
        php,
        false,
        true,
        &[("HTTP_COOKIE", &carrier), ("HTTP_X_PROBE_API", "1")],
    )?;
    check(got["user"] == false && got["errors"] != true, || {
        format!("API: {got}")
    })
}

/// A carrier token that cannot be verified leaves a page signed out, never a 401.
pub fn bad_carrier_stays_signed_out(php: &Php, _: &AdminArea) -> Result<(), String> {
    for (token, bound) in [("forged", true), ("", true), (GOOD, false)] {
        let got = probe(php, false, bound, &cookie(&format!("{CARRIER}={token}")))?;
        check(
            got["user"] == false && got["errors"]["code"] != "ss_admin_invalid_session",
            || format!("{token:?} bound={bound}: {got}"),
        )?;
    }
    Ok(())
}

/// Only the exact carrier name counts.
pub fn carrier_name_is_exact(php: &Php, _: &AdminArea) -> Result<(), String> {
    for name in [
        "ss_admin_session_",
        "SS_ADMIN_SESSION_hash",
        "xss_admin_session_hash",
    ] {
        let got = probe(php, false, true, &cookie(&format!("{name}={GOOD}")))?;
        check(got["user"] == false, || format!("{name}: {got}"))?;
    }
    Ok(())
}

/// A user an earlier `determine_current_user` callback set is kept.
pub fn carrier_keeps_an_earlier_user(php: &Php, _: &AdminArea) -> Result<(), String> {
    let carrier = format!("{CARRIER}={GOOD}");
    let got = probe(
        php,
        false,
        true,
        &[("HTTP_COOKIE", &carrier), ("HTTP_X_PROBE_USER", "1")],
    )?;
    check(got["user"] == 5, || format!("{got}"))
}

/// A request signed in by the carrier leaves nothing behind for the next one.
pub fn carrier_token_never_carries_over(php: &Php, _: &AdminArea) -> Result<(), String> {
    let got = probe(php, false, true, &cookie(&format!("{CARRIER}={GOOD}")))?;
    check(got["user"] == USER, || format!("first: {got}"))?;
    let got = probe(php, false, true, &[])?;
    check(got["user"] == false, || format!("second: {got}"))
}
