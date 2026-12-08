//! The options storage through the real options API: the storage conformance suite on SQLite, MySQL and PostgreSQL,
//! the rows' autoload, and no plaintext in a row or in a persistent (Valkey) object cache.
//!
//! MySQL runs when `SPEEDYSPEC_TEST_MYSQL_URL` is set, PostgreSQL when `SPEEDYSPEC_TEST_POSTGRES_URL` is, and the
//! object cache test when `SPEEDYSPEC_TEST_VALKEY_URL` (`valkey://host:port`) is; otherwise each says it skipped.

use std::collections::BTreeMap;
use std::rc::Rc;
use std::sync::Mutex;
use std::time::Duration;

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use speedyspec_cache::CachingStore;
use speedyspec_cache_kv::KvCache;
use speedyspec_data::{EngineConfig, EngineFactory};
use speedyspec_data_mysql::MySqlEngineFactory;
use speedyspec_data_postgres::PostgresEngineFactory;
use speedyspec_data_query::EngineRegistry;
use speedyspec_data_sqlite::SqliteEngineFactory;
use speedyspec_data_valkey::{ValkeyStore, driver_url};
use speedyspec_secrets::{CurrentScope, LocalKeyring, ResolvedKeys, SecretsApi, SystemClock};
use speedyspec_secrets_contracts::conformance::storage_suite;
use speedyspec_secrets_contracts::{
    DataKey, Scope, SealedRecord, SealedSecret, SecretName, SecretStorage, SecretVersion,
    SecretsError, SecretsStore, WrappedKey, Zeroizing,
};
use speedyspec_secrets_options::{
    NETWORK_PREFIX, NetworkOptionCache, OptionNames, OptionsSecretStorage, SITE_PREFIX,
};
use speedyspec_secrets_sodium::SodiumCipher;
use speedyspec_wp_db::{MemoryWpdbHost, MemoryWpdbState, NativeWpdb, WpDbConfig, WpDbParts};
use speedyspec_wp_hooks::{IgnoreDeprecations, WpHookApi};
use speedyspec_wp_hooks_contracts::{Callback, HookName, HookValue};
use speedyspec_wp_hooks_memory::MemoryHookStore;
use speedyspec_wp_object_cache::{CurrentObjectCache, ObjectCachePorts};
use speedyspec_wp_object_cache_contracts::ObjectCache;
use speedyspec_wp_options::{
    Autoload, FixedProtectedOptions, HookSanitizing, InstallingFlag, NetworkMeta,
    NetworkOptionsApi, NetworkPorts, OptionName, OptionRepository, OptionsApi, OptionsDeps,
    OptionsError, SerializedValue, SiteConfiguration, SitemetaRepository,
};
use speedyspec_wp_options_sql::{SqlOptionRepository, SqlSitemetaRepository};

/// MySQL and PostgreSQL tests share tables (or a schema): one at a time.
static TABLES: Mutex<()> = Mutex::new(());

/// Every table these tests make starts with this.
const BASE: &str = "ssecopt_";

/// The PostgreSQL schema these tests own, dropped and made afresh for each store.
const PG_SCHEMA: &str = "t_secrets_options";

const SITE: Scope = Scope::Site {
    network: 1,
    blog: 1,
};

/// The secret every no-plaintext check looks for.
const PLAINTEXT: &[u8] = b"correct-horse-battery-staple-4471";

#[derive(Clone, Copy)]
enum Engine {
    MySql,
    Sqlite,
    Postgres,
}

fn options_schema(table: &str) -> String {
    format!(
        "CREATE TABLE {table} (option_id bigint(20) unsigned NOT NULL auto_increment, \
         option_name varchar(191) NOT NULL default '', option_value longtext NOT NULL, \
         autoload varchar(20) NOT NULL default 'yes', PRIMARY KEY (option_id), UNIQUE KEY option_name (option_name), \
         KEY autoload (autoload)) DEFAULT CHARSET=utf8mb4 COLLATE=utf8mb4_unicode_520_ci"
    )
}

fn sitemeta_schema(table: &str) -> String {
    format!(
        "CREATE TABLE {table} (meta_id bigint(20) unsigned NOT NULL auto_increment, \
         site_id bigint(20) unsigned NOT NULL default '0', meta_key varchar(255) default NULL, meta_value longtext, \
         PRIMARY KEY (meta_id), KEY meta_key (meta_key(191)), KEY site_id (site_id)) \
         DEFAULT CHARSET=utf8mb4 COLLATE=utf8mb4_unicode_520_ci"
    )
}

