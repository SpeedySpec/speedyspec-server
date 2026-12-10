//! Signing in and out (user.php L41-L358 and L555-L599, pluggable.php L690-L766, WordPress 7.2-RC2), each a
//! Composed Method over [`AuthPorts`] that answers as RC2's function does:
//!
//! - [`signon`] is `wp_signon()`: `$_POST`'s `log` (unslashed), `pwd` and `rememberme` when no credentials are given,
//!   the by-reference `wp_authenticate` action, `secure_signon_cookie`, the `$auth_secure_cookie` global,
//!   `wp_authenticate_cookie` added at 30, `wp_authenticate()`, `wp_set_auth_cookie()`, the raw
//!   `user_activation_key` update (no cache clean, no `profile_update`) and `wp_login`.
//! - [`authenticate`] is `wp_authenticate()`, the [`Authenticator`](speedyspec_wp_users_contracts::Authenticator)
//!   port's neutral answer: `sanitize_user()`, `trim()`, the `authenticate` filter, `authentication_failed` for `null`
//!   or `false`, and `wp_login_failed` for every `WP_Error` but `empty_username` and `empty_password`.
//! - [`logout`] is `wp_logout()`.
//! - [`username_password`], [`email_password`], [`cookie`] and [`spam_check`] are the `authenticate` callbacks, and
//!   [`validate_logged_in_cookie`] the `determine_current_user` one. A caller hooks them by WordPress's names; they
//!   reach each other only through the `authenticate` filter (Chain of Responsibility), never by a direct call.
//!
//! The pluggables they call go through their ports (`wp_authenticate()`, `wp_set_auth_cookie()`,
//! `wp_validate_auth_cookie()`, `wp_parse_auth_cookie()`, `wp_clear_auth_cookie()`, `wp_set_current_user()`,
//! `wp_set_password()`, `wp_check_password()` and `wp_password_needs_rehash()`), so a PHP rebinding is honoured.
//!
//! Every message goes through [`Translator`](speedyspec_wp_users_contracts::Translator) and is RC2's, byte for byte,
//! HTML and escaping included.
//!
//! One documented break ([[no-phpass]]): a phpass (`$P$`, `$H$`) or raw MD5 (32 characters or fewer) hash never
//! matches, even when `wp_check_password()` answers true, so it signs nobody in and is never rehashed. RC2 checks and
//! rehashes it.
//!
//! The password is held in wiped buffers here; it reaches the hooks and ports RC2 passes it to, and never a log or
//! an error.

use speedyspec_php_serialize::PhpValue;
use speedyspec_php_serialize::semantics::{is_empty, to_php_string};
use speedyspec_wp_db_contracts::{WpDbError, take_hook_error};
use speedyspec_wp_hooks_contracts::{HookName, HookValue};
use speedyspec_wp_users_contracts::UserError;

use super::AuthPorts;
use super::cookies::{
    Wiped, WipedValue, action, constant, current_user_id, element, filter, readable,
};
use super::sessions;
use crate::php::{hook_error, hs, hv, pv, skey, sprintf, trim, truthy};
use crate::values::slot_mut;
use crate::wp_unslash;

/// `wp_authenticate()`'s codes that fire no `wp_login_failed`, compared strictly (`in_array( …, true )`).
const IGNORE_CODES: [&[u8]; 2] = [b"empty_username", b"empty_password"];

// -------------------------------------------------------------------------------------------------------------------
// wp_signon()

