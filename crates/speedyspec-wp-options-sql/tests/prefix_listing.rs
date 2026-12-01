//! The prefix listings and the conditional insert on every SQL engine: the database's own `LIKE` answer treats `_`
//! and `%` in the prefix as literal (checked with no byte-for-byte filter after it), and a failed statement is an
//! error, never an empty listing or a lost race.

use std::collections::BTreeMap;
use std::rc::Rc;
use std::sync::Mutex;

use speedyspec_data::{EngineConfig, EngineFactory};
use speedyspec_data_mysql::MySqlEngineFactory;
use speedyspec_data_postgres::PostgresEngineFactory;
use speedyspec_data_query::EngineRegistry;
use speedyspec_data_sqlite::SqliteEngineFactory;
use speedyspec_wp_db::{MemoryWpdbHost, MemoryWpdbState, NativeWpdb, WpDbConfig, WpDbParts};
use speedyspec_wp_hooks::{IgnoreDeprecations, WpHookApi};
use speedyspec_wp_hooks_memory::MemoryHookStore;
use speedyspec_wp_options::Option as OptionEntity;
use speedyspec_wp_options::{
    Autoload, NetworkMeta, OptionName, OptionRepository, SerializedValue, SitemetaRepository,
};
use speedyspec_wp_options_sql::{SqlOptionRepository, SqlSitemetaRepository};

/// The MySQL and PostgreSQL tests share tables (or a schema): one at a time.
static TABLES: Mutex<()> = Mutex::new(());

const PREFIX: &str = "prefixlist_";

/// The PostgreSQL schema these tests own, dropped and made afresh for each test.
const PG_SCHEMA: &str = "t_options_prefix_listing";

enum Engine {
    MySql,
    Sqlite,
    Postgres,
}

struct Rig {
    db: Rc<NativeWpdb>,
    options: SqlOptionRepository,
    sitemeta: SqlSitemetaRepository,
}

/// Repositories over fresh `prefixlist_options` and `prefixlist_sitemeta`, or `None` when the engine's test URL is
/// not set.
fn rig(engine: Engine) -> Option<Rig> {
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
    let db = Rc::new(NativeWpdb::new(WpDbParts {
        store: registry.sql("default").unwrap(),
        hooks: Rc::new(WpHookApi::new(
            Rc::new(MemoryHookStore::new()),
            Rc::new(IgnoreDeprecations),
        )),
        state: Rc::new(MemoryWpdbState::new()),
        host: Rc::new(MemoryWpdbHost::new()),
        config: WpDbConfig {
            user: String::new(),
            password: String::new(),
            name: "speedyspec_test".into(),
            host: "localhost".into(),
            charset: Some("utf8mb4".into()),
            collate: None,
            table_prefix: PREFIX.into(),
        },
    }));
    db.db_connect(true).unwrap();
    db.set_prefix(PREFIX, true).unwrap();
    for table in ["options", "sitemeta"] {
        db.query(&format!("DROP TABLE IF EXISTS {PREFIX}{table}"))
            .unwrap();
    }
    db.query(&format!(
        "CREATE TABLE {PREFIX}options (option_id bigint(20) unsigned NOT NULL auto_increment, \
         option_name varchar(191) NOT NULL default '', option_value longtext NOT NULL, \
         autoload varchar(20) NOT NULL default 'yes', PRIMARY KEY (option_id), UNIQUE KEY option_name (option_name), \
         KEY autoload (autoload)) DEFAULT CHARSET=utf8mb4 COLLATE=utf8mb4_unicode_520_ci"
    ))
    .unwrap();
    db.query(&format!(
        "CREATE TABLE {PREFIX}sitemeta (meta_id bigint(20) unsigned NOT NULL auto_increment, \
         site_id bigint(20) unsigned NOT NULL default '0', meta_key varchar(255) default NULL, meta_value longtext, \
         PRIMARY KEY (meta_id), KEY meta_key (meta_key(191)), KEY site_id (site_id)) \
         DEFAULT CHARSET=utf8mb4 COLLATE=utf8mb4_unicode_520_ci"
    ))
    .unwrap();
    Some(Rig {
        options: SqlOptionRepository::new(db.clone(), "default".into()),
        sitemeta: SqlSitemetaRepository::new(db.clone()),
        db,
    })
}

