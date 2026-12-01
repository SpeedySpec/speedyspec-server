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
//! | a network | the network option `_speedyspec_network_secret_{name}` (`wp_sitemeta` on multisite) |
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
//! - **Port owned by its consumer:** [`OptionNames`] is the prefix listing `names` needs, which the options contracts
//!   do not have; the composition root binds it to the option repositories' `names_with_prefix` and
//!   `keys_with_prefix`.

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

/// The prefix of a network secret's network option name.
pub const NETWORK_PREFIX: &str = "_speedyspec_network_secret_";

/// Lists stored option names by prefix: the one query `names` needs that the options contracts lack.
///
/// A port this crate owns (Dependency Inversion); the composition root binds it to the option repository's
/// `names_with_prefix` and the sitemeta repository's `keys_with_prefix`. Names compare byte for byte.
pub trait OptionNames {
    /// The current site's options whose names start with `prefix`.
    fn site_option_names(&self, prefix: &str) -> Result<Vec<String>, OptionsError>;
    /// The network's options whose names start with `prefix` (on a single site, the site's options, where
    /// WordPress keeps network options there).
    fn network_option_names(&self, network: u64, prefix: &str)
    -> Result<Vec<String>, OptionsError>;
}

/// Sealed records in options (Adapter): the current site's in its options, a network's in its network options.
///
/// Only the current site's scope is served: a site scope for any other blog is [`SecretsError::Invalid`], since the
/// options API reads the tables of the blog this request is switched to. Reading another blog's secrets means
/// `switch_to_blog()` first, in PHP, as WordPress does for options. A network scope names its network explicitly, so
/// any network is served.
///
/// ## Compare-and-swap
///
/// - **Site scope:** atomic. A create is the options API's conditional insert (a plain `INSERT` that never
///   overwrites), a swap its conditional `UPDATE ... WHERE option_value = <expected bytes>`. `add_option` is not used
///   for a create: its `INSERT ... ON DUPLICATE KEY UPDATE` overwrites a row another process inserted after this one
///   looked, so two racing creates would both succeed.
/// - **Network scope:** the options contracts have no conditional network write, so a create is
///   `add_network_option` (which answers `false` when the row exists) and a swap reads, compares, then
///   `update_network_option`s. Between that read and that write, another process's write can land and be
///   overwritten: two writers racing the same network secret can both succeed, the later one's record kept. Two
///   creates racing at the same moment can likewise both insert, since `wp_sitemeta` has no unique key. The window is
///   a read and a write long; a later options-contracts minor could add a conditional network write and close it.
pub struct OptionsSecretStorage {
    options: Rc<dyn ConditionalOptions>,
    network: Rc<dyn NetworkOptions>,
    names: Rc<dyn OptionNames>,
    current: Rc<dyn CurrentScope>,
}

/// Where a scope's records live.
enum Place {
    Site,
    Network(u64),
}

fn site_option(name: &SecretName) -> String {
    format!("{SITE_PREFIX}{name}")
}

