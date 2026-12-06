//! The Secrets API's configuration, read only from environment variables.
//!
//! The [proposal](https://make.wordpress.org/core/2026/08/25/proposal-a-secrets-api-for-wordpress-7-2/)
//! ([Trac #66187](https://core.trac.wordpress.org/ticket/66187)) configures its backend in `wp-config.php` and a
//! `secrets.php` drop-in. SpeedySpec takes everything from the environment, which every replica gets the same, so
//! replicas never coordinate and nothing comes from `wp-config.php` or the runtime config file.

use speedyspec_secrets_contracts::SecretsError;

/// Which storage holds the sealed records.
pub const STORAGE_ENV: &str = "SPEEDYSPEC_SECRETS_STORAGE";
/// Which keyring wraps the data keys.
pub const KEYRING_ENV: &str = "SPEEDYSPEC_SECRETS_KEYRING";
/// Whether the local keyring may generate its key file: `if-missing` (the default) or `never`.
pub const KEY_GENERATE_ENV: &str = "SPEEDYSPEC_SECRETS_KEY_GENERATE";

/// Where sealed records live.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
#[non_exhaustive]
pub enum StorageKind {
    /// The site's options (`_speedyspec_secret_{name}` rows), the default.
    #[default]
    Options,
    /// Process memory, for tests and throwaway sites.
    Memory,
    /// Vault/OpenBao KV v2 (`speedyspec-secrets-vault`), holding the same sealed records.
    Vault,
}

/// Who wraps data keys.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
#[non_exhaustive]
pub enum KeyringKind {
    /// [`LocalKeyring`](crate::LocalKeyring), the default.
    #[default]
    Local,
    /// Vault/OpenBao Transit (`speedyspec-secrets-vault`); the master key never leaves Vault.
    VaultTransit,
}

/// Whether the local keyring's master key may be generated when none exists.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
#[non_exhaustive]
pub enum KeyGeneration {
    /// A key file is written when neither the environment nor the key file holds a key, the default.
    #[default]
    IfMissing,
    /// Never: the key comes from the environment or an existing key file, else the keyring is unavailable. A
    /// connected installation's workers run so (`member_spec`): a key generated on one front's file system would
    /// seal the member's secrets where no other replica, and not the member's own runtime, could open them.
    Never,
}

/// The backend choices, from [`STORAGE_ENV`] and [`KEYRING_ENV`], and whether a key may be generated, from
/// [`KEY_GENERATE_ENV`]. The master key is read by [`MasterKeySource`](crate::MasterKeySource).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
#[non_exhaustive]
pub struct SecretsConfig {
    pub storage: StorageKind,
    pub keyring: KeyringKind,
    pub generate: KeyGeneration,
}

impl SecretsConfig {
    /// Reads the configuration; an unset or empty variable takes its default.
    ///
    /// # Errors
    ///
    /// [`SecretsError::Invalid`] naming the variable when its value is unknown. The message never repeats the value.
    /// The Vault settings themselves are read by `speedyspec-secrets-vault`.
    pub fn from_env(env: &dyn Fn(&str) -> Option<String>) -> Result<SecretsConfig, SecretsError> {
        let storage = match var(env, STORAGE_ENV).as_deref() {
            None | Some("options") => StorageKind::Options,
            Some("memory") => StorageKind::Memory,
            Some("vault") => StorageKind::Vault,
            Some(_) => {
                return Err(SecretsError::Invalid(format!(
                    "{STORAGE_ENV} must be options, vault or memory"
                )));
            }
        };
        let keyring = match var(env, KEYRING_ENV).as_deref() {
            None | Some("local") => KeyringKind::Local,
            Some("vault-transit") => KeyringKind::VaultTransit,
            Some(_) => {
                return Err(SecretsError::Invalid(format!(
                    "{KEYRING_ENV} must be local or vault-transit"
                )));
            }
        };
        let generate = match var(env, KEY_GENERATE_ENV).as_deref() {
            None | Some("if-missing") => KeyGeneration::IfMissing,
            Some("never") => KeyGeneration::Never,
            Some(_) => {
                return Err(SecretsError::Invalid(format!(
                    "{KEY_GENERATE_ENV} must be if-missing or never"
                )));
            }
        };
        Ok(SecretsConfig {
            storage,
            keyring,
            generate,
        })
    }
}

/// The variable's value, `None` when it is unset or empty.
fn var(env: &dyn Fn(&str) -> Option<String>, name: &str) -> Option<String> {
    env(name).filter(|v| !v.is_empty())
}
