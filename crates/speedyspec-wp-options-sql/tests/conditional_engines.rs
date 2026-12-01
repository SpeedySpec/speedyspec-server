//! `update_if` on every SQL engine: the compare is on the stored bytes, so a case or accent variant never matches
//! (whatever the column's collation says) and multibyte text matches byte for byte. The repository's conformance suite
//! runs on every engine too, for the engine layer translates WordPress's MySQL text for SQLite and PostgreSQL.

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
use speedyspec_wp_options::conformance::option_repository_suite;
use speedyspec_wp_options::{Autoload, OptionName, OptionRepository, SerializedValue};
use speedyspec_wp_options_sql::SqlOptionRepository;

/// The MySQL and PostgreSQL tests share one table (or schema): one at a time.
static TABLES: Mutex<()> = Mutex::new(());

const PREFIX: &str = "casengine_";

/// The PostgreSQL schema these tests own, dropped and made afresh for each test.
const PG_SCHEMA: &str = "t_options_compare_and_swap";

enum Engine {
    MySql,
    Sqlite,
    Postgres,
}

/// A repository over its own `casengine_options` table, or `None` when the engine's test URL is not set.
fn repo(engine: Engine) -> Option<SqlOptionRepository> {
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
    db.query(&format!("DROP TABLE IF EXISTS {PREFIX}options"))
        .unwrap();
    db.query(&format!(
        "CREATE TABLE {PREFIX}options (option_id bigint(20) unsigned NOT NULL auto_increment, \
         option_name varchar(191) NOT NULL default '', option_value longtext NOT NULL, \
         autoload varchar(20) NOT NULL default 'yes', PRIMARY KEY (option_id), UNIQUE KEY option_name (option_name), \
         KEY autoload (autoload)) DEFAULT CHARSET=utf8mb4 COLLATE=utf8mb4_unicode_520_ci"
    ))
    .unwrap();
    Some(SqlOptionRepository::new(db, "default".into()))
}

fn bytes(v: &str) -> SerializedValue {
    SerializedValue::new(v.as_bytes().to_vec())
}

fn name() -> OptionName {
    OptionName::new("cron").unwrap()
}

fn stored(repo: &SqlOptionRepository) -> Vec<u8> {
    repo.value(&name(), true)
        .unwrap()
        .unwrap()
        .as_bytes()
        .to_vec()
}

/// Case and accent variants are refused and leave the row alone; the exact bytes (multibyte, a four-byte emoji, a
/// quote and a backslash among them) swap it.
fn compares_bytes(engine: Engine) {
    let _one = TABLES.lock().unwrap_or_else(|e| e.into_inner());
    let Some(repo) = repo(engine) else {
        println!("skip: the engine's test URL is not set");
        return;
    };
    let held = "a:1:{s:4:\"Café\";s:9:\"🚀 it's \\\";}";
    repo.add(&OptionEntity {
        name: name(),
        value: bytes(held),
        autoload: Autoload::On,
    })
    .unwrap();
    for variant in [
        "a:1:{s:4:\"CAFÉ\";s:9:\"🚀 it's \\\";}",
        "a:1:{s:4:\"Cafe\";s:9:\"🚀 it's \\\";}",
        "a:1:{s:4:\"café\";s:9:\"🚀 it's \\\";}",
        "a:1:{s:4:\"Café\";s:9:\"🚀 it's \\\";} ",
        "",
    ] {
        assert_eq!(
            repo.update_if(&name(), &bytes(variant), Some(&bytes("x")), None)
                .unwrap(),
            0,
            "{variant:?} must not match"
        );
        assert_eq!(stored(&repo), held.as_bytes());
    }
    assert_eq!(
        repo.update_if(&name(), &bytes(held), Some(&bytes("x")), None)
            .unwrap(),
        1
    );
    assert_eq!(stored(&repo), b"x");
    // The old bytes no longer match: the next swap must read the row again.
    assert_eq!(
        repo.update_if(&name(), &bytes(held), Some(&bytes("y")), None)
            .unwrap(),
        0
    );
    assert_eq!(stored(&repo), b"x");
}

#[test]
fn compares_bytes_on_sqlite() {
    compares_bytes(Engine::Sqlite);
}

#[test]
fn compares_bytes_on_mysql() {
    compares_bytes(Engine::MySql);
}

#[test]
fn compares_bytes_on_postgres() {
    compares_bytes(Engine::Postgres);
}

/// The repository's conformance suite, every statement in WordPress's MySQL text, on `engine`.
fn conforms(engine: Engine) {
    let _one = TABLES.lock().unwrap_or_else(|e| e.into_inner());
    let Some(repo) = repo(engine) else {
        println!("skip: the engine's test URL is not set");
        return;
    };
    option_repository_suite(&repo);
}

#[test]
fn conforms_on_sqlite() {
    conforms(Engine::Sqlite);
}

#[test]
fn conforms_on_mysql() {
    conforms(Engine::MySql);
}

#[test]
fn conforms_on_postgres() {
    conforms(Engine::Postgres);
}
