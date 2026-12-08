//! `SqlOptionRows` over `NativeWpdb` on SQLite (and MySQL when `SPEEDYSPEC_TEST_MYSQL_URL` is set): the options table
//! as `wp-admin/options.php` reads it, `SELECT * FROM $wpdb->options ORDER BY option_name`, in the order the
//! database's collation gives.

use std::collections::BTreeMap;
use std::rc::Rc;
use std::sync::Mutex;

use speedyspec_data::{EngineConfig, EngineFactory};
use speedyspec_data_mysql::MySqlEngineFactory;
use speedyspec_data_query::EngineRegistry;
use speedyspec_data_sqlite::SqliteEngineFactory;
use speedyspec_wp_db::{MemoryWpdbHost, MemoryWpdbState, NativeWpdb, WpDbConfig, WpDbParts};
use speedyspec_wp_hooks::{IgnoreDeprecations, WpHookApi};
use speedyspec_wp_hooks_memory::MemoryHookStore;
use speedyspec_wp_settings::SqlOptionRows;
use speedyspec_wp_settings_contracts::{OptionRow, OptionRows};

/// The MySQL tests share a table: one at a time.
static TABLES: Mutex<()> = Mutex::new(());

const PREFIX: &str = "rows_";

#[derive(Clone, Copy)]
enum Engine {
    MySql,
    Sqlite,
}

/// `NativeWpdb` over `engine` with `rows_options` as `wp-admin/includes/schema.php` creates it (`utf8mb4_unicode_520_ci`)
/// when `table` is set; `None` when the engine's URL is unset.
fn wpdb(engine: Engine, table: bool) -> Option<Rc<NativeWpdb>> {
    let (factory, url, options, database): (
        Rc<dyn EngineFactory>,
        String,
        BTreeMap<String, String>,
        String,
    ) = match engine {
        Engine::MySql => {
            let url = std::env::var("SPEEDYSPEC_TEST_MYSQL_URL").ok()?;
            let database = url.rsplit('/').next().unwrap_or_default().to_owned();
            (Rc::new(MySqlEngineFactory), url, BTreeMap::new(), database)
        }
        Engine::Sqlite => (
            Rc::new(SqliteEngineFactory),
            "sqlite://:memory:".into(),
            BTreeMap::from([("database".into(), "speedyspec_test".into())]),
            "speedyspec_test".into(),
        ),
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
            name: database,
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
    if table {
        db.query(&format!(
            "CREATE TABLE {PREFIX}options (option_id bigint(20) unsigned NOT NULL auto_increment, \
             option_name varchar(191) NOT NULL default '', option_value longtext NOT NULL, \
             autoload varchar(20) NOT NULL default 'yes', PRIMARY KEY (option_id), UNIQUE KEY option_name (option_name), \
             KEY autoload (autoload)) DEFAULT CHARSET=utf8mb4 COLLATE=utf8mb4_unicode_520_ci"
        ))
        .unwrap();
    }
    Some(db)
}

/// Runs `test` on `engine`, or says it is skipped when its URL is unset.
fn on(engine: Engine, table: bool, test: impl FnOnce(Rc<NativeWpdb>)) {
    let _one = TABLES.lock().unwrap_or_else(|e| e.into_inner());
    match wpdb(engine, table) {
        Some(db) => test(db),
        None => println!("skipped: the engine's test URL is unset"),
    }
}

fn insert(db: &NativeWpdb, rows: &[(&str, &str)]) {
    for (name, value) in rows {
        db.query(&format!(
            "INSERT INTO {PREFIX}options (option_name, option_value, autoload) VALUES ('{name}', '{value}', 'yes')"
        ))
        .unwrap();
    }
}

fn names(rows: &[OptionRow]) -> Vec<&str> {
    rows.iter().map(|row| row.name.as_str()).collect()
}

/// The database orders the rows: its case-insensitive collation puts `alpha` before `Beta` and `Zeta`, where a byte
/// order (Rust's `sort()`) would put the capitals first.
fn ordered_by_database(engine: Engine) {
    on(engine, true, |db| {
        insert(
            &db,
            &[("Zeta", "z"), ("alpha", "a"), ("Beta", "b"), ("gamma", "g")],
        );

        let rows = SqlOptionRows::new(db).all().expect("the rows");

        assert_eq!(names(&rows), ["alpha", "Beta", "gamma", "Zeta"]);
        let mut bytes = names(&rows);
        bytes.sort_unstable();
        assert_eq!(
            bytes,
            ["Beta", "Zeta", "alpha", "gamma"],
            "not Rust's order"
        );
    });
}

#[test]
fn rows_ordered_by_database() {
    ordered_by_database(Engine::Sqlite);
}

#[test]
fn rows_ordered_by_database_on_mysql() {
    ordered_by_database(Engine::MySql);
}

/// Every row as stored: serialized data and an empty name included (the screen decides what to show).
#[test]
fn rows_are_the_stored_values() {
    on(Engine::Sqlite, true, |db| {
        insert(
            &db,
            &[
                ("blogname", "My Site"),
                ("", "nameless"),
                ("acme_list", "a:1:{i:0;i:1;}"),
                ("acme_lines", "one\ntwo"),
            ],
        );

        let rows = SqlOptionRows::new(db).all().expect("the rows");

        let row = |name: &str, value: &str| OptionRow {
            name: name.into(),
            value: value.into(),
        };
        assert_eq!(
            rows,
            [
                row("", "nameless"),
                row("acme_lines", "one\ntwo"),
                row("acme_list", "a:1:{i:0;i:1;}"),
                row("blogname", "My Site"),
            ]
        );
    });
}

/// A name or value that is not valid UTF-8 is decoded with U+FFFD for each bad sequence, the mark the All Settings
/// screen reads to show the row as not editable (the contract's strings cannot hold the bytes).
#[test]
fn rows_not_valid_utf8_are_marked() {
    on(Engine::Sqlite, true, |db| {
        // As hexadecimal literals: `wpdb` refuses a query whose own text is not valid UTF-8 (`caf\xE9`, `acme_\xFF`).
        db.query(&format!(
            "INSERT INTO {PREFIX}options (option_name, option_value, autoload) VALUES \
             ('acme_bytes', X'636166E9', 'yes'), (X'61636D655FFF', 'plain', 'yes')"
        ))
        .unwrap();
        let rows = SqlOptionRows::new(db).all().expect("the rows");
        let row = |name: &str, value: &str| OptionRow {
            name: name.into(),
            value: value.into(),
        };
        assert_eq!(rows.len(), 2, "{rows:?}");
        assert!(rows.contains(&row("acme_bytes", "caf\u{FFFD}")), "{rows:?}");
        assert!(rows.contains(&row("acme_\u{FFFD}", "plain")), "{rows:?}");
    });
}

/// `$wpdb->get_results()` answers null when the query fails, and `(array) null` is no row.
#[test]
fn a_missing_table_has_no_rows() {
    on(Engine::Sqlite, false, |db| {
        assert_eq!(SqlOptionRows::new(db).all(), Ok(Vec::new()));
    });
}
