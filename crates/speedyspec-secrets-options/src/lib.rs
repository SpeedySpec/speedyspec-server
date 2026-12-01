//! The Secrets API's default storage: one option per sealed secret, through the options contracts.
//!
//! It follows WordPress's
//! [Proposal: A Secrets API for WordPress 7.2](https://make.wordpress.org/core/2026/08/25/proposal-a-secrets-api-for-wordpress-7-2/)
//! ([Trac #66187](https://core.trac.wordpress.org/ticket/66187)) in keeping secrets in the options table, a site's
//! in its options and a network's in its network options, so the options' hooks fire on them as on any option. It
//! differs in that every row holds only a sealed record (never a value), the rows are never autoloaded, and every
//! write is a compare-and-swap; the row names are SpeedySpec's, since WordPress has not shipped the API.
//!
//! | Scope | Row |
//! |---|---|
//! | a site | the option `_speedyspec_secret_{name}`, `autoload` `off` |
//! | a network, multisite | the network option `_speedyspec_network_secret_{name}` in `wp_sitemeta` |
//! | the network, single site | the option `_speedyspec_network_secret_{name}`, `autoload` `off` (WordPress keeps a single site's network options in its options) |
//!
//! The row's value is the base64 of [`SealedRecord::to_bytes`]: text with no `:` or `;`, so `maybe_serialize`
//! leaves it alone and the stored bytes are exactly that text.
//!
//! ## Patterns
//!
//! - **Adapter (Hexagonal):** [`OptionsSecretStorage`] implements the [`SecretStorage`] port over the options
//!   contracts ([`ConditionalOptions`], [`NetworkOptions`]); it sends no SQL of its own, so it works on every engine
//!   the options seam does, and the object cache only ever holds ciphertext.
//! - **Optimistic Offline Lock:** `store_if`'s version is the row's stored bytes, compared by the options API's
//!   conditional write ([`ConditionalOptions::update_option_if`]), as cron's compare-and-swap uses it.
//! - **Ports owned by their consumer:** [`OptionNames`] is the prefix listing `names` needs, and
//!   [`NetworkOptionCache`] the network option cache eviction the network compare needs; the options contracts have
//!   neither, so the composition root binds them to the options seam (the repositories' `names_with_prefix` and
//!   `keys_with_prefix`, and `NetworkOptionsApi::forget_cached_network`).
//!
//! ## Fails closed
//!
//! A listing that fails is an error, never an empty list. After every write the row is read back, past this
//! process's caches: a row an option filter rewrote is [`SecretsError::Storage`] ("an option filter changed the
//! stored secret"), and the error never carries the row or the value.

use std::any::Any;
use std::rc::Rc;

use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use speedyspec_secrets::CurrentScope;
use speedyspec_secrets_contracts::{Scope, SealedRecord, SecretName, SecretStorage, SecretsError};
use speedyspec_wp_hooks_contracts::{HookError, HookValue};
use speedyspec_wp_options_contracts::{
    ConditionalOptions, ConditionalWrite, NetworkOptions, OptionsError, php_string,
};

/// The prefix of a site secret's option name.
pub const SITE_PREFIX: &str = "_speedyspec_secret_";

/// The prefix of a network secret's option name.
pub const NETWORK_PREFIX: &str = "_speedyspec_network_secret_";

/// What a write that an option filter rewrote reports. It never names the row or the value.
const FILTER_CHANGED: &str = "an option filter changed the stored secret";

/// What a write that an option filter refused reports.
const FILTER_REFUSED: &str = "an option filter refused the write";

/// Lists stored option names by prefix: the one query `names` needs that the options contracts lack.
///
/// A port this crate owns (Dependency Inversion); the composition root binds it to the option repository's
/// `names_with_prefix` and the sitemeta repository's `keys_with_prefix`. Names compare byte for byte. A failed
/// listing is an error, never an empty list.
///
/// For Task 8's worker: on a single site network secrets are options, so the storage lists them with
/// [`OptionNames::site_option_names`] and never calls [`OptionNames::network_option_names`]; a binding must still
/// list a single site's network names from the options table, never `wp_sitemeta`, if it is ever called there.
pub trait OptionNames {
    /// The current site's options whose names start with `prefix`.
    fn site_option_names(&self, prefix: &str) -> Result<Vec<String>, OptionsError>;
    /// The network's `wp_sitemeta` keys that start with `prefix` (multisite).
    fn network_option_names(&self, network: u64, prefix: &str)
    -> Result<Vec<String>, OptionsError>;
}

