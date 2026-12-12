//! The bearer authenticator: `Authorization: Bearer <token>` on an API request makes the token's user the current
//! user, through the users contracts' [`SessionTokens`] port, or, for a fine-grained API token (`sst_…`), the tokens
//! contracts' [`ApiTokens`] port.
//!
//! It follows WordPress's application-password authenticator (`wp_validate_application_password()` and
//! `rest_application_password_check_errors()`): a native callback on `determine_current_user` at 20 that never
//! authenticates twice and only acts on requests WordPress treats as API requests (`XMLRPC_REQUEST` or
//! `REST_REQUEST`, through `application_password_is_api_request`), and one on `rest_authentication_errors` at 90 that
//! answers what it found. Every REST namespace is covered; a non-API request never is.
//!
//! A bearer request is no cookie request. Where WordPress's login cookie came with the bearer and already
//! authenticated the request (`wp_validate_auth_cookie()` at 10, `wp_validate_logged_in_cookie()` at 20, noted as
//! `$wp_rest_auth_cookie === true` by `rest_cookie_collect_status()`), the bearer still decides: its user replaces the
//! cookie's, and a refused bearer leaves nobody signed in. Otherwise a stray cookie (the user also signed in at
//! wp-login.php) would win, and `rest_cookie_check_errors()` would then find no nonce and make the request user 0. A
//! user another authenticator found (anything but the cookie) is never authenticated twice.
//!
//! Fails closed: a token [`SessionTokens::verify`] refuses, and any bearer while no `SessionTokens` is bound (or it
//! cannot be built), is rejected, and `rest_authentication_errors` answers 401 `ss_admin_invalid_session`. A verified
//! bearer answers `true` there, so the cookie nonce check (`rest_cookie_check_errors`, at 100) is skipped: a bearer is
//! not an ambient credential, so it needs no `wp_rest` nonce.
//!
//! An API token is an admin API credential only (R10): it is looked at only on a request whose REST route is in the
//! `ss-admin-api/v1` namespace; anywhere else (`wp/v2`, XML-RPC, the front end) it authenticates nobody and answers
//! nothing. There a token [`ApiTokens::verify`] refuses answers 401 `ss_admin_invalid_token`, and any token while no
//! `ApiTokens` is bound (or it cannot be built) 501 `ss_admin_unavailable` with area `tokens`. A verified token's
//! scopes are kept for the request ([`request_token_scopes`]), for the admin routes to enforce.

use std::cell::{Cell, RefCell};

use speedyspec_admin::optional_port;
use speedyspec_admin_contracts::{UNAVAILABLE_CODE, UNAVAILABLE_MESSAGE};
use speedyspec_container::Container;
use speedyspec_hooks::Value;
use speedyspec_php::native::NativeError;
use speedyspec_wp_tokens_contracts::{API_TOKENS, ApiTokens, TOKEN_PREFIX, TokenScope};
use speedyspec_wp_users_contracts::{SESSION_TOKENS, SessionTokens};

use crate::admin_request::is_admin_api_request;
use crate::wp::{call, truthy};

/// The `determine_current_user` callback.
pub(crate) const DETERMINE_CURRENT_USER: &str = "_ss_admin_bearer_determine_current_user";
/// The `rest_authentication_errors` callback.
pub(crate) const AUTHENTICATION_ERRORS: &str = "_ss_admin_bearer_authentication_errors";

/// What the bearer did in this request.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Status {
    /// No bearer was looked at.
    None,
    /// A bearer authenticated the current user.
    Authenticated,
    /// A bearer was refused.
    Rejected,
    /// An API token was refused.
    TokenRejected,
    /// An API token came while no `ApiTokens` answers.
    TokensUnavailable,
}

