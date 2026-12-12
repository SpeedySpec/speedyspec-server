//! The auth cookies (pluggable.php L788-L1253, WordPress 7.2-RC2): `wp_validate_auth_cookie()` ([`validate`]),
//! `wp_generate_auth_cookie()` ([`generate`]), `wp_parse_auth_cookie()` ([`parse`]), `wp_set_auth_cookie()`
//! ([`set`]) and `wp_clear_auth_cookie()` ([`clear`]), each a Composed Method over [`AuthPorts`].
//!
//! Each takes the PHP function's arguments as the caller passed them and answers as the function does: the user's
//! id or `false`, the cookie or `''`, the five strings or `false`, and nothing. The pluggables they call are
//! reached through their ports (`wp_parse_auth_cookie()` from [`validate`], `wp_generate_auth_cookie()` from
//! [`set`]), so a PHP rebinding is honoured, and the sessions through the
//! [`SessionManager`](speedyspec_wp_users_contracts::SessionManager).
//!
//! A cookie is `login|expiration|token|hmac`. The HMAC is `hash_hmac( 'sha256', "login|expiration|token", $key )`,
//! keyed by `wp_hash( "login|pass_frag|expiration|token", $scheme )` through [`KeyedHasher`], and compared in
//! constant time as `hash_equals()` does. `$pass_frag` is `substr( $user_pass, 8, 4 )` for a `$P$` or `$2y$` hash and
//! the last four bytes otherwise, sliced by bytes as `substr()` does.
//!
//! Fails closed: a cookie signed with this request's stand-in key (the Secrets API is down) is refused exactly as a
//! bad HMAC is, with `auth_cookie_bad_hash`, and an unreadable clock or an unbound session store is an error that
//! signs nobody in.
//!
//! The key, the messages that carry the token and the HMAC are held in [`Zeroizing`] buffers and wiped when
//! dropped; none reaches a log or an error.
//!
//! [`KeyedHasher`]: speedyspec_wp_users_contracts::KeyedHasher

use speedyspec_php_serialize::PhpValue;
use speedyspec_php_serialize::semantics::{is_empty, loose_eq, to_php_int, to_php_string};
use speedyspec_secrets_contracts::Zeroizing;
use speedyspec_wp_hooks_contracts::{HookName, HookValue};
use speedyspec_wp_users_contracts::{SetCookie, UserError};
use subtle::ConstantTimeEq;

use super::AuthPorts;
use super::sessions::{self, at_least, now};
use crate::keys::hmac_hex;
use crate::php::{hook_error, hs, hv, numeric_string, pv, skey, truthy};

/// `HOUR_IN_SECONDS`.
pub const HOUR_IN_SECONDS: i64 = 3_600;
/// `DAY_IN_SECONDS`.
pub const DAY_IN_SECONDS: i64 = 86_400;
/// `YEAR_IN_SECONDS`.
pub const YEAR_IN_SECONDS: i64 = 365 * DAY_IN_SECONDS;

/// PHP's `E_WARNING`.
const E_WARNING: i64 = 2;

// -------------------------------------------------------------------------------------------------------------------
// wp_parse_auth_cookie()

/// `wp_parse_auth_cookie( $cookie, $scheme )`: the cookie's `username`, `expiration`, `token`, `hmac` and `scheme`,
/// or `false`.
///
/// An `empty()` cookie is read from `$_COOKIE` under the scheme's constant (`switch` compares loosely; any other
/// scheme picks `SECURE_AUTH_COOKIE` and `secure_auth` when `is_ssl()`, else `AUTH_COOKIE` and `auth`). The cookie
/// must `explode()` into exactly four parts. `scheme` in the answer is the scheme as passed (or as the `default:`
/// branch set it), whatever its type.
pub fn parse(
    ports: &AuthPorts,
    cookie: &HookValue,
    scheme: &HookValue,
) -> Result<PhpValue, UserError> {
    let mut scheme = readable(scheme, "wp_parse_auth_cookie()'s $scheme")?;
    let cookie = if truthy(cookie) {
        readable(cookie, "wp_parse_auth_cookie()'s $cookie")?
    } else {
        let name = if loose_eq(&scheme, &PhpValue::Str(b"auth".to_vec())) {
            constant(ports, "AUTH_COOKIE")?
        } else if loose_eq(&scheme, &PhpValue::Str(b"secure_auth".to_vec())) {
            constant(ports, "SECURE_AUTH_COOKIE")?
        } else if loose_eq(&scheme, &PhpValue::Str(b"logged_in".to_vec())) {
            constant(ports, "LOGGED_IN_COOKIE")?
        } else if ports.request.is_ssl()? {
            scheme = PhpValue::Str(b"secure_auth".to_vec());
            constant(ports, "SECURE_AUTH_COOKIE")?
        } else {
            scheme = PhpValue::Str(b"auth".to_vec());
            constant(ports, "AUTH_COOKIE")?
        };
        let name = to_php_string(&name);
        match ports.request.cookie(&String::from_utf8_lossy(&name))? {
            Some(value) if !is_empty(&value) => value,
            _ => return Ok(PhpValue::Bool(false)),
        }
    };

    // explode( '|', $cookie )
    let text = Zeroizing::new(explode_subject(&cookie)?);
    let parts: Vec<&[u8]> = text.split(|b| *b == b'|').collect();
    let [username, expiration, token, hmac] = parts.as_slice() else {
        return Ok(PhpValue::Bool(false));
    };
    // compact( 'username', 'expiration', 'token', 'hmac', 'scheme' )
    Ok(PhpValue::Array(vec![
        (skey(b"username"), PhpValue::Str(username.to_vec())),
        (skey(b"expiration"), PhpValue::Str(expiration.to_vec())),
        (skey(b"token"), PhpValue::Str(token.to_vec())),
        (skey(b"hmac"), PhpValue::Str(hmac.to_vec())),
        (skey(b"scheme"), scheme),
    ]))
}