fn locked(engine: Engine, test: impl FnOnce(Rig)) {
    let _one = TABLES.lock().unwrap_or_else(|e| e.into_inner());
    match rig(engine) {
        Some(rig) => test(rig),
        None => {
            use std::io::Write as _;
            let _ = writeln!(std::io::stderr(), "skipped: the engine's test URL is unset");
        }
    }
}

fn entity(name: &str) -> OptionEntity {
    OptionEntity {
        name: OptionName::new(name).unwrap(),
        value: SerializedValue::new(b"v".to_vec()),
        autoload: Autoload::Off,
    }
}

/// Lowercase only, so the column's collation plays no part: what comes back is the `LIKE` itself.
const NAMES: [&str; 6] = ["a_b_1", "a_b_2", "axb_3", "a_bx", "a%b_4", "azb_5"];

fn sorted(mut v: Vec<String>) -> Vec<String> {
    v.sort_unstable();
    v
}

fn like_is_literal(rig: Rig) {
    for n in NAMES {
        rig.options.add(&entity(n)).unwrap();
        for network in [1, 2] {
            assert!(
                rig.sitemeta
                    .add(NetworkMeta {
                        network_id: network,
                        key: n.into(),
                        value: SerializedValue::new(b"v".to_vec()),
                    })
                    .unwrap()
            );
        }
    }
    assert_eq!(
        sorted(rig.options.names_like_prefix("a_b_").unwrap()),
        ["a_b_1", "a_b_2"]
    );
    assert_eq!(rig.options.names_like_prefix("a%b").unwrap(), ["a%b_4"]);
    assert_eq!(
        sorted(rig.sitemeta.keys_like_prefix(1, "a_b_").unwrap()),
        ["a_b_1", "a_b_2"]
    );
    assert_eq!(rig.sitemeta.keys_like_prefix(2, "a%b").unwrap(), ["a%b_4"]);
    assert!(rig.sitemeta.keys_like_prefix(3, "a_b_").unwrap().is_empty());
}

fn listings_fail_closed(rig: Rig) {
    for table in ["options", "sitemeta"] {
        rig.db
            .query(&format!("DROP TABLE {PREFIX}{table}"))
            .unwrap();
    }
    assert!(rig.options.names_with_prefix("a_").is_err());
    assert!(rig.options.names_like_prefix("a_").is_err());
    assert!(rig.sitemeta.keys_with_prefix(1, "a_").is_err());
    assert!(rig.sitemeta.keys_like_prefix(1, "a_").is_err());
}

fn add_if_absent_fails_closed(rig: Rig) {
    assert_eq!(rig.options.add_if_absent(&entity("once")).unwrap(), 1);
    assert_eq!(rig.options.add_if_absent(&entity("once")).unwrap(), 0);
    rig.db
        .query(&format!("DROP TABLE {PREFIX}options"))
        .unwrap();
    assert!(rig.options.add_if_absent(&entity("again")).is_err());
}

#[test]
fn like_is_literal_on_sqlite() {
    locked(Engine::Sqlite, like_is_literal);
}

#[test]
fn like_is_literal_on_mysql() {
    locked(Engine::MySql, like_is_literal);
}

#[test]
fn like_is_literal_on_postgres() {
    locked(Engine::Postgres, like_is_literal);
}

#[test]
fn listings_fail_closed_on_sqlite() {
    locked(Engine::Sqlite, listings_fail_closed);
}

#[test]
fn listings_fail_closed_on_mysql() {
    locked(Engine::MySql, listings_fail_closed);
}

#[test]
fn add_if_absent_fails_closed_on_sqlite() {
    locked(Engine::Sqlite, add_if_absent_fails_closed);
}

#[test]
fn add_if_absent_fails_closed_on_mysql() {
    locked(Engine::MySql, add_if_absent_fails_closed);
}
