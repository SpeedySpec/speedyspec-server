//! `wp_salt( $scheme )` (pluggable.php L2594-L2707, WordPress 7.2-RC2), with the Secrets API where RC2 reads and
//! writes site options.
//!
//! RC2's order, line by line: the request cache, then `$duplicated_keys` once per request, then `SECRET_KEY` and
//! (for `auth`) `SECRET_SALT`, then each type's `{SCHEME}_{TYPE}` constant, and only a type still empty goes to the
//! secret. An unknown scheme has one key and salts it with `hash_hmac( 'md5', $scheme, $key )`. The `salt` filter
//! runs on every call.
//!
//! Where RC2 calls `get_site_option()`, `wp_generate_password()` and `update_site_option()`, the lookup reads the
//! secret `speedyspec.salt.{scheme}_{type}` instead; with none, it imports WordPress's truthy option row once, or
//! generates a key, through `get_or_create`. It never writes the row, and it doesn't run
//! `wp_prime_site_option_caches()` (documented breaks).
//!
//! Patterns: a Composed Method over a fixed lookup order (constants, secret, one-time import, generate):
//! `compute` for the constants, `from_secrets` and `read_or_create` for the rest. RC2 fixes the order, so no
//! link is inserted or reordered.

use speedyspec_php_serialize::semantics::{is_empty, to_php_string};
use speedyspec_php_serialize::{PhpKey, PhpValue};
use speedyspec_secrets_contracts::{Scope, SecretName, SecretsError, Zeroizing};
use speedyspec_wp_hooks_contracts::HookName;
use speedyspec_wp_options_contracts::OptionsError;
use speedyspec_wp_users_contracts::{Redacted, UserError};

use super::alphabet::generate_bytes;
use super::hash::hmac_hex;
use super::{KeyPorts, SaltAnswer, SaltCache};
use crate::php::{hook_error, hs, hv, pv, truthy};
use crate::values::key_of;

/// The log event of a request whose keys the Secrets API couldn't answer.
pub const KEYS_UNAVAILABLE: &str = "users_keys_unavailable";

/// The schemes with a key and a salt of their own.
const SCHEMES: [&str; 4] = ["auth", "secure_auth", "logged_in", "nonce"];

/// The constants `$duplicated_keys` counts, in RC2's order.
const FIRSTS: [&str; 5] = ["AUTH", "SECURE_AUTH", "LOGGED_IN", "NONCE", "SECRET"];

/// `wp-config-sample.php`'s placeholder.
const PHRASE: &str = "put your unique phrase here";

/// The length of a generated key: `wp_generate_password( 64, true, true )`.
const KEY_LEN: usize = 64;

/// `wp_salt( $scheme )`: the value after the `salt` filter, and whether a part of it is a stand-in.
pub fn salt(
    scheme: &PhpValue,
    cache: &SaltCache,
    ports: &KeyPorts,
) -> Result<(PhpValue, bool), UserError> {
    let answer = ensure(scheme, cache, ports)?;
    // apply_filters( 'salt', $cached_salts[ $scheme ], $scheme )
    let filtered = ports
        .hooks
        .apply_filters(
            &HookName::from("salt"),
            hs(answer.value.expose()),
            vec![hv(scheme)],
        )
        .map_err(hook_error)?;
    let value = pv(&filtered).ok_or_else(|| {
        UserError::Hook("the salt filter answered a value PHP can't pass here".into())
    })?;
    Ok((value, answer.stand_in))
}

/// `$cached_salts[ $scheme ]`, computed and cached when the request hasn't yet: `wp_salt( $scheme )` up to, and
/// without, the `salt` filter. [`salt`] runs the filter after it; a caller that only needs to know whether the key is
/// a stand-in (`Keys::available()`) runs this alone, so the request's hook trace gains no `salt` call RC2 never makes.
pub fn ensure(
    scheme: &PhpValue,
    cache: &SaltCache,
    ports: &KeyPorts,
) -> Result<SaltAnswer, UserError> {
    // isset( $cached_salts[ $scheme ] )
    let slot = cache_slot(scheme)?;
    let cached = cache.salts.borrow().get(&slot).cloned();
    Ok(match cached {
        Some(answer) => answer,
        None => {
            let answer = compute(scheme, cache, ports)?;
            cache.salts.borrow_mut().insert(slot, answer.clone());
            answer
        }
    })
}

