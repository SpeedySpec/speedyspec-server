//! The guard around `after_switch_theme`, ported from the reference's `_wp_admin_guard_after_switch_theme()` and
//! `_wp_admin_end_after_switch_theme_guard()` (`AD/themes-page.php:1225`): `after_switch_theme` runs on `init` of the
//! request after a switch, which for the native Themes page is an `ss-admin-api/v1` read. A theme that redirects to
//! its welcome page and exits there would turn the JSON answer into a redirect to an HTML page, so while the guard is
//! on the redirect is remembered and a request that ends answers `admin_init_redirect` with its location, as the
//! `admin_init` guard does ([`crate::admin_init_guard`]), with a text naming the theme switch. What the callbacks
//! print is discarded.
//!
//! WordPress's PHP pair stays until everything is ported, so the two coexist: the Rust callbacks have their own names
//! ([`GUARD_START`], [`GUARD_END`]), and the Rust guard stands aside when the PHP pair is hooked on
//! `after_switch_theme`, so a switch is never guarded twice.
//!
//! The opened buffer level is the PHP global `$_ss_admin_after_switch_theme_level`, as the reference keeps its own: it
//! goes with the request, so the guard keeps no thread-local.

use speedyspec_hooks::Value;
use speedyspec_php::native::NativeError;

use crate::admin_init_guard;
use crate::wp::{call, php_int, translate};

/// The guard's start, hooked first.
pub(crate) const GUARD_START: &str = "_ss_admin_guard_after_switch_theme";
/// The guard's end, hooked last.
pub(crate) const GUARD_END: &str = "_ss_admin_end_after_switch_theme_guard";

/// WordPress's own guard start: while it is hooked, the PHP pair guards and the Rust one stands aside.
const PHP_GUARD_START: &str = "_wp_admin_guard_after_switch_theme";

/// The output buffer level the guard opened.
const LEVEL: &str = "_ss_admin_after_switch_theme_level";

/// Puts the pair on `after_switch_theme`, first and last.
pub(crate) fn request_start() {
    if !call("function_exists", &[Value::Str("add_action".into())])
        .is_ok_and(|v| crate::wp::truthy(&v))
    {
        return;
    }
    for (callback, priority) in [(GUARD_START, i64::MIN), (GUARD_END, i64::MAX)] {
        let _ = call(
            "add_action",
            &[
                Value::Str("after_switch_theme".into()),
                Value::Str(callback.into()),
                Value::Int(priority),
                Value::Int(0),
            ],
        );
    }
}

/// Whether WordPress's PHP pair is hooked on `after_switch_theme`.
fn php_pair_hooked() -> bool {
    call(
        "has_action",
        &[
            Value::Str("after_switch_theme".into()),
            Value::Str(PHP_GUARD_START.into()),
        ],
    )
    .is_ok_and(|hooked| !matches!(hooked, Value::Bool(false) | Value::Null))
}

/// `_ss_admin_guard_after_switch_theme()`: on an admin API request, unless WordPress's own pair guards it, opens a
/// buffer and starts the `admin_init` guard with the theme switch's text.
pub(crate) fn start() -> Result<Value, NativeError> {
    if !crate::admin_request::is_admin_api_request() || php_pair_hooked() {
        return Ok(Value::Null);
    }
    let level = php_int(&call("ob_get_level", &[])?);
    let _ = speedyspec_php::set_global(LEVEL, &Value::Int(level));
    call("ob_start", &[])?;
    admin_init_guard::guard(
        true,
        &translate(
            "The activated theme, or a plugin, redirected the admin after the theme was switched.",
        )?,
    )?;
    Ok(Value::Null)
}

/// `_ss_admin_end_after_switch_theme_guard()`: ends the guard [`start`] started and discards what the callbacks
/// printed; nothing when it did not start.
pub(crate) fn end() -> Result<Value, NativeError> {
    let Some(Value::Int(level)) = speedyspec_php::global(LEVEL) else {
        return Ok(Value::Null);
    };
    admin_init_guard::guard(false, "")?;
    // A buffer that cannot be removed ends the loop rather than spinning on it.
    while php_int(&call("ob_get_level", &[])?) > level
        && crate::wp::truthy(&call("ob_end_clean", &[])?)
    {}
    let _ = speedyspec_php::set_global(LEVEL, &Value::Null);
    Ok(Value::Null)
}