/// Drops what this process's object cache holds for a network option, so the next `get_network_option` reads the
/// row. The network compare-and-swap evicts before it compares, so it compares against the row, not a stale cache.
///
/// A port this crate owns; the composition root binds it to `NetworkOptionsApi::forget_cached_network`.
pub trait NetworkOptionCache {
    fn forget(&self, network: u64, name: &str) -> Result<(), SecretsError>;
}

/// Sealed records in options (Adapter): the current site's in its options, a network's in its network options.
///
/// Only the current site's scope is served: a site scope for any other blog is [`SecretsError::Invalid`], since the
/// options API reads the tables of the blog this request is switched to. Reading another blog's secrets means
/// `switch_to_blog()` first, in PHP, as WordPress does for options. On multisite a network scope names its network
/// explicitly, so any network is served; on a single site only the current network is.
///
/// ## Compare-and-swap
///
/// - **Options (a site, and a single site's network):** atomic. A create is the options API's conditional insert
///   (a plain `INSERT` that never overwrites), a swap its conditional `UPDATE ... WHERE option_value = <expected
///   bytes>`. `add_option` is not used for a create: its `INSERT ... ON DUPLICATE KEY UPDATE` overwrites a row
///   another process inserted after this one looked, so two racing creates would both succeed.
/// - **`wp_sitemeta` (a network on multisite):** the options contracts have no conditional network write. A swap
///   evicts this process's cached copy ([`NetworkOptionCache`]), reads the row, compares it with the expected record,
///   then `update_network_option`s; a create is `add_network_option`, which answers `false` when the row exists. The
///   remaining window is one read plus one write: another process's write between them is overwritten, and two
///   creates in it can both insert, since `wp_sitemeta` has no unique key. A later options-contracts minor could add
///   a conditional network write and close it.
pub struct OptionsSecretStorage {
    options: Rc<dyn ConditionalOptions>,
    network: Rc<dyn NetworkOptions>,
    network_cache: Rc<dyn NetworkOptionCache>,
    names: Rc<dyn OptionNames>,
    current: Rc<dyn CurrentScope>,
}

/// Where a scope's records live.
enum Place {
    /// Options named `{prefix}{name}`.
    Options(&'static str),
    /// A network's `wp_sitemeta`, named `{NETWORK_PREFIX}{name}`.
    Sitemeta(u64),
}

/// An options failure as a secrets failure; a hook's or a PHP callback's failure keeps its payload, to be rethrown.
fn storage(e: OptionsError) -> SecretsError {
    match e {
        OptionsError::Hook(hook) => SecretsError::Hook(hook),
        OptionsError::Php(value) => SecretsError::Hook(HookError {
            message: "a PHP callback threw an exception".into(),
            payload: Some(Rc::new(value) as Rc<dyn Any>),
        }),
        other => SecretsError::Storage(other.to_string()),
    }
}

/// The row's value for `record`.
fn encode(record: &SealedRecord) -> Result<String, SecretsError> {
    Ok(STANDARD.encode(record.to_bytes()?))
}

/// The record in a row's bytes, or `None` when they are not one.
fn record_in(bytes: &[u8]) -> Option<SealedRecord> {
    SealedRecord::from_bytes(&STANDARD.decode(bytes).ok()?).ok()
}

/// A value's text, when it is text.
fn text_of(value: &HookValue) -> Option<Vec<u8>> {
    let value = value.read();
    match value.as_ref() {
        HookValue::Str(_) | HookValue::Bytes(_) => php_string(&value),
        _ => None,
    }
}

/// The record a row holds; `None` for the option API's `false` (no row). A row that is not a sealed record (not
/// text, not base64, not a record) is [`SecretsError::Tampered`].
fn decode(value: &HookValue) -> Result<Option<SealedRecord>, SecretsError> {
    if matches!(value.read().as_ref(), HookValue::Bool(false)) {
        return Ok(None);
    }
    text_of(value)
        .and_then(|text| record_in(&text))
        .map(Some)
        .ok_or(SecretsError::Tampered)
}

/// What a read-back that is not the written row means: another writer's record (`raced`), or a filter's rewrite.
fn not_written(read: Option<&[u8]>, raced: Result<(), SecretsError>) -> Result<(), SecretsError> {
    match read.and_then(record_in) {
        Some(_) => raced,
        None => Err(SecretsError::Storage(FILTER_CHANGED.into())),
    }
}

/// `autoload` `false`: the column's `off`, so a secret is never in `alloptions`.
fn not_autoloaded() -> HookValue {
    HookValue::Bool(false)
}

impl OptionsSecretStorage {
    pub fn new(
        options: Rc<dyn ConditionalOptions>,
        network: Rc<dyn NetworkOptions>,
        network_cache: Rc<dyn NetworkOptionCache>,
        names: Rc<dyn OptionNames>,
        current: Rc<dyn CurrentScope>,
    ) -> OptionsSecretStorage {
        OptionsSecretStorage {
            options,
            network,
            network_cache,
            names,
            current,
        }
    }