thread_local! {
    static STATUS: Cell<Status> = const { Cell::new(Status::None) };
    /// The scopes of the API token that authenticated this request.
    static SCOPES: RefCell<Option<Vec<TokenScope>>> = const { RefCell::new(None) };
    /// The session verifier of the bearer that authenticated this request (its claims' `session`).
    static SESSION: RefCell<Option<String>> = const { RefCell::new(None) };
}

/// The scopes of the API token the current request authenticated with; `None` when it did not authenticate with one
/// (no bearer, a session token, or a token that was refused). On a connected installation's worker, the scopes the
/// hub's assertion carries for a request a token authenticated at the hub.
pub fn request_token_scopes() -> Option<Vec<TokenScope>> {
    SCOPES
        .with(|s| s.borrow().clone())
        .or_else(crate::member::assertion_token_scopes)
}

/// Whether an API token authenticated the current request.
pub(crate) fn token_authenticated() -> bool {
    SCOPES.with(|s| s.borrow().is_some())
}

/// The WordPress session verifier of the bearer token that authenticated this request, if one did.
pub(crate) fn bearer_session() -> Option<String> {
    SESSION.with(|s| s.borrow().clone())
}

/// What happened in this request: nothing yet.
fn forget() {
    STATUS.with(|s| s.set(Status::None));
    SCOPES.with(|s| *s.borrow_mut() = None);
    SESSION.with(|s| s.borrow_mut().take());
}

/// The longest `Authorization` header read; a longer bearer is refused unread.
const MAX_HEADER_LEN: usize = 8192;

/// What an `Authorization` header holds for this authenticator.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Bearer<'a> {
    /// Not the `Bearer` scheme (or no header): another authenticator's business.
    Absent,
    /// The `Bearer` scheme with a token of RFC 6750's `b64token` form.
    Token(&'a str),
    /// The `Bearer` scheme with no token, or one that is not a `b64token`.
    Invalid,
}

/// The bearer in `header` (the scheme is case-insensitive, RFC 7235).
pub(crate) fn bearer(header: Option<&str>) -> Bearer<'_> {
    let Some(header) = header else {
        return Bearer::Absent;
    };
    let header = header.trim_matches([' ', '\t']);
    let (scheme, rest) = header.split_once([' ', '\t']).unwrap_or((header, ""));
    if !scheme.eq_ignore_ascii_case("bearer") {
        return Bearer::Absent;
    }
    let token = rest.trim_start_matches([' ', '\t']);
    let body = token.trim_end_matches('=');
    let b64token = !body.is_empty()
        && body
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"-._~+/".contains(&b));
    if b64token && header.len() <= MAX_HEADER_LEN {
        Bearer::Token(token)
    } else {
        Bearer::Invalid
    }
}

fn add_filter(hook: &str, callback: &str, priority: i64) {
    let _ = call(
        "add_filter",
        &[
            Value::Str(hook.to_owned()),
            Value::Str(callback.to_owned()),
            Value::Int(priority),
            Value::Int(1),
        ],
    );
}

/// The request started: nothing a previous request recorded carries over (its `request_end` may not have run, after
/// a panic in teardown), and the callbacks go on their filters.
pub(crate) fn request_start() {
    forget();
    let exists = call("function_exists", &[Value::Str("add_filter".into())]);
    if !exists.is_ok_and(|v| truthy(&v)) {
        return;
    }
    add_filter("determine_current_user", DETERMINE_CURRENT_USER, 20);
    add_filter("rest_authentication_errors", AUTHENTICATION_ERRORS, 90);
}

/// The request ended: what the bearer did is forgotten.
pub(crate) fn request_end() {
    forget();
}

/// The request's `Authorization` header, read through the compiler so the JIT `$_SERVER` is filled: as
/// `wp_populate_basic_auth_from_authorization_header()` reads it, `HTTP_AUTHORIZATION`, else (CGI behind a rewrite)
/// `REDIRECT_HTTP_AUTHORIZATION`.
fn authorization() -> Option<String> {
    match speedyspec_php::eval(
        "speedyspec://admin/auth",
        "return $_SERVER['HTTP_AUTHORIZATION'] ?? $_SERVER['REDIRECT_HTTP_AUTHORIZATION'] ?? null;",
    ) {
        Ok(Value::Str(value)) => Some(value),
        _ => None,
    }
}

