//! pluggable.php's sign-in and auth cookie functions, user.php's sign-in, authentication callbacks and session
//! functions, and the cookie constants (WordPress 7.2-RC2) as natives and pluggable ports: the defaults bound at the
//! sign-in pluggables' keys ([`NativeAuthenticator`], [`NativeLogout`], [`NativeAuthCookieValidator`],
//! [`NativeAuthCookieGenerator`], [`NativeAuthCookieParser`], [`NativeAuthCookieSetter`], [`NativeAuthCookieClearer`]
//! and [`NativeAuthRedirect`]), and the functions `auth.php` calls (`SpeedySpec\WpUsers\Native\…`).
//!
//! Each default runs the Rust rule (`speedyspec-wp-users`'s sessions and sign-in) over [`AuthPorts`] built from the
//! area's ports, every one resolved from the container on every call. Where RC2 calls a pluggable function, the rule
//! calls its port, so a PHP object bound at the key is honoured by the others. The request's [`SaltCache`] says which
//! keys are stand-ins (carry-over 2), and the session store reads the clock the rules read (carry-over 3).
//!
//! Owner decision 4: on a REST request, the cookie callbacks answer `false` unless rest-api.php's
//! `rest_cookie_collect_status()` and `rest_cookie_check_errors()` are declared, and the area wires both, by name, when
//! they are and nothing has: so a REST request a cookie signs in always demands its `wp_rest` nonce.
//!
//! No cookie, token, HMAC or password is logged or put in an error.
//!
//! [`SaltCache`]: speedyspec_wp_users::SaltCache

use std::rc::Rc;

use speedyspec_php_ext::Value;
use speedyspec_php_serialize::{PhpValue, to_hook_value};
use speedyspec_wp_hooks_contracts::HookValue;
use speedyspec_wp_users::{AuthPorts, constants, cookies, redirect, sign_in};
use speedyspec_wp_users_contracts::{
    AuthCookieClearer, AuthCookieGenerator, AuthCookieParser, AuthCookieSetter,
    AuthCookieValidator, AuthRedirect, Authenticator, KeyedHasher, Logout, UserError,
};

use crate::Shared;
use crate::adapters::{call_helper, call_php, exists, rust_entry, rust_value, truthy};
use crate::auth_adapters::{PhpProfiles, PhpSessionManagers, PhpSignInSteps};
use crate::keys_native::PhpProperties;
use crate::native::{Native, R, a, back, port_error, rust};
use crate::query_native::QueryHooks;
use crate::write_adapters::live;

/// The `ms_cookie_constants()` constants: the multisite paths and domain.
const MULTISITE_CONSTANTS: [&str; 4] = [
    "COOKIEPATH",
    "SITECOOKIEPATH",
    "ADMIN_COOKIE_PATH",
    "COOKIE_DOMAIN",
];

/// rest-api.php's cookie status collector, on the five `auth_cookie_*` actions (default-filters.php).
const REST_STATUS: &str = "rest_cookie_collect_status";
/// rest-api.php's nonce check, on `rest_authentication_errors` at 100 (default-filters.php).
const REST_ERRORS: &str = "rest_cookie_check_errors";
/// The actions [`REST_STATUS`] collects from.
const REST_STATUS_ACTIONS: [&str; 5] = [
    "auth_cookie_malformed",
    "auth_cookie_expired",
    "auth_cookie_bad_username",
    "auth_cookie_bad_hash",
    "auth_cookie_valid",
];

fn shared() -> Result<Rc<Shared>, UserError> {
    crate::shared().map_err(|_| crate::user_native::unavailable())
}

/// A value the rules take: plain, a PHP object kept as itself (a live marker).
fn plain_in(value: &HookValue) -> Result<HookValue, UserError> {
    Ok(to_hook_value(&rust_value(value)?))
}

/// The pluggables as the rules call them (Adapter): each argument made the PHP value again, each answer plain.
struct Plain<'a>(&'a Shared);

impl KeyedHasher for Plain<'_> {
    fn wp_hash(
        &self,
        data: &HookValue,
        scheme: &HookValue,
        algo: &HookValue,
    ) -> Result<HookValue, UserError> {
        plain_in(
            &self
                .0
                .hasher
                .wp_hash(&live(data)?, &live(scheme)?, &live(algo)?)?,
        )
    }
}

