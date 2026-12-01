//! [`SecretsArea`]: the native area, its port bindings and its PHP twins.

use std::rc::Rc;

use speedyspec_container::Container;
use speedyspec_container_php::ContainerArea;
use speedyspec_php::NativeArea;
use speedyspec_php::ext_php_rs::builders::FunctionBuilder;
use speedyspec_secrets_contracts::{Cipher, Keyring, SecretStorage};
use speedyspec_wp_hooks::WpHookApi;

use crate::adapters::{PhpCurrentScope, PhpKeyring, PhpSecretStorage};
use crate::caps;
use crate::natives::{self, Natives};
use crate::secret_class::SecretTable;

/// The storage port's container key, and its PHP twin interface.
pub const SECRET_STORAGE: &str = "SpeedySpec\\Secrets\\SecretStorage";
/// The keyring port's container key, and its PHP twin interface.
pub const KEYRING: &str = "SpeedySpec\\Secrets\\Keyring";

const FACADE: &str = include_str!("secrets.php");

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
                secrets: SecretTable::default(),
            }),
        }
    }

    /// Binds `storage` and `keyring` under their ports, for the life of the worker.
    pub fn bind_defaults(&self, storage: Rc<dyn SecretStorage>, keyring: Rc<dyn Keyring>) {
        let container = &self.natives.container;
        container.bind_port::<dyn SecretStorage>(SECRET_STORAGE, move |_, _| Ok(storage.clone()));
        container.bind_port::<dyn Keyring>(KEYRING, move |_, _| Ok(keyring.clone()));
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

    fn request_start(&self) {
        if let Err(err) = speedyspec_php::eval("speedyspec://secrets", FACADE) {
            eprintln!("speedyspec_wordpress: installing the Secrets API failed: {err}");
        }
        if let Err(err) = caps::add_filter(&self.natives.hooks) {
            eprintln!("speedyspec_wordpress: adding the secrets capabilities failed: {err}");
        }
    }

    fn request_end(&self) {
        self.natives.secrets.clear();
    }
}