/// `explode()`'s `$string`: a scalar as PHP converts it; an array or an object is PHP's `TypeError`.
fn explode_subject(cookie: &PhpValue) -> Result<Vec<u8>, UserError> {
    match cookie {
        PhpValue::Array(_) => Err(type_error("explode", 2, "string", "array")),
        PhpValue::Object { class, .. }
        | PhpValue::Custom { class, .. }
        | PhpValue::Enum { class, .. } => Err(type_error("explode", 2, "string", class)),
        other => Ok(to_php_string(other)),
    }
}

// -------------------------------------------------------------------------------------------------------------------
// wp_validate_auth_cookie()

/// `wp_validate_auth_cookie( $cookie, $scheme )`: the user's id, or `false` after the hook that says why.
///
/// In RC2's order:
/// 1. `wp_parse_auth_cookie()` through its port; falsy fires `auth_cookie_malformed( $cookie, $scheme )`;
/// 2. the expiry, plus `HOUR_IN_SECONDS` when `wp_doing_ajax()` or `$_SERVER['REQUEST_METHOD'] === 'POST'`, before
///    `time()`: `auth_cookie_expired`;
/// 3. `get_user_by( 'login', $username )`: `auth_cookie_bad_username`;
/// 4. the HMAC, in constant time, and refused when this request's key for the scheme is a stand-in:
///    `auth_cookie_bad_hash`;
/// 5. `WP_Session_Tokens::get_instance( $user->ID )->verify( $token )`: `auth_cookie_bad_session_token`;
/// 6. `$GLOBALS['login_grace_period'] = 1` when the grace hour was used;
/// 7. `auth_cookie_valid( $cookie_elements, $user )`, and `$user->ID`.
pub fn validate(
    ports: &AuthPorts,
    cookie: &HookValue,
    scheme: &HookValue,
) -> Result<PhpValue, UserError> {
    let elements = ports.parser.parse(cookie, scheme)?;
    if is_empty(&elements) {
        action(
            ports,
            "auth_cookie_malformed",
            vec![cookie.clone(), scheme.clone()],
        )?;
        return Ok(PhpValue::Bool(false));
    }

    let scheme = element(&elements, b"scheme");
    let username = element(&elements, b"username");
    let hmac = element(&elements, b"hmac");
    let token = element(&elements, b"token");
    let expiration = element(&elements, b"expiration");

    // Allow a grace period for POST and Ajax requests.
    let grace = ports.stops.doing_ajax()?
        || match ports.request.server("REQUEST_METHOD")? {
            Some(method) => method == PhpValue::Str(b"POST".to_vec()),
            None => {
                ports.steps.undefined_key("REQUEST_METHOD")?;
                false
            }
        };
    // `$expired += HOUR_IN_SECONDS` with PHP 8's arithmetic (a leading-numeric string's warning included). On a
    // non-numeric expiry RC2's sum is a `TypeError` any client can raise; the port refuses the cookie as expired
    // instead (a documented break, compat/users-auth/breaks.json's rulings).
    let expired = if grace {
        match add(ports, &expiration, &PhpValue::Int(HOUR_IN_SECONDS)) {
            Ok(sum) => Some(sum),
            Err(UserError::Type(_)) => None,
            Err(other) => return Err(other),
        }
    } else {
        Some(expiration.clone())
    };
    // Quick check to see if an honest cookie has expired: `$expired < time()` as PHP 8 compares.
    let honest = match &expired {
        Some(expired) => at_least(expired, now(ports)?),
        None => false,
    };
    if !honest {
        action(ports, "auth_cookie_expired", vec![hv(&elements)])?;
        return Ok(PhpValue::Bool(false));
    }

    let user = ports.users.get_user_by(&hs(b"login"), &hv(&username))?;
    if !truthy(&user) {
        action(ports, "auth_cookie_bad_username", vec![hv(&elements)])?;
        return Ok(PhpValue::Bool(false));
    }

    let pass = Zeroizing::new(to_php_string(&ports.props.prop(&user, "user_pass")?));
    let hash = signature(
        ports,
        &to_php_string(&username),
        &pass,
        &expiration,
        &token,
        &scheme,
    )?;
    let given = Zeroizing::new(to_php_string(&hmac));
    let matches: bool = hash.as_bytes().ct_eq(given.as_slice()).into();
    if !matches || ports.keys.is_stand_in(&to_php_string(&scheme)) {
        action(ports, "auth_cookie_bad_hash", vec![hv(&elements)])?;
        return Ok(PhpValue::Bool(false));
    }

    let id = ports.props.prop(&user, "ID")?;
    if !sessions::verify(ports, &id, &token)? {
        action(ports, "auth_cookie_bad_session_token", vec![hv(&elements)])?;
        return Ok(PhpValue::Bool(false));
    }

    // Ajax/POST grace period set above.
    if !at_least(&expiration, now(ports)?) {
        ports
            .request
            .set_global("login_grace_period", &HookValue::Int(1))?;
    }

    action(ports, "auth_cookie_valid", vec![hv(&elements), user])?;
    Ok(id)
}

