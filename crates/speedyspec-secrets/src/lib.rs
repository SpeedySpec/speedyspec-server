//! The Secrets API's Service Layer: set, get, delete and rotate named secrets, sealed at rest.
//!
//! It follows WordPress's
//! [Proposal: A Secrets API for WordPress 7.2](https://make.wordpress.org/core/2026/08/25/proposal-a-secrets-api-for-wordpress-7-2/)
//! ([Trac #66187](https://core.trac.wordpress.org/ticket/66187)): named secrets in a site or network scope, a
//! CURRENT and a PREVIOUS version for rotation, and a change action that carries fingerprints, never values. It
//! differs in that storage only ever holds sealed records (envelope encryption, always on), the master key is
//! dedicated to secrets, and every name is SpeedySpec's (`speedyspec_secret_changed`), since WordPress has not
//! shipped the API.
//!
//! ## Patterns
//!
//! - **Service Layer:** [`SecretsApi`] holds the command handlers (set, delete, retire, rotate) and the queries
//!   (get, names) behind one entry point.
//! - **Repository:** [`SecretStorage`](speedyspec_secrets_contracts::SecretStorage) stores the
//!   [`SealedRecord`](speedyspec_secrets_contracts::SealedRecord) aggregate; [`MemorySecretStorage`] is the memory
//!   adapter. Every read-modify-write goes through its compare-and-swap, `store_if`, and retries a bounded number
//!   of times, so replicas never coordinate.
//! - **Strategy:** the [`Cipher`](speedyspec_secrets_contracts::Cipher) and
//!   [`Keyring`](speedyspec_secrets_contracts::Keyring) ports, chosen at construction.
//! - **Observer:** the [`SECRET_CHANGED`] action, `speedyspec_secret_changed`.
//! - **Strategy (keyring):** [`LocalKeyring`] wraps data keys under a dedicated master key, which
//!   [`MasterKeySource`] reads from the environment or its own key file, or generates; it never comes from salts or
//!   `wp-config.php`. [`SecretsConfig`] reads every other setting from the environment.
//!
//! ## Hosts
//!
//! The key file (`{site_dir}/secrets/master.key`) needs a unix host and a filesystem with hard links; elsewhere
//! (Windows, SMB/CIFS, Azure Files) the key must come from `SPEEDYSPEC_SECRETS_KEY`. See [`MasterKeySource`].

mod envelope;
mod hooks;
mod memory;

mod api;
mod config;
mod current;
mod key_source;
mod keyring_local;
mod store;

pub use api::{Clock, SecretsApi, SystemClock, WRITE_ATTEMPTS};
pub use config::{
    KEY_GENERATE_ENV, KEYRING_ENV, KeyGeneration, KeyringKind, STORAGE_ENV, SecretsConfig,
    StorageKind,
};
pub use current::CurrentScope;
pub use hooks::SECRET_CHANGED;
pub use key_source::{KEY_ENV, KEY_PREVIOUS_ENV, MasterKeySource, ResolvedKeys};
pub use keyring_local::{LOCAL_KEYRING_ID, LocalKeyring};
pub use memory::MemorySecretStorage;