/// `$cached_salts[ $scheme ]`'s key, as bytes; an array or object is PHP's `TypeError`. The referer checks read
/// `isset( $_REQUEST[ $query_arg ] )` with the same rule.
pub(super) fn cache_slot(scheme: &PhpValue) -> Result<Vec<u8>, UserError> {
    let illegal = |kind: &str| {
        Err(UserError::Type(format!(
            "Cannot access offset of type {kind} in isset or empty"
        )))
    };
    match scheme {
        PhpValue::Array(_) => illegal("array"),
        PhpValue::Object { class, .. }
        | PhpValue::Custom { class, .. }
        | PhpValue::Enum { class, .. } => illegal(class),
        other => Ok(match key_of(other) {
            PhpKey::Int(i) => i.to_string().into_bytes(),
            PhpKey::Str(s) => s,
        }),
    }
}

/// Everything after the cache check: RC2's L2609-L2702.
fn compute(
    scheme: &PhpValue,
    cache: &SaltCache,
    ports: &KeyPorts,
) -> Result<SaltAnswer, UserError> {
    duplicated_keys(cache, ports)?;
    let duplicated = cache.duplicated.borrow();
    let duplicated = duplicated.as_deref().unwrap_or_default();
    // defined( $c ) && constant( $c ) && empty( $duplicated_keys[ constant( $c ) ] )
    let usable = |name: &str| -> Result<Option<Zeroizing<Vec<u8>>>, UserError> {
        Ok(match ports.constants.value(name)? {
            Some(value) if !is_empty(&value) && !is_duplicated(duplicated, &value) => {
                Some(Zeroizing::new(to_php_string(&value)))
            }
            _ => None,
        })
    };

    let mut key = Zeroizing::new(Vec::new());
    let mut salt = Zeroizing::new(Vec::new());
    let mut stand_in = false;
    if let Some(value) = usable("SECRET_KEY")? {
        key = value;
    }
    if is_scheme(scheme, "auth")
        && let Some(value) = usable("SECRET_SALT")?
    {
        salt = value;
    }

    if let Some(known) = SCHEMES.iter().find(|known| is_scheme(scheme, known)) {
        for (kind, value) in [("key", &mut key), ("salt", &mut salt)] {
            let name = format!("{known}_{kind}");
            if let Some(constant) = usable(&name.to_uppercase())? {
                *value = constant;
            } else if value.is_empty() {
                let (secret, stood_in) = from_secrets(&name, cache, ports)?;
                *value = secret;
                stand_in |= stood_in;
            }
        }
    } else {
        if key.is_empty() {
            let (secret, stood_in) = from_secrets("secret_key", cache, ports)?;
            key = secret;
            stand_in |= stood_in;
        }
        // hash_hmac( 'md5', $scheme, $values['key'] )
        let hex = hmac_hex(b"md5", &to_php_string(scheme), &key).expect("md5 is a Rust HMAC");
        salt = Zeroizing::new(hex.into_bytes());
    }

    let mut value = Zeroizing::new(Vec::with_capacity(key.len() + salt.len()));
    value.extend_from_slice(&key);
    value.extend_from_slice(&salt);
    Ok(SaltAnswer {
        value: Redacted::new(value.to_vec()),
        stand_in,
    })
}

/// `'auth' === $scheme`, and `in_array( $scheme, …, true )`'s comparison: only a string matches.
fn is_scheme(scheme: &PhpValue, name: &str) -> bool {
    matches!(scheme, PhpValue::Str(s) if s == name.as_bytes())
}

/// RC2's `static $duplicated_keys`, computed on the request's first uncached call (L2609-L2631).
fn duplicated_keys(cache: &SaltCache, ports: &KeyPorts) -> Result<(), UserError> {
    if cache.duplicated.borrow().is_some() {
        return Ok(());
    }
    let mut duplicated: Vec<(PhpKey, bool)> = Vec::new();
    let mut mark = |key: PhpKey, value: Option<bool>| {
        // $duplicated_keys[ $value ] = isset( $duplicated_keys[ $value ] )
        let seen = duplicated.iter().position(|(k, _)| *k == key);
        let value = value.unwrap_or(seen.is_some());
        match seen {
            Some(at) => duplicated[at].1 = value,
            None => duplicated.push((key, value)),
        }
    };
    for first in FIRSTS {
        for second in ["KEY", "SALT"] {
            if let Some(value) = ports.constants.value(&format!("{first}_{second}"))? {
                mark(key_of(&value), None);
            }
        }
    }
    mark(key_of(&PhpValue::Str(PHRASE.into())), Some(true));
    let translated = ports.translator.translate(PHRASE, None)?;
    mark(key_of(&PhpValue::Str(translated.into_bytes())), Some(true));
    *cache.duplicated.borrow_mut() = Some(duplicated);
    Ok(())
}