/// The engine's registry, or `None` when its test URL is not set.
fn registry(engine: Engine) -> Option<EngineRegistry> {
    let (factory, url, options): (Rc<dyn EngineFactory>, String, BTreeMap<String, String>) =
        match engine {
            Engine::MySql => (
                Rc::new(MySqlEngineFactory),
                std::env::var("SPEEDYSPEC_TEST_MYSQL_URL").ok()?,
                BTreeMap::new(),
            ),
            Engine::Sqlite => (
                Rc::new(SqliteEngineFactory),
                "sqlite://:memory:".into(),
                BTreeMap::from([("database".into(), "speedyspec_test".into())]),
            ),
            Engine::Postgres => {
                let url = std::env::var("SPEEDYSPEC_TEST_POSTGRES_URL").ok()?;
                let mut admin =
                    postgres::Client::connect(&url, postgres::NoTls).expect("PostgreSQL is up");
                admin
                    .batch_execute(&format!(
                        "DROP SCHEMA IF EXISTS {PG_SCHEMA} CASCADE; CREATE SCHEMA {PG_SCHEMA}"
                    ))
                    .unwrap();
                (
                    Rc::new(PostgresEngineFactory),
                    url,
                    BTreeMap::from([("schema".into(), PG_SCHEMA.into())]),
                )
            }
        };
    let registry = EngineRegistry::new();
    registry.register_factory(factory);
    registry
        .configure(EngineConfig {
            name: "default".into(),
            url,
            options,
        })
        .unwrap();
    Some(registry)
}

/// A `wpdb` over the registry's connection with the table prefix `prefix`.
fn wpdb(registry: &EngineRegistry, prefix: &str) -> Rc<NativeWpdb> {
    let hooks = Rc::new(WpHookApi::new(
        Rc::new(MemoryHookStore::new()),
        Rc::new(IgnoreDeprecations),
    ));
    let db = Rc::new(NativeWpdb::new(WpDbParts {
        store: registry.sql("default").unwrap(),
        hooks,
        state: Rc::new(MemoryWpdbState::new()),
        host: Rc::new(MemoryWpdbHost::new()),
        config: WpDbConfig {
            user: String::new(),
            password: String::new(),
            name: "speedyspec_test".into(),
            host: "localhost".into(),
            charset: Some("utf8mb4".into()),
            collate: None,
            table_prefix: prefix.into(),
        },
    }));
    db.db_connect(true).unwrap();
    db.set_prefix(prefix, true).unwrap();
    db
}

/// Drops and makes `table` with `schema`.
fn fresh_table(db: &NativeWpdb, table: &str, schema: String) {
    db.query(&format!("DROP TABLE IF EXISTS {table}")).unwrap();
    db.query(&schema).unwrap();
}

/// The composition root's binding of [`OptionNames`] to the repositories' prefix listings.
struct RepositoryNames {
    options: Rc<dyn OptionRepository>,
    sitemeta: Rc<dyn SitemetaRepository>,
}

impl OptionNames for RepositoryNames {
    fn site_option_names(&self, prefix: &str) -> Result<Vec<String>, OptionsError> {
        self.options.names_with_prefix(prefix)
    }

    fn network_option_names(
        &self,
        network: u64,
        prefix: &str,
    ) -> Result<Vec<String>, OptionsError> {
        self.sitemeta
            .keys_with_prefix(network as i64, prefix)
            .map_err(|e| OptionsError::Db(e.to_string()))
    }
}

/// A request that is serving one site, as `switch_to_blog()` leaves it, on a multisite or not.
struct Serving(u64, u64, bool);

impl CurrentScope for Serving {
    fn current(&self) -> Result<(u64, u64), SecretsError> {
        Ok((self.0, self.1))
    }

    fn is_multisite(&self) -> Result<bool, SecretsError> {
        Ok(self.2)
    }
}

/// The composition root's binding of [`NetworkOptionCache`] to the options API's network cache eviction.
struct NetworkCache(Rc<NetworkOptionsApi>);

impl NetworkOptionCache for NetworkCache {
    fn forget(&self, network: u64, name: &str) -> Result<(), SecretsError> {
        self.0
            .forget_cached_network(network, name)
            .map_err(|e| SecretsError::Storage(e.to_string()))
    }
}