impl Authenticator for Plain<'_> {
    fn authenticate(
        &self,
        username: &HookValue,
        password: &HookValue,
    ) -> Result<HookValue, UserError> {
        plain_in(
            &self
                .0
                .authenticator
                .authenticate(&live(username)?, &live(password)?)?,
        )
    }
}

impl AuthCookieValidator for Plain<'_> {
    fn validate(&self, cookie: &HookValue, scheme: &HookValue) -> Result<PhpValue, UserError> {
        self.0.validator.validate(&live(cookie)?, &live(scheme)?)
    }
}

impl AuthCookieParser for Plain<'_> {
    fn parse(&self, cookie: &HookValue, scheme: &HookValue) -> Result<PhpValue, UserError> {
        self.0.parser.parse(&live(cookie)?, &live(scheme)?)
    }
}

impl AuthCookieGenerator for Plain<'_> {
    fn generate(
        &self,
        user_id: &HookValue,
        expiration: &HookValue,
        scheme: &HookValue,
        token: &HookValue,
    ) -> Result<PhpValue, UserError> {
        self.0.generator.generate(
            &live(user_id)?,
            &live(expiration)?,
            &live(scheme)?,
            &live(token)?,
        )
    }
}

impl AuthCookieSetter for Plain<'_> {
    fn set(
        &self,
        user_id: &HookValue,
        remember: &HookValue,
        secure: &HookValue,
        token: &HookValue,
    ) -> Result<(), UserError> {
        self.0.auth_setter.set(
            &live(user_id)?,
            &live(remember)?,
            &live(secure)?,
            &live(token)?,
        )
    }
}

impl AuthCookieClearer for Plain<'_> {
    fn clear(&self) -> Result<(), UserError> {
        self.0.clearer.clear()
    }
}

/// Runs `body` over the sign-in's ports, as a Rust caller's or a native's use of the area.
pub(crate) fn authed<T>(
    body: impl FnOnce(&Shared, &AuthPorts) -> Result<T, UserError>,
) -> Result<T, UserError> {
    rust_entry(|| {
        let shared = shared()?;
        let hooks = QueryHooks(&shared.hooks);
        let pluggables = Plain(&shared);
        // Carry-over 2: this request's wp_salt() cache, the one the keys' rules fill.
        let salts = shared.salt_cache();
        let ports = AuthPorts {
            hooks: &hooks,
            meta: &shared.metadata,
            // Carry-over 3: the clock the session store reads.
            clock: shared.clock.as_ref(),
            passwords: shared.passwords.as_ref(),
            request: shared.request.as_ref(),
            constants: shared.constants.as_ref(),
            sites: shared.sites.as_ref(),
            options: &shared.options,
            network: &shared.network,
            notices: shared.notices.as_ref(),
            stops: shared.stops.as_ref(),
            hasher: &pluggables,
            keys: salts.as_ref(),
            users: shared.by_field.as_ref(),
            userdata: shared.by_id.as_ref(),
            current: shared.getter.as_ref(),
            props: &PhpProperties,
            parser: &pluggables,
            generator: &pluggables,
            cookies: shared.response_cookies.as_ref(),
            manager: shared.session_manager.as_ref(),
            managers: &PhpSessionManagers,
            formatting: shared.formatting.as_ref(),
            translator: shared.translator.as_ref(),
            errors: shared.error_objects.as_ref(),
            urls: shared.urls.as_ref(),
            redirects: shared.redirects.as_ref(),
            authenticator: &pluggables,
            validator: &pluggables,
            setter: &pluggables,
            clearer: &pluggables,
            current_setter: shared.setter.as_ref(),
            password_setter: shared.password_setter.as_ref(),
            wpdb: shared.wpdb.as_ref(),
            profiles: &PhpProfiles,
            steps: &PhpSignInSteps,
        };
        body(&shared, &ports)
    })
}

// ----- Owner decision 4 and the late wiring

/// `has_filter( $hook, $callback )`, through PHP: whether anything hooked it already.
fn hooked(hook: &str, callback: &str) -> Result<bool, UserError> {
    Ok(!matches!(
        call_php(
            "has_filter",
            &[Value::Str(hook.into()), Value::Str(callback.into())]
        )?,
        Value::Bool(false)
    ))
}