/// `wp_signon( $credentials, $secure_cookie )`: the signed-in `WP_User`, or `wp_authenticate()`'s `WP_Error`.
///
/// In RC2's order:
/// 1. an `empty()` `$credentials` becomes `user_login` `''`, `user_password` `''` and `remember` `false`, then takes
///    `$_POST['log']` (a string, unslashed), `$_POST['pwd']` (a string, as sent) and `$_POST['rememberme']`;
/// 2. `remember` becomes `true` or `false`;
/// 3. `do_action_ref_array( 'wp_authenticate', array( &$login, &$password ) )`, the values read back;
/// 4. `$secure_cookie` from `is_ssl()` when `''`, then `secure_signon_cookie( $secure_cookie, $credentials )`, and
///    the global `$auth_secure_cookie`;
/// 5. `add_filter( 'authenticate', 'wp_authenticate_cookie', 30, 3 )` on every call;
/// 6. `wp_authenticate()`; a `WP_Error` is answered as it is;
/// 7. `wp_set_auth_cookie( $user->ID, $remember, $secure_cookie )`;
/// 8. a non-empty `user_activation_key` cleared with `$wpdb->update()` (no cache clean, no `profile_update`), and on
///    the object;
/// 9. `wp_login( $user->user_login, $user )`.
pub fn signon(
    ports: &AuthPorts,
    credentials: &HookValue,
    secure_cookie: &HookValue,
) -> Result<HookValue, UserError> {
    let mut credentials = WipedValue(readable(credentials, "wp_signon()'s $credentials")?);
    if is_empty(&credentials.0) {
        credentials.0 = PhpValue::Array(vec![
            (skey(b"user_login"), PhpValue::Str(Vec::new())),
            (skey(b"user_password"), PhpValue::Str(Vec::new())),
            (skey(b"remember"), PhpValue::Bool(false)),
        ]);
        if let Some(log @ PhpValue::Str(_)) = ports.request.post("log")?
            && !is_empty(&log)
        {
            put(
                &mut credentials.0,
                b"user_login",
                wp_unslash(&WipedValue(log).0),
            );
        }
        if let Some(pwd @ PhpValue::Str(_)) = ports.request.post("pwd")?
            && !is_empty(&pwd)
        {
            put(&mut credentials.0, b"user_password", pwd);
        }
        if let Some(remember) = ports.request.post("rememberme")?
            && !is_empty(&remember)
        {
            put(&mut credentials.0, b"remember", remember);
        }
    }
    writable(&credentials.0)?;

    let remember = !is_empty(&element(&credentials.0, b"remember"));
    put(&mut credentials.0, b"remember", PhpValue::Bool(remember));

    // Taking a reference creates a missing key, as PHP's `&$credentials['user_login']` does.
    let (login, password) = {
        let login = WipedValue(element(&credentials.0, b"user_login"));
        let password = WipedValue(element(&credentials.0, b"user_password"));
        ports.steps.authenticate_action(&login.0, &password.0)?
    };
    put(&mut credentials.0, b"user_login", login);
    put(&mut credentials.0, b"user_password", password);

    let secure_cookie = if pv(secure_cookie) == Some(PhpValue::Str(Vec::new())) {
        HookValue::Bool(ports.request.is_ssl()?)
    } else {
        secure_cookie.clone()
    };
    // The Hook API owns the copy it is handed, as RC2's callbacks receive `$credentials`.
    let secure_cookie = filter(
        ports,
        "secure_signon_cookie",
        secure_cookie,
        vec![hv(&credentials.0)],
    )?;

    // XXX ugly hack to pass this to wp_authenticate_cookie().
    ports
        .request
        .set_global("auth_secure_cookie", &secure_cookie)?;

    ports
        .hooks
        .add_filter(
            &HookName::from("authenticate"),
            ports.steps.callback("wp_authenticate_cookie"),
            &HookValue::Int(30),
            3,
        )
        .map_err(hook_error)?;

    let user = {
        let login = Wiped(hv(&element(&credentials.0, b"user_login")));
        let password = Wiped(hv(&element(&credentials.0, b"user_password")));
        ports.authenticator.authenticate(&login.0, &password.0)?
    };
    if ports.errors.is_error(&user)? {
        return Ok(user);
    }

    let id = ports.props.prop(&user, "ID")?;
    ports.setter.set(
        &hv(&id),
        &hv(&element(&credentials.0, b"remember")),
        &secure_cookie,
        &HookValue::Str(String::new()),
    )?;

    // Clear `user_activation_key` after a successful login.
    let key = WipedValue(ports.props.prop(&user, "user_activation_key")?);
    let user = if is_empty(&key.0) {
        user
    } else {
        let table = ports.wpdb.table_name("users");
        let result = ports.wpdb.update(
            &table,
            &[(
                "user_activation_key".to_owned(),
                HookValue::Str(String::new()),
            )],
            &[("ID".to_owned(), hv(&id))],
            None,
            None,
        );
        // `$wpdb->update()`'s answer is ignored, as RC2 ignores it; a hook callback's failure is not.
        if let (Err(WpDbError::Hook(e)), _) | (_, Some(e)) = (result, take_hook_error()) {
            return Err(UserError::Hook(e.message));
        }
        ports
            .steps
            .set_prop(&user, "user_activation_key", &PhpValue::Str(Vec::new()))?
    };

    let login = ports.props.prop(&user, "user_login")?;
    action(ports, "wp_login", vec![hv(&login), user.clone()])?;
    Ok(user)
}

/// `$credentials['remember'] = …` on a value that isn't an array is PHP's error.
fn writable(credentials: &PhpValue) -> Result<(), UserError> {
    match credentials {
        PhpValue::Array(_) => Ok(()),
        PhpValue::Str(_) => Err(UserError::Type(
            "Cannot access offset of type string on string".into(),
        )),
        _ => Err(UserError::Thrown {
            class: "Error".into(),
            message: "Cannot use a scalar value as an array".into(),
        }),
    }
}