/// `$cookie_elements[ $name ]`; `null` when it is missing or the answer isn't an array.
pub(crate) fn element(elements: &PhpValue, name: &[u8]) -> PhpValue {
    match elements {
        PhpValue::Array(items) => items
            .iter()
            .find(|(k, _)| *k == skey(name))
            .map_or(PhpValue::Null, |(_, v)| v.clone()),
        _ => PhpValue::Null,
    }
}

// -------------------------------------------------------------------------------------------------------------------
// wp_generate_auth_cookie()

/// `wp_generate_auth_cookie( $user_id, $expiration, $scheme, $token )`: `login|expiration|token|hmac` through the
/// `auth_cookie` filter, or `''` when `get_userdata()` finds no user.
///
/// A falsy token is replaced by `WP_Session_Tokens::get_instance( $user_id )->create( $expiration )`'s.
pub fn generate(
    ports: &AuthPorts,
    user_id: &HookValue,
    expiration: &HookValue,
    scheme: &HookValue,
    token: &HookValue,
) -> Result<PhpValue, UserError> {
    let user = ports.userdata.get_userdata(user_id)?;
    if !truthy(&user) {
        return Ok(PhpValue::Str(Vec::new()));
    }
    let expiration = readable(expiration, "wp_generate_auth_cookie()'s $expiration")?;
    let scheme = readable(scheme, "wp_generate_auth_cookie()'s $scheme")?;

    // This copy of the token is wiped when the call ends, on every path, errors included.
    let token = WipedValue(if truthy(token) {
        readable(token, "wp_generate_auth_cookie()'s $token")?
    } else {
        let user_id = readable(user_id, "wp_generate_auth_cookie()'s $user_id")?;
        let created = sessions::create(ports, &user_id, &expiration)?;
        PhpValue::Str(created.expose().to_vec())
    });
    let token = &token.0;

    let login = to_php_string(&ports.props.prop(&user, "user_login")?);
    let pass = Zeroizing::new(to_php_string(&ports.props.prop(&user, "user_pass")?));
    let hash = signature(ports, &login, &pass, &expiration, token, &scheme)?;

    let token_text = Zeroizing::new(to_php_string(token));
    let mut cookie = Zeroizing::new(Vec::new());
    for part in [
        login.as_slice(),
        &to_php_string(&expiration),
        token_text.as_slice(),
        hash.as_bytes(),
    ] {
        if !cookie.is_empty() {
            cookie.push(b'|');
        }
        cookie.extend_from_slice(part);
    }

    let filtered = ports
        .hooks
        .apply_filters(
            &HookName::from("auth_cookie"),
            hs(&cookie),
            vec![user_id.clone(), hv(&expiration), hv(&scheme), hv(token)],
        )
        .map_err(hook_error)?;
    readable(&filtered, "the auth_cookie filter")
}