/// The network options every site's storage shares: `{BASE}sitemeta`, multisite.
struct Networks {
    api: Rc<NetworkOptionsApi>,
    sitemeta: Rc<SqlSitemetaRepository>,
}

/// One site's options stack and its storage.
struct Site {
    api: Rc<OptionsApi>,
    network_api: Rc<NetworkOptionsApi>,
    repo: Rc<SqlOptionRepository>,
    cache: Rc<CurrentObjectCache>,
    hooks: Rc<WpHookApi>,
    storage: Rc<OptionsSecretStorage>,
}

/// The site `(network, blog)`'s options in `{BASE}{network}_{blog}_options`, over `cache` (a fresh in-memory one
/// when `None`), with `networks`' network options (made over this site's options when `None`).
fn site(
    registry: &EngineRegistry,
    at: (u64, u64),
    networks: Option<&Networks>,
    persistent: Option<Rc<dyn CachingStore>>,
) -> (Site, Option<Networks>) {
    site_on(registry, at, networks, persistent, true, true)
}

/// [`site`], on a multisite or a single site, over fresh tables or (`fresh` false) the ones already there: a second
/// connection to the same site.
fn site_on(
    registry: &EngineRegistry,
    (network, blog): (u64, u64),
    networks: Option<&Networks>,
    persistent: Option<Rc<dyn CachingStore>>,
    multisite: bool,
    fresh: bool,
) -> (Site, Option<Networks>) {
    let prefix = format!("{BASE}{network}_{blog}_");
    let db = wpdb(registry, &prefix);
    if fresh {
        fresh_table(
            &db,
            &format!("{prefix}options"),
            options_schema(&format!("{prefix}options")),
        );
    }
    let hooks = Rc::new(WpHookApi::new(
        Rc::new(MemoryHookStore::new()),
        Rc::new(IgnoreDeprecations),
    ));
    let cache = Rc::new(CurrentObjectCache::new(
        ObjectCachePorts::rust(),
        persistent,
    ));
    let repo = Rc::new(SqlOptionRepository::new(db, "default".into()));
    // An installed site always has autoloaded options; with none, `wp_load_alloptions()` loads every row.
    if fresh {
        repo.add(&speedyspec_wp_options::Option {
            name: option("siteurl"),
            value: SerializedValue::new(b"https://example.test".to_vec()),
            autoload: Autoload::On,
        })
        .unwrap();
    }
    let api = Rc::new(OptionsApi::new(OptionsDeps::rust(
        hooks.clone(),
        cache.clone(),
        repo.clone(),
    )));
    let made = networks.is_none().then(|| {
        let meta_db = wpdb(registry, BASE);
        fresh_table(
            &meta_db,
            &format!("{BASE}sitemeta"),
            sitemeta_schema(&format!("{BASE}sitemeta")),
        );
        let sitemeta = Rc::new(SqlSitemetaRepository::new(meta_db));
        let configuration = Rc::new(SiteConfiguration {
            multisite,
            blog_id: blog,
            network_id: network,
        });
        let api = Rc::new(NetworkOptionsApi::new(
            api.clone(),
            sitemeta.clone(),
            cache.clone(),
            hooks.clone(),
            NetworkPorts {
                multisite: configuration,
                installing: Rc::new(InstallingFlag::new()),
                sanitizing: Rc::new(HookSanitizing::new(hooks.clone())),
                protected: Rc::new(FixedProtectedOptions),
            },
        ));
        Networks { api, sitemeta }
    });
    let networks = networks.or(made.as_ref()).unwrap();
    let network_api = networks.api.clone();
    let storage = Rc::new(OptionsSecretStorage::new(
        api.clone(),
        networks.api.clone(),
        Rc::new(NetworkCache(networks.api.clone())),
        Rc::new(RepositoryNames {
            options: repo.clone(),
            sitemeta: networks.sitemeta.clone(),
        }),
        Rc::new(Serving(network, blog, multisite)),
    ));
    (
        Site {
            api,
            network_api,
            repo,
            cache,
            hooks,
            storage,
        },
        made,
    )
}

/// Stands in for `switch_to_blog()`: each site scope goes to the storage serving that site, whose options are that
/// site's tables; every storage shares one set of network options.
struct Switching {
    sites: Vec<((u64, u64), Rc<OptionsSecretStorage>)>,
}

