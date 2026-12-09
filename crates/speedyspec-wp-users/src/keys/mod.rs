//! WordPress's keys (pluggable.php, WordPress 7.2-RC2): `wp_salt()`'s key lookup ([`salt`]), `wp_hash()`
//! ([`hash`]), the nonces ([`nonce_tick`], [`create_nonce`], [`verify_nonce`]) and the referer checks
//! ([`check_admin_referer`], [`check_ajax_referer`]), as rules over [`KeyPorts`].
//!
//! The keys come from a Composed Method over a fixed lookup order (constants, secret, one-time import, generate):
//! the `wp-config.php` constants WordPress accepts, then the Secrets API's `speedyspec.salt.*` secret, which imports
//! WordPress's option row once or generates a key ([`generate_key`]). RC2 fixes the order, so it is one method of
//! named steps, not a chain of handlers. When the Secrets API fails, the rules fail closed with a per-request
//! stand-in that is never stored. HMAC is a Rust fast path for `md5`, `sha1` and `sha256` ([`hmac_hex`]), with the
//! [`HashHmac`](speedyspec_wp_users_contracts::HashHmac) port (PHP's `hash_hmac()`) for every other algorithm.
//!
//! The rules hold no state. RC2's `static $cached_salts` and `$duplicated_keys` are a [`SaltCache`] the caller
//! keeps for one request.
//!
//! The nonces and the referer checks call the other pluggables through their ports, as RC2 calls the PHP functions
//! (`wp_get_current_user()`, `wp_get_session_token()`, `wp_nonce_tick()`, `wp_hash()` and `wp_verify_nonce()`), so
//! a PHP rebinding of one is honoured by the others.

mod alphabet;
mod hash;
mod nonce;
mod referer;
mod salt;

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::fmt;

use speedyspec_php_serialize::{PhpKey, PhpValue};
use speedyspec_secrets_contracts::SecretsStore;
use speedyspec_wp_hooks_contracts::{HookApi, HookValue};
use speedyspec_wp_options_contracts::NetworkOptions;
use speedyspec_wp_users_contracts::{
    Constants, CurrentUserGetter, Die, HashHmac, KeyedHasher, Microtime, NonceTick, NonceVerifier,
    Notices, Redacted, Redirects, RequestValues, SaltSource, SessionTokenSource, Sites, Translator,
    UserError,
};

pub use alphabet::{PASSWORD_CHARS, generate_key};
pub use hash::{hash, hmac_hex};
pub use nonce::{create_nonce, nonce_tick, php_concat, verify_nonce};
pub use referer::{check_admin_referer, check_ajax_referer};
pub use salt::{KEYS_UNAVAILABLE, ensure, salt};

/// `$object->$name`, as PHP reads a property (through `__get()` when the class has one), for the `WP_User` that
/// `wp_get_current_user()` answers (`(int) $user->ID`, pluggable.php L2482 and L2548).
pub trait PropertyReader {
    /// The property's value; `null` when the object lacks it.
    fn prop(&self, object: &HookValue, name: &str) -> Result<PhpValue, UserError>;
}

/// A [`PropertyReader`] over objects Rust holds as plain values. A plain value that isn't an object, or an object
/// without the property, reads as `null` (where PHP would also warn). A live object only PHP can read is an error,
/// never `null`: failing open would make every logged-in user uid 0.
pub struct PlainProperties;

impl PropertyReader for PlainProperties {
    fn prop(&self, object: &HookValue, name: &str) -> Result<PhpValue, UserError> {
        let object = crate::php::pv(object).ok_or_else(|| {
            UserError::Hook(
                "PlainProperties was given a live PHP object, which only PHP can read".into(),
            )
        })?;
        Ok(crate::php::prop(&object, name)
            .cloned()
            .unwrap_or(PhpValue::Null))
    }
}