/// The cookie's HMAC as lowercase hex: `hash_hmac( 'sha256', "login|expiration|token", $key )` with `$key` as
/// `wp_hash( "login|pass_frag|expiration|token", $scheme )`.
fn signature(
    ports: &AuthPorts,
    login: &[u8],
    pass: &[u8],
    expiration: &PhpValue,
    token: &PhpValue,
    scheme: &PhpValue,
) -> Result<Zeroizing<String>, UserError> {
    let expiration = to_php_string(expiration);
    let token = Zeroizing::new(to_php_string(token));
    let data = joined(&[login, pass_frag(pass), &expiration, &token]);
    let data = Wiped(hs(&data));
    let key = ports
        .hasher
        .wp_hash(&data.0, &hv(scheme), &HookValue::Str("md5".into()))?;
    let key = Zeroizing::new(match key {
        HookValue::Str(text) => text.into_bytes(),
        HookValue::Bytes(bytes) => bytes,
        other => to_php_string(&readable(&other, "wp_hash()")?),
    });
    let message = joined(&[login, &expiration, &token]);
    let hex = hmac_hex(b"sha256", &message, &key)
        .ok_or_else(|| UserError::Hook("sha256 is always a Rust HMAC".into()))?;
    Ok(Zeroizing::new(hex))
}

/// The parts joined with `|`, in a buffer wiped when dropped.
fn joined(parts: &[&[u8]]) -> Zeroizing<Vec<u8>> {
    let mut out = Zeroizing::new(Vec::with_capacity(parts.iter().map(|p| p.len() + 1).sum()));
    for (i, part) in parts.iter().enumerate() {
        if i > 0 {
            out.push(b'|');
        }
        out.extend_from_slice(part);
    }
    out
}

/// A hook value holding key material (a key, a token, a password), wiped when dropped: its string bytes, an array's
/// values included, are zeroed.
pub struct Wiped(pub HookValue);

impl Drop for Wiped {
    fn drop(&mut self) {
        wipe_hook(std::mem::replace(&mut self.0, HookValue::Null));
    }
}

/// Zeroes a hook value's string bytes, an array's values included, as it drops them.
fn wipe_hook(value: HookValue) {
    match value {
        HookValue::Str(text) => drop(Zeroizing::new(text)),
        HookValue::Bytes(bytes) => drop(Zeroizing::new(bytes)),
        HookValue::Array(items) => items.into_iter().for_each(|(_, v)| wipe_hook(v)),
        _ => {}
    }
}

/// A [`PhpValue`] whose string bytes (an array's too) are zeroed when it is dropped, as [`Wiped`] is for a
/// [`HookValue`].
pub(crate) struct WipedValue(pub(crate) PhpValue);

impl Drop for WipedValue {
    fn drop(&mut self) {
        wipe(std::mem::replace(&mut self.0, PhpValue::Null));
    }
}

/// Zeroes a value's string bytes, an array's values included, as it drops them.
fn wipe(value: PhpValue) {
    match value {
        PhpValue::Str(bytes) => drop(Zeroizing::new(bytes)),
        PhpValue::Array(items) => items.into_iter().for_each(|(_, v)| wipe(v)),
        _ => {}
    }
}

/// `$pass_frag`: `substr( $user_pass, 8, 4 )` for a `$P$` (phpass) or `$2y$` (vanilla bcrypt) hash, else
/// `substr( $user_pass, -4 )`, by bytes as `substr()` slices.
pub fn pass_frag(pass: &[u8]) -> &[u8] {
    if pass.starts_with(b"$P$") || pass.starts_with(b"$2y$") {
        let start = pass.len().min(8);
        &pass[start..pass.len().min(12)]
    } else {
        &pass[pass.len().saturating_sub(4)..]
    }
}

// -------------------------------------------------------------------------------------------------------------------
// wp_set_auth_cookie()

