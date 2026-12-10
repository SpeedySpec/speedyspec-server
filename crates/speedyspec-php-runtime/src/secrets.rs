//! The Secrets API's composition root: the storage and keyring the environment chooses, bound under their ports.
//!
//! Everything comes from the environment ([`SecretsConfig::from_env`], [`MasterKeySource`]), never `wp-config.php`
//! or the runtime config file, so replicas given the same environment never coordinate. A backend that can't be built
//! (the options storage without a database, no master key and no site directory) is bound as [`Unavailable`]: every
//! call fails as `secrets_unavailable`, and nothing falls back. A configuration that is wrong refuses the boot.

use std::path::{Path, PathBuf};
use std::rc::Rc;

use speedyspec_container::Container;
use speedyspec_secrets::{
    KEY_ENV, KeyringKind, LocalKeyring, MasterKeySource, MemorySecretStorage, SecretsApi,
    SecretsConfig, StorageKind, SystemClock,
};
use speedyspec_secrets_contracts::{Keyring, SecretStorage, SecretsError};
use speedyspec_secrets_options::{NetworkOptionCache, OptionNames, OptionsSecretStorage};
use speedyspec_secrets_php::{KEYRING, PhpCurrentScope, SECRET_STORAGE, SecretsArea, Unavailable};
use speedyspec_secrets_sodium::SodiumCipher;
use speedyspec_secrets_vault::client::VaultClient;
use speedyspec_secrets_vault::config::VaultConfig;
use speedyspec_secrets_vault::kv::VaultKvStorage;
use speedyspec_secrets_vault::transit::TransitKeyring;
use speedyspec_secrets_vault::transport::UreqTransport;
use speedyspec_wp_hooks::WpHookApi;
use speedyspec_wp_options::{NetworkOptionsApi, OptionRepository, SitemetaRepository};
use speedyspec_wp_options_contracts::OptionsError;

use crate::database::WorkerDatabase;

/// The Secrets area, and what the boot log reports.
pub struct SecretsBoot {
    pub area: SecretsArea,
    /// The key file written because no master key existed.
    pub generated: Option<PathBuf>,
    /// Why the storage or keyring is unavailable.
    pub unavailable: Vec<String>,
    /// The Secrets API's Service Layer over the storage and keyring bound when it is called (a PHP object bound for
    /// the request answers for it), for the admin area's connection secrets.
    pub api: crate::members_secrets::SecretsApiSource,
}

/// [`OptionNames`] over the option and `wp_sitemeta` repositories (their prefix listings).
struct RepositoryOptionNames {
    options: Rc<dyn OptionRepository>,
    sitemeta: Rc<dyn SitemetaRepository>,
}

impl OptionNames for RepositoryOptionNames {
    fn site_option_names(&self, prefix: &str) -> Result<Vec<String>, OptionsError> {
        self.options.names_with_prefix(prefix)
    }

    fn network_option_names(
        &self,
        network: u64,
        prefix: &str,
    ) -> Result<Vec<String>, OptionsError> {
        let network = i64::try_from(network)
            .map_err(|_| OptionsError::Db("a network id is at most i64::MAX".into()))?;
        self.sitemeta
            .keys_with_prefix(network, prefix)
            .map_err(|e| OptionsError::Db(e.to_string()))
    }
}

/// [`NetworkOptionCache`] over [`NetworkOptionsApi::forget_cached_network`].
struct ForgetCachedNetwork(Rc<NetworkOptionsApi>);

impl NetworkOptionCache for ForgetCachedNetwork {
    fn forget(&self, network: u64, name: &str) -> Result<(), SecretsError> {
        self.0
            .forget_cached_network(network, name)
            .map_err(|e| SecretsError::Storage(e.to_string()))
    }
}

/// The Vault client and its settings, shared by the KV storage and the Transit keyring when both are chosen.
struct Vault {
    client: Rc<VaultClient>,
    config: VaultConfig,
}

impl Vault {
    /// Reads the Vault settings and builds the client. It never contacts Vault: the first secrets call logs in, so
    /// a worker boots while Vault is down and its calls fail as `secrets_unavailable` until Vault answers.
    fn from_env(env: &dyn Fn(&str) -> Option<String>) -> Result<Vault, String> {
        let config = VaultConfig::from_env(env).map_err(|e| e.to_string())?;
        let transport = UreqTransport::new(&config).map_err(|e| e.to_string())?;
        Ok(Vault {
            client: Rc::new(VaultClient::new(&config, Rc::new(transport))),
            config,
        })
    }
}