/// Whether WordPress treats this request as an API request, as `wp_authenticate_application_password()` decides.
/// A failure to tell is not an API request.
fn is_api_request() -> bool {
    let api = speedyspec_php::eval(
        "speedyspec://admin/auth",
        "return ( defined( 'XMLRPC_REQUEST' ) && XMLRPC_REQUEST ) || ( defined( 'REST_REQUEST' ) && REST_REQUEST );",
    )
    .is_ok_and(|v| truthy(&v));
    call(
        "apply_filters",
        &[
            Value::Str("application_password_is_api_request".into()),
            Value::Bool(api),
        ],
    )
    .is_ok_and(|v| truthy(&v))
}

/// Whether WordPress's login cookie authenticated this request: `$wp_rest_auth_cookie` is `true`, as
/// `rest_cookie_collect_status()` leaves it on `auth_cookie_valid`. A failure to tell is no.
fn cookie_authenticated() -> bool {
    speedyspec_php::eval(
        "speedyspec://admin/auth",
        "return true === ( $GLOBALS['wp_rest_auth_cookie'] ?? null );",
    )
    .is_ok_and(|v| truthy(&v))
}

/// The user `token` names and its session verifier, when the bound [`SessionTokens`] verifies it. Unbound, or
/// failing to build, verifies nothing.
fn verify(container: &Container, token: &str) -> Option<(i64, String)> {
    let tokens = optional_port::<dyn SessionTokens>(container, SESSION_TOKENS)
        .ok()
        .flatten()?;
    tokens
        .verify(token)
        .ok()
        .map(|claims| (claims.user.0, claims.session))
}

/// The current user for API token `token` on an API request: the verified token's user, its scopes kept for the
/// request. Off the admin API nothing happens.
fn api_token(container: &Container, token: &str, input: Value) -> Value {
    if !is_admin_api_request() {
        return input;
    }
    let tokens = match optional_port::<dyn ApiTokens>(container, API_TOKENS) {
        Ok(Some(tokens)) => tokens,
        _ => {
            STATUS.with(|s| s.set(Status::TokensUnavailable));
            return input;
        }
    };
    match tokens.verify(token) {
        Ok(verified) if verified.user.0 > 0 => {
            STATUS.with(|s| s.set(Status::Authenticated));
            SCOPES.with(|s| *s.borrow_mut() = Some(verified.scopes));
            Value::Int(verified.user.0)
        }
        _ => {
            STATUS.with(|s| s.set(Status::TokenRejected));
            input
        }
    }
}

/// `_ss_admin_bearer_determine_current_user( $input_user )`.
pub(crate) fn determine_current_user(
    container: &Container,
    args: &[Value],
) -> Result<Value, NativeError> {
    let input = args.first().cloned().unwrap_or(Value::Bool(false));
    let header = authorization();
    let token = match bearer(header.as_deref()) {
        Bearer::Absent => return Ok(input),
        Bearer::Token(token) => Some(token),
        Bearer::Invalid => None,
    };
    if !is_api_request() {
        return Ok(input);
    }
    // Don't authenticate twice, unless it was WordPress's login cookie: a bearer request is no cookie request.
    let by_cookie = truthy(&input) && cookie_authenticated();
    if truthy(&input) && !by_cookie {
        return Ok(input);
    }
    let anonymous = if by_cookie {
        Value::Bool(false)
    } else {
        input.clone()
    };
    if let Some(token) = token.filter(|token| token.starts_with(TOKEN_PREFIX)) {
        // Off the admin API an API token is nobody's: the cookie's user stays, as without a bearer.
        if !is_admin_api_request() {
            return Ok(input);
        }
        return Ok(api_token(container, token, anonymous));
    }
    match token.and_then(|token| verify(container, token)) {
        Some((user, session)) if user > 0 => {
            STATUS.with(|s| s.set(Status::Authenticated));
            SESSION.with(|s| *s.borrow_mut() = Some(session));
            Ok(Value::Int(user))
        }
        _ => {
            STATUS.with(|s| s.set(Status::Rejected));
            Ok(anonymous)
        }
    }
}

