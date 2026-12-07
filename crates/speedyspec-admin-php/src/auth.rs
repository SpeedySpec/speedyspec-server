//! The bearer authenticator: `Authorization: Bearer <token>` on an API request makes the token's user the current
//! user, through the users contracts' [`SessionTokens`] port.
//!
//! It follows WordPress's application-password authenticator (`wp_validate_application_password()` and
//! `rest_application_password_check_errors()`): a native callback on `determine_current_user` at 20 that never
//! authenticates twice and only acts on requests WordPress treats as API requests (`XMLRPC_REQUEST` or
//! `REST_REQUEST`, through `application_password_is_api_request`), and one on `rest_authentication_errors` at 90 that
//! answers what it found. Every REST namespace is covered; a non-API request never is.
//!
//! Fails closed: a token [`SessionTokens::verify`] refuses, and any bearer while no `SessionTokens` is bound (or it
//! cannot be built), is rejected, and `rest_authentication_errors` answers 401 `ss_admin_invalid_session`. A verified
//! bearer answers `true` there, so the cookie nonce check (`rest_cookie_check_errors`, at 100) is skipped: a bearer is
//! not an ambient credential, so it needs no `wp_rest` nonce.
//!
//! A request that is not an API request is signed in by the carrier cookie (`ss_admin_session_{COOKIEHASH}`) instead,
//! verified through the same port; a token it refuses, or an unbound `SessionTokens`, leaves the page signed out,
//! never an error. This exists only for the classic pages the file editor's loopback still loads, and goes away with
//! them: API requests never read the carrier cookie, an ambient credential.
//!
//! The token either path verified is kept for the request ([`verified_token`]), so the file editor's loopback can
//! carry the caller's own JWT.

use std::cell::{Cell, RefCell};

use speedyspec_admin::optional_port;
use speedyspec_admin_shell::carrier_cookie_name_for;
use speedyspec_container::Container;
use speedyspec_hooks::Value;
use speedyspec_php::native::NativeError;
use speedyspec_wp_filesystem_contracts::Secret;
use speedyspec_wp_users_contracts::{SESSION_TOKENS, SessionTokens};

use crate::wp::{call, constant, truthy};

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
}

thread_local! {
    static STATUS: Cell<Status> = const { Cell::new(Status::None) };
    /// The JWT the bearer or the carrier cookie verified in this request.
    static TOKEN: RefCell<Option<Secret>> = const { RefCell::new(None) };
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

fn forget() {
    STATUS.with(|s| s.set(Status::None));
    TOKEN.with(|t| *t.borrow_mut() = None);
}

fn remember(token: &str) {
    TOKEN.with(|t| *t.borrow_mut() = Some(Secret::new(token.to_owned())));
}

/// Test only, for the crate's integration tests: sets (or forgets) the request's verified JWT, as the authenticator
/// would.
#[doc(hidden)]
pub fn remember_token_for_tests(token: Option<&str>) {
    TOKEN.with(|t| *t.borrow_mut() = token.map(|token| Secret::new(token.to_owned())));
}

/// The JWT that authenticated this request, through the bearer or the carrier cookie; `None` otherwise.
pub(crate) fn verified_token() -> Option<Secret> {
    TOKEN.with(|t| t.borrow().clone())
}

/// The carrier cookie's value, read through the compiler so the JIT `$_COOKIE` is filled; `None` without a
/// `COOKIEHASH` or the cookie.
fn carrier_cookie() -> Option<String> {
    let name = carrier_cookie_name_for(&constant("COOKIEHASH")?);
    let literal = name.replace('\\', "\\\\").replace('\'', "\\'");
    match speedyspec_php::eval(
        "speedyspec://admin/auth",
        &format!("return $_COOKIE['{literal}'] ?? null;"),
    ) {
        Ok(Value::Str(value)) if !value.is_empty() => Some(value),
        _ => None,
    }
}

/// A page that is not an API request: the carrier cookie's verified JWT signs its user in; anything else leaves
/// `input`.
fn carrier(container: &Container, input: Value) -> Value {
    let Some(token) = carrier_cookie() else {
        return input;
    };
    match verify(container, &token) {
        Some(user) if user > 0 => {
            remember(&token);
            Value::Int(user)
        }
        _ => input,
    }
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

/// The user `token` names, when the bound [`SessionTokens`] verifies it. Unbound, or failing to build, verifies
/// nothing.
fn verify(container: &Container, token: &str) -> Option<i64> {
    let tokens = optional_port::<dyn SessionTokens>(container, SESSION_TOKENS)
        .ok()
        .flatten()?;
    tokens.verify(token).ok().map(|claims| claims.user.0)
}

/// `_ss_admin_bearer_determine_current_user( $input_user )`.
pub(crate) fn determine_current_user(
    container: &Container,
    args: &[Value],
) -> Result<Value, NativeError> {
    let input = args.first().cloned().unwrap_or(Value::Bool(false));
    // Don't authenticate twice.
    if truthy(&input) {
        return Ok(input);
    }
    if !is_api_request() {
        return Ok(carrier(container, input));
    }
    let header = authorization();
    let token = match bearer(header.as_deref()) {
        Bearer::Absent => return Ok(input),
        Bearer::Token(token) => Some(token),
        Bearer::Invalid => None,
    };
    match token.and_then(|token| verify(container, token).map(|user| (token, user))) {
        Some((token, user)) if user > 0 => {
            STATUS.with(|s| s.set(Status::Authenticated));
            remember(token);
            Ok(Value::Int(user))
        }
        _ => {
            STATUS.with(|s| s.set(Status::Rejected));
            Ok(input)
        }
    }
}

/// The 401 a refused bearer answers, in `wp-login.php`'s words.
const INVALID_SESSION: &str = "return new WP_Error( 'ss_admin_invalid_session', __( 'Your session has expired. Please log in to continue where you left off.' ), array( 'status' => 401 ) );";

/// `_ss_admin_bearer_authentication_errors( $result )`.
pub(crate) fn authentication_errors(args: &[Value]) -> Result<Value, NativeError> {
    let result = args.first().cloned().unwrap_or(Value::Null);
    if truthy(&result) {
        return Ok(result);
    }
    match STATUS.with(Cell::get) {
        Status::None => Ok(result),
        Status::Authenticated => Ok(Value::Bool(true)),
        Status::Rejected => speedyspec_php::eval("speedyspec://admin/auth", INVALID_SESSION)
            .map_err(|e| NativeError::throw("Error", e.to_string())),
    }
}

/// Test only: leaves the state a request would, as if its `request_end` never ran; then whether it is clean.
#[cfg(test)]
pub(crate) fn soil(dirty: bool) -> bool {
    if dirty {
        STATUS.with(|s| s.set(Status::Authenticated));
        remember("dirty");
    }
    STATUS.with(Cell::get) == Status::None && verified_token().is_none()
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