impl Switching {
    fn to(&self, scope: &Scope) -> &OptionsSecretStorage {
        let want = match *scope {
            Scope::Site { network, blog } => (network, blog),
            Scope::Network { .. } => self.sites[0].0,
        };
        &self.sites.iter().find(|(at, _)| *at == want).unwrap().1
    }
}

impl SecretStorage for Switching {
    fn load(&self, scope: &Scope, name: &SecretName) -> Result<Option<SealedRecord>, SecretsError> {
        self.to(scope).load(scope, name)
    }

    fn store(
        &self,
        scope: &Scope,
        name: &SecretName,
        record: &SealedRecord,
    ) -> Result<(), SecretsError> {
        self.to(scope).store(scope, name, record)
    }

    fn store_if(
        &self,
        scope: &Scope,
        name: &SecretName,
        expected: Option<&SealedRecord>,
        record: &SealedRecord,
    ) -> Result<(), SecretsError> {
        self.to(scope).store_if(scope, name, expected, record)
    }

    fn delete(&self, scope: &Scope, name: &SecretName) -> Result<bool, SecretsError> {
        self.to(scope).delete(scope, name)
    }

    fn names(&self, scope: &Scope) -> Result<Vec<SecretName>, SecretsError> {
        self.to(scope).names(scope)
    }
}

/// Says a test skipped, on stderr itself: the test harness captures `println!`, not a direct write.
fn skipped(why: &str) {
    use std::io::Write as _;
    let _ = writeln!(std::io::stderr(), "skipped: {why}");
}

/// The sites the conformance suite uses, each with empty tables; `None` when the engine's URL is not set.
fn switching(engine: Engine) -> Option<Rc<dyn SecretStorage>> {
    let registry = registry(engine)?;
    let (first, networks) = site(&registry, (1, 1), None, None);
    let networks = networks.unwrap();
    let mut sites = vec![((1, 1), first.storage)];
    for at in [(1, 2), (2, 1)] {
        sites.push((at, site(&registry, at, Some(&networks), None).0.storage));
    }
    Some(Rc::new(Switching { sites }))
}

fn suite(engine: Engine) {
    let _one = TABLES.lock().unwrap_or_else(|e| e.into_inner());
    if switching(engine).is_none() {
        skipped("the engine's test URL is unset");
        return;
    }
    storage_suite(|| switching(engine).unwrap());
}

#[test]
fn storage_suite_passes_on_sqlite() {
    suite(Engine::Sqlite);
}

#[test]
fn storage_suite_passes_on_mysql() {
    suite(Engine::MySql);
}

#[test]
fn storage_suite_passes_on_postgres() {
    suite(Engine::Postgres);
}

fn name(n: &str) -> SecretName {
    SecretName::new(n).unwrap()
}

/// The Secrets API over `storage`, the libsodium cipher and a local keyring with a fixed master key.
fn secrets(storage: Rc<dyn SecretStorage>) -> SecretsApi {
    let cipher = Rc::new(SodiumCipher::new());
    let keyring = LocalKeyring::new(
        ResolvedKeys {
            current: DataKey::from_slice(&[7; 32]).unwrap(),
            previous: None,
            generated: None,
        },
        cipher.clone(),
        cipher.clone(),
    );
    SecretsApi::new(
        storage,
        Rc::new(keyring),
        cipher,
        Rc::new(WpHookApi::new(
            Rc::new(MemoryHookStore::new()),
            Rc::new(IgnoreDeprecations),
        )),
        Rc::new(SystemClock),
    )
}

fn contains(haystack: &[u8], needle: &[u8]) -> bool {
    haystack.windows(needle.len()).any(|w| w == needle)
}

/// The forms of [`PLAINTEXT`] a careless encoding would leave: as it is, base64, and hex.
fn leaks(bytes: &[u8]) -> bool {
    let hex: String = PLAINTEXT.iter().map(|b| format!("{b:02x}")).collect();
    contains(bytes, PLAINTEXT)
        || contains(bytes, STANDARD.encode(PLAINTEXT).as_bytes())
        || contains(bytes, hex.as_bytes())
}

fn option(n: &str) -> OptionName {
    OptionName::new(n).unwrap()
}

fn record(tag: u8) -> SealedRecord {
    SealedRecord::new(
        SealedSecret::new(
            1,
            WrappedKey::new("test", "0011223344556677", vec![tag; 40]),
            vec![tag; 24],
            vec![tag; 33],
            1_764_460_800,
            format!("{tag:016x}"),
        ),
        None,
    )
}