/// The 401 a refused bearer answers, in `wp-login.php`'s words.
const INVALID_SESSION: &str = "return new WP_Error( 'ss_admin_invalid_session', __( 'Your session has expired. Please log in to continue where you left off.' ), array( 'status' => 401 ) );";

/// The 401 a refused API token answers.
const INVALID_TOKEN: &str = "return new WP_Error( 'ss_admin_invalid_token', __( 'The API token is not valid.' ), array( 'status' => 401 ) );";

/// The 501 an API token answers while no `ApiTokens` is bound.
fn tokens_unavailable() -> String {
    format!(
        "return new WP_Error( '{UNAVAILABLE_CODE}', __( '{UNAVAILABLE_MESSAGE}' ), array( 'status' => 501, 'area' => 'tokens' ) );"
    )
}

/// `$code` (a `return new WP_Error( … );`) evaluated.
fn error(code: &str) -> Result<Value, NativeError> {
    speedyspec_php::eval("speedyspec://admin/auth", code)
        .map_err(|e| NativeError::throw("Error", e.to_string()))
}

/// `_ss_admin_bearer_authentication_errors( $result )`.
pub(crate) fn authentication_errors(args: &[Value]) -> Result<Value, NativeError> {
    let result = args.first().cloned().unwrap_or(Value::Null);
    if truthy(&result) {
        return Ok(result);
    }
    match STATUS.with(Cell::get) {
        Status::None => Ok(result),
        Status::Authenticated => Ok(Value::Bool(true)),
        Status::Rejected => error(INVALID_SESSION),
        Status::TokenRejected => error(INVALID_TOKEN),
        Status::TokensUnavailable => error(&tokens_unavailable()),
    }
}

/// Test only: leaves the state a request would, as if its `request_end` never ran; then whether it is clean.
#[cfg(test)]
pub(crate) fn soil(dirty: bool) -> bool {
    if dirty {
        STATUS.with(|s| s.set(Status::Authenticated));
        SCOPES.with(|s| *s.borrow_mut() = Some(Vec::new()));
        SESSION.with(|s| *s.borrow_mut() = Some("verifier".into()));
    }
    STATUS.with(Cell::get) == Status::None
        && request_token_scopes().is_none()
        && bearer_session().is_none()
}

#[cfg(test)]
mod tests {
    use super::{Bearer, bearer};

    #[test]
    fn bearer_scheme_and_token() {
        assert_eq!(bearer(None), Bearer::Absent);
        assert_eq!(bearer(Some("Basic dXNlcjpwYXNz")), Bearer::Absent);
        assert_eq!(bearer(Some("Bearerx abc")), Bearer::Absent);
        assert_eq!(bearer(Some("Bearer a.b-c_d")), Bearer::Token("a.b-c_d"));
        assert_eq!(bearer(Some("bearer  a.b.c ")), Bearer::Token("a.b.c"));
        assert_eq!(bearer(Some("BEARER abc==")), Bearer::Token("abc=="));
        for invalid in [
            "Bearer",
            "Bearer ",
            "Bearer a b",
            "Bearer a\"b",
            "Bearer ==",
            "Bearer a=b",
        ] {
            assert_eq!(bearer(Some(invalid)), Bearer::Invalid, "{invalid}");
        }
        let long = format!("Bearer {}", "a".repeat(super::MAX_HEADER_LEN));
        assert_eq!(bearer(Some(&long)), Bearer::Invalid);
    }
}