// -------------------------------------------------------------------------------------------------------------------
// wp_authenticate()

/// `wp_authenticate( $username, $password )`: the `authenticate` filter's `WP_User` or `WP_Error`.
///
/// `sanitize_user( $username )` and `trim( $password )` (an array is `trim()`'s `TypeError`); `null` or `false` from
/// the filter becomes `authentication_failed`; a `WP_Error` whose first code isn't `empty_username` or
/// `empty_password` fires `wp_login_failed( $username, $error )`.
pub fn authenticate(
    ports: &AuthPorts,
    username: &HookValue,
    password: &HookValue,
) -> Result<HookValue, UserError> {
    let username = ports
        .formatting
        .sanitize_user(&readable(username, "wp_authenticate()'s $username")?, false)?;
    let password = WipedValue(readable(password, "wp_authenticate()'s $password")?);
    let password = WipedValue(PhpValue::Str(trim(&password.0)?));

    // The Hook API owns the copy it is handed, as RC2's callbacks receive `$password`.
    let user = filter(
        ports,
        "authenticate",
        HookValue::Null,
        vec![hv(&username), hv(&password.0)],
    )?;
    let user = if matches!(user, HookValue::Null | HookValue::Bool(false)) {
        error(
            ports,
            "authentication_failed",
            &tr(
                ports,
                "<strong>Error:</strong> Invalid username, email address or incorrect password.",
            )?,
        )?
    } else {
        user
    };

    if ports.errors.is_error(&user)? {
        let code = ports.errors.error_code(&user)?;
        let ignored =
            matches!(&code, PhpValue::Str(code) if IGNORE_CODES.contains(&code.as_slice()));
        if !ignored {
            action(ports, "wp_login_failed", vec![hv(&username), user.clone()])?;
        }
    }
    Ok(user)
}

// -------------------------------------------------------------------------------------------------------------------
// The authenticate callbacks.

/// What a password callback looks the user up by.
#[derive(Clone, Copy)]
enum By {
    /// `wp_authenticate_username_password()`.
    Login,
    /// `wp_authenticate_email_password()`.
    Email,
}

/// `wp_authenticate_username_password( $user, $username, $password )` (`authenticate`, 20): a `WP_User` passes
/// through; an empty field is `empty_username` and/or `empty_password` (unless `$user` is a `WP_Error` already); an
/// unknown login is `invalid_username`; then `wp_authenticate_user`, the password check (`incorrect_password`) and the
/// rehash.
pub fn username_password(
    ports: &AuthPorts,
    user: &HookValue,
    username: &HookValue,
    password: &HookValue,
) -> Result<HookValue, UserError> {
    password_callback(ports, By::Login, user, username, password)
}

/// `wp_authenticate_email_password( $user, $email, $password )` (`authenticate`, 20): as [`username_password`], with
/// `empty_username` worded for the email field, a value `is_email()` refuses passed through, and an unknown address
/// `invalid_email`.
pub fn email_password(
    ports: &AuthPorts,
    user: &HookValue,
    email: &HookValue,
    password: &HookValue,
) -> Result<HookValue, UserError> {
    password_callback(ports, By::Email, user, email, password)
}

