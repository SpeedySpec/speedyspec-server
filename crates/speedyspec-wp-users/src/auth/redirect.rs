//! `auth_redirect()` (pluggable.php L1286-L1356, WordPress 7.2-RC2) as a Composed Method over [`AuthPorts`].
//!
//! Where RC2 calls `wp_redirect()` then `exit`, the rule calls [`Redirects::redirect`], the stand-in for both, and
//! returns its [`Stop`] at once, so nothing runs past the `exit`. A redirect port that answers no `Stop` left the
//! request running; the rule answers an error then, never a signed-in `return`, so the caller can't serve a page to
//! someone who isn't signed in (fail closed).
//!
//! [`Redirects::redirect`]: speedyspec_wp_users_contracts::Redirects::redirect

use speedyspec_php_serialize::PhpValue;
use speedyspec_php_serialize::semantics::{is_empty, to_php_string};
use speedyspec_wp_hooks_contracts::HookValue;
use speedyspec_wp_users_contracts::{Stop, UserError};

use super::AuthPorts;
use super::cookies::{action, filter};
use crate::php::{hv, truthy};

/// `auth_redirect()`: `None` when the auth cookie is good (RC2's `return`), `Some(Stop)` once it has redirected and
/// the request has ended.
///
/// In RC2's order:
/// 1. `$secure = is_ssl() || force_ssl_admin()`, through `secure_auth_redirect`; a secure request over http to
///    `wp-admin` is sent to https first;
/// 2. `wp_validate_auth_cookie( '', apply_filters( 'auth_redirect_scheme', '' ) )`;
/// 3. a user: `do_action( 'auth_redirect', $user_id )`; when not `$secure`, a user whose `use_ssl` option is set is
///    sent to https from `wp-admin`; then return;
/// 4. no user: `nocache_headers()`, and the login page (`wp_login_url( $redirect, true )`) with the referer as the
///    way back from `options.php`, else the request's own URL.
pub fn auth_redirect(ports: &AuthPorts) -> Result<Option<Stop>, UserError> {
    let secure = ports.request.is_ssl()? || ports.redirects.force_ssl_admin()?;
    let secure = filter(
        ports,
        "secure_auth_redirect",
        HookValue::Bool(secure),
        Vec::new(),
    )?;
    let secure = truthy(&secure);

    let uri = server_text(ports, "REQUEST_URI")?;
    // If https is required and request is http, redirect.
    if secure && !ports.request.is_ssl()? && contains(&uri, b"wp-admin") {
        return to_https(ports, &uri).map(Some);
    }

    let scheme = filter(
        ports,
        "auth_redirect_scheme",
        HookValue::Str(String::new()),
        Vec::new(),
    )?;
    let user_id = ports
        .validator
        .validate(&HookValue::Str(String::new()), &scheme)?;
    if !is_empty(&user_id) {
        action(ports, "auth_redirect", vec![hv(&user_id)])?;

        // If the user wants ssl but the session is not ssl, redirect.
        if !secure
            && !is_empty(&ports.profiles.user_option("use_ssl", &user_id)?)
            && contains(&uri, b"wp-admin")
        {
            return to_https(ports, &uri).map(Some);
        }

        return Ok(None); // The cookie is good, so we're done.
    }

    // The cookie is no good, so force login.
    ports.redirects.nocache_headers()?;

    let redirect = if contains(&uri, b"/options.php") && !is_empty(&ports.redirects.referer()?) {
        ports.redirects.referer()?
    } else {
        let mut url = b"http://".to_vec();
        url.extend_from_slice(&server_text(ports, "HTTP_HOST")?);
        url.extend_from_slice(&uri);
        ports
            .redirects
            .set_url_scheme(&PhpValue::Str(url), &PhpValue::Null)?
    };

    let login_url = ports.urls.login_url_for(&redirect, true)?;
    stop(ports, &login_url).map(Some)
}

/// The https redirect: `set_url_scheme( REQUEST_URI, 'https' )` for an absolute request URI, else
/// `'https://' . HTTP_HOST . REQUEST_URI`.
fn to_https(ports: &AuthPorts, uri: &[u8]) -> Result<Stop, UserError> {
    let location = if uri.starts_with(b"http") {
        ports.redirects.set_url_scheme(
            &PhpValue::Str(uri.to_vec()),
            &PhpValue::Str(b"https".to_vec()),
        )?
    } else {
        let mut url = b"https://".to_vec();
        url.extend_from_slice(&server_text(ports, "HTTP_HOST")?);
        url.extend_from_slice(uri);
        PhpValue::Str(url)
    };
    stop(ports, &location)
}

/// `wp_redirect( $location ); exit;`: the port's [`Stop`], or an error when the request didn't end.
fn stop(ports: &AuthPorts, location: &PhpValue) -> Result<Stop, UserError> {
    ports.redirects.redirect(location)?.ok_or_else(|| {
        UserError::Hook(
            "auth_redirect() redirected, but the request did not end; nobody is signed in".into(),
        )
    })
}

/// `$_SERVER[ $name ]` as a string: an unset key reads as `null`, which `str_contains()` and `.` take as `''`.
fn server_text(ports: &AuthPorts, name: &str) -> Result<Vec<u8>, UserError> {
    Ok(ports
        .request
        .server(name)?
        .map_or_else(Vec::new, |value| to_php_string(&value)))
}

/// `str_contains( $haystack, $needle )`.
fn contains(haystack: &[u8], needle: &[u8]) -> bool {
    haystack.windows(needle.len()).any(|w| w == needle)
}
