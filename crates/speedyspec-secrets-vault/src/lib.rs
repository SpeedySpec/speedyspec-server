//! The Secrets API's Vault/OpenBao adapters: KV v2 storage and the Transit keyring.
//!
//! WordPress's
//! [Proposal: A Secrets API for WordPress 7.2](https://make.wordpress.org/core/2026/08/25/proposal-a-secrets-api-for-wordpress-7-2/)
//! ([Trac #66187](https://core.trac.wordpress.org/ticket/66187)) lets a site keep secrets in an external vault.
//! SpeedySpec does the same behind its own ports: [`speedyspec_secrets_contracts::SecretStorage`] and
//! [`speedyspec_secrets_contracts::Keyring`]. Either adapter works with the other backends: Vault KV storage under
//! the local keyring, or the options storage under Transit.
//!
//! ## Patterns
//!
//! - **Ports and adapters:** the KV storage and the Transit keyring are adapters for the contracts' ports; the
//!   Service Layer (`speedyspec-secrets`) never learns about Vault.
//! - **Gateway:** the Vault client wraps Vault's HTTP API: the address, the namespace header, the token, login and
//!   error mapping. The adapters only build paths and bodies.
//! - **Strategy:** the transport (real HTTP, or a fake in tests) and the authentication (token, AppRole,
//!   Kubernetes).
//! - **Optimistic offline lock:** `store_if` uses KV v2's check-and-set version, so replicas never coordinate.
//!
//! Everything is configured from the environment ([`config::VaultConfig::from_env`]). Every failure to reach or
//! authenticate to Vault is [`speedyspec_secrets_contracts::SecretsError::Unavailable`]; nothing falls back to
//! another backend.

pub mod client;
pub mod config;
pub mod kv;
#[cfg(feature = "testing")]
pub mod testing;
pub mod transit;
pub mod transport;