/// The two password callbacks' steps, in RC2's order.
fn password_callback(
    ports: &AuthPorts,
    by: By,
    user: &HookValue,
    name: &HookValue,
    password: &HookValue,
) -> Result<HookValue, UserError> {
    if ports.steps.is_user(user)? {
        return Ok(user.clone());
    }

    if !truthy(name) || !truthy(password) {
        if ports.errors.is_error(user)? {
            return Ok(user.clone());
        }
        let error = ports.errors.new_error()?;
        if !truthy(name) {
            // The email field uses 'empty_username' for back-compat with wp_signon().
            let message = match by {
                By::Login => "<strong>Error:</strong> The username field is empty.",
                By::Email => "<strong>Error:</strong> The email field is empty.",
            };
            add(ports, &error, "empty_username", &tr(ports, message)?)?;
        }
        if !truthy(password) {
            add(
                ports,
                &error,
                "empty_password",
                &tr(
                    ports,
                    "<strong>Error:</strong> The password field is empty.",
                )?,
            )?;
        }
        return Ok(error);
    }

    let field: &[u8] = match by {
        By::Login => b"login",
        By::Email => {
            let email = readable(name, "wp_authenticate_email_password()'s $email")?;
            if is_empty(&ports.formatting.is_email(&email)?) {
                return Ok(user.clone());
            }
            b"email"
        }
    };

    let found = ports.users.get_user_by(&hs(field), name)?;
    if !truthy(&found) {
        return match by {
            By::Login => {
                let escaped = esc_html(ports, name)?;
                let message = sprintf(
                    &tr(
                        ports,
                        "<strong>Error:</strong> The username <strong>%s</strong> is not registered on this site. If you are unsure of your username, try your email address instead.",
                    )?,
                    &[&escaped],
                )?;
                error(ports, "invalid_username", &message)
            }
            By::Email => error(
                ports,
                "invalid_email",
                &tr(
                    ports,
                    "Unknown email address. Check again or try your username.",
                )?,
            ),
        };
    }

    // The Hook API owns the copy it is handed, as RC2's callbacks receive `$password`.
    let user = filter(ports, "wp_authenticate_user", found, vec![password.clone()])?;
    if ports.errors.is_error(&user)? {
        return Ok(user);
    }

    let pass = WipedValue(ports.props.prop(&user, "user_pass")?);
    let id = ports.props.prop(&user, "ID")?;
    let given = WipedValue(readable(password, "the password callback's $password")?);
    let valid = ports.passwords.check(&given.0, &pass.0, &id)? && !legacy(&pass.0);
    if !valid {
        let format = match by {
            By::Login => {
                "<strong>Error:</strong> The password you entered for the username %s is incorrect."
            }
            By::Email => {
                "<strong>Error:</strong> The password you entered for the email address %s is incorrect."
            }
        };
        let mut who = b"<strong>".to_vec();
        who.extend_from_slice(&esc_html(ports, name)?);
        who.extend_from_slice(b"</strong>");
        let mut message = sprintf(&tr(ports, format)?, &[&who])?;
        message.extend_from_slice(b" <a href=\"");
        message.extend_from_slice(&to_php_string(&ports.urls.lostpassword_url()?));
        message.extend_from_slice(b"\">");
        message.extend_from_slice(&tr(ports, "Lost your password?")?);
        message.extend_from_slice(b"</a>");
        return error(ports, "incorrect_password", &message);
    }

    if ports.passwords.needs_rehash(&pass.0, &id)? {
        ports.password_setter.set_password(&given.0, &id)?;
    }
    Ok(user)
}

/// A hash SpeedySpec never verifies ([[no-phpass]]): phpass (`$P$`, `$H$`), or 32 characters or fewer, which
/// `wp_check_password()` compares as a raw MD5.
fn legacy(hash: &PhpValue) -> bool {
    let hash = to_php_string(hash);
    let legacy = hash.starts_with(b"$P$") || hash.starts_with(b"$H$") || hash.len() <= 32;
    drop(speedyspec_secrets_contracts::Zeroizing::new(hash));
    legacy
}

/// `wp_authenticate_cookie( $user, $username, $password )` (`authenticate`, 30, added by `wp_signon()`): a `WP_User`
/// passes through; with both fields empty, `wp_validate_auth_cookie()` signs in `new WP_User( $id )`, or, when the
/// cookie `$auth_secure_cookie` names is set, the session expired (`expired_session`); else silent.
pub fn cookie(
    ports: &AuthPorts,
    user: &HookValue,
    username: &HookValue,
    password: &HookValue,
) -> Result<HookValue, UserError> {
    if ports.steps.is_user(user)? {
        return Ok(user.clone());
    }

    if !truthy(username) && !truthy(password) {
        let user_id = ports.validator.validate(
            &HookValue::Str(String::new()),
            &HookValue::Str(String::new()),
        )?;
        if !is_empty(&user_id) {
            return ports.steps.new_user(&hv(&user_id));
        }

        let name = if truthy(&ports.request.global("auth_secure_cookie")?) {
            constant(ports, "SECURE_AUTH_COOKIE")?
        } else {
            constant(ports, "AUTH_COOKIE")?
        };
        if request_cookie(ports, &name)?.is_some_and(|value| !is_empty(&WipedValue(value).0)) {
            return error(
                ports,
                "expired_session",
                &tr(ports, "Please log in again.")?,
            );
        }
        // If the cookie is not set, be silent.
    }

    Ok(user.clone())
}