/// `add_filter( $hook, $callback, $priority, $accepted )` when `$callback` isn't hooked there already.
pub(crate) fn wire(
    hook: &str,
    callback: &str,
    priority: i64,
    accepted: i64,
) -> Result<(), UserError> {
    // Review M2: each line at most once a request, so a plugin's later remove_filter() stands, as in RC2.
    let line = format!("{hook}|{callback}");
    if WIRED.with(|wired| wired.borrow().contains(&line)) {
        return Ok(());
    }
    // Final review M2: the line counts as wired only once it is hooked, so a failed add_filter() leaves it unwired
    // and rest_refused() fails closed.
    if !hooked(hook, callback)? {
        call_php(
            "add_filter",
            &[
                Value::Str(hook.into()),
                Value::Str(callback.into()),
                Value::Int(priority),
                Value::Int(accepted),
            ],
        )?;
    }
    WIRED.with(|wired| wired.borrow_mut().insert(line));
    Ok(())
}

/// The lines default-filters.php adds for functions another file declares, wired once those functions exist (they
/// load after the request starts): the application password callbacks (`authenticate` and
/// `determine_current_user` at 20) and owner decision 4's REST cookie lines. Each only when declared and not hooked.
pub(crate) fn wire_late() -> Result<(), UserError> {
    if exists("wp_authenticate_application_password") {
        wire(
            "authenticate",
            "wp_authenticate_application_password",
            20,
            3,
        )?;
    }
    if exists("wp_validate_application_password") {
        wire(
            "determine_current_user",
            "wp_validate_application_password",
            20,
            1,
        )?;
    }
    if exists(REST_STATUS) && exists(REST_ERRORS) {
        for action in REST_STATUS_ACTIONS {
            wire(action, REST_STATUS, 10, 1)?;
        }
        wire("rest_authentication_errors", REST_ERRORS, 100, 1)?;
    }
    Ok(())
}

thread_local! {
    /// The lines [`wire`] has wired (or found hooked) this request, as `hook|callback`.
    static WIRED: std::cell::RefCell<std::collections::HashSet<String>> =
        std::cell::RefCell::new(std::collections::HashSet::new());
}

/// Forgets the lines [`wire`] wired, at the start of a request.
pub(crate) fn reset_wiring() {
    WIRED.with(|wired| wired.borrow_mut().clear());
}

/// Owner decision 4: a REST request may be signed in by cookie only while rest-api.php's nonce check can run.
///
/// Whether the request is a REST request is read from the request, as the worker routes it (review I3): RC2's
/// `WP::init()` validates the cookie before `rest_api_loaded()` defines `REST_REQUEST`, so the constant can't say. The
/// helper `rest_request()` (auth.php) answers `true` for `REST_REQUEST`, a `rest_route` query var (`$_GET` or `$_POST`,
/// as `WP::parse_request()` reads it), or a path under the REST prefix below the home path (with or without
/// `/index.php`).
///
/// The nonce check can run only where [`wire_late`] wired it this request: rest-api.php's functions declared but never
/// wired (a request role that never reaches `wp_cookie_constants()` after rest-api.php loads, review I1) count as
/// undeclared, so a REST request is refused rather than signed in without the check.
fn rest_refused() -> Result<bool, UserError> {
    let line = format!("rest_authentication_errors|{REST_ERRORS}");
    if exists(REST_STATUS)
        && exists(REST_ERRORS)
        && WIRED.with(|wired| wired.borrow().contains(&line))
    {
        return Ok(false);
    }
    Ok(truthy(&call_helper("rest_request", &[])?))
}

// ----- The defaults bound at the pluggables' keys

/// `wp_authenticate()`'s default (pluggable.php L572-L629), bound at `AUTHENTICATOR`.
pub struct NativeAuthenticator;

impl Authenticator for NativeAuthenticator {
    fn authenticate(
        &self,
        username: &HookValue,
        password: &HookValue,
    ) -> Result<HookValue, UserError> {
        authed(|_, ports| sign_in::authenticate(ports, &plain_in(username)?, &plain_in(password)?))
    }
}

/// `wp_logout()`'s default (pluggable.php L647-L666), bound at `LOGOUT`.
pub struct NativeLogout;

impl Logout for NativeLogout {
    fn logout(&self) -> Result<(), UserError> {
        authed(|_, ports| sign_in::logout(ports))
    }
}

/// `wp_validate_auth_cookie()`'s default (pluggable.php L688-L788), bound at `AUTH_COOKIE_VALIDATOR`, with owner
/// decision 4's REST guard first.
pub struct NativeAuthCookieValidator;

