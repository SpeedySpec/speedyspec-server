//! The guard around `after_switch_theme` (`_wp_admin_guard_after_switch_theme()` and
//! `_wp_admin_end_after_switch_theme_guard()`, `AD/themes-page.php:1225`): `after_switch_theme` runs on `init` of the
//! request after a switch, which for the native Themes page is an `ss-admin-api/v1` read. A theme that redirects to
//! its welcome page and exits there would turn the JSON answer into a redirect to an HTML page, so while the guard is
//! on the redirect is remembered and a request that ends answers `admin_init_redirect` with its location, as the
//! `admin_init` guard does ([`crate::admin_init_guard`]), with a text naming the theme switch. What the callbacks
//! print is discarded.
//!
//! The opened buffer level is the PHP global `$_wp_admin_after_switch_theme_level`, as in the reference: it goes
//! with the request, so the guard keeps no thread-local.

use speedyspec_hooks::Value;
use speedyspec_php::native::NativeError;

use crate::admin_init_guard;
use crate::wp::{call, php_int, translate};

/// `_wp_admin_guard_after_switch_theme()`, hooked first.
pub(crate) const GUARD_START: &str = "_wp_admin_guard_after_switch_theme";
/// `_wp_admin_end_after_switch_theme_guard()`, hooked last.
pub(crate) const GUARD_END: &str = "_wp_admin_end_after_switch_theme_guard";

/// The output buffer level the guard opened.
const LEVEL: &str = "_wp_admin_after_switch_theme_level";

/// The admin API request's REST route, as WordPress will route it: `$wp`'s `rest_route` once the request is parsed,
/// else `$_GET['rest_route']`, else the path under the REST prefix (`rest_get_url_prefix()`) below the home path.
const REQUEST_ROUTE: &str = r#"
if ( isset( $GLOBALS['wp'] ) && is_object( $GLOBALS['wp'] ) && ! empty( $GLOBALS['wp']->query_vars['rest_route'] ) ) { return (string) $GLOBALS['wp']->query_vars['rest_route']; }
if ( isset( $_GET['rest_route'] ) && is_string( $_GET['rest_route'] ) ) { return $_GET['rest_route']; }
$prefix = function_exists( 'rest_get_url_prefix' ) ? rest_get_url_prefix() : 'wp-json';
$home   = function_exists( 'get_option' ) ? get_option( 'home' ) : '';
$base   = rtrim( is_string( $home ) && '' !== $home ? (string) parse_url( $home, PHP_URL_PATH ) : '', '/' ) . '/' . trim( (string) $prefix, '/' );
$path   = (string) parse_url( (string) ( $_SERVER['REQUEST_URI'] ?? '' ), PHP_URL_PATH );
return 0 === strpos( $path, $base . '/' ) ? substr( $path, strlen( $base ) ) : null;
"#;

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

/// Whether the request is an `ss-admin-api/v1` request (the reference's `wp_is_admin_api_request()`).
fn admin_api_request() -> bool {
    match speedyspec_php::eval("speedyspec://admin/after-switch-route", REQUEST_ROUTE) {
        Ok(Value::Str(route)) => crate::exit_answer::in_admin_namespace(&route),
        _ => false,
    }
}

/// `_wp_admin_guard_after_switch_theme()`: on an admin API request, opens a buffer and starts the `admin_init` guard
/// with the theme switch's text.
pub(crate) fn start() -> Result<Value, NativeError> {
    if !admin_api_request() {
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

/// `_wp_admin_end_after_switch_theme_guard()`: ends the guard [`start`] started and discards what the callbacks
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
