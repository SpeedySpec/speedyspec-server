//! The guard around the `admin_init` the classic menu fires (`_wp_admin_guard_admin_init()` and its helpers, as the
//! detached admin defines them): plugins redirect and exit on `admin_init` (an activation welcome screen, keeping
//! some users out of the admin), which in an admin API request would end the response with a redirect to an HTML
//! page. While the guard is on, the last redirect location is remembered (by the one `wp_redirect` filter,
//! [`crate::classic::die`]), and the shared exit answer ([`crate::exit_answer`]) answers a request that ended during
//! `admin_init` with a JSON error instead.

use std::cell::Cell;

use speedyspec_hooks::{Key, Value};
use speedyspec_php::native::NativeError;

use crate::classic::die;
use crate::php_array::{get, set};
use crate::wp::{is_string, text_of, translate};

/// `_wp_admin_remember_admin_init_redirect()`, the reference's remember filter; the `wp_redirect` filter calls it.
pub(crate) const REMEMBER_REDIRECT: &str = "_wp_admin_remember_admin_init_redirect";
/// The answer of a request that ended during the guarded hook.
pub(crate) const EXIT_RESPONSE: &str = "_wp_admin_admin_init_exit_response";

const GUARD: &str = "_wp_admin_init_guard";

thread_local! {
    /// Whether the guard holds the `wp_redirect` filter.
    static HOLDING: Cell<bool> = const { Cell::new(false) };
}

/// Forgets the guard's hold (the request ended; the filter went with it).
pub(crate) fn request_end() {
    HOLDING.with(|h| h.set(false));
}

/// `_wp_admin_guard_admin_init( $start, $message = '' )`.
pub(crate) fn guard(start: bool, message: &str) -> Result<(), NativeError> {
    if !start {
        let _ = speedyspec_php::set_global(GUARD, &Value::Null);
        if HOLDING.with(|h| h.replace(false)) {
            die::release_redirect_filter();
        }
        return Ok(());
    }
    let state = Value::Array(vec![
        (Key::Str("location".into()), Value::Null),
        (Key::Str("message".into()), Value::Str(message.to_owned())),
    ]);
    let _ = speedyspec_php::set_global(GUARD, &state);
    if !HOLDING.with(Cell::get) {
        die::hold_redirect_filter()?;
        HOLDING.with(|h| h.set(true));
    }
    crate::exit_answer::ensure_handler()
}

/// `_wp_admin_remember_admin_init_redirect( $location )`: remembers the location while the guard is on (the
/// `wp_redirect` filter calls it); the location is returned unchanged.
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

/// Test only: see `auth::soil`.
#[cfg(test)]
pub(crate) fn soil(dirty: bool) -> bool {
    if dirty {
        HOLDING.with(|h| h.set(true));
    }
    !HOLDING.with(Cell::get)
}
