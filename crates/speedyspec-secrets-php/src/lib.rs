//! The Secrets API in PHP: the `SpeedySpec\Secrets` functions, the `Secret` and `SecretVersion` classes, the
//! capabilities that gate writes, and the `#[php_port]` twins of the storage and keyring ports.
//!
//! It follows WordPress's
//! [Proposal: A Secrets API for WordPress 7.2](https://make.wordpress.org/core/2026/08/25/proposal-a-secrets-api-for-wordpress-7-2/)
//! ([Trac #66187](https://core.trac.wordpress.org/ticket/66187)): `set_secret()`, `get_secret()`, `delete_secret()`
//! and their network variants, a `Secret` value that never prints its plaintext, CURRENT and PREVIOUS versions, and
//! moving an option into a secret. It differs in that:
//!
//! - **The names are SpeedySpec's.** WordPress has not shipped the API, so PHP sees `SpeedySpec\Secrets\set_secret()`
//!   and `SpeedySpec\Secrets\Secret`, never `wp_set_secret()` or `WP_Secret`.
//! - **Capabilities gate writes only.** `speedyspec_manage_secrets` and `speedyspec_manage_network_secrets` are
//!   checked by the write functions; reads are open, as `get_option()` is, so cron and anonymous requests can read
//!   their credentials.
//! - **The storage and keyring are container ports,** rebindable from PHP through `SpeedySpec\Secrets\SecretStorage`
//!   and `SpeedySpec\Secrets\Keyring`, where the proposal has a `secrets.php` drop-in.
//! - **A `Secret` holds no plaintext in PHP.** It is a native object whose value is Rust memory, zeroized when the
//!   object is freed; only `reveal()` copies it into PHP. The value parameters are `#[\SensitiveParameter]`.
//!
//! ## Patterns
//!
//! - **Command handlers:** one native function per operation (set, get, delete, import, and the network variants),
//!   each over the Service Layer ([`speedyspec_secrets::SecretsApi`]). Everything PHP sees is native: there is no
//!   embedded PHP.
//! - **Adapter (Hexagonal):** [`PhpSecretStorage`] and [`PhpKeyring`] put a PHP object behind the storage and keyring
//!   ports; [`PhpCurrentScope`] answers the current site from PHP; [`Unavailable`] is the fail-closed stand-in when a
//!   backend can't be built.
//! - **Value Object:** `Secret` ([`PhpSecret`]), whose plaintext stays in Rust.
//! - **Observer:** the `map_meta_cap` filter that grants the two capabilities.

mod adapters;
mod area;
mod caps;
mod natives;
mod secret_class;
mod store;
mod twins;

pub use adapters::{PhpCurrentScope, PhpKeyring, PhpSecretStorage, Unavailable};
pub use area::{KEYRING, SECRET_STORAGE, SecretsArea};
pub use caps::{MANAGE_NETWORK_SECRETS, MANAGE_SECRETS};
pub use secret_class::{PhpSecret, PhpSecretVersion};
pub use store::ResolvedSecretsStore;
pub use twins::{KeyringTwin, SecretStorageTwin};
