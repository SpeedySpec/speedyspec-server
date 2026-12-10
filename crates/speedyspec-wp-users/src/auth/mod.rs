//! WordPress's sessions and sign-in (pluggable.php, user.php and the session token classes, WordPress 7.2-RC2), as
//! rules over [`AuthPorts`].
//!
//! - [`sessions`]: `WP_Session_Tokens`' and `WP_User_Meta_Session_Tokens`' steps. A [`Session`](sessions::Session)
//!   is RC2's ordered PHP array, and [`Sessions`](sessions::Sessions) one user's set, read from and written to the
//!   `session_tokens` user meta row through the metadata API, so `added_user_meta`, `updated_user_meta` and
//!   `deleted_user_meta` fire as in WordPress. [`SessionManager`](sessions::SessionManager) is
//!   `WP_Session_Tokens::get_instance()`'s class, and [`UserMetaSessions`](sessions::UserMetaSessions) the default
//!   one.
//! - [`cookies`]: `wp_generate_auth_cookie()`, `wp_parse_auth_cookie()`, `wp_validate_auth_cookie()`,
//!   `wp_set_auth_cookie()` and `wp_clear_auth_cookie()`.
//! - [`constants`]: `ms_cookie_constants()` and `wp_cookie_constants()`, as the values still to define.
//! - [`set_cookie_line`]: the `Set-Cookie` line PHP's `setcookie()` writes, for a caller that keeps the lines
//!   instead of sending them.
//!
//! The rules hold no state. Like the keys' [`KeyPorts`](crate::KeyPorts), every port a rule reaches comes in one
//! [`AuthPorts`] per call, and a pluggable function is reached through its port, so a PHP rebinding is honoured.
//!
//! Patterns: Data Mapper ([`sessions::read`] and [`sessions::write`] between the meta row and the
//! [`Sessions`](sessions::Sessions)), Composed Method (`create()` as [`sessions::new_session`]'s named steps, and each
//! cookie function), Strategy (the `session_token_manager` class as a [`SessionManager`](sessions::SessionManager))
//! and Observer (`attach_session_information`, `random_password` and the `auth_cookie_*` hooks through the Hook
//! API).

pub mod constants;
pub mod cookies;
pub mod sessions;
pub mod set_cookie_line;

use speedyspec_wp_hooks_contracts::HookApi;
use speedyspec_wp_meta_contracts::Metadata;
use speedyspec_wp_options_contracts::{NetworkOptions, Options};
use speedyspec_wp_users_contracts::{
    AuthCookieGenerator, AuthCookieParser, Constants, CurrentUserGetter, Die, KeyedHasher,
    Microtime, Notices, Passwords, RequestValues, ResponseCookies, Sites, UserByField, UserById,
};

use crate::keys::{PropertyReader, SaltCache};
use sessions::SessionManager;

/// Whether this request's key for a scheme is a phase 6 stand-in (the Secrets API couldn't answer it), so nothing
/// signed with it may sign anyone in.
pub trait StandIns {
    /// `true` when this request's `wp_salt( $scheme )` holds a stand-in. A scheme the request hasn't computed (or a
    /// `wp_salt()` rebound in PHP) is not known to be one.
    fn is_stand_in(&self, scheme: &[u8]) -> bool;
}

impl StandIns for SaltCache {
    fn is_stand_in(&self, scheme: &[u8]) -> bool {
        self.stand_in(scheme) == Some(true)
    }
}

/// Everything the session and sign-in rules reach, for one call.
pub struct AuthPorts<'a> {
    /// The Hook API, for `attach_session_information`, `session_token_manager` and the cookie hooks.
    pub hooks: &'a dyn HookApi,
    /// The metadata API, with meta type `user`: `get_user_meta()`, `update_user_meta()` and `delete_user_meta()`.
    pub meta: &'a dyn Metadata,
    /// `time()`, as the integer part of phase 6's `microtime()`, so a recording freezes one clock.
    pub clock: &'a dyn Microtime,
    /// `wp_generate_password()`, which fires `random_password`.
    pub passwords: &'a dyn Passwords,
    /// `$_SERVER`, `$_COOKIE`, `is_ssl()` and `$GLOBALS['login_grace_period']`.
    pub request: &'a dyn RequestValues,
    /// The cookie constants (`AUTH_COOKIE`, `COOKIEPATH`, ...), read with `constant()`.
    pub constants: &'a dyn Constants,
    /// `is_multisite()`, `get_network()` and `is_subdomain_install()`.
    pub sites: &'a dyn Sites,
    /// `get_option( 'home' )` and `get_option( 'siteurl' )`.
    pub options: &'a dyn Options,
    /// `get_site_option( 'siteurl' )`.
    pub network: &'a dyn NetworkOptions,
    /// PHP's warnings, such as "A non-numeric value encountered".
    pub notices: &'a dyn Notices,
    /// `wp_doing_ajax()`.
    pub stops: &'a dyn Die,
    /// `wp_hash()`.
    pub hasher: &'a dyn KeyedHasher,
    /// Whether a scheme's key is a stand-in this request.
    pub keys: &'a dyn StandIns,
    /// `get_user_by()`.
    pub users: &'a dyn UserByField,
    /// `get_userdata()`.
    pub userdata: &'a dyn UserById,
    /// `wp_get_current_user()`, for `get_current_user_id()`.
    pub current: &'a dyn CurrentUserGetter,
    /// `$user->ID`, `$user->user_login` and `$user->user_pass` on a `WP_User`.
    pub props: &'a dyn PropertyReader,
    /// `wp_parse_auth_cookie()`, which `wp_validate_auth_cookie()` calls.
    pub parser: &'a dyn AuthCookieParser,
    /// `wp_generate_auth_cookie()`, which `wp_set_auth_cookie()` calls.
    pub generator: &'a dyn AuthCookieGenerator,
    /// PHP's `setcookie()`.
    pub cookies: &'a dyn ResponseCookies,
    /// `WP_Session_Tokens::get_instance( $user_id )`'s `verify()` and `create()`.
    pub manager: &'a dyn SessionManager,
}
