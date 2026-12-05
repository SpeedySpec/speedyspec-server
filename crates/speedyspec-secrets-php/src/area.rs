//! [`SecretsArea`]: the native area, its port bindings and its PHP twins.

use std::rc::Rc;

use speedyspec_container::Container;
use speedyspec_container_php::ContainerArea;
use speedyspec_php::NativeArea;
use speedyspec_php::ext_php_rs::builders::FunctionBuilder;
use speedyspec_secrets_contracts::{Cipher, Keyring, SECRETS_STORE, SecretStorage, SecretsStore};
use speedyspec_wp_hooks::WpHookApi;

use crate::adapters::{PhpCurrentScope, PhpKeyring, PhpSecretStorage};
use crate::caps;
use crate::natives::{self, Natives};
use crate::secret_class;
use crate::store::ResolvedSecretsStore;

/// The storage port's container key, and its PHP twin interface.
pub const SECRET_STORAGE: &str = "SpeedySpec\\Secrets\\SecretStorage";
/// The keyring port's container key, and its PHP twin interface.
pub const KEYRING: &str = "SpeedySpec\\Secrets\\Keyring";

/// Writes one log line, `(event, message)`.
type Log = dyn Fn(&str, &str);

/// The native area of the Secrets API.
///
/// The functions, `Secret` and `SecretVersion` mirror the
/// [proposal](https://make.wordpress.org/core/2026/08/25/proposal-a-secrets-api-for-wordpress-7-2/)
/// ([Trac #66187](https://core.trac.wordpress.org/ticket/66187))'s `wp_set_secret()`, `wp_get_secret()`,
/// `wp_delete_secret()`, `WP_Secret` and its version constants, under SpeedySpec's names in `SpeedySpec\Secrets`.
/// The storage and keyring are resolved from the container on every call ([`SECRET_STORAGE`], [`KEYRING`]); the
/// composition root binds them with [`SecretsArea::bind_defaults`], and a PHP object implementing a twin interface
/// replaces one for a request.
pub struct SecretsArea {
    natives: Rc<Natives>,
    log: Rc<Log>,
}

/// A log line, `(event, message)`: the worker passes its own JSON log; standalone, it goes to stderr.
fn stderr_log(event: &str, message: &str) {
    eprintln!("speedyspec_wordpress: {event}: {message}");
}

impl SecretsArea {
    /// The area, firing `speedyspec_secret_changed` and filtering `map_meta_cap` through `hooks`, resolving its ports
    /// from `container`, and sealing with `cipher`. The current site comes from PHP ([`PhpCurrentScope`]).
    pub fn new(
        hooks: Rc<WpHookApi>,
        container: Rc<Container>,
        cipher: Rc<dyn Cipher>,
    ) -> SecretsArea {
        SecretsArea {
            natives: Rc::new(Natives {
                container,
                hooks,
                cipher,
                current: Rc::new(PhpCurrentScope),
            }),
            log: Rc::new(stderr_log),
        }
    }

    /// Logs through `log( $event, $message )` (the worker's JSON log line) instead of stderr.
    pub fn with_log(mut self, log: impl Fn(&str, &str) + 'static) -> SecretsArea {
        self.log = Rc::new(log);
        self
    }

    /// Binds `storage` and `keyring` under their ports, and the [`SecretsStore`] over them at [`SECRETS_STORE`], for
    /// the life of the worker.
    pub fn bind_defaults(&self, storage: Rc<dyn SecretStorage>, keyring: Rc<dyn Keyring>) {
        let container = &self.natives.container;
        container.bind_port::<dyn SecretStorage>(SECRET_STORAGE, move |_, _| Ok(storage.clone()));
        container.bind_port::<dyn Keyring>(KEYRING, move |_, _| Ok(keyring.clone()));
        let store: Rc<dyn SecretsStore> = Rc::new(self.store());
        container.bind_port::<dyn SecretsStore>(SECRETS_STORE, move |_, _| Ok(store.clone()));
    }

    /// The [`SecretsStore`] over whatever storage and keyring the container has bound at each call.
    pub fn store(&self) -> ResolvedSecretsStore {
        ResolvedSecretsStore::new(self.natives.clone())
    }

    /// `area` with the storage and keyring ports registered, so a PHP object bound to one reaches Rust callers as a
    /// [`PhpSecretStorage`] or a [`PhpKeyring`].
    pub fn ports(area: ContainerArea) -> ContainerArea {
        area.port::<dyn SecretStorage>(SECRET_STORAGE, |object| {
            Rc::new(PhpSecretStorage::new(object))
        })
        .port::<dyn Keyring>(KEYRING, |object| Rc::new(PhpKeyring::new(object)))
    }
}

impl NativeArea for SecretsArea {
    fn functions(&self) -> Vec<FunctionBuilder<'static>> {
        natives::functions(&self.natives)
    }

    fn register_classes(&self) -> Result<(), String> {
        secret_class::register_classes()
    }

    /// Adds the `map_meta_cap` filter before any PHP code of the request runs.
    fn request_start(&self) {
        if let Err(err) = caps::add_filter(&self.natives.hooks) {
            (self.log)(
                "php_worker_secrets_capabilities_failed",
                &format!("adding the secrets capabilities failed: {err}"),
            );
        }
    }
}