/// `wp_set_auth_cookie( $user_id, $remember, $secure, $token )`: three or four `setcookie()` calls through
/// [`ResponseCookies`](speedyspec_wp_users_contracts::ResponseCookies), or none when `send_auth_cookies` answers
/// falsy.
///
/// In RC2's order: `auth_cookie_expiration` (14 days remembered, with `$expire` 12 hours later; else 2 days and a
/// session cookie); `$secure` from `is_ssl()` when `''`; the logged-in cookie secure only when `home` is `https`;
/// `secure_auth_cookie` and `secure_logged_in_cookie`; a session when `$token` is `''`; both cookies through the
/// generator port; `set_auth_cookie` and `set_logged_in_cookie`; `send_auth_cookies`; then the cookies at
/// `PLUGINS_COOKIE_PATH`, `ADMIN_COOKIE_PATH`, `COOKIEPATH` and, when it differs, `SITECOOKIEPATH`.
pub fn set(
    ports: &AuthPorts,
    user_id: &HookValue,
    remember: &HookValue,
    secure: &HookValue,
    token: &HookValue,
) -> Result<(), UserError> {
    let (expiration, expire) = if truthy(remember) {
        let now = PhpValue::Int(now(ports)?);
        let lifetime = filter(
            ports,
            "auth_cookie_expiration",
            HookValue::Int(14 * DAY_IN_SECONDS),
            vec![user_id.clone(), remember.clone()],
        )?;
        let expiration = add(
            ports,
            &now,
            &readable(&lifetime, "the auth_cookie_expiration filter")?,
        )?;
        let expire = add(ports, &expiration, &PhpValue::Int(12 * HOUR_IN_SECONDS))?;
        (expiration, expire)
    } else {
        let now = PhpValue::Int(now(ports)?);
        let lifetime = filter(
            ports,
            "auth_cookie_expiration",
            HookValue::Int(2 * DAY_IN_SECONDS),
            vec![user_id.clone(), remember.clone()],
        )?;
        let expiration = add(
            ports,
            &now,
            &readable(&lifetime, "the auth_cookie_expiration filter")?,
        )?;
        (expiration, PhpValue::Int(0))
    };

    let secure = if pv(secure) == Some(PhpValue::Str(Vec::new())) {
        HookValue::Bool(ports.request.is_ssl()?)
    } else {
        secure.clone()
    };

    // Front-end cookie is secure when the auth cookie is secure and the site's home URL uses HTTPS.
    let secure_logged_in = truthy(&secure) && {
        let home = ports
            .options
            .get_option("home", None)
            .map_err(|e| UserError::Options(e.to_string()))?;
        let home = readable(&home, "get_option( 'home' )")?;
        url_scheme(&to_php_string(&home)) == Some(b"https".as_slice())
    };

    let secure = filter(ports, "secure_auth_cookie", secure, vec![user_id.clone()])?;
    let secure_logged_in = filter(
        ports,
        "secure_logged_in_cookie",
        HookValue::Bool(secure_logged_in),
        vec![user_id.clone(), secure.clone()],
    )?;

    let (auth_cookie_name, scheme) = if truthy(&secure) {
        (constant(ports, "SECURE_AUTH_COOKIE")?, "secure_auth")
    } else {
        (constant(ports, "AUTH_COOKIE")?, "auth")
    };

    // Wiped when the call ends: a token created here exists nowhere else but in the cookies.
    let token = Wiped(if pv(token) == Some(PhpValue::Str(Vec::new())) {
        let user_id = readable(user_id, "wp_set_auth_cookie()'s $user_id")?;
        let created = sessions::create(ports, &user_id, &expiration)?;
        hs(created.expose())
    } else {
        token.clone()
    });
    let token = &token.0;

    let auth_cookie =
        ports
            .generator
            .generate(user_id, &hv(&expiration), &hs(scheme.as_bytes()), token)?;
    let logged_in_cookie =
        ports
            .generator
            .generate(user_id, &hv(&expiration), &hs(b"logged_in"), token)?;

    action(
        ports,
        "set_auth_cookie",
        vec![
            hv(&auth_cookie),
            hv(&expire),
            hv(&expiration),
            user_id.clone(),
            hs(scheme.as_bytes()),
            token.clone(),
        ],
    )?;
    action(
        ports,
        "set_logged_in_cookie",
        vec![
            hv(&logged_in_cookie),
            hv(&expire),
            hv(&expiration),
            user_id.clone(),
            hs(b"logged_in"),
            token.clone(),
        ],
    )?;

    let send = filter(
        ports,
        "send_auth_cookies",
        HookValue::Bool(true),
        vec![
            hv(&expire),
            hv(&expiration),
            user_id.clone(),
            hs(scheme.as_bytes()),
            token.clone(),
        ],
    )?;
    if !truthy(&send) {
        return Ok(());
    }

    let expires = to_php_int(&expire);
    let secure = truthy(&secure);
    let secure_logged_in = truthy(&secure_logged_in);
    let auth_name = to_php_string(&auth_cookie_name);
    let auth_value = Zeroizing::new(to_php_string(&auth_cookie));
    let logged_in_value = Zeroizing::new(to_php_string(&logged_in_cookie));

    let send = |name: &[u8], value: &[u8], path: &str, secure: bool| -> Result<(), UserError> {
        ports.cookies.set(&SetCookie {
            name: name.to_vec(),
            value: value.to_vec(),
            expires,
            path: to_php_string(&constant(ports, path)?),
            domain: to_php_string(&constant(ports, "COOKIE_DOMAIN")?),
            secure,
            httponly: true,
        })
    };
    send(&auth_name, &auth_value, "PLUGINS_COOKIE_PATH", secure)?;
    send(&auth_name, &auth_value, "ADMIN_COOKIE_PATH", secure)?;
    let logged_in_name = to_php_string(&constant(ports, "LOGGED_IN_COOKIE")?);
    send(
        &logged_in_name,
        &logged_in_value,
        "COOKIEPATH",
        secure_logged_in,
    )?;
    if constant(ports, "COOKIEPATH")? != constant(ports, "SITECOOKIEPATH")? {
        let logged_in_name = to_php_string(&constant(ports, "LOGGED_IN_COOKIE")?);
        send(
            &logged_in_name,
            &logged_in_value,
            "SITECOOKIEPATH",
            secure_logged_in,
        )?;
    }
    Ok(())
}