impl AuthCookieValidator for NativeAuthCookieValidator {
    fn validate(&self, cookie: &HookValue, scheme: &HookValue) -> Result<PhpValue, UserError> {
        authed(|_, ports| {
            if rest_refused()? {
                return Ok(PhpValue::Bool(false));
            }
            cookies::validate(ports, &plain_in(cookie)?, &plain_in(scheme)?)
        })
    }
}

/// `wp_generate_auth_cookie()`'s default (pluggable.php L805-L853), bound at `AUTH_COOKIE_GENERATOR`.
pub struct NativeAuthCookieGenerator;

impl AuthCookieGenerator for NativeAuthCookieGenerator {
    fn generate(
        &self,
        user_id: &HookValue,
        expiration: &HookValue,
        scheme: &HookValue,
        token: &HookValue,
    ) -> Result<PhpValue, UserError> {
        authed(|_, ports| {
            cookies::generate(
                ports,
                &plain_in(user_id)?,
                &plain_in(expiration)?,
                &plain_in(scheme)?,
                &plain_in(token)?,
            )
        })
    }
}

/// `wp_parse_auth_cookie()`'s default (pluggable.php L870-L913), bound at `AUTH_COOKIE_PARSER`.
pub struct NativeAuthCookieParser;

impl AuthCookieParser for NativeAuthCookieParser {
    fn parse(&self, cookie: &HookValue, scheme: &HookValue) -> Result<PhpValue, UserError> {
        authed(|_, ports| cookies::parse(ports, &plain_in(cookie)?, &plain_in(scheme)?))
    }
}

/// `wp_set_auth_cookie()`'s default (pluggable.php L935-L1067), bound at `AUTH_COOKIE_SETTER`.
pub struct NativeAuthCookieSetter;

impl AuthCookieSetter for NativeAuthCookieSetter {
    fn set(
        &self,
        user_id: &HookValue,
        remember: &HookValue,
        secure: &HookValue,
        token: &HookValue,
    ) -> Result<(), UserError> {
        authed(|_, ports| {
            cookies::set(
                ports,
                &plain_in(user_id)?,
                &plain_in(remember)?,
                &plain_in(secure)?,
                &plain_in(token)?,
            )
        })
    }
}

/// `wp_clear_auth_cookie()`'s default (pluggable.php L1077-L1113), bound at `AUTH_COOKIE_CLEARER`.
pub struct NativeAuthCookieClearer;

impl AuthCookieClearer for NativeAuthCookieClearer {
    fn clear(&self) -> Result<(), UserError> {
        authed(|_, ports| cookies::clear(ports))
    }
}

/// `auth_redirect()`'s default (pluggable.php L1286-L1356), bound at `AUTH_REDIRECT`. A redirect ends the request
/// through the real `wp_redirect()` and `exit` ([`Redirects::redirect`]); the native then returns at once.
///
/// [`Redirects::redirect`]: speedyspec_wp_users_contracts::Redirects::redirect
pub struct NativeAuthRedirect;

impl AuthRedirect for NativeAuthRedirect {
    fn auth_redirect(&self) -> Result<(), UserError> {
        authed(|_, ports| redirect::auth_redirect(ports).map(|_| ()))
    }
}

/// Defines the cookie constants not yet defined, as `wp_cookie_constants()` (and, on multisite,
/// `ms_cookie_constants()` before it) would: every one when `only` is `None`, else only those named.
pub(crate) fn define_cookie_constants(only: Option<&[&str]>) -> Result<(), UserError> {
    authed(|shared, ports| {
        for (name, value) in constants::cookie_constants(ports)? {
            if only.is_none_or(|names| names.contains(&name)) {
                shared.constants.define(name, &value)?;
            }
        }
        Ok(())
    })
}

/// The process environment variable naming the worker's request role (speedyspec-admin-rest's `APP_ROLE_ENV`).
const APP_ROLE_ENV: &str = "SPEEDYSPEC_APP_ROLE";

/// The request roles that never run wp-settings.php, so nothing fires `muplugins_loaded`: the admin API's
/// (speedyspec-admin-rest's `ADMIN_API_ROLE` and `MEMBER_ROLE`). Their workers boot from configuration alone: the
/// database and the network come from the environment and the preload, never from `wp-config.php`.
const ROLES_WITHOUT_SETTINGS: [&str; 2] = ["admin-api", "admin-api-member"];