#[test]
fn rows_are_not_autoloaded() {
    let registry = registry(Engine::Sqlite).unwrap();
    let (s, _networks) = site(&registry, (1, 1), None, None);
    let api = secrets(s.storage.clone());
    let autoload = |n: &str| {
        s.repo
            .autoload_of(&option(&format!("{SITE_PREFIX}{n}")))
            .unwrap()
    };

    // A create (the conditional insert), then a swap (the conditional update).
    api.set(&SITE, &name("api_key"), PLAINTEXT, 1).unwrap();
    assert_eq!(autoload("api_key"), Some(Autoload::Off), "created");
    api.set(&SITE, &name("api_key"), b"second", 1).unwrap();
    assert_eq!(autoload("api_key"), Some(Autoload::Off), "swapped");

    // The unconditional store, adding and replacing.
    s.storage.store(&SITE, &name("plain"), &record(1)).unwrap();
    assert_eq!(autoload("plain"), Some(Autoload::Off), "stored");
    s.storage.store(&SITE, &name("plain"), &record(2)).unwrap();
    assert_eq!(autoload("plain"), Some(Autoload::Off), "restored");

    // Never in alloptions.
    let all = s
        .repo
        .autoloaded(&["yes".into(), "on".into(), "auto-on".into(), "auto".into()])
        .unwrap();
    assert!(
        all.iter().all(|(n, _)| !n.starts_with(SITE_PREFIX)),
        "{all:?}"
    );
}

#[test]
fn row_holds_no_plaintext() {
    let registry = registry(Engine::Sqlite).unwrap();
    let (s, networks) = site(&registry, (1, 1), None, None);
    let networks = networks.unwrap();
    let api = secrets(s.storage.clone());
    let network = Scope::Network { network: 1 };
    api.set(&SITE, &name("api_key"), PLAINTEXT, 1).unwrap();
    api.set(&network, &name("api_key"), PLAINTEXT, 1).unwrap();
    // A second set moves CURRENT to PREVIOUS, so both slots hold it once.
    api.set(&SITE, &name("api_key"), PLAINTEXT, 1).unwrap();

    let row = s
        .repo
        .value(&option(&format!("{SITE_PREFIX}api_key")), false)
        .unwrap()
        .expect("the site row");
    assert!(!leaks(row.as_bytes()), "the site row holds the value");
    let meta = networks
        .sitemeta
        .find(1, &format!("{NETWORK_PREFIX}api_key"))
        .unwrap()
        .expect("the network row");
    assert!(
        !leaks(meta.value.as_bytes()),
        "the network row holds the value"
    );
    for every in s.repo.all().unwrap() {
        assert!(!leaks(every.1.as_bytes()), "{} holds the value", every.0);
    }

    // And it still opens.
    let got = api
        .get(&SITE, &name("api_key"), SecretVersion::Previous)
        .unwrap()
        .unwrap();
    assert_eq!(got.reveal(), PLAINTEXT);
}

#[test]
fn other_site_is_refused() {
    let registry = registry(Engine::Sqlite).unwrap();
    let (s, _networks) = site(&registry, (1, 1), None, None);
    for other in [
        Scope::Site {
            network: 1,
            blog: 2,
        },
        Scope::Site {
            network: 2,
            blog: 1,
        },
    ] {
        assert!(matches!(
            s.storage.store(&other, &name("api_key"), &record(1)),
            Err(SecretsError::Invalid(_))
        ));
        assert!(matches!(
            s.storage.load(&other, &name("api_key")),
            Err(SecretsError::Invalid(_))
        ));
        assert!(matches!(
            s.storage.names(&other),
            Err(SecretsError::Invalid(_))
        ));
    }
    // A network scope names its network, so any is served.
    let elsewhere = Scope::Network { network: 9 };
    s.storage
        .store(&elsewhere, &name("api_key"), &record(1))
        .unwrap();
    assert_eq!(s.storage.names(&elsewhere).unwrap(), vec![name("api_key")]);
}