/// `! empty( $duplicated_keys[ $value ] )`.
fn is_duplicated(duplicated: &[(PhpKey, bool)], value: &PhpValue) -> bool {
    let key = key_of(value);
    duplicated.iter().any(|(k, dup)| *k == key && *dup)
}

/// The secret that replaces RC2's `{scheme}_{type}` (or `secret_key`) site option, and whether it is a stand-in.
///
/// A Secrets API failure answers a fresh key that is never stored, and logs [`KEYS_UNAVAILABLE`] once per request.
/// A hook's failure inside the Secrets API is not a key failure: it is reported, to be rethrown.
fn from_secrets(
    option: &str,
    cache: &SaltCache,
    ports: &KeyPorts,
) -> Result<(Zeroizing<Vec<u8>>, bool), UserError> {
    match read_or_create(option, ports)? {
        Ok(value) => Ok((value, false)),
        Err(SecretsError::Hook(e)) => Err(hook_error(e)),
        Err(e) => {
            if !cache.logged.replace(true) {
                (ports.log)(KEYS_UNAVAILABLE, &e.to_string());
            }
            Ok((generate_bytes(KEY_LEN)?, true))
        }
    }
}

/// The secret's CURRENT value; with none, WordPress's option row when truthy, else a generated key, sealed through
/// `get_or_create` so replicas converge on one. The outer error is a port other than the Secrets API failing.
fn read_or_create(
    option: &str,
    ports: &KeyPorts,
) -> Result<Result<Zeroizing<Vec<u8>>, SecretsError>, UserError> {
    let name = match SecretName::new(&format!("speedyspec.salt.{option}")) {
        Ok(name) => name,
        Err(e) => return Ok(Err(e)),
    };
    let scope = scope(ports)?;
    match ports.secrets.get(&scope, &name) {
        Ok(Some(secret)) => return Ok(usable_secret(secret.reveal())),
        Ok(None) => {}
        Err(e) => return Ok(Err(e)),
    }

    // get_site_option( "{$scheme}_{$type}" ), imported when truthy (`! $values[ $type ]`).
    let row = ports
        .network
        .get_network_option(None, option, None)
        .map_err(options_error)?;
    let imported = match pv(&row) {
        Some(value) if truthy(&row) => Some(Zeroizing::new(to_php_string(&value))),
        _ => None,
    };
    let generate = || -> Result<Zeroizing<Vec<u8>>, SecretsError> {
        match &imported {
            Some(value) if !value.is_empty() => Ok(value.clone()),
            _ => generate_bytes(KEY_LEN)
                .map_err(|_| SecretsError::Unavailable("the system random source failed".into())),
        }
    };
    Ok(ports
        .secrets
        .get_or_create(&scope, &name, &generate)
        .and_then(|secret| usable_secret(secret.reveal())))
}

/// A stored secret as a key, unless PHP finds it falsy (`''` or `'0'`): RC2 never keeps such a key
/// (`! $values[ $type ]`, L2685-L2698), and get_or_create can't replace a stored record, so a falsy one fails
/// closed like any other Secrets API failure. The error names the rule, never the value.
fn usable_secret(value: &[u8]) -> Result<Zeroizing<Vec<u8>>, SecretsError> {
    if matches!(value, [] | [b'0']) {
        return Err(SecretsError::Invalid(
            "a stored salt is empty or '0', which WordPress never uses as a key".into(),
        ));
    }
    Ok(Zeroizing::new(value.to_vec()))
}

/// The secret's scope: the current network on multisite, else the current site.
fn scope(ports: &KeyPorts) -> Result<Scope, UserError> {
    let network = ports.sites.current_network_id()?;
    Ok(if ports.sites.is_multisite()? {
        Scope::Network { network }
    } else {
        Scope::Site {
            network,
            blog: ports.sites.current_blog_id()?,
        }
    })
}

fn options_error(e: OptionsError) -> UserError {
    UserError::Options(e.to_string())
}
