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

mod envelope;
mod hooks;
mod memory;

mod api;

pub use api::{Clock, SecretsApi, SystemClock, WRITE_ATTEMPTS};
pub use hooks::SECRET_CHANGED;
pub use memory::MemorySecretStorage;