/// Whether this worker's requests never run wp-settings.php (review I1).
pub(crate) fn runs_without_settings() -> bool {
    std::env::var(APP_ROLE_ENV).is_ok_and(|role| ROLES_WITHOUT_SETTINGS.contains(&role.as_str()))
}

/// The cookie constants, as the request starts in a role that never runs wp-settings.php: RC2's values, with the
/// network wp-config.php's constants give (the worker's preload defines them), since no file has declared
/// `is_multisite()` or `get_network()` yet. The options are the request's site's, read natively.
pub(crate) fn define_configured_cookie_constants() -> Result<(), UserError> {
    authed(|shared, ports| {
        for (name, value) in constants::configured_cookie_constants(ports)? {
            shared.constants.define(name, &value)?;
        }
        Ok(())
    })
}

// ----- The natives auth.php calls

/// A port's answer as PHP holds it.
fn out(answer: Result<HookValue, UserError>) -> R {
    let answer = answer.map_err(port_error)?;
    back(&rust(&answer)?)
}

/// A port's PHP-value answer as PHP holds it.
fn out_value(answer: Result<PhpValue, UserError>) -> R {
    back(&answer.map_err(port_error)?)
}

/// A port's empty answer.
fn done(answer: Result<(), UserError>) -> R {
    answer.map_err(port_error)?;
    Ok(Value::Null)
}

fn area() -> Result<Rc<Shared>, speedyspec_php::native::NativeError> {
    crate::shared()
}

fn wp_authenticate(args: &[Value]) -> R {
    out(area()?.authenticator.authenticate(&a(args, 0), &a(args, 1)))
}

fn wp_logout(_args: &[Value]) -> R {
    done(area()?.logout.logout())
}

fn wp_validate_auth_cookie(args: &[Value]) -> R {
    out_value(area()?.validator.validate(&a(args, 0), &a(args, 1)))
}

fn wp_generate_auth_cookie(args: &[Value]) -> R {
    out_value(
        area()?
            .generator
            .generate(&a(args, 0), &a(args, 1), &a(args, 2), &a(args, 3)),
    )
}

fn wp_parse_auth_cookie(args: &[Value]) -> R {
    out_value(area()?.parser.parse(&a(args, 0), &a(args, 1)))
}

fn wp_set_auth_cookie(args: &[Value]) -> R {
    done(
        area()?
            .auth_setter
            .set(&a(args, 0), &a(args, 1), &a(args, 2), &a(args, 3)),
    )
}

fn wp_clear_auth_cookie(_args: &[Value]) -> R {
    done(area()?.clearer.clear())
}

fn auth_redirect(_args: &[Value]) -> R {
    done(area()?.auth_redirect.auth_redirect())
}

fn wp_signon(args: &[Value]) -> R {
    let (credentials, secure) = (a(args, 0), a(args, 1));
    out(authed(|_, ports| {
        sign_in::signon(ports, &plain_in(&credentials)?, &plain_in(&secure)?)
    }))
}

fn wp_authenticate_username_password(args: &[Value]) -> R {
    let (user, name, password) = (a(args, 0), a(args, 1), a(args, 2));
    out(authed(|_, ports| {
        sign_in::username_password(
            ports,
            &plain_in(&user)?,
            &plain_in(&name)?,
            &plain_in(&password)?,
        )
    }))
}

fn wp_authenticate_email_password(args: &[Value]) -> R {
    let (user, email, password) = (a(args, 0), a(args, 1), a(args, 2));
    out(authed(|_, ports| {
        sign_in::email_password(
            ports,
            &plain_in(&user)?,
            &plain_in(&email)?,
            &plain_in(&password)?,
        )
    }))
}

fn wp_authenticate_cookie(args: &[Value]) -> R {
    let (user, name, password) = (a(args, 0), a(args, 1), a(args, 2));
    out(authed(|_, ports| {
        sign_in::cookie(
            ports,
            &plain_in(&user)?,
            &plain_in(&name)?,
            &plain_in(&password)?,
        )
    }))
}

fn wp_authenticate_spam_check(args: &[Value]) -> R {
    let user = a(args, 0);
    out(authed(|_, ports| {
        sign_in::spam_check(ports, &plain_in(&user)?)
    }))
}

