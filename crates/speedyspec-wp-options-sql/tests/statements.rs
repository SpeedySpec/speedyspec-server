//! Every statement the options repositories send, as the `query` filter sees it, against the text WordPress 7.2-RC2
//! sends for the same call (`option.php`, through `class-wpdb.php`'s `prepare`, `insert`, `update` and `delete`).
//!
//! The tables use their own prefix (`stmt_`), so the other suites sharing the database keep theirs.

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::rc::Rc;
use std::sync::Mutex;

use speedyspec_data::EngineConfig;
use speedyspec_data_mysql::MySqlEngineFactory;
use speedyspec_data_query::EngineRegistry;
use speedyspec_wp_db::{MemoryWpdbHost, MemoryWpdbState, NativeWpdb, WpDbConfig, WpDbParts};
use speedyspec_wp_hooks::{IgnoreDeprecations, WpHookApi};
use speedyspec_wp_hooks_contracts::{Callback, HookName, HookValue};
use speedyspec_wp_hooks_memory::MemoryHookStore;
use speedyspec_wp_options::Option as OptionEntity;
use speedyspec_wp_options::{
    Autoload, ExpiredTransients, NetworkMeta, OptionName, OptionRepository, SerializedValue,
    SitemetaRepository, TransientPrefix,
};
use speedyspec_wp_options_sql::{SqlExpiredTransients, SqlOptionRepository, SqlSitemetaRepository};

const OPTIONS: &str = "CREATE TABLE stmt_options (option_id bigint(20) unsigned NOT NULL auto_increment, \
    option_name varchar(191) NOT NULL default '', option_value longtext NOT NULL, \
    autoload varchar(20) NOT NULL default 'yes', PRIMARY KEY (option_id), UNIQUE KEY option_name (option_name), \
    KEY autoload (autoload)) DEFAULT CHARSET=utf8mb4 COLLATE=utf8mb4_unicode_520_ci";

const SITEMETA: &str = "CREATE TABLE stmt_sitemeta (meta_id bigint(20) unsigned NOT NULL auto_increment, \
    site_id bigint(20) unsigned NOT NULL default '0', meta_key varchar(255) default NULL, meta_value longtext, \
    PRIMARY KEY (meta_id), KEY meta_key (meta_key(191)), KEY site_id (site_id)) \
    DEFAULT CHARSET=utf8mb4 COLLATE=utf8mb4_unicode_520_ci";

/// The tests share the `stmt_` tables: one at a time.
static TABLES: Mutex<()> = Mutex::new(());

struct Rig {
    db: Rc<NativeWpdb>,
    seen: Rc<RefCell<Vec<String>>>,
    differ: RefCell<Vec<String>>,
}

impl Rig {
    /// Notes a statement that is not WordPress's; [`Rig::finish`] reports them all.
    fn same<const N: usize>(&self, sent: Vec<String>, wordpress: [&str; N]) {
        if sent != wordpress {
            self.differ
                .borrow_mut()
                .push(format!("sent:      {sent:?}\nwordpress: {wordpress:?}"));
        }
    }

    fn finish(&self) {
        let differ = self.differ.borrow();
        assert!(differ.is_empty(), "\n{}", differ.join("\n\n"));
    }

    /// The statements `run` sent, in order, less `wpdb`'s charset lookup (`SHOW FULL COLUMNS`, once per table, which
    /// WordPress's `wpdb` sends too).
    fn sent(&self, run: impl FnOnce()) -> Vec<String> {
        self.seen.borrow_mut().clear();
        run();
        std::mem::take(&mut *self.seen.borrow_mut())
            .into_iter()
            .filter(|sql| !sql.starts_with("SHOW FULL COLUMNS FROM "))
            .collect()
    }
}

