//! WordPress's sessions and sign-in (pluggable.php, user.php and the session token classes, WordPress 7.2-RC2), as
//! rules over [`AuthPorts`].
//!
//! - [`sessions`]: `WP_Session_Tokens`' and `WP_User_Meta_Session_Tokens`' steps. A [`Session`](sessions::Session)
//!   is RC2's ordered PHP array, and [`Sessions`](sessions::Sessions) one user's set, read from and written to the
//!   `session_tokens` user meta row through the metadata API, so `added_user_meta`, `updated_user_meta` and
//!   `deleted_user_meta` fire as in WordPress. The store is the contracts' [`SessionManager`] port, and
//!   [`UserMetaSessions`](sessions::UserMetaSessions) the default one.
//! - [`cookies`]: `wp_generate_auth_cookie()`, `wp_parse_auth_cookie()`, `wp_validate_auth_cookie()`,
//!   `wp_set_auth_cookie()` and `wp_clear_auth_cookie()`.
//! - [`constants`]: `ms_cookie_constants()` and `wp_cookie_constants()`, as the values still to define.
//! - [`set_cookie_line`]: the `Set-Cookie` line PHP's `setcookie()` writes, for a caller that keeps the lines
//!   instead of sending them.
//! - [`sign_in`]: `wp_signon()`, `wp_authenticate()`, `wp_logout()` and the `authenticate` and
//!   `determine_current_user` callbacks (`wp_authenticate_username_password()`, `wp_authenticate_email_password()`,
//!   `wp_authenticate_cookie()`, `wp_authenticate_spam_check()` and `wp_validate_logged_in_cookie()`).
//! - [`redirect`]: `auth_redirect()`, which ends the request through
//!   [`Redirects::redirect`](speedyspec_wp_users_contracts::Redirects::redirect).
//!
//! The rules hold no state. Like the keys' [`KeyPorts`](crate::KeyPorts), every port a rule reaches comes in one
//! [`AuthPorts`] per call, and a pluggable function is reached through its port, so a PHP rebinding is honoured.
//!
//! Patterns: Data Mapper ([`sessions::read`] and [`sessions::write`] between the meta row and the
//! [`Sessions`](sessions::Sessions)), Composed Method (`create()` as [`sessions::new_session`]'s named steps, and each
//! cookie function), Strategy (the session store as a [`SessionManager`])
//! and Observer (`attach_session_information`, `random_password` and the `auth_cookie_*` hooks through the Hook
//! API, and the `authenticate` callbacks, which reach each other only through the `authenticate` filter, as a Chain of
//! Responsibility) and Gateway ([`SignInSteps`], the PHP object model's calls the contracts have no port for, and the
//! redirects, URLs, `$wpdb` and the other areas' functions reached through their contracts ports).

pub mod constants;
pub mod cookies;
pub mod redirect;
pub mod sessions;
pub mod set_cookie_line;
pub mod sign_in;

use speedyspec_php_serialize::PhpValue;
use speedyspec_wp_db_contracts::Wpdb;
use speedyspec_wp_hooks_contracts::{Callback, HookApi, HookValue};
use speedyspec_wp_meta_contracts::Metadata;
use speedyspec_wp_options_contracts::{NetworkOptions, Options};
use speedyspec_wp_users_contracts::{
    AuthCookieClearer, AuthCookieGenerator, AuthCookieParser, AuthCookieSetter,
    AuthCookieValidator, Authenticator, Constants, CurrentUserGetter, CurrentUserSetter, Die,
    ErrorObjects, Formatting, KeyedHasher, Microtime, Notices, PasswordSetter, Passwords,
    Redirects, RequestValues, ResponseCookies, SessionManager, Sites, Translator, Urls,
    UserByField, UserById, UserError, UserProfiles,
};

use crate::keys::{PropertyReader, SaltCache};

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