fn wp_validate_logged_in_cookie(args: &[Value]) -> R {
    let user_id = a(args, 0);
    out(authed(|_, ports| {
        sign_in::validate_logged_in_cookie(ports, &plain_in(&user_id)?)
    }))
}

/// `wp_get_session_token()`: the `logged_in` cookie's token, or `''`.
fn session_token() -> Result<PhpValue, UserError> {
    let shared = shared()?;
    let cookie = shared.parser.parse(
        &HookValue::Str(String::new()),
        &HookValue::Str("logged_in".into()),
    )?;
    let token = match &cookie {
        PhpValue::Array(items) => items
            .iter()
            .find(|(k, _)| *k == speedyspec_php_serialize::PhpKey::Str(b"token".to_vec()))
            .map(|(_, v)| v.clone()),
        _ => None,
    };
    Ok(match token {
        Some(token) if !speedyspec_php_serialize::semantics::is_empty(&token) => token,
        _ => PhpValue::Str(Vec::new()),
    })
}

fn wp_get_session_token(_args: &[Value]) -> R {
    out_value(rust_entry(session_token))
}

/// `WP_Session_Tokens::get_instance( get_current_user_id() )`.
fn current_manager() -> R {
    let id = crate::native::call_php("get_current_user_id", &[])?;
    crate::native::call_php("WP_Session_Tokens::get_instance", &[id])
}

fn wp_get_all_sessions(_args: &[Value]) -> R {
    crate::native::call_method(&current_manager()?, "get_all", &[])
}

/// `$manager->$method( $token )` for the current session's token, when there is one.
fn with_current_token(method: &str) -> R {
    let token = rust_entry(session_token).map_err(port_error)?;
    if truthy(&back(&token)?) {
        crate::native::call_method(&current_manager()?, method, &[back(&token)?])?;
    }
    Ok(Value::Null)
}

fn wp_destroy_current_session(_args: &[Value]) -> R {
    with_current_token("destroy")
}

fn wp_destroy_other_sessions(_args: &[Value]) -> R {
    with_current_token("destroy_others")
}

fn wp_destroy_all_sessions(_args: &[Value]) -> R {
    crate::native::call_method(&current_manager()?, "destroy_all", &[])?;
    Ok(Value::Null)
}

/// `wp_cookie_constants()`: the constants not yet defined (wp-settings.php L586), then the lines wired once the files
/// that declare their callbacks have loaded ([`wire_late`]).
fn wp_cookie_constants(_args: &[Value]) -> R {
    done(define_cookie_constants(None).and_then(|()| rust_entry(wire_late)))
}

/// `ms_cookie_constants()`: the multisite constants not yet defined (wp-settings.php L582).
fn ms_cookie_constants(_args: &[Value]) -> R {
    done(define_cookie_constants(Some(&MULTISITE_CONSTANTS)))
}

/// The native functions, by their names under [`crate::NATIVE`].
pub(crate) const ENTRIES: &[(&str, Native)] = &[
    ("wp_authenticate", wp_authenticate),
    ("wp_logout", wp_logout),
    ("wp_validate_auth_cookie", wp_validate_auth_cookie),
    ("wp_generate_auth_cookie", wp_generate_auth_cookie),
    ("wp_parse_auth_cookie", wp_parse_auth_cookie),
    ("wp_set_auth_cookie", wp_set_auth_cookie),
    ("wp_clear_auth_cookie", wp_clear_auth_cookie),
    ("auth_redirect", auth_redirect),
    ("wp_signon", wp_signon),
    (
        "wp_authenticate_username_password",
        wp_authenticate_username_password,
    ),
    (
        "wp_authenticate_email_password",
        wp_authenticate_email_password,
    ),
    ("wp_authenticate_cookie", wp_authenticate_cookie),
    ("wp_authenticate_spam_check", wp_authenticate_spam_check),
    ("wp_validate_logged_in_cookie", wp_validate_logged_in_cookie),
    ("wp_get_session_token", wp_get_session_token),
    ("wp_get_all_sessions", wp_get_all_sessions),
    ("wp_destroy_current_session", wp_destroy_current_session),
    ("wp_destroy_other_sessions", wp_destroy_other_sessions),
    ("wp_destroy_all_sessions", wp_destroy_all_sessions),
    ("wp_cookie_constants", wp_cookie_constants),
    ("ms_cookie_constants", ms_cookie_constants),
];