    /// Where `scope` lives, or [`SecretsError::Invalid`] for a site (or, on a single site, a network) other than the
    /// current one.
    fn place(&self, scope: &Scope) -> Result<Place, SecretsError> {
        let (current_network, current_blog) = self.current.current()?;
        match *scope {
            Scope::Site { network, blog } => {
                if (network, blog) != (current_network, current_blog) {
                    return Err(SecretsError::Invalid(
                        "the options storage serves only the current site; switch to that blog first".into(),
                    ));
                }
                Ok(Place::Options(SITE_PREFIX))
            }
            Scope::Network { network } if self.current.is_multisite()? => {
                Ok(Place::Sitemeta(network))
            }
            Scope::Network { network } => {
                if network != current_network {
                    return Err(SecretsError::Invalid(
                        "a single site has only its own network".into(),
                    ));
                }
                Ok(Place::Options(NETWORK_PREFIX))
            }
        }
    }

    /// `maybe_serialize`'s bytes for the row's text.
    fn bytes_of(&self, text: &str) -> Result<Vec<u8>, SecretsError> {
        self.options
            .serialized_form(&HookValue::Str(text.to_owned()))
            .map_err(storage)
    }

    /// Reads the option's row back, past this process's caches, and checks it holds `written`.
    fn verify_option(
        &self,
        option: &str,
        written: &[u8],
        raced: Result<(), SecretsError>,
    ) -> Result<(), SecretsError> {
        self.options.forget_cached(option).map_err(storage)?;
        let stored = self.options.stored_bytes(option).map_err(storage)?;
        if stored.as_deref() == Some(written) {
            return Ok(());
        }
        not_written(stored.as_deref(), raced)
    }

    /// An option's conditional write: `expected` `None` inserts and never overwrites.
    fn option_store_if(
        &self,
        option: &str,
        expected: Option<&SealedRecord>,
        record: &SealedRecord,
    ) -> Result<(), SecretsError> {
        let new = encode(record)?;
        let new_bytes = self.bytes_of(&new)?;
        let expected_bytes = match expected {
            None => None,
            Some(e) => Some(self.bytes_of(&encode(e)?)?),
        };
        let wrote = self
            .options
            .update_option_if(
                option,
                expected_bytes.as_deref(),
                HookValue::Str(new),
                not_autoloaded(),
            )
            .map_err(storage)?;
        match wrote {
            ConditionalWrite::Written => {
                self.verify_option(option, &new_bytes, Err(SecretsError::Conflict))
            }
            ConditionalWrite::Conflict => {
                // This process's caches may hold what another process replaced; the caller reloads from the row.
                self.options.forget_cached(option).map_err(storage)?;
                Err(SecretsError::Conflict)
            }
            ConditionalWrite::Unchanged => {
                // `update_option` compared with this process's cached value. When that already held the new record,
                // the cache is stale (the row may not hold it): the caller retries from the row.
                let cached = self.options.get_option(option, None).map_err(storage)?;
                let cached_is_new = text_of(&cached).is_some_and(|t| t == new_bytes);
                self.options.forget_cached(option).map_err(storage)?;
                let stored = self.options.stored_bytes(option).map_err(storage)?;
                if expected_bytes.is_some()
                    && stored == expected_bytes
                    && stored.as_deref() == Some(new_bytes.as_slice())
                {
                    // The record was already stored: the swap is done.
                    Ok(())
                } else if cached_is_new || stored != expected_bytes {
                    Err(SecretsError::Conflict)
                } else {
                    Err(SecretsError::Storage(FILTER_REFUSED.into()))
                }
            }
        }
    }

    /// The network option's row, read past this process's cache.
    fn fresh_network(&self, network: u64, option: &str) -> Result<HookValue, SecretsError> {
        self.network_cache.forget(network, option)?;
        self.network
            .get_network_option(Some(network), option, None)
            .map_err(storage)
    }

    /// Reads the network option's row back, past this process's cache, and checks it holds `written`.
    fn verify_network(
        &self,
        network: u64,
        option: &str,
        written: &str,
        raced: Result<(), SecretsError>,
    ) -> Result<(), SecretsError> {
        let read = text_of(&self.fresh_network(network, option)?);
        if read.as_deref() == Some(written.as_bytes()) {
            return Ok(());
        }
        not_written(read.as_deref(), raced)
    }