/// The PHP object model's calls the sign-in rules make and no contracts port covers: a by-reference action, a named
/// function as a callback, `instanceof WP_User`, `new WP_User` and a property write (Gateway). The rules use it; the
/// PHP side implements it, as it does [`UserWriteSteps`](crate::UserWriteSteps), so a `WP_User` subclass and a
/// plugin's callbacks run as in WordPress. Each method is the RC2 call it stands for. Other areas' functions
/// (`get_error_code()`, `is_user_spammy()`, `is_blog_admin()`, `is_network_admin()` and `get_user_option()`) come
/// through their contracts ports in [`AuthPorts`].
pub trait SignInSteps {
    /// `do_action_ref_array( 'wp_authenticate', array( &$login, &$password ) )` (user.php L80-L91): both values as
    /// the callbacks left them.
    fn authenticate_action(
        &self,
        login: &PhpValue,
        password: &PhpValue,
    ) -> Result<(PhpValue, PhpValue), UserError>;
    /// The named WordPress function as a hook callback, as `add_filter( $hook, 'wp_authenticate_cookie', … )` names
    /// it, so `remove_filter()` and `has_filter()` find it by name.
    fn callback(&self, function: &str) -> Callback;
    /// `$value instanceof WP_User`.
    fn is_user(&self, value: &HookValue) -> Result<bool, UserError>;
    /// `new WP_User( $id )`.
    fn new_user(&self, id: &HookValue) -> Result<HookValue, UserError>;
    /// `$user->$name = $value`: the object after the write (the same object, for a live one).
    fn set_prop(
        &self,
        user: &HookValue,
        name: &str,
        value: &PhpValue,
    ) -> Result<HookValue, UserError>;
    /// PHP's `E_WARNING` `Undefined array key "$key"`, as reading an unset `$_SERVER` entry directly raises it
    /// (`$_SERVER['REQUEST_METHOD']` in `wp_validate_auth_cookie()`). Defaults to raising nothing.
    fn undefined_key(&self, key: &str) -> Result<(), UserError> {
        let _ = key;
        Ok(())
    }
}

/// The stores of the session classes a `session_token_manager` filter may name instead of WordPress's (Abstract
/// Factory): only PHP can construct one, so the PHP side implements this.
pub trait SessionManagers {
    /// `new $class( $user_id )`'s storage methods as a [`SessionManager`] (each call made on an instance for that
    /// call's user), or `None` when `class` names no `WP_Session_Tokens` subclass PHP can construct.
    fn named(&self, class: &[u8]) -> Result<Option<Box<dyn SessionManager + '_>>, UserError>;
}

/// No other session class: every name but WordPress's fails closed.
pub struct NoSessionManagers;

impl SessionManagers for NoSessionManagers {
    fn named(&self, _class: &[u8]) -> Result<Option<Box<dyn SessionManager + '_>>, UserError> {
        Ok(None)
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
    /// `$_SERVER`, `$_COOKIE`, `$_POST`, `is_ssl()`, `is_blog_admin()`, `is_network_admin()` and the globals.
    pub request: &'a dyn RequestValues,
    /// The cookie constants (`AUTH_COOKIE`, `COOKIEPATH`, ...), read with `constant()`.
    pub constants: &'a dyn Constants,
    /// `is_multisite()`, `get_network()`, `is_subdomain_install()` and `is_user_spammy()`.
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
    /// The session store `WP_Session_Tokens`' storage methods reach ([`UserMetaSessions`](sessions::UserMetaSessions)
    /// by default). Bind it to the same clock as [`clock`](Self::clock), so a session and its cookie agree on
    /// `time()`.
    pub manager: &'a dyn SessionManager,
    /// The stores of the other classes `session_token_manager` may name.
    pub managers: &'a dyn SessionManagers,
    /// `sanitize_user()`, `esc_html()` and `is_email()`.
    pub formatting: &'a dyn Formatting,
    /// `__()`, for the sign-in errors.
    pub translator: &'a dyn Translator,
    /// `new WP_Error()`, `$error->add()`, `$error->get_error_code()` and `is_wp_error()`.
    pub errors: &'a dyn ErrorObjects,
    /// `wp_lostpassword_url()` and `wp_login_url( $redirect, $force_reauth )`.
    pub urls: &'a dyn Urls,
    /// `wp_redirect()` and `exit`, `set_url_scheme()`, `nocache_headers()`, `wp_get_referer()` and
    /// `force_ssl_admin()`.
    pub redirects: &'a dyn Redirects,
    /// `wp_authenticate()`, which `wp_signon()` calls.
    pub authenticator: &'a dyn Authenticator,
    /// `wp_validate_auth_cookie()`, which the cookie callbacks and `auth_redirect()` call.
    pub validator: &'a dyn AuthCookieValidator,
    /// `wp_set_auth_cookie()`, which `wp_signon()` calls.
    pub setter: &'a dyn AuthCookieSetter,
    /// `wp_clear_auth_cookie()`, which `wp_logout()` calls.
    pub clearer: &'a dyn AuthCookieClearer,
    /// `wp_set_current_user()`, which `wp_logout()` calls.
    pub current_setter: &'a dyn CurrentUserSetter,
    /// `wp_set_password()`, which the callbacks call to rehash.
    pub password_setter: &'a dyn PasswordSetter,
    /// `$wpdb`, for `wp_signon()`'s `user_activation_key` update.
    pub wpdb: &'a dyn Wpdb,
    /// `get_user_option()`, for `auth_redirect()`'s `use_ssl`.
    pub profiles: &'a dyn UserProfiles,
    /// The PHP object model's calls no contracts port covers.
    pub steps: &'a dyn SignInSteps,
}