/// `parse_url( $url, PHP_URL_SCHEME )` for the URLs WordPress stores: the bytes before the first `:` when they are
/// all letters, digits, `+`, `-` or `.`, unless what follows is a port (`example.org:80`); `None` otherwise.
pub(crate) fn url_scheme(url: &[u8]) -> Option<&[u8]> {
    let colon = url.iter().position(|b| *b == b':')?;
    if colon == 0 {
        return None;
    }
    let scheme = &url[..colon];
    if !scheme
        .iter()
        .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'+' | b'-' | b'.'))
    {
        return None;
    }
    let rest = &url[colon + 1..];
    if rest.is_empty() || rest[0] == b'/' {
        return Some(scheme);
    }
    // A port, as in "a.com:80": digits up to the end or a '/', fewer than six of them.
    let digits = rest.iter().take_while(|b| b.is_ascii_digit()).count();
    if (digits == rest.len() || rest[digits] == b'/') && digits + 1 < 7 {
        return None;
    }
    Some(scheme)
}

/// `$a + $b` with PHP 8's rules: `null` and booleans count as ints, a numeric string as its number, a
/// leading-numeric string as its prefix after an `E_WARNING`, and anything else is a `TypeError` naming both types.
/// An int sum that overflows is a float.
fn add(ports: &AuthPorts, a: &PhpValue, b: &PhpValue) -> Result<PhpValue, UserError> {
    let unsupported = || {
        UserError::Type(format!(
            "Unsupported operand types: {} + {}",
            type_name(a),
            type_name(b)
        ))
    };
    let x = operand(ports, a)?.ok_or_else(unsupported)?;
    let y = operand(ports, b)?.ok_or_else(unsupported)?;
    Ok(match (x, y) {
        (Num::Int(x), Num::Int(y)) => x
            .checked_add(y)
            .map_or(PhpValue::Float(x as f64 + y as f64), PhpValue::Int),
        _ => PhpValue::Float(x.float() + y.float()),
    })
}

/// A number as PHP's arithmetic reads an operand.
#[derive(Clone, Copy)]
enum Num {
    Int(i64),
    Float(f64),
}

impl Num {
    fn float(self) -> f64 {
        match self {
            Num::Int(i) => i as f64,
            Num::Float(f) => f,
        }
    }
}

/// One operand, `None` when PHP's arithmetic doesn't take it.
fn operand(ports: &AuthPorts, value: &PhpValue) -> Result<Option<Num>, UserError> {
    Ok(match value {
        PhpValue::Null => Some(Num::Int(0)),
        PhpValue::Bool(b) => Some(Num::Int(i64::from(*b))),
        PhpValue::Int(i) => Some(Num::Int(*i)),
        PhpValue::Float(f) => Some(Num::Float(*f)),
        PhpValue::Str(s) if numeric_string(s) => Some(number(s)),
        PhpValue::Str(s) => match leading_number(s) {
            Some(prefix) => {
                ports
                    .notices
                    .trigger_error("", "A non-numeric value encountered", E_WARNING)?;
                Some(number(prefix))
            }
            None => None,
        },
        _ => None,
    })
}

/// A numeric string's number: an int when it is one and fits, else a float.
fn number(text: &[u8]) -> Num {
    let text = String::from_utf8_lossy(text);
    let text = text.trim_matches(|c: char| matches!(c, ' ' | '\t' | '\n' | '\r' | '\x0b' | '\x0c'));
    match text.parse::<i64>() {
        Ok(i) => Num::Int(i),
        Err(_) => Num::Float(text.parse::<f64>().unwrap_or(0.0)),
    }
}

/// A string's leading number (leading whitespace, a sign, digits with an optional fraction, an optional exponent),
/// or `None` when it doesn't start with one.
fn leading_number(bytes: &[u8]) -> Option<&[u8]> {
    let ws = |b: &u8| matches!(b, b' ' | b'\t' | b'\n' | b'\r' | b'\x0b' | b'\x0c');
    let start = bytes.iter().position(|b| !ws(b)).unwrap_or(bytes.len());
    let s = &bytes[start..];
    let mut i = usize::from(matches!(s.first(), Some(b'+' | b'-')));
    let int_digits = s[i..].iter().take_while(|b| b.is_ascii_digit()).count();
    i += int_digits;
    if s.get(i) == Some(&b'.') {
        let frac_digits = s[i + 1..].iter().take_while(|b| b.is_ascii_digit()).count();
        if int_digits + frac_digits == 0 {
            return None;
        }
        i += 1 + frac_digits;
    } else if int_digits == 0 {
        return None;
    }
    if matches!(s.get(i), Some(b'e' | b'E')) {
        let mut j = i + 1;
        if matches!(s.get(j), Some(b'+' | b'-')) {
            j += 1;
        }
        let exp_digits = s[j..].iter().take_while(|b| b.is_ascii_digit()).count();
        if exp_digits > 0 {
            i = j + exp_digits;
        }
    }
    Some(&s[..i])
}