fn network_option(name: &SecretName) -> String {
    format!("{NETWORK_PREFIX}{name}")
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

/// The record a row holds; `None` for the option API's `false` (no row). A row that is not a sealed record (not
/// text, not base64, not a record) is [`SecretsError::Tampered`].
fn decode(value: &HookValue) -> Result<Option<SealedRecord>, SecretsError> {
    let value = value.read();
    if matches!(value.as_ref(), HookValue::Bool(false)) {
        return Ok(None);
    }
    let text = match value.as_ref() {
        HookValue::Str(_) | HookValue::Bytes(_) => php_string(&value),
        _ => None,
    }
    .ok_or(SecretsError::Tampered)?;
    let bytes = STANDARD.decode(text).map_err(|_| SecretsError::Tampered)?;
    SealedRecord::from_bytes(&bytes)
        .map(Some)
        .map_err(|_| SecretsError::Tampered)
}

/// `autoload` `false`: the column's `off`, so a secret is never in `alloptions`.
fn not_autoloaded() -> HookValue {
    HookValue::Bool(false)
}

impl OptionsSecretStorage {
    pub fn new(
        options: Rc<dyn ConditionalOptions>,
        network: Rc<dyn NetworkOptions>,
        names: Rc<dyn OptionNames>,
        current: Rc<dyn CurrentScope>,
    ) -> OptionsSecretStorage {
        OptionsSecretStorage {
            options,
            network,
            names,
            current,
        }
    }

    /// Where `scope` lives, or [`SecretsError::Invalid`] for a site other than the current one.
    fn place(&self, scope: &Scope) -> Result<Place, SecretsError> {
        match *scope {
            Scope::Site { network, blog } => {
                if (network, blog) != self.current.current() {
                    return Err(SecretsError::Invalid(
                        "the options storage serves only the current site; switch to that blog first".into(),
                    ));
                }
                Ok(Place::Site)
            }
            Scope::Network { network } => Ok(Place::Network(network)),
        }
    }

    /// A site's conditional write: `expected` `None` inserts and never overwrites.
    fn site_store_if(
        &self,
        option: &str,
        expected: Option<&SealedRecord>,
        record: &SealedRecord,
    ) -> Result<(), SecretsError> {
        let new = encode(record)?;
        let expected_bytes = match expected {
            None => None,
            Some(e) => Some(
                self.options
                    .serialized_form(&HookValue::Str(encode(e)?))
                    .map_err(storage)?,
            ),
        };
        let wrote = self
            .options
            .update_option_if(
                option,
                expected_bytes.as_deref(),
                HookValue::Str(new.clone()),
                not_autoloaded(),
            )
            .map_err(storage)?;
        match wrote {
            ConditionalWrite::Written => Ok(()),
            ConditionalWrite::Conflict => {
                // This process's caches may hold what another process replaced; the caller reloads from the row.
                self.options.forget_cached(option).map_err(storage)?;
                Err(SecretsError::Conflict)
            }
            ConditionalWrite::Unchanged => {
                let stored = self.options.stored_bytes(option).map_err(storage)?;
                let new_bytes = self
                    .options
                    .serialized_form(&HookValue::Str(new))
                    .map_err(storage)?;
                if expected_bytes.is_some() && stored == expected_bytes && stored == Some(new_bytes)
                {
                    // The record was already stored: the swap is done.
                    Ok(())
                } else if stored == expected_bytes {
                    Err(SecretsError::Storage(
                        "a pre_update_option filter refused the write".into(),
                    ))
                } else {
                    self.options.forget_cached(option).map_err(storage)?;
                    Err(SecretsError::Conflict)
                }
            }
        }
    }

    /// A network's compare-and-swap: not atomic (see the type's documentation).
    fn network_store_if(
        &self,
        network: u64,
        option: &str,
        expected: Option<&SealedRecord>,
        record: &SealedRecord,
    ) -> Result<(), SecretsError> {
        let new = HookValue::Str(encode(record)?);
        let Some(expected) = expected else {
            return if self
                .network
                .add_network_option(Some(network), option, new)
                .map_err(storage)?
            {
                Ok(())
            } else {
                Err(SecretsError::Conflict)
            };
        };
        let stored = decode(
            &self
                .network
                .get_network_option(Some(network), option, None)
                .map_err(storage)?,
        )?;
        if stored.as_ref() != Some(expected) {
            return Err(SecretsError::Conflict);
        }
        // The race window: another process's write between the read above and this write is overwritten.
        if self
            .network
            .update_network_option(Some(network), option, new)
            .map_err(storage)?
            || record == expected
        {
            Ok(())
        } else {
            Err(SecretsError::Storage(
                "a pre_update_site_option filter refused the write".into(),
            ))
        }
    }
}

impl SecretStorage for OptionsSecretStorage {
    fn load(&self, scope: &Scope, name: &SecretName) -> Result<Option<SealedRecord>, SecretsError> {
        let value = match self.place(scope)? {
            Place::Site => self.options.get_option(&site_option(name), None),
            Place::Network(network) => {
                self.network
                    .get_network_option(Some(network), &network_option(name), None)
            }
        }
        .map_err(storage)?;
        decode(&value)
    }

    /// `update_option` with `autoload` `false`, which adds the row (`off`) when it is missing; on a network,
    /// `update_network_option`, which adds it too.
    fn store(
        &self,
        scope: &Scope,
        name: &SecretName,
        record: &SealedRecord,
    ) -> Result<(), SecretsError> {
        let value = HookValue::Str(encode(record)?);
        match self.place(scope)? {
            Place::Site => self
                .options
                .update_option(&site_option(name), value, not_autoloaded()),
            Place::Network(network) => {
                self.network
                    .update_network_option(Some(network), &network_option(name), value)
            }
        }
        .map_err(storage)?;
        Ok(())
    }

    fn store_if(
        &self,
        scope: &Scope,
        name: &SecretName,
        expected: Option<&SealedRecord>,
        record: &SealedRecord,
    ) -> Result<(), SecretsError> {
        match self.place(scope)? {
            Place::Site => self.site_store_if(&site_option(name), expected, record),
            Place::Network(network) => {
                self.network_store_if(network, &network_option(name), expected, record)
            }
        }
    }

    fn delete(&self, scope: &Scope, name: &SecretName) -> Result<bool, SecretsError> {
        match self.place(scope)? {
            Place::Site => self.options.delete_option(&site_option(name)),
            Place::Network(network) => self
                .network
                .delete_network_option(Some(network), &network_option(name)),
        }
        .map_err(storage)
    }

    /// The names under the scope's prefix; a row whose rest is not a valid secret name is skipped.
    fn names(&self, scope: &Scope) -> Result<Vec<SecretName>, SecretsError> {
        let (prefix, rows) = match self.place(scope)? {
            Place::Site => (SITE_PREFIX, self.names.site_option_names(SITE_PREFIX)),
            Place::Network(network) => (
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