/// Everything the key and nonce rules reach, for one call.
pub struct KeyPorts<'a> {
    /// The Hook API, for the `salt` filter and the nonce hooks.
    pub hooks: &'a dyn HookApi,
    /// `wp-config.php`'s `*_KEY` and `*_SALT` constants.
    pub constants: &'a dyn Constants,
    /// `__()`.
    pub translator: &'a dyn Translator,
    /// `_doing_it_wrong()`.
    pub notices: &'a dyn Notices,
    /// `is_multisite()` and the current site and network, which pick a secret's scope.
    pub sites: &'a dyn Sites,
    /// `get_site_option()`, for the one import of WordPress's option row.
    pub network: &'a dyn NetworkOptions,
    /// The Secrets API, where the keys live.
    pub secrets: &'a dyn SecretsStore,
    /// `wp_salt()`, which `wp_hash()` calls.
    pub salt: &'a dyn SaltSource,
    /// `wp_hash()`, which the nonces call.
    pub hasher: &'a dyn KeyedHasher,
    /// `wp_nonce_tick()`.
    pub tick: &'a dyn NonceTick,
    /// `wp_verify_nonce()`, which the referer checks call.
    pub verifier: &'a dyn NonceVerifier,
    /// `wp_get_current_user()`.
    pub current: &'a dyn CurrentUserGetter,
    /// `wp_get_session_token()`.
    pub token: &'a dyn SessionTokenSource,
    /// PHP's `hash_hmac()` and `hash_hmac_algos()`.
    pub hmac: &'a dyn HashHmac,
    /// `admin_url()` and `wp_get_referer()`.
    pub redirects: &'a dyn Redirects,
    /// `wp_nonce_ays()`, `wp_die()`, `die` and `wp_doing_ajax()`.
    pub stops: &'a dyn Die,
    /// `$_REQUEST`.
    pub request: &'a dyn RequestValues,
    /// The clock.
    pub clock: &'a dyn Microtime,
    /// `$user->ID`, on the user `wp_get_current_user()` answers.
    pub props: &'a dyn PropertyReader,
    /// The area's log: an event name and a detail that never carries a value
    /// ([`KEYS_UNAVAILABLE`] with the Secrets API error's `Display`).
    pub log: &'a dyn Fn(&str, &str),
}

/// What `wp_salt()` computed for one scheme before the `salt` filter: `$key . $salt`, and whether a part of it is
/// a stand-in for a key the Secrets API couldn't answer.
#[derive(Clone, Debug)]
pub struct SaltAnswer {
    /// `$values['key'] . $values['salt']`.
    pub value: Redacted,
    /// Whether a part is a per-request stand-in, never stored.
    pub stand_in: bool,
}

/// One request's memory of `wp_salt()`: RC2's `static $cached_salts` (by scheme, as a PHP array key) and
/// `static $duplicated_keys`, and whether the request has logged [`KEYS_UNAVAILABLE`] yet.
///
/// `Debug` prints only the schemes: the values and the constants are keys.
pub struct SaltCache {
    salts: RefCell<HashMap<Vec<u8>, SaltAnswer>>,
    duplicated: RefCell<Option<Vec<(PhpKey, bool)>>>,
    logged: Cell<bool>,
}

impl SaltCache {
    /// An empty cache, for a new request.
    pub fn new() -> SaltCache {
        SaltCache {
            salts: RefCell::new(HashMap::new()),
            duplicated: RefCell::new(None),
            logged: Cell::new(false),
        }
    }
}

impl SaltCache {
    /// Whether this request's `wp_salt( $scheme )` holds a stand-in, read without running the `salt` filter;
    /// `None` when the request hasn't computed the scheme (or `wp_salt()` is rebound in PHP).
    pub fn stand_in(&self, scheme: &[u8]) -> Option<bool> {
        self.salts
            .borrow()
            .get(scheme)
            .map(|answer| answer.stand_in)
    }
}

impl Default for SaltCache {
    fn default() -> SaltCache {
        SaltCache::new()
    }
}

impl fmt::Debug for SaltCache {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let salts = self.salts.borrow();
        let mut schemes: Vec<String> = salts
            .keys()
            .map(|k| String::from_utf8_lossy(k).into_owned())
            .collect();
        schemes.sort();
        f.debug_struct("SaltCache")
            .field("schemes", &schemes)
            .finish_non_exhaustive()
    }
}