fn rig() -> Rig {
    let url = std::env::var("SPEEDYSPEC_TEST_MYSQL_URL").expect("set SPEEDYSPEC_TEST_MYSQL_URL");
    let registry = EngineRegistry::new();
    registry.register_factory(Rc::new(MySqlEngineFactory));
    registry
        .configure(EngineConfig {
            name: "default".into(),
            url,
            options: BTreeMap::new(),
        })
        .unwrap();
    let hooks = Rc::new(WpHookApi::new(
        Rc::new(MemoryHookStore::new()),
        Rc::new(IgnoreDeprecations),
    ));
    let db = Rc::new(NativeWpdb::new(WpDbParts {
        store: registry.sql("default").unwrap(),
        hooks: hooks.clone(),
        state: Rc::new(MemoryWpdbState::new()),
        host: Rc::new(MemoryWpdbHost::new()),
        config: WpDbConfig {
            user: "root".into(),
            password: "password".into(),
            name: "speedyspec_test".into(),
            host: "127.0.0.1:33306".into(),
            charset: Some("utf8mb4".into()),
            collate: None,
            table_prefix: "stmt_".into(),
        },
    }));
    db.db_connect(true).unwrap();
    db.set_prefix("stmt_", true).unwrap();
    for (table, schema) in [("stmt_options", OPTIONS), ("stmt_sitemeta", SITEMETA)] {
        db.query(&format!("DROP TABLE IF EXISTS {table}")).unwrap();
        db.query(schema).unwrap();
    }
    // wp_set_wpdb_vars(): `site_id` is `%d` (no other column these statements write is listed).
    db.set_field_types(indexmap::IndexMap::from([(
        "site_id".to_string(),
        "%d".to_string(),
    )]));
    let seen = Rc::new(RefCell::new(Vec::new()));
    let log = seen.clone();
    hooks
        .add_filter(
            &HookName::from("query"),
            Callback::rust("record_query", move |args: &[HookValue]| {
                if let HookValue::Str(sql) = &args[0] {
                    log.borrow_mut().push(sql.clone());
                }
                Ok(args[0].clone())
            }),
            &HookValue::Int(10),
            1,
        )
        .unwrap();
    Rig {
        db,
        seen,
        differ: RefCell::new(Vec::new()),
    }
}

fn name(n: &str) -> OptionName {
    OptionName::new(n).unwrap()
}

fn option(n: &str, value: &str, autoload: Autoload) -> OptionEntity {
    OptionEntity {
        name: name(n),
        value: SerializedValue::new(value.as_bytes().to_vec()),
        autoload,
    }
}

fn value(v: &str) -> SerializedValue {
    SerializedValue::new(v.as_bytes().to_vec())
}