    /// A network's compare-and-swap on multisite: the window is one read plus one write (see the type's
    /// documentation).
    fn network_store_if(
        &self,
        network: u64,
        option: &str,
        expected: Option<&SealedRecord>,
        record: &SealedRecord,
    ) -> Result<(), SecretsError> {
        let new = encode(record)?;
        let stored = decode(&self.fresh_network(network, option)?)?;
        if stored.as_ref() != expected {
            self.network_cache.forget(network, option)?;
            return Err(SecretsError::Conflict);
        }
        let value = HookValue::Str(new.clone());
        match expected {
            None => {
                if !self
                    .network
                    .add_network_option(Some(network), option, value)
                    .map_err(storage)?
                {
                    self.network_cache.forget(network, option)?;
                    return Err(SecretsError::Conflict);
                }
            }
            Some(expected) => {
                // The window: another process's write between the read above and this write is overwritten.
                let updated = self
                    .network
                    .update_network_option(Some(network), option, value)
                    .map_err(storage)?;
                if !updated && record != expected {
                    let read = text_of(&self.fresh_network(network, option)?);
                    if read.as_deref() == Some(encode(expected)?.as_bytes()) {
                        return Err(SecretsError::Storage(FILTER_REFUSED.into()));
                    }
                }
            }
        }
        self.verify_network(network, option, &new, Err(SecretsError::Conflict))
    }
}

impl SecretStorage for OptionsSecretStorage {
    fn load(&self, scope: &Scope, name: &SecretName) -> Result<Option<SealedRecord>, SecretsError> {
        let value = match self.place(scope)? {
            Place::Options(prefix) => self.options.get_option(&format!("{prefix}{name}"), None),
            Place::Sitemeta(network) => self.network.get_network_option(
                Some(network),
                &format!("{NETWORK_PREFIX}{name}"),
                None,
            ),
        }
        .map_err(storage)?;
        decode(&value)
    }

    /// `update_option` with `autoload` `false`, which adds the row (`off`) when it is missing; on multisite's
    /// network, `update_network_option`, which adds it too. The row is read back: a filter's rewrite fails.
    fn store(
        &self,
        scope: &Scope,
        name: &SecretName,
        record: &SealedRecord,
    ) -> Result<(), SecretsError> {
        let new = encode(record)?;
        match self.place(scope)? {
            Place::Options(prefix) => {
                let option = format!("{prefix}{name}");
                self.options
                    .update_option(&option, HookValue::Str(new.clone()), not_autoloaded())
                    .map_err(storage)?;
                // A later writer's record is theirs to keep: an unconditional store does not conflict.
                self.verify_option(&option, &self.bytes_of(&new)?, Ok(()))
            }
            Place::Sitemeta(network) => {
                let option = format!("{NETWORK_PREFIX}{name}");
                self.network
                    .update_network_option(Some(network), &option, HookValue::Str(new.clone()))
                    .map_err(storage)?;
                self.verify_network(network, &option, &new, Ok(()))
            }
        }
    }

    fn store_if(
        &self,
        scope: &Scope,
        name: &SecretName,
        expected: Option<&SealedRecord>,
        record: &SealedRecord,
    ) -> Result<(), SecretsError> {
        match self.place(scope)? {
            Place::Options(prefix) => {
                self.option_store_if(&format!("{prefix}{name}"), expected, record)
            }
            Place::Sitemeta(network) => self.network_store_if(
                network,
                &format!("{NETWORK_PREFIX}{name}"),
                expected,
                record,
            ),
        }
    }

    fn delete(&self, scope: &Scope, name: &SecretName) -> Result<bool, SecretsError> {
        match self.place(scope)? {
            Place::Options(prefix) => self.options.delete_option(&format!("{prefix}{name}")),
            Place::Sitemeta(network) => self
                .network
                .delete_network_option(Some(network), &format!("{NETWORK_PREFIX}{name}")),
        }
        .map_err(storage)
    }

    /// The names under the scope's prefix; a row whose rest is not a valid secret name is skipped. A failed listing
    /// is an error.
    fn names(&self, scope: &Scope) -> Result<Vec<SecretName>, SecretsError> {
        let (prefix, rows) = match self.place(scope)? {
            Place::Options(prefix) => (prefix, self.names.site_option_names(prefix)),
            Place::Sitemeta(network) => (
                NETWORK_PREFIX,
                self.names.network_option_names(network, NETWORK_PREFIX),
            ),
        };
        let mut names: Vec<SecretName> = rows
            .map_err(storage)?
            .iter()
            .filter_map(|row| row.strip_prefix(prefix))
            .filter_map(|rest| SecretName::new(rest).ok())
            .collect();
        names.sort();
        names.dedup();
        Ok(names)
    }
}