/// `wp_authenticate_spam_check( $user )` (`authenticate`, 99): on multisite, a `WP_User` that
/// `check_is_user_spammed( is_user_spammy( $user ), $user )` flags is `spammer_account`; anything else passes.
pub fn spam_check(ports: &AuthPorts, user: &HookValue) -> Result<HookValue, UserError> {
    if ports.steps.is_user(user)? && ports.sites.is_multisite()? {
        let spammy = ports.sites.is_user_spammy(user)?;
        let spammed = filter(
            ports,
            "check_is_user_spammed",
            HookValue::Bool(spammy),
            vec![user.clone()],
        )?;
        if truthy(&spammed) {
            return error(
                ports,
                "spammer_account",
                &tr(
                    ports,
                    "<strong>Error:</strong> Your account has been marked as a spammer.",
                )?,
            );
        }
    }
    Ok(user.clone())
}

/// `wp_validate_logged_in_cookie( $user_id )` (`determine_current_user`, 20): a truthy id as it is; `false` in the
/// blog or network admin or without a `logged_in` cookie; else `wp_validate_auth_cookie( $cookie, 'logged_in' )`.
pub fn validate_logged_in_cookie(
    ports: &AuthPorts,
    user_id: &HookValue,
) -> Result<HookValue, UserError> {
    if truthy(user_id) {
        return Ok(user_id.clone());
    }

    if ports.request.is_blog_admin()? || ports.request.is_network_admin()? {
        return Ok(HookValue::Bool(false));
    }
    let name = constant(ports, "LOGGED_IN_COOKIE")?;
    let cookie = match request_cookie(ports, &name)? {
        Some(value) if !is_empty(&value) => WipedValue(value),
        _ => return Ok(HookValue::Bool(false)),
    };

    let answer = ports
        .validator
        .validate(&Wiped(hv(&cookie.0)).0, &HookValue::Str("logged_in".into()))?;
    Ok(hv(&answer))
}

// -------------------------------------------------------------------------------------------------------------------
// wp_logout()

/// `wp_logout()`: `get_current_user_id()`, `wp_destroy_current_session()` (the session the `logged_in` cookie names,
/// read through `wp_parse_auth_cookie( '', 'logged_in' )`), `wp_clear_auth_cookie()`, `wp_set_current_user( 0 )`,
/// then `wp_logout( $user_id )`.
pub fn logout(ports: &AuthPorts) -> Result<(), UserError> {
    let user_id = current_user_id(ports)?;

    // wp_destroy_current_session(): wp_get_session_token(), then destroy() when there is one.
    let cookie = WipedValue(ports.parser.parse(
        &HookValue::Str(String::new()),
        &HookValue::Str("logged_in".into()),
    )?);
    let token = WipedValue(element(&cookie.0, b"token"));
    if !is_empty(&token.0) {
        let current = PhpValue::Int(current_user_id(ports)?);
        sessions::destroy(ports, &current, &token.0)?;
    }

    ports.clearer.clear()?;
    ports
        .current_setter
        .wp_set_current_user(&HookValue::Int(0), &HookValue::Str(String::new()))?;

    action(ports, "wp_logout", vec![HookValue::Int(user_id)])
}

// -------------------------------------------------------------------------------------------------------------------
// Shared steps.

/// `$array[ $key ] = $value`, the old value wiped.
fn put(array: &mut PhpValue, key: &[u8], value: PhpValue) {
    drop(WipedValue(std::mem::replace(
        slot_mut(array, skey(key)),
        value,
    )));
}

/// `__( $text )`.
fn tr(ports: &AuthPorts, text: &str) -> Result<Vec<u8>, UserError> {
    Ok(ports.translator.translate(text, None)?.into_bytes())
}

/// `esc_html( $text )`, as bytes.
fn esc_html(ports: &AuthPorts, text: &HookValue) -> Result<Vec<u8>, UserError> {
    let text = readable(text, "esc_html()'s $text")?;
    Ok(to_php_string(&ports.formatting.esc_html(&text)?))
}

/// `new WP_Error( $code, $message )`.
fn error(ports: &AuthPorts, code: &str, message: &[u8]) -> Result<HookValue, UserError> {
    let error = ports.errors.new_error()?;
    add(ports, &error, code, message)?;
    Ok(error)
}

/// `$error->add( $code, $message )`, with the default `''` data the constructor passes too.
fn add(ports: &AuthPorts, error: &HookValue, code: &str, message: &[u8]) -> Result<(), UserError> {
    ports.errors.add(
        error,
        code,
        &PhpValue::Str(message.to_vec()),
        &PhpValue::Str(Vec::new()),
    )
}

/// `$_COOKIE[ $name ]`, `None` when unset.
fn request_cookie(ports: &AuthPorts, name: &PhpValue) -> Result<Option<PhpValue>, UserError> {
    ports
        .request
        .cookie(&String::from_utf8_lossy(&to_php_string(name)))
}
