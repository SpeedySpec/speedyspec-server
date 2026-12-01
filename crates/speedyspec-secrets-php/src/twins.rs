//! The PHP twin interfaces of the storage and keyring ports, which PHP implements to replace one.
//!
//! `#[php_port]` declares each interface at the start of every request. A PHP object bound to one in the container
//! (`SpeedySpec\Container\Container::getInstance()->bind( SecretStorage::class, … )`) answers for PHP and Rust
//! callers alike, through [`crate::PhpSecretStorage`] or [`crate::PhpKeyring`]. The
//! [proposal](https://make.wordpress.org/core/2026/08/25/proposal-a-secrets-api-for-wordpress-7-2/)
//! ([Trac #66187](https://core.trac.wordpress.org/ticket/66187)) replaces its backend with a `secrets.php` drop-in;
//! SpeedySpec uses these integration points instead.
//!
//! A scope crosses as its label (`site:{network}:{blog}` or `network:{network}`). A record crosses as the bytes of
//! `SealedRecord::to_bytes()`: a storage only ever sees sealed records, never a value.

use speedyspec_php_ext::{PortError, Value, php_port};

/// The storage port's twin: where sealed records live.
///
/// - `load( string $scope, string $name ): ?string` — the record's bytes, or `null` when there is none;
/// - `store( string $scope, string $name, string $record ): void`;
/// - `store_if( string $scope, string $name, ?string $expected, string $record ): bool` — compare-and-swap:
///   `false` when the stored record is not `$expected` (`null`: no record may exist yet), writing nothing;
/// - `delete( string $scope, string $name ): bool` — `false` when there was none;
/// - `names( string $scope ): array` — every name stored in the scope.
///
/// Replaces the [proposal](https://make.wordpress.org/core/2026/08/25/proposal-a-secrets-api-for-wordpress-7-2/)
/// ([Trac #66187](https://core.trac.wordpress.org/ticket/66187))'s `secrets.php` drop-in for storage.
#[php_port(name = "SpeedySpec\\Secrets\\SecretStorage")]
pub trait SecretStorageTwin {
    fn load(&self, scope: Value, name: Value) -> Result<Value, PortError>;
    fn store(&self, scope: Value, name: Value, record: Value) -> Result<Value, PortError>;
    fn store_if(
        &self,
        scope: Value,
        name: Value,
        expected: Value,
        record: Value,
    ) -> Result<Value, PortError>;
    fn delete(&self, scope: Value, name: Value) -> Result<Value, PortError>;
    fn names(&self, scope: Value) -> Result<Value, PortError>;
}

/// The keyring port's twin: who wraps data keys.
///
/// A wrapped key crosses as `['keyring' => string, 'key_id' => string, 'bytes' => string]`.
///
/// - `id(): string`;
/// - `wrap( string $scope, string $key ): array`;
/// - `unwrap( string $scope, array $wrapped ): string` — the 32-byte data key;
/// - `rewrap( string $scope, array $wrapped ): array` — under the current master key;
/// - `fingerprint( string $scope, string $value ): string` — 16 lowercase hex characters.
///
/// A PHP keyring necessarily handles data keys (and, for `fingerprint`, the value): binding one hands PHP what the
/// built-in keyring keeps in Rust.
///
/// Replaces the [proposal](https://make.wordpress.org/core/2026/08/25/proposal-a-secrets-api-for-wordpress-7-2/)
/// ([Trac #66187](https://core.trac.wordpress.org/ticket/66187))'s `secrets.php` drop-in for key handling.
#[php_port(name = "SpeedySpec\\Secrets\\Keyring")]
pub trait KeyringTwin {
    fn id(&self) -> Result<Value, PortError>;
    fn wrap(&self, scope: Value, key: Value) -> Result<Value, PortError>;
    fn unwrap(&self, scope: Value, wrapped: Value) -> Result<Value, PortError>;
    fn rewrap(&self, scope: Value, wrapped: Value) -> Result<Value, PortError>;
    fn fingerprint(&self, scope: Value, value: Value) -> Result<Value, PortError>;
}
