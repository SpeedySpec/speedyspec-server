//! The guard around the `admin_init` the classic menu fires (`_wp_admin_guard_admin_init()` and its helpers, as the
//! detached admin defines them): plugins redirect and exit on `admin_init` (an activation welcome screen, keeping
//! some users out of the admin), which in an admin API request would end the response with a redirect to an HTML
//! page. While the guard is on, the last redirect location is remembered, and a shutdown handler answers a request
//! that ended during `admin_init` with a JSON error instead.

use std::cell::Cell;

use speedyspec_hooks::{Key, Value};
use speedyspec_php::native::NativeError;

use crate::php_array::{get, set};
use crate::wp::{call, is_string, text_of, translate};

/// The `wp_redirect` filter the guard adds.
pub(crate) const REMEMBER_REDIRECT: &str = "_wp_admin_remember_admin_init_redirect";
/// The shutdown handler the guard registers.
pub(crate) const EXIT_HANDLER: &str = "_wp_admin_admin_init_exit_handler";
/// The answer of a request that ended during the guarded hook.
pub(crate) const EXIT_RESPONSE: &str = "_wp_admin_admin_init_exit_response";

const GUARD: &str = "_wp_admin_init_guard";
const PHP_INT_MAX: i64 = i64::MAX;

thread_local! {
    /// `static $shutdown_registered`: once per request.
    static SHUTDOWN_REGISTERED: Cell<bool> = const { Cell::new(false) };
}

/// Forgets the request's shutdown registration (the request ended).
pub(crate) fn request_end() {
    SHUTDOWN_REGISTERED.with(|r| r.set(false));
}

/// `_wp_admin_guard_admin_init( $start, $message = '' )`.
pub(crate) fn guard(start: bool, message: &str) -> Result<(), NativeError> {
    let filter = [
        Value::Str("wp_redirect".into()),
        Value::Str(REMEMBER_REDIRECT.into()),
        Value::Int(PHP_INT_MAX),
    ];
    if !start {
        let _ = speedyspec_php::set_global(GUARD, &Value::Null);
        call("remove_filter", &filter)?;
        return Ok(());
    }
    let state = Value::Array(vec![
        (Key::Str("location".into()), Value::Null),
        (Key::Str("message".into()), Value::Str(message.to_owned())),
    ]);
    let _ = speedyspec_php::set_global(GUARD, &state);
    call("add_filter", &filter)?;
    if !SHUTDOWN_REGISTERED.with(|r| r.replace(true)) {
        call(
            "register_shutdown_function",
            &[Value::Str(EXIT_HANDLER.into())],
        )?;
    }
    Ok(())
}

/// `_wp_admin_remember_admin_init_redirect( $location )`: hooked to `wp_redirect` while the guard is on; the
/// location is returned unchanged.
pub(crate) fn remember_redirect(args: &[Value]) -> Result<Value, NativeError> {
    let location = args.first().cloned().unwrap_or(Value::Null);
    if let Some(Value::Array(mut state)) = speedyspec_php::global(GUARD)
        && is_string(&location)
        && !text_of(&location).is_empty()
    {
        set(&mut state, Key::Str("location".into()), location.clone());
        let _ = speedyspec_php::set_global(GUARD, &Value::Array(state));
    }
    Ok(location)
}

/// `_wp_admin_admin_init_exit_response()`: `{code: 'admin_init_redirect', message, data: {status: 409, location}}`,
/// or `null` when the guard is not on.
pub(crate) fn exit_response() -> Result<Value, NativeError> {
    let Some(Value::Array(state)) = speedyspec_php::global(GUARD) else {
        return Ok(Value::Null);
    };
    let field = |k: &str| {
        get(&state, &Key::Str(k.into()))
            .cloned()
            .unwrap_or(Value::Null)
    };
    let message = match field("message") {
        m if !text_of(&m).is_empty() => m,
        _ => Value::Str(translate(
            "A plugin redirected the admin while it started.",
        )?),
    };
    Ok(Value::Array(vec![
        (
            Key::Str("code".into()),
            Value::Str("admin_init_redirect".into()),
        ),
        (Key::Str("message".into()), message),
        (
            Key::Str("data".into()),
            Value::Array(vec![
                (Key::Str("status".into()), Value::Int(409)),
                (Key::Str("location".into()), field("location")),
            ]),
        ),
    ]))
}

/// `_wp_admin_admin_init_exit_handler()`: answers a request that ended during the guarded hook with the JSON error;
/// nothing when the hook returned, or when the response has already started.
pub(crate) fn exit_handler() -> Result<Value, NativeError> {
    let error = exit_response()?;
    if matches!(error, Value::Null) {
        return Ok(Value::Null);
    }
    // Whatever was buffered is part of the redirect, not of a REST response.
    while crate::wp::php_int(&call("ob_get_level", &[])?) > 0 {
        call("ob_end_clean", &[])?;
    }
    if crate::wp::truthy(&call("headers_sent", &[])?) {
        return Ok(Value::Null);
    }
    call("header_remove", &[Value::Str("Location".into())])?;
    call("status_header", &[Value::Int(409)])?;
    let charset = text_of(&call("get_option", &[Value::Str("blog_charset".into())])?);
    call(
        "header",
        &[Value::Str(format!(
            "Content-Type: application/json; charset={charset}"
        ))],
    )?;
    call("nocache_headers", &[])?;
    let json = call("wp_json_encode", &[error])?;
    call("printf", &[Value::Str("%s".into()), json])?;
    Ok(Value::Null)
}