#[test]
#[ignore = "needs MySQL: set SPEEDYSPEC_TEST_MYSQL_URL"]
fn option_statements_are_wordpress_text() {
    let _one = TABLES.lock().unwrap_or_else(|e| e.into_inner());
    let r = rig();
    let repo = SqlOptionRepository::new(r.db.clone(), "default".into());

    // add_option().
    r.same(
        r.sent(|| {
            repo.add(&option("a", "v", Autoload::On)).unwrap();
        }),
        ["INSERT INTO `stmt_options` (`option_name`, `option_value`, `autoload`) VALUES ('a', 'v', 'on') \
          ON DUPLICATE KEY UPDATE `option_name` = VALUES(`option_name`), `option_value` = VALUES(`option_value`), \
          `autoload` = VALUES(`autoload`)"]
    );
    repo.add(&option("b", "w", Autoload::Off)).unwrap();
    repo.add(&option("c", "x", Autoload::Auto)).unwrap();

    // get_option() on a miss of the caches.
    r.same(
        r.sent(|| {
            repo.value(&name("a"), false).unwrap();
        }),
        ["SELECT option_value FROM stmt_options WHERE option_name = 'a' LIMIT 1"],
    );
    // update_option()'s autoload read.
    r.same(
        r.sent(|| {
            repo.autoload_of(&name("a")).unwrap();
        }),
        ["SELECT autoload FROM stmt_options WHERE option_name = 'a' LIMIT 1"],
    );
    // delete_option()'s autoload read.
    r.same(
        r.sent(|| {
            repo.autoload_before_delete(&name("a")).unwrap();
        }),
        ["SELECT autoload FROM stmt_options WHERE option_name = 'a'"],
    );
    // wp_prime_option_caches().
    r.same(
        r.sent(|| {
            repo.values_of(&["a".into(), "b".into()]).unwrap();
        }),
        ["SELECT option_name, option_value FROM stmt_options WHERE option_name IN ('a','b')"],
    );
    // wp_load_alloptions().
    let values: Vec<String> = ["yes", "on", "auto-on", "auto"]
        .iter()
        .map(|v| v.to_string())
        .collect();
    r.same(
        r.sent(|| {
            repo.autoloaded(&values).unwrap();
        }),
        [
            "SELECT option_name, option_value FROM stmt_options WHERE autoload IN ( 'yes', 'on', 'auto-on', 'auto' )"
        ]
    );
    // A filtered list is escaped as esc_sql() escapes it.
    r.same(
        r.sent(|| {
            repo.autoloaded(&["it's".into()]).unwrap();
        }),
        ["SELECT option_name, option_value FROM stmt_options WHERE autoload IN ( 'it\\'s' )"],
    );
    // An emptied list: implode() of nothing.
    r.same(
        r.sent(|| {
            repo.autoloaded(&[]).unwrap();
        }),
        ["SELECT option_name, option_value FROM stmt_options WHERE autoload IN ( '' )"],
    );
    // wp_load_alloptions()'s fallback.
    r.same(
        r.sent(|| {
            repo.all().unwrap();
        }),
        ["SELECT option_name, option_value FROM stmt_options"],
    );
    // wp_set_option_autoload_values().
    let mut change = Vec::new();
    r.same(
        r.sent(|| {
            change = repo
                .needing_autoload_change(&[
                    (Autoload::On, vec!["a".into(), "b".into()]),
                    (Autoload::Off, vec!["c".into()]),
                ])
                .unwrap();
        }),
        [
            "SELECT option_name FROM stmt_options WHERE autoload != 'on' AND option_name IN ('a','b') OR \
             autoload != 'off' AND option_name IN ('c')"
        ]
    );
    change.sort();
    assert_eq!(change, ["b", "c"]);
    r.same(
        r.sent(|| {
            assert_eq!(
                repo.set_autoload(&["b".into(), "c".into()], &Autoload::On)
                    .unwrap(),
                2
            );
        }),
        ["UPDATE stmt_options SET autoload = 'on' WHERE option_name IN ('b','c')"],
    );
    // update_option().
    r.same(
        r.sent(|| {
            repo.update(&name("a"), Some(&value("v2")), None).unwrap();
        }),
        ["UPDATE `stmt_options` SET `option_value` = 'v2' WHERE `option_name` = 'a'"],
    );
    r.same(
        r.sent(|| {
            repo.update(&name("a"), Some(&value("v3")), Some(&Autoload::Off))
                .unwrap();
        }),
        ["UPDATE `stmt_options` SET `option_value` = 'v3', `autoload` = 'off' WHERE `option_name` = 'a'"]
    );
    r.same(
        r.sent(|| {
            repo.update(&name("a"), None, None).unwrap();
        }),
        ["UPDATE `stmt_options` SET `option_value` = NULL WHERE `option_name` = 'a'"],
    );
    // delete_option().
    r.same(
        r.sent(|| {
            assert_eq!(repo.remove(&name("b")).unwrap(), 1);
        }),
        ["DELETE FROM `stmt_options` WHERE `option_name` = 'b'"],
    );
    r.finish();
}

