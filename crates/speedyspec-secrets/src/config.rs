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

/// Where sealed records live.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
#[non_exhaustive]
pub enum StorageKind {
    /// The site's options (`_speedyspec_secret_{name}` rows), the default.
    #[default]
    Options,
    /// Process memory, for tests and throwaway sites.
    Memory,
}

/// Who wraps data keys.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
#[non_exhaustive]
pub enum KeyringKind {
    /// [`LocalKeyring`](crate::LocalKeyring), the default.
    #[default]
    Local,
}

/// The backend choices, from [`STORAGE_ENV`] and [`KEYRING_ENV`]. The master key is read by
/// [`MasterKeySource`](crate::MasterKeySource).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
#[non_exhaustive]
pub struct SecretsConfig {
    pub storage: StorageKind,
    pub keyring: KeyringKind,
}

impl SecretsConfig {
    /// Reads the configuration; an unset or empty variable takes its default.
    ///
    /// # Errors
    ///
    /// [`SecretsError::Invalid`] naming the variable when its value is unknown, or names a backend that isn't
    /// built yet (Vault arrives in phase 3). The message never repeats the value.
    pub fn from_env(env: &dyn Fn(&str) -> Option<String>) -> Result<SecretsConfig, SecretsError> {
        let storage = match var(env, STORAGE_ENV).as_deref() {
            None | Some("options") => StorageKind::Options,
            Some("memory") => StorageKind::Memory,
            Some("vault") => {
                return Err(SecretsError::Invalid(
                    "vault storage arrives in phase 3".to_owned(),
                ));
            }
            Some(_) => {
                return Err(SecretsError::Invalid(format!(
                    "{STORAGE_ENV} must be options or memory"
                )));
            }
        };
        let keyring = match var(env, KEYRING_ENV).as_deref() {
            None | Some("local") => KeyringKind::Local,
            Some("vault-transit") => {
                return Err(SecretsError::Invalid(
                    "the vault-transit keyring arrives in phase 3".to_owned(),
                ));
            }
            Some(_) => {
                return Err(SecretsError::Invalid(format!(
                    "{KEYRING_ENV} must be local"
                )));
            }
        };
        Ok(SecretsConfig { storage, keyring })
    }
}

/// The variable's value, `None` when it is unset or empty.
fn var(env: &dyn Fn(&str) -> Option<String>, name: &str) -> Option<String> {
    env(name).filter(|v| !v.is_empty())
}