#[test]
fn unreadable_row_is_tampered() {
    let registry = registry(Engine::Sqlite).unwrap();
    let (s, _networks) = site(&registry, (1, 1), None, None);
    s.storage
        .store(&SITE, &name("api_key"), &record(1))
        .unwrap();
    s.repo
        .update(
            &option(&format!("{SITE_PREFIX}api_key")),
            Some(&SerializedValue::new(b"not base64!".to_vec())),
            None,
        )
        .unwrap();
    s.cache.end_request();
    assert!(matches!(
        s.storage.load(&SITE, &name("api_key")),
        Err(SecretsError::Tampered)
    ));
}

/// Every key under `prefix` in Valkey, with its value.
fn valkey_entries(url: &str, prefix: &str) -> Vec<(Vec<u8>, Vec<u8>)> {
    let client = redis::Client::open(driver_url(url, false).unwrap()).unwrap();
    let mut conn = client.get_connection().unwrap();
    let keys: Vec<Vec<u8>> = redis::cmd("KEYS")
        .arg(format!("{prefix}*"))
        .query(&mut conn)
        .unwrap();
    keys.into_iter()
        .map(|k| {
            let kind: String = redis::cmd("TYPE").arg(&k).query(&mut conn).unwrap();
            assert_eq!(kind, "string", "an object cache entry that is not a string");
            let v: Vec<u8> = redis::cmd("GET").arg(&k).query(&mut conn).unwrap();
            (k, v)
        })
        .collect()
}

#[test]
fn object_cache_holds_no_plaintext() {
    let Ok(url) = std::env::var("SPEEDYSPEC_TEST_VALKEY_URL") else {
        skipped("SPEEDYSPEC_TEST_VALKEY_URL unset");
        return;
    };
    let prefix = format!("ssecopt-{}:", std::process::id());
    let kv = ValkeyStore::new(
        "valkey",
        &driver_url(&url, false).unwrap(),
        &prefix,
        Duration::from_secs(2),
    )
    .unwrap();
    let store: Rc<dyn CachingStore> = Rc::new(KvCache::new(Rc::new(kv), "object-cache"));
    store.flush().unwrap();
    let registry = registry(Engine::Sqlite).unwrap();
    let (s, _networks) = site(&registry, (1, 1), None, Some(store.clone()));
    let api = secrets(s.storage.clone());
    let network = Scope::Network { network: 1 };

    api.set(&SITE, &name("api_key"), PLAINTEXT, 1).unwrap();
    api.set(&network, &name("api_key"), PLAINTEXT, 1).unwrap();
    // A new request reads both through the persistent cache.
    s.cache.end_request();
    for scope in [SITE, network] {
        let got = api
            .get(&scope, &name("api_key"), SecretVersion::Current)
            .unwrap()
            .unwrap();
        assert_eq!(got.reveal(), PLAINTEXT);
    }

    // The request's end writes what the reads cached.
    s.cache.end_request();
    let entries = valkey_entries(&url, &prefix);
    let cached = |option: &str| entries.iter().any(|(k, _)| contains(k, option.as_bytes()));
    assert!(
        cached(&format!("{SITE_PREFIX}api_key")) && cached(&format!("{NETWORK_PREFIX}api_key")),
        "the rows were never cached: {:?}",
        entries
            .iter()
            .map(|(k, _)| String::from_utf8_lossy(k))
            .collect::<Vec<_>>()
    );
    for (key, value) in &entries {
        assert!(
            !leaks(value) && !leaks(key),
            "{} holds the value",
            String::from_utf8_lossy(key)
        );
    }
    store.flush().unwrap();
}

fn encoded(record: &SealedRecord) -> String {
    STANDARD.encode(record.to_bytes().unwrap())
}

/// The network compare-and-swap compares against the row: another process's write that this process's cache has
/// not seen is a conflict, and a retry from the row succeeds.
#[test]
fn network_swap_compares_the_row() {
    let registry = registry(Engine::Sqlite).unwrap();
    let (s, networks) = site(&registry, (1, 1), None, None);
    let networks = networks.unwrap();
    let network = Scope::Network { network: 1 };
    let key = name("api_key");
    s.storage
        .store_if(&network, &key, None, &record(1))
        .unwrap();
    assert_eq!(s.storage.load(&network, &key).unwrap(), Some(record(1)));

    // Another process replaces the row; this process's cache still holds record 1.
    networks
        .sitemeta
        .update(NetworkMeta {
            network_id: 1,
            key: format!("{NETWORK_PREFIX}api_key"),
            value: SerializedValue::new(encoded(&record(2)).into_bytes()),
        })
        .unwrap();
    assert_eq!(s.storage.load(&network, &key).unwrap(), Some(record(1)));

    assert!(matches!(
        s.storage
            .store_if(&network, &key, Some(&record(1)), &record(3)),
        Err(SecretsError::Conflict)
    ));
    assert_eq!(s.storage.load(&network, &key).unwrap(), Some(record(2)));
    s.storage
        .store_if(&network, &key, Some(&record(2)), &record(3))
        .unwrap();
    assert_eq!(s.storage.load(&network, &key).unwrap(), Some(record(3)));
}

