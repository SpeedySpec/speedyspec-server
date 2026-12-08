//! [`PhpLoopbackCookies`]: the login cookie of the file editor's loopback (R7), minted as
//! `WP_REST_Admin_File_Editor_Controller::session_cookie()` mints it.
//!
//! A cookie-authenticated request gets a fresh auth cookie of about two minutes for its own WordPress session (the
//! secure one when the admin is HTTPS). A request authenticated by an application password, or whose `logged_in`
//! cookie is not the current user's, gets none, as in the reference. A bearer session token gets none either: its
//! claims hold only the session's verifier (a hash), and an auth cookie needs the session's own token. The cookie's
//! value is a [`Secret`]: it is in no answer, log or `Debug` output.

use speedyspec_admin_extensions::LoopbackCookies;
use speedyspec_hooks::Value as Php;
use speedyspec_wp_filesystem_contracts::{LoopbackAuth, Secret};

use crate::exit_answer::exiting;
use crate::wp::{call, constant, php_int, text_of};

/// How long the minted cookie lasts: `2 * MINUTE_IN_SECONDS`.
const LIFETIME: i64 = 2 * 60;

/// `PHP_URL_SCHEME`.
const PHP_URL_SCHEME: i64 = 0;

fn s(text: &str) -> Php {
    Php::Str(text.to_owned())
}

/// The loopback cookie, minted in PHP. A WordPress function that fails (a throwing `auth_cookie` filter) mints
/// nothing: the loopback then fails and the editor reverts the change, as without a session.
pub struct PhpLoopbackCookies;

impl LoopbackCookies for PhpLoopbackCookies {
    fn mint(&self) -> Option<LoopbackAuth> {
        if exiting() {
            return None;
        }
        let user = php_int(&call("get_current_user_id", &[]).ok()?);
        let token = text_of(&call("wp_get_session_token", &[]).ok()?);
        if user == 0 || token.is_empty() || app_password()? {
            return None;
        }
        // `wp_validate_auth_cookie( '', 'logged_in' ) !== $user`: false, or another user.
        let cookie_user = call("wp_validate_auth_cookie", &[s(""), s("logged_in")]).ok()?;
        if !matches!(&*cookie_user.read(), Php::Int(id) if *id == user) {
            return None;
        }
        let admin = call("admin_url", &[]).ok()?;
        let scheme = call("wp_parse_url", &[admin, Php::Int(PHP_URL_SCHEME)]).ok()?;
        let secure = matches!(&*scheme.read(), Php::Str(scheme) if scheme == "https");
        let name = constant(if secure {
            "SECURE_AUTH_COOKIE"
        } else {
            "AUTH_COOKIE"
        })?;
        let expiration = php_int(&call("time", &[]).ok()?) + LIFETIME;
        let value = call(
            "wp_generate_auth_cookie",
            &[
                Php::Int(user),
                Php::Int(expiration),
                s(if secure { "secure_auth" } else { "auth" }),
                s(&token),
            ],
        )
        .ok()?;
        Some(LoopbackAuth {
            cookie_name: name,
            cookie_value: Secret::new(text_of(&value)),
        })
    }
}

/// `null !== rest_get_authenticated_app_password()`; `None` when it cannot be asked.
fn app_password() -> Option<bool> {
    let exists = call(
        "function_exists",
        &[s("rest_get_authenticated_app_password")],
    )
    .ok()?;
    if !crate::wp::truthy(&exists) {
        return Some(false);
    }
    let uuid = call("rest_get_authenticated_app_password", &[]).ok()?;
    Some(!matches!(&*uuid.read(), Php::Null))
}