#[test]
#[ignore = "needs MySQL: set SPEEDYSPEC_TEST_MYSQL_URL"]
fn sitemeta_statements_are_wordpress_text() {
    let _one = TABLES.lock().unwrap_or_else(|e| e.into_inner());
    let r = rig();
    let repo = SqlSitemetaRepository::new(r.db.clone());
    let meta = |key: &str, v: &str| NetworkMeta {
        network_id: 1,
        key: key.into(),
        value: value(v),
    };

    // add_network_option().
    r.same(
        r.sent(|| {
            assert!(repo.add(meta("k", "v")).unwrap());
        }),
        ["INSERT INTO `stmt_sitemeta` (`site_id`, `meta_key`, `meta_value`) VALUES (1, 'k', 'v')"],
    );
    repo.add(meta("j", "w")).unwrap();
    // get_network_option().
    r.same(
        r.sent(|| {
            repo.find(1, "k").unwrap();
        }),
        ["SELECT meta_value FROM stmt_sitemeta WHERE meta_key = 'k' AND site_id = 1"],
    );
    // wp_prime_network_option_caches().
    r.same(
        r.sent(|| {
            repo.find_many(1, &["k".into(), "j".into()]).unwrap();
        }),
        ["SELECT meta_key, meta_value FROM stmt_sitemeta WHERE meta_key IN ('k','j') AND site_id = 1"]
    );
    // delete_network_option()'s read.
    r.same(
        r.sent(|| {
            assert!(repo.exists(1, "k").unwrap());
        }),
        ["SELECT meta_id FROM stmt_sitemeta WHERE meta_key = 'k' AND site_id = 1"],
    );
    // update_network_option().
    r.same(
        r.sent(|| {
            assert_eq!(repo.update(meta("k", "v2")).unwrap(), 1);
        }),
        ["UPDATE `stmt_sitemeta` SET `meta_value` = 'v2' WHERE `site_id` = 1 AND `meta_key` = 'k'"],
    );
    // delete_network_option().
    r.same(
        r.sent(|| {
            assert_eq!(repo.remove(1, "k").unwrap(), 1);
        }),
        ["DELETE FROM `stmt_sitemeta` WHERE `meta_key` = 'k' AND `site_id` = 1"],
    );
    r.finish();
}

#[test]
#[ignore = "needs MySQL: set SPEEDYSPEC_TEST_MYSQL_URL"]
fn expired_transient_statements_are_wordpress_text() {
    let _one = TABLES.lock().unwrap_or_else(|e| e.into_inner());
    let r = rig();
    let purge = SqlExpiredTransients::new(r.db.clone());
    r.same(
        r.sent(|| {
            purge
                .purge_options(TransientPrefix::Transient, 1700000000)
                .unwrap();
        }),
        ["DELETE a, b FROM stmt_options a, stmt_options b\n\
          \t\t\tWHERE a.option_name LIKE '\\\\_transient\\\\_%'\n\
          \t\t\tAND a.option_name NOT LIKE '\\\\_transient\\\\_timeout\\\\_%'\n\
          \t\t\tAND b.option_name = CONCAT( '_transient_timeout_', SUBSTRING( a.option_name, 12 ) )\n\
          \t\t\tAND b.option_value < 1700000000"]
    );
    r.same(
        r.sent(|| {
            purge
                .purge_options(TransientPrefix::SiteTransient, 1700000000)
                .unwrap();
        }),
        ["DELETE a, b FROM stmt_options a, stmt_options b\n\
          \t\t\t\tWHERE a.option_name LIKE '\\\\_site\\\\_transient\\\\_%'\n\
          \t\t\t\tAND a.option_name NOT LIKE '\\\\_site\\\\_transient\\\\_timeout\\\\_%'\n\
          \t\t\t\tAND b.option_name = CONCAT( '_site_transient_timeout_', SUBSTRING( a.option_name, 17 ) )\n\
          \t\t\t\tAND b.option_value < 1700000000"]
    );
    r.same(
        r.sent(|| {
            purge.purge_sitemeta(1700000000).unwrap();
        }),
        ["DELETE a, b FROM stmt_sitemeta a, stmt_sitemeta b\n\
          \t\t\t\tWHERE a.meta_key LIKE '\\\\_site\\\\_transient\\\\_%'\n\
          \t\t\t\tAND a.meta_key NOT LIKE '\\\\_site\\\\_transient\\\\_timeout\\\\_%'\n\
          \t\t\t\tAND b.meta_key = CONCAT( '_site_transient_timeout_', SUBSTRING( a.meta_key, 17 ) )\n\
          \t\t\t\tAND b.meta_value < 1700000000"]
    );
    r.finish();
}