/// On a single site network secrets are options, written by the same conditional writes as a site's.
#[test]
fn single_site_network_is_conditional() {
    let registry = registry(Engine::Sqlite).unwrap();
    let (s, networks) = site_on(&registry, (1, 1), None, None, false, true);
    let networks = networks.unwrap();
    let network = Scope::Network { network: 1 };
    let key = name("api_key");

    s.storage
        .store_if(&network, &key, None, &record(1))
        .unwrap();
    let row = option(&format!("{NETWORK_PREFIX}api_key"));
    assert_eq!(s.repo.autoload_of(&row).unwrap(), Some(Autoload::Off));
    assert!(
        networks
            .sitemeta
            .keys_with_prefix(1, NETWORK_PREFIX)
            .unwrap()
            .is_empty(),
        "a single site writes no wp_sitemeta row"
    );
    assert!(matches!(
        s.storage.store_if(&network, &key, None, &record(2)),
        Err(SecretsError::Conflict)
    ));
    s.storage
        .store_if(&network, &key, Some(&record(1)), &record(2))
        .unwrap();
    assert!(matches!(
        s.storage
            .store_if(&network, &key, Some(&record(1)), &record(3)),
        Err(SecretsError::Conflict)
    ));
    assert_eq!(s.storage.load(&network, &key).unwrap(), Some(record(2)));
    assert_eq!(s.storage.names(&network).unwrap(), vec![key.clone()]);
    assert!(s.storage.names(&SITE).unwrap().is_empty());
    assert!(matches!(
        s.storage.load(&Scope::Network { network: 2 }, &key),
        Err(SecretsError::Invalid(_))
    ));
    assert!(s.storage.delete(&network, &key).unwrap());
}

/// A listing that fails.
struct Down;

impl OptionNames for Down {
    fn site_option_names(&self, _: &str) -> Result<Vec<String>, OptionsError> {
        Err(OptionsError::Db("the listing failed".into()))
    }

    fn network_option_names(&self, _: u64, _: &str) -> Result<Vec<String>, OptionsError> {
        Err(OptionsError::Db("the listing failed".into()))
    }
}

/// A failed listing fails `names` and `rotate_master_key`, never an empty success.
#[test]
fn failed_listing_fails_closed() {
    let registry = registry(Engine::Sqlite).unwrap();
    let (s, _networks) = site(&registry, (1, 1), None, None);
    let storage = Rc::new(OptionsSecretStorage::new(
        s.api.clone(),
        s.network_api.clone(),
        Rc::new(NetworkCache(s.network_api.clone())),
        Rc::new(Down),
        Rc::new(Serving(1, 1, true)),
    ));
    for scope in [SITE, Scope::Network { network: 1 }] {
        assert!(matches!(
            storage.names(&scope),
            Err(SecretsError::Storage(_))
        ));
    }
    let api = secrets(storage);
    api.set(&SITE, &name("api_key"), PLAINTEXT, 1).unwrap();
    assert!(api.names(&SITE).is_err());
    assert!(api.rotate_master_key(&SITE).is_err());
}

/// Adds a filter on `hook` that replaces the value with other text.
fn rewrite(s: &Site, hook: &str) {
    s.hooks
        .add_filter(
            &HookName::from(hook),
            Callback::rust("rewrite", |_: &[HookValue]| {
                Ok(HookValue::Str("rewritten".into()))
            }),
            &HookValue::Int(10),
            1,
        )
        .unwrap();
}

fn changed(err: &SecretsError) -> bool {
    let text = format!("{err} {err:?}");
    !leaks(text.as_bytes())
        && !text.contains("rewritten")
        && matches!(err, SecretsError::Storage(m) if m == "an option filter changed the stored secret")
}