/// The sealed records' storage `kind` names.
fn storage(
    kind: StorageKind,
    database: Option<&WorkerDatabase>,
    vault: Option<&Vault>,
) -> Result<Rc<dyn SecretStorage>, String> {
    match kind {
        StorageKind::Options => {
            let Some(db) = database else {
                return Err("the options storage needs the database (DB_NAME)".into());
            };
            Ok(Rc::new(OptionsSecretStorage::new(
                db.options.clone(),
                db.network_options.clone(),
                Rc::new(ForgetCachedNetwork(db.network_options.clone())),
                Rc::new(RepositoryOptionNames {
                    options: db.options.deps().repository.clone(),
                    sitemeta: db.sitemeta.clone(),
                }),
                Rc::new(PhpCurrentScope),
            )))
        }
        StorageKind::Memory => Ok(Rc::new(MemorySecretStorage::new())),
        StorageKind::Vault => match vault {
            Some(v) => Ok(Rc::new(VaultKvStorage::new(
                v.client.clone(),
                &v.config.kv_mount,
                &v.config.kv_prefix,
            ))),
            None => Err("the vault storage needs the Vault settings".into()),
        },
        _ => Err("the configured storage is not built into this runtime".into()),
    }
}

/// The Secrets API over the storage and keyring `container` binds when it is called, as the area's functions build
/// it. An unbound port is [`SecretsError::Unavailable`], with a fixed message.
fn secrets_api(
    container: Rc<Container>,
    cipher: Rc<SodiumCipher>,
    hooks: Rc<WpHookApi>,
) -> crate::members_secrets::SecretsApiSource {
    Rc::new(move || {
        let unbound = |_| SecretsError::Unavailable("no secrets backend is bound".into());
        let storage = container
            .make_port::<dyn SecretStorage>(SECRET_STORAGE)
            .map_err(unbound)?;
        let keyring = container
            .make_port::<dyn Keyring>(KEYRING)
            .map_err(unbound)?;
        Ok(SecretsApi::new(
            storage,
            keyring,
            cipher.clone(),
            hooks.clone(),
            Rc::new(SystemClock),
        ))
    })
}