/// PHP's type name in an operator's `TypeError`.
fn type_name(value: &PhpValue) -> &str {
    match value {
        PhpValue::Null => "null",
        PhpValue::Bool(_) => "bool",
        PhpValue::Int(_) => "int",
        PhpValue::Float(_) => "float",
        PhpValue::Str(_) => "string",
        PhpValue::Array(_) => "array",
        PhpValue::Object { class, .. }
        | PhpValue::Custom { class, .. }
        | PhpValue::Enum { class, .. } => class,
        PhpValue::Ref(_) | PhpValue::ObjectRef(_) => "null",
    }
}

// -------------------------------------------------------------------------------------------------------------------
// wp_clear_auth_cookie()

/// A cookie name `wp_clear_auth_cookie()` expires.
#[derive(Clone, Copy)]
enum Name {
    /// A constant's value.
    Constant(&'static str),
    /// `$prefix . get_current_user_id()`.
    CurrentUser(&'static str),
    /// `'wp-postpass_' . COOKIEHASH`.
    PostPass,
}

/// `wp_clear_auth_cookie()`'s seventeen `setcookie()` calls, in RC2's order: the name, the path constant, and
/// whether `COOKIE_DOMAIN` is passed.
const CLEARED: [(Name, &str, bool); 17] = [
    // Auth cookies.
    (Name::Constant("AUTH_COOKIE"), "ADMIN_COOKIE_PATH", true),
    (
        Name::Constant("SECURE_AUTH_COOKIE"),
        "ADMIN_COOKIE_PATH",
        true,
    ),
    (Name::Constant("AUTH_COOKIE"), "PLUGINS_COOKIE_PATH", true),
    (
        Name::Constant("SECURE_AUTH_COOKIE"),
        "PLUGINS_COOKIE_PATH",
        true,
    ),
    (Name::Constant("LOGGED_IN_COOKIE"), "COOKIEPATH", true),
    (Name::Constant("LOGGED_IN_COOKIE"), "SITECOOKIEPATH", true),
    // Settings cookies.
    (Name::CurrentUser("wp-settings-"), "SITECOOKIEPATH", false),
    (
        Name::CurrentUser("wp-settings-time-"),
        "SITECOOKIEPATH",
        false,
    ),
    // Old cookies.
    (Name::Constant("AUTH_COOKIE"), "COOKIEPATH", true),
    (Name::Constant("AUTH_COOKIE"), "SITECOOKIEPATH", true),
    (Name::Constant("SECURE_AUTH_COOKIE"), "COOKIEPATH", true),
    (Name::Constant("SECURE_AUTH_COOKIE"), "SITECOOKIEPATH", true),
    // Even older cookies.
    (Name::Constant("USER_COOKIE"), "COOKIEPATH", true),
    (Name::Constant("PASS_COOKIE"), "COOKIEPATH", true),
    (Name::Constant("USER_COOKIE"), "SITECOOKIEPATH", true),
    (Name::Constant("PASS_COOKIE"), "SITECOOKIEPATH", true),
    // Post password cookie.
    (Name::PostPass, "COOKIEPATH", true),
];

/// `wp_clear_auth_cookie()`: `clear_auth_cookie`, then, unless `send_auth_cookies( true, 0, 0, 0, '', '' )` answers
/// falsy, seventeen `setcookie()` calls with the value `' '`, `time() - YEAR_IN_SECONDS`, and no secure or httponly
/// flag. The two settings cookies pass no domain.
pub fn clear(ports: &AuthPorts) -> Result<(), UserError> {
    action(ports, "clear_auth_cookie", Vec::new())?;
    let send = filter(
        ports,
        "send_auth_cookies",
        HookValue::Bool(true),
        vec![
            HookValue::Int(0),
            HookValue::Int(0),
            HookValue::Int(0),
            HookValue::Str(String::new()),
            HookValue::Str(String::new()),
        ],
    )?;
    if !truthy(&send) {
        return Ok(());
    }

    for (name, path, domain) in CLEARED {
        let name = match name {
            Name::Constant(constant_name) => to_php_string(&constant(ports, constant_name)?),
            Name::CurrentUser(prefix) => {
                let mut name = prefix.as_bytes().to_vec();
                name.extend_from_slice(current_user_id(ports)?.to_string().as_bytes());
                name
            }
            Name::PostPass => {
                let mut name = b"wp-postpass_".to_vec();
                name.extend_from_slice(&to_php_string(&constant(ports, "COOKIEHASH")?));
                name
            }
        };
        let expires = now(ports)? - YEAR_IN_SECONDS;
        let path = to_php_string(&constant(ports, path)?);
        let domain = if domain {
            to_php_string(&constant(ports, "COOKIE_DOMAIN")?)
        } else {
            Vec::new()
        };
        ports.cookies.set(&SetCookie {
            name,
            value: b" ".to_vec(),
            expires,
            path,
            domain,
            secure: false,
            httponly: false,
        })?;
    }
    Ok(())
}

/// `get_current_user_id()`: `isset( $user->ID ) ? (int) $user->ID : 0` on `wp_get_current_user()`.
pub(crate) fn current_user_id(ports: &AuthPorts) -> Result<i64, UserError> {
    let user = ports.current.wp_get_current_user()?;
    Ok(match ports.props.prop(&user, "ID")? {
        PhpValue::Null => 0,
        id => to_php_int(&id),
    })
}

// -------------------------------------------------------------------------------------------------------------------
// Shared steps.

/// `constant( $name )`: a constant that isn't defined is PHP's `Error`.
pub(crate) fn constant(ports: &AuthPorts, name: &str) -> Result<PhpValue, UserError> {
    ports
        .constants
        .value(name)?
        .ok_or_else(|| UserError::Thrown {
            class: "Error".into(),
            message: format!("Undefined constant \"{name}\""),
        })
}

/// `do_action( $hook, ...$args )`.
pub(crate) fn action(ports: &AuthPorts, hook: &str, args: Vec<HookValue>) -> Result<(), UserError> {
    ports
        .hooks
        .do_action(&HookName::from(hook), args)
        .map_err(hook_error)
}

/// `apply_filters( $hook, $value, ...$args )`.
pub(crate) fn filter(
    ports: &AuthPorts,
    hook: &str,
    value: HookValue,
    args: Vec<HookValue>,
) -> Result<HookValue, UserError> {
    ports
        .hooks
        .apply_filters(&HookName::from(hook), value, args)
        .map_err(hook_error)
}

/// A hook or port answer as a PHP value. A live PHP object can't be read here; the error names where it came from,
/// never the value.
pub(crate) fn readable(value: &HookValue, from: &str) -> Result<PhpValue, UserError> {
    pv(value).ok_or_else(|| {
        UserError::Hook(format!(
            "{from} is a live object, which the Rust cookie rules can't read"
        ))
    })
}

/// PHP's `TypeError` for an argument of the wrong type.
fn type_error(function: &str, position: u32, expected: &str, given: &str) -> UserError {
    let name = match (function, position) {
        ("explode", 2) => "$string",
        _ => "$value",
    };
    UserError::Type(format!(
        "{function}(): Argument #{position} ({name}) must be of type {expected}, {given} given"
    ))
}

#[cfg(test)]
mod tests {
    use super::{leading_number, pass_frag, url_scheme};

    #[test]
    fn pass_frag_slices_bytes() {
        assert_eq!(pass_frag(b"$P$BabcdefghIJKL"), b"efgh");
        assert_eq!(pass_frag(b"$2y$10$abcdefgh"), b"bcde");
        assert_eq!(pass_frag(b"$wp$2y$10$abcdefghijkl"), b"ijkl");
        assert_eq!(pass_frag(b"$P$ab"), b"");
        assert_eq!(pass_frag(b"$2y$10$a"), b"");
        assert_eq!(pass_frag(b"abc"), b"abc");
        assert_eq!(pass_frag(b""), b"");
    }

    #[test]
    fn url_scheme_as_parse_url() {
        assert_eq!(
            url_scheme(b"https://example.org"),
            Some(b"https".as_slice())
        );
        assert_eq!(
            url_scheme(b"HTTPS://example.org"),
            Some(b"HTTPS".as_slice())
        );
        assert_eq!(url_scheme(b"http://example.org"), Some(b"http".as_slice()));
        assert_eq!(url_scheme(b"https:443"), None);
        assert_eq!(url_scheme(b"example.org"), None);
        assert_eq!(url_scheme(b"//example.org"), None);
        assert_eq!(url_scheme(b""), None);
    }

    #[test]
    fn leading_numbers() {
        assert_eq!(leading_number(b"12abc"), Some(b"12".as_slice()));
        assert_eq!(leading_number(b" 1.5e3x"), Some(b"1.5e3".as_slice()));
        assert_eq!(leading_number(b"abc"), None);
        assert_eq!(leading_number(b"."), None);
    }
}