/// A filter that rewrites the stored value fails the set, and the error carries neither the value nor the row.
#[test]
fn filter_rewrite_fails_the_set() {
    let registry = registry(Engine::Sqlite).unwrap();
    let (s, _networks) = site(&registry, (1, 1), None, None);
    rewrite(&s, &format!("pre_update_option_{SITE_PREFIX}api_key"));
    let api = secrets(s.storage.clone());
    let err = api.set(&SITE, &name("api_key"), PLAINTEXT, 1).unwrap_err();
    assert!(changed(&err), "{err:?}");

    // On a multisite network, a create and a swap.
    let network = Scope::Network { network: 1 };
    rewrite(&s, &format!("pre_add_site_option_{NETWORK_PREFIX}created"));
    let err = api
        .set(&network, &name("created"), PLAINTEXT, 1)
        .unwrap_err();
    assert!(changed(&err), "{err:?}");
    api.set(&network, &name("swapped"), PLAINTEXT, 1).unwrap();
    rewrite(
        &s,
        &format!("pre_update_site_option_{NETWORK_PREFIX}swapped"),
    );
    let err = api
        .set(&network, &name("swapped"), b"second", 1)
        .unwrap_err();
    assert!(changed(&err), "{err:?}");
}

/// A stale cache that already holds the new record makes `update_option` see nothing to write: that is a retryable
/// conflict, and the retry from the row succeeds.
#[test]
fn stale_cache_holding_the_new_record_conflicts() {
    let registry = registry(Engine::Sqlite).unwrap();
    let (s, _networks) = site(&registry, (1, 1), None, None);
    let key = name("api_key");
    s.storage.store_if(&SITE, &key, None, &record(1)).unwrap();
    s.cache
        .set(
            &HookValue::Str(format!("{SITE_PREFIX}api_key")),
            HookValue::Str(encoded(&record(2))),
            &HookValue::Str("options".into()),
            0,
        )
        .unwrap();
    let got = s
        .storage
        .store_if(&SITE, &key, Some(&record(1)), &record(2));
    assert!(matches!(got, Err(SecretsError::Conflict)), "{got:?}");
    assert_eq!(s.storage.load(&SITE, &key).unwrap(), Some(record(1)));
    s.storage
        .store_if(&SITE, &key, Some(&record(1)), &record(2))
        .unwrap();
    assert_eq!(s.storage.load(&SITE, &key).unwrap(), Some(record(2)));
}

/// Two replicas, each with its own connection and caches, creating the same secret with different values: the one
/// that lost the compare-and-swap drops its value, and both answer what is stored.
#[test]
fn racing_creates_converge() {
    let _one = TABLES.lock().unwrap_or_else(|e| e.into_inner());
    let Some(registry) = registry(Engine::MySql) else {
        skipped("the engine's test URL is unset");
        return;
    };
    let (first, networks) = site(&registry, (1, 1), None, None);
    let networks = networks.unwrap();
    let (second, _) = site_on(&registry, (1, 1), Some(&networks), None, true, false);
    let a = secrets(first.storage.clone());
    let b = secrets(second.storage.clone());
    let key = name("keys.nonce");

    // `b` creates the secret while `a` is generating its own: `a` has already seen no record, so only the
    // compare-and-swap stands between it and overwriting `b`'s.
    let from_b: std::cell::RefCell<Option<Vec<u8>>> = std::cell::RefCell::new(None);
    let a_value = a
        .get_or_create(&SITE, &key, &|| {
            let won =
                b.get_or_create(&SITE, &key, &|| Ok(Zeroizing::new(b"replica-b".to_vec())))?;
            *from_b.borrow_mut() = Some(won.reveal().to_vec());
            Ok(Zeroizing::new(b"replica-a".to_vec()))
        })
        .unwrap();
    let b_value = b
        .get_or_create(&SITE, &key, &|| Ok(Zeroizing::new(b"replica-c".to_vec())))
        .unwrap();

    assert_eq!(from_b.borrow().as_deref(), Some(&b"replica-b"[..]));
    assert_eq!(
        a_value.reveal(),
        b"replica-b",
        "the loser answers the winner"
    );
    assert_eq!(b_value.reveal(), b"replica-b");
    assert_eq!(a_value.fingerprint(), b_value.fingerprint());
    let stored = first.storage.load(&SITE, &key).unwrap().unwrap();
    assert_eq!(stored.current().fingerprint(), b_value.fingerprint());
    assert!(stored.previous().is_none(), "a loser writes nothing");
}