/// Builds the Secrets area and binds its ports.
///
/// # Errors
///
/// A message naming the variable or path when the configuration or the master key is invalid; it never carries a
/// key or a variable's value.
pub fn secrets_area(
    env: &dyn Fn(&str) -> Option<String>,
    site_dir: Option<&Path>,
    hooks: Rc<WpHookApi>,
    container: Rc<Container>,
    database: Option<&WorkerDatabase>,
) -> Result<SecretsBoot, String> {
    let config = SecretsConfig::from_env(env).map_err(|e| e.to_string())?;
    // A Vault setting that is missing or wrong refuses the boot, naming the variable.
    let vault =
        if config.storage == StorageKind::Vault || config.keyring == KeyringKind::VaultTransit {
            Some(Vault::from_env(env)?)
        } else {
            None
        };
    let cipher = Rc::new(SodiumCipher::new());
    let mut unavailable = Vec::new();
    let mut generated = None;
    let keyring: Rc<dyn Keyring> = match config.keyring {
        KeyringKind::Local => {
            let has_key = env(KEY_ENV).is_some_and(|v| !v.is_empty());
            match site_dir {
                None if !has_key => {
                    let why = format!(
                        "no master key: set {KEY_ENV}, or give the app a site directory for its key file"
                    );
                    unavailable.push(why.clone());
                    Rc::new(Unavailable::new(why))
                }
                // With the key in the environment the key file is never read. With
                // `SPEEDYSPEC_SECRETS_KEY_GENERATE=never` (a connected installation's workers, ruling P47) no key
                // file is created: without a key the keyring is unavailable.
                dir => match MasterKeySource::new(cipher.clone())
                    .with_generation(config.generate)
                    .resolve(env, dir.unwrap_or(Path::new("")))
                {
                    Ok(keys) => {
                        generated = keys.generated.clone();
                        Rc::new(LocalKeyring::new(keys, cipher.clone(), cipher.clone()))
                    }
                    Err(SecretsError::Unavailable(why)) => {
                        unavailable.push(why.clone());
                        Rc::new(Unavailable::new(why))
                    }
                    Err(e) => return Err(e.to_string()),
                },
            }
        }
        // The master key never leaves Vault, so no key file is read or generated.
        KeyringKind::VaultTransit => match &vault {
            Some(v) => Rc::new(TransitKeyring::new(
                v.client.clone(),
                &v.config.transit_mount,
                &v.config.transit_key,
            )),
            None => return Err("the vault-transit keyring needs the Vault settings".into()),
        },
        _ => return Err("the configured keyring is not built into this runtime".into()),
    };
    let storage = storage(config.storage, database, vault.as_ref()).unwrap_or_else(|why| {
        unavailable.push(why.clone());
        Rc::new(Unavailable::new(why))
    });
    let api = secrets_api(container.clone(), cipher.clone(), hooks.clone());
    let area = SecretsArea::new(hooks, container, cipher);
    area.bind_defaults(storage, keyring);
    Ok(SecretsBoot {
        area,
        generated,
        unavailable,
        api,
    })
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;
    use std::rc::Rc;

    use speedyspec_container::Container;
    use speedyspec_secrets_contracts::{Keyring, Scope, SecretName, SecretStorage, SecretsError};
    use speedyspec_secrets_php::{KEYRING, SECRET_STORAGE};
    use speedyspec_wp_hooks_memory::MemoryHookStore;
    use speedyspec_wp_hooks_php::WpHooksArea;

    use super::secrets_area;

    fn env(pairs: &[(&str, &str)]) -> impl Fn(&str) -> Option<String> {
        let map: HashMap<String, String> = pairs
            .iter()
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .collect();
        move |key| map.get(key).cloned()
    }

    const KEY: &str = "AAECAwQFBgcICQoLDA0ODxAREhMUFRYXGBkaGxwdHh8=";

    #[test]
    fn ports_are_bound_and_memory_storage_round_trips() {
        let container = Rc::new(Container::new());
        let hooks = WpHooksArea::new(container.clone(), Rc::new(MemoryHookStore::new()));
        let boot = secrets_area(
            &env(&[
                ("SPEEDYSPEC_SECRETS_STORAGE", "memory"),
                ("SPEEDYSPEC_SECRETS_KEY", KEY),
            ]),
            None,
            hooks.api(),
            container.clone(),
            None,
        )
        .unwrap();
        assert!(boot.generated.is_none() && boot.unavailable.is_empty());
        let storage = container
            .make_port::<dyn SecretStorage>(SECRET_STORAGE)
            .unwrap();
        let scope = Scope::Site {
            network: 1,
            blog: 1,
        };
        assert!(
            storage
                .load(&scope, &SecretName::new("a").unwrap())
                .unwrap()
                .is_none()
        );
        let keyring = container.make_port::<dyn Keyring>(KEYRING).unwrap();
        assert_eq!(keyring.id(), "local");
    }

    #[test]
    fn options_storage_without_a_database_is_unavailable() {
        let container = Rc::new(Container::new());
        let hooks = WpHooksArea::new(container.clone(), Rc::new(MemoryHookStore::new()));
        let boot = secrets_area(
            &env(&[("SPEEDYSPEC_SECRETS_KEY", KEY)]),
            None,
            hooks.api(),
            container.clone(),
            None,
        )
        .unwrap();
        assert_eq!(boot.unavailable.len(), 1);
        let storage = container
            .make_port::<dyn SecretStorage>(SECRET_STORAGE)
            .unwrap();
        let scope = Scope::Network { network: 1 };
        assert!(matches!(
            storage.names(&scope),
            Err(SecretsError::Unavailable(_))
        ));
    }

    #[test]
    fn no_key_and_no_site_dir_is_unavailable() {
        let container = Rc::new(Container::new());
        let hooks = WpHooksArea::new(container.clone(), Rc::new(MemoryHookStore::new()));
        let boot = secrets_area(
            &env(&[("SPEEDYSPEC_SECRETS_STORAGE", "memory")]),
            None,
            hooks.api(),
            container.clone(),
            None,
        )
        .unwrap();
        assert!(boot.unavailable[0].contains("SPEEDYSPEC_SECRETS_KEY"));
        let keyring = container.make_port::<dyn Keyring>(KEYRING).unwrap();
        assert!(matches!(
            keyring.fingerprint(&Scope::Network { network: 1 }, b"x"),
            Err(SecretsError::Unavailable(_))
        ));
    }

    #[test]
    fn key_is_generated_in_the_site_dir() {
        let site = tempfile::tempdir().unwrap();
        let container = Rc::new(Container::new());
        let hooks = WpHooksArea::new(container.clone(), Rc::new(MemoryHookStore::new()));
        let boot = secrets_area(
            &env(&[("SPEEDYSPEC_SECRETS_STORAGE", "memory")]),
            Some(site.path()),
            hooks.api(),
            container,
            None,
        )
        .unwrap();
        assert_eq!(
            boot.generated.as_deref(),
            Some(site.path().join("secrets/master.key").as_path())
        );
    }

    /// A member worker's environment (`member_spec`): no key in the environment, a site directory, and
    /// `SPEEDYSPEC_SECRETS_KEY_GENERATE=never` (ruling P47).
    const NEVER: (&str, &str) = ("SPEEDYSPEC_SECRETS_KEY_GENERATE", "never");

    #[test]
    fn never_without_a_key_creates_no_file_and_is_unavailable() {
        let site = tempfile::tempdir().unwrap();
        let container = Rc::new(Container::new());
        let hooks = WpHooksArea::new(container.clone(), Rc::new(MemoryHookStore::new()));
        let boot = secrets_area(
            &env(&[("SPEEDYSPEC_SECRETS_STORAGE", "memory"), NEVER]),
            Some(site.path()),
            hooks.api(),
            container.clone(),
            None,
        )
        .unwrap();
        assert!(boot.generated.is_none(), "{:?}", boot.generated);
        assert!(
            !site.path().join("secrets").exists(),
            "no key directory or file is created"
        );
        assert_eq!(boot.unavailable.len(), 1, "{:?}", boot.unavailable);
        assert!(boot.unavailable[0].contains("SPEEDYSPEC_SECRETS_KEY"));
        let keyring = container.make_port::<dyn Keyring>(KEYRING).unwrap();
        assert!(matches!(
            keyring.fingerprint(&Scope::Network { network: 1 }, b"x"),
            Err(SecretsError::Unavailable(_))
        ));
    }

    #[test]
    fn never_uses_an_existing_key_file() {
        use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt};
        let site = tempfile::tempdir().unwrap();
        std::fs::DirBuilder::new()
            .mode(0o700)
            .create(site.path().join("secrets"))
            .unwrap();
        let mut file = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(site.path().join("secrets/master.key"))
            .unwrap();
        std::io::Write::write_all(&mut file, format!("{KEY}\n").as_bytes()).unwrap();
        let container = Rc::new(Container::new());
        let hooks = WpHooksArea::new(container.clone(), Rc::new(MemoryHookStore::new()));
        let boot = secrets_area(
            &env(&[("SPEEDYSPEC_SECRETS_STORAGE", "memory"), NEVER]),
            Some(site.path()),
            hooks.api(),
            container.clone(),
            None,
        )
        .unwrap();
        assert!(boot.generated.is_none() && boot.unavailable.is_empty());
        let keyring = container.make_port::<dyn Keyring>(KEYRING).unwrap();
        assert!(
            keyring
                .fingerprint(&Scope::Network { network: 1 }, b"x")
                .is_ok()
        );
    }

    #[test]
    fn never_uses_the_key_in_the_environment() {
        let site = tempfile::tempdir().unwrap();
        let container = Rc::new(Container::new());
        let hooks = WpHooksArea::new(container.clone(), Rc::new(MemoryHookStore::new()));
        let boot = secrets_area(
            &env(&[
                ("SPEEDYSPEC_SECRETS_STORAGE", "memory"),
                ("SPEEDYSPEC_SECRETS_KEY", KEY),
                NEVER,
            ]),
            Some(site.path()),
            hooks.api(),
            container,
            None,
        )
        .unwrap();
        assert!(boot.generated.is_none() && boot.unavailable.is_empty());
        assert!(!site.path().join("secrets").exists());
    }

    #[test]
    fn bad_configuration_refuses_the_boot_without_echoing_it() {
        let container = Rc::new(Container::new());
        let hooks = WpHooksArea::new(container.clone(), Rc::new(MemoryHookStore::new()));
        let bad = |pairs: &[(&str, &str)]| {
            secrets_area(&env(pairs), None, hooks.api(), container.clone(), None)
                .err()
                .unwrap()
        };
        let storage = bad(&[("SPEEDYSPEC_SECRETS_STORAGE", "floppy-disk")]);
        assert!(storage.contains("SPEEDYSPEC_SECRETS_STORAGE") && !storage.contains("floppy"));
        let key = bad(&[("SPEEDYSPEC_SECRETS_KEY", "not-a-key-at-all")]);
        assert!(key.contains("SPEEDYSPEC_SECRETS_KEY") && !key.contains("not-a-key"));
    }
}
