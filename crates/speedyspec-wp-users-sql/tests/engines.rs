//! `SqlUserRepository` over `NativeWpdb` on every engine: the conformance suites, MySQL's collation, the statement
//! text the `query` filter sees, and hook failures. MySQL and PostgreSQL run when `SPEEDYSPEC_TEST_MYSQL_URL` or
//! `SPEEDYSPEC_TEST_POSTGRES_URL` is set, and print `skipped` otherwise.

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::rc::Rc;
use std::sync::Mutex;

use speedyspec_data::{EngineConfig, EngineFactory};
use speedyspec_data_mysql::MySqlEngineFactory;
use speedyspec_data_postgres::PostgresEngineFactory;
use speedyspec_data_query::EngineRegistry;
use speedyspec_data_sqlite::SqliteEngineFactory;
use speedyspec_wp_db::{MemoryWpdbHost, MemoryWpdbState, NativeWpdb, WpDbConfig, WpDbParts};
use speedyspec_wp_db_contracts::{WpValue, take_hook_error};
use speedyspec_wp_hooks::{IgnoreDeprecations, WpHookApi};
use speedyspec_wp_hooks_contracts::{Callback, HookError, HookName};
use speedyspec_wp_hooks_memory::MemoryHookStore;
use speedyspec_wp_users_contracts::conformance::{
    mysql_user_suite, user_extra_columns_suite, user_multisite_suite, user_repository_suite,
};
use speedyspec_wp_users_contracts::{User, UserError, UserField, UserId, UserRepository};
use speedyspec_wp_users_sql::SqlUserRepository;

/// The tests share the users table: one at a time.
static TABLES: Mutex<()> = Mutex::new(());

#[derive(Clone, Copy, PartialEq)]
enum Engine {
    MySql,
    Sqlite,
    Postgres,
}

impl Engine {
    fn name(self) -> &'static str {
        match self {
            Engine::MySql => "mysql",
            Engine::Sqlite => "sqlite",
            Engine::Postgres => "postgres",
        }
    }
}

const PG_SCHEMA: &str = "t_users_engines";

/// The columns a table has beyond schema.php's single-site ones.
#[derive(Clone, Copy)]
enum Shape {
    Single,
    Multisite,
    Extra,
}

/// `wp_users`, as `wp-admin/includes/schema.php` creates it (WordPress 7.2-RC2), in `shape`.
fn users_table(shape: Shape) -> String {
    let more = match shape {
        Shape::Single => "",
        Shape::Multisite => {
            "spam tinyint(2) NOT NULL default '0', deleted tinyint(2) NOT NULL default '0', "
        }
        Shape::Extra => "plugin_col varchar(20) NULL default NULL, ",
    };
    format!(
        "CREATE TABLE wp_users (ID bigint(20) unsigned NOT NULL auto_increment, \
         user_login varchar(60) NOT NULL default '', user_pass varchar(255) NOT NULL default '', \
         user_nicename varchar(50) NOT NULL default '', user_email varchar(100) NOT NULL default '', \
         user_url varchar(100) NOT NULL default '', \
         user_registered datetime NOT NULL default '0000-00-00 00:00:00', \
         user_activation_key varchar(255) NOT NULL default '', user_status int(11) NOT NULL default '0', \
         display_name varchar(250) NOT NULL default '', {more}PRIMARY KEY (ID), KEY user_login_key (user_login), \
         KEY user_nicename (user_nicename), KEY user_email (user_email)) \
         DEFAULT CHARSET=utf8mb4 COLLATE=utf8mb4_unicode_520_ci"
    )
}

struct Rig {
    db: Rc<NativeWpdb>,
    hooks: Rc<WpHookApi>,
    repo: SqlUserRepository,
}

fn rig(engine: Engine, shape: Shape) -> Option<Rig> {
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
    let database = match engine {
        Engine::MySql => url.rsplit('/').next().unwrap_or_default().to_string(),
        _ => "speedyspec_test".to_string(),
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
            user: String::new(),
            password: String::new(),
            name: database,
            host: "localhost".into(),
            charset: Some("utf8mb4".into()),
            collate: None,
            table_prefix: "wp_".into(),
        },
    }));
    db.db_connect(true).unwrap();
    db.set_prefix("wp_", true).unwrap();
    db.query("DROP TABLE IF EXISTS wp_users").unwrap();
    db.query(&users_table(shape)).unwrap();
    let repo = SqlUserRepository::new(db.clone(), engine.name());
    Some(Rig { db, hooks, repo })
}

fn text(bytes: &[u8]) -> WpValue {
    match String::from_utf8(bytes.to_vec()) {
        Ok(t) => WpValue::Str(t),
        Err(e) => WpValue::Bytes(e.into_bytes()),
    }
}

/// Writes `rows` as `wp_insert_user()` would leave them, past the repository.
fn seed(db: &NativeWpdb, rows: &[User]) {
    for user in rows {
        let mut columns = vec![
            "ID".to_string(),
            "user_login".into(),
            "user_pass".into(),
            "user_nicename".into(),
            "user_email".into(),
            "user_url".into(),
            "user_registered".into(),
            "user_activation_key".into(),
            "user_status".into(),
            "display_name".into(),
        ];
        let mut args = vec![
            WpValue::Int(user.id.0),
            text(&user.login),
            text(user.pass.expose()),
            text(&user.nicename),
            text(&user.email),
            text(&user.url),
            text(&user.registered),
            text(user.activation_key.expose()),
            WpValue::Int(user.status),
            text(&user.display_name),
        ];
        if let (Some(spam), Some(deleted)) = (user.spam, user.deleted) {
            columns.extend(["spam".into(), "deleted".into()]);
            args.extend([WpValue::Int(spam), WpValue::Int(deleted)]);
        }
        let mut placeholders: Vec<&str> = args
            .iter()
            .map(|a| match a {
                WpValue::Int(_) => "%d",
                _ => "%s",
            })
            .collect();
        for (name, value) in &user.extra {
            columns.push(String::from_utf8_lossy(name).into_owned());
            match value {
                Some(v) => {
                    args.push(text(v));
                    placeholders.push("%s");
                }
                None => placeholders.push("NULL"),
            }
        }
        let template = format!(
            "INSERT INTO wp_users ({}) VALUES ({})",
            columns.join(", "),
            placeholders.join(", ")
        );
        let sql = db.prepare(Some(template.as_bytes()), &args).unwrap();
        db.query_bytes(&sql).unwrap();
    }
}

fn on(engine: Engine, shape: Shape, test: impl FnOnce(Rig)) {
    let _one = TABLES.lock().unwrap_or_else(|e| e.into_inner());
    match rig(engine, shape) {
        Some(rig) => test(rig),
        None => println!("skipped: no {} URL is set", engine.name()),
    }
}

/// Runs a suite on `engine`, each call over a freshly seeded table.
fn suites(engine: Engine) {
    for (shape, suite) in [
        (
            Shape::Single,
            user_repository_suite as fn(&dyn Fn(&[User]) -> Box<dyn UserRepository>),
        ),
        (Shape::Extra, user_extra_columns_suite),
        (Shape::Multisite, user_multisite_suite),
    ] {
        let _one = TABLES.lock().unwrap_or_else(|e| e.into_inner());
        if std::env::var("SPEEDYSPEC_TEST_MYSQL_URL").is_err() && engine == Engine::MySql
            || std::env::var("SPEEDYSPEC_TEST_POSTGRES_URL").is_err() && engine == Engine::Postgres
        {
            println!("skipped: no {} URL is set", engine.name());
            return;
        }
        suite(&|rows: &[User]| -> Box<dyn UserRepository> {
            let rig = rig(engine, shape).expect("the engine is set");
            seed(&rig.db, rows);
            assert_eq!(rig.repo.engine(), engine.name());
            Box::new(rig.repo)
        });
    }
}

#[test]
fn suites_on_sqlite() {
    suites(Engine::Sqlite);
}

#[test]
fn suites_on_mysql() {
    suites(Engine::MySql);
}

#[test]
fn suites_on_postgres() {
    suites(Engine::Postgres);
}

#[test]
fn mysql_collation() {
    let _one = TABLES.lock().unwrap_or_else(|e| e.into_inner());
    if std::env::var("SPEEDYSPEC_TEST_MYSQL_URL").is_err() {
        println!("skipped: no mysql URL is set");
        return;
    }
    mysql_user_suite(&|rows: &[User]| -> Box<dyn UserRepository> {
        let rig = rig(Engine::MySql, Shape::Single).expect("MySQL is set");
        seed(&rig.db, rows);
        Box::new(rig.repo)
    });
}

/// The statements the `query` filter sees are WordPress's: class-wp-user.php L265-L270 and pluggable.php L142-L144.
#[test]
fn statement_text() {
    on(Engine::Sqlite, Shape::Single, |rig| {
        let sent: Rc<RefCell<Vec<String>>> = Rc::default();
        let log = sent.clone();
        rig.hooks
            .add_filter(
                &HookName::from("query"),
                Callback::rust("record", move |args: &[WpValue]| {
                    let query = args.first().cloned().unwrap_or(WpValue::Null);
                    if let WpValue::Str(text) = &query {
                        log.borrow_mut().push(text.clone());
                    }
                    Ok(query)
                }),
                &WpValue::Int(10),
                1,
            )
            .unwrap();
        rig.repo.find_by(UserField::Id, b"5").unwrap();
        rig.repo.find_by(UserField::Login, b"o'brien").unwrap();
        rig.repo.find_by(UserField::Slug, b"ed").unwrap();
        rig.repo
            .find_by(UserField::Email, b"ed@example.org")
            .unwrap();
        rig.repo.find_many(&[UserId(3), UserId(7)]).unwrap();
        rig.repo.find_many(&[]).unwrap();
        let sent: Vec<String> = sent
            .borrow()
            .iter()
            .filter(|q| !q.starts_with("SHOW "))
            .cloned()
            .collect();
        assert_eq!(
            sent,
            [
                "SELECT * FROM wp_users WHERE ID = '5' LIMIT 1",
                "SELECT * FROM wp_users WHERE user_login = 'o\\'brien' LIMIT 1",
                "SELECT * FROM wp_users WHERE user_nicename = 'ed' LIMIT 1",
                "SELECT * FROM wp_users WHERE user_email = 'ed@example.org' LIMIT 1",
                "SELECT * FROM wp_users WHERE ID IN (3,7)",
            ]
        );
    });
}

#[test]
fn hook_failure_surfaces() {
    on(Engine::Sqlite, Shape::Single, |rig| {
        let _ = take_hook_error();
        rig.hooks
            .add_filter(
                &HookName::from("query"),
                Callback::rust("throws", |_: &[WpValue]| Err(HookError::message("boom"))),
                &WpValue::Int(10),
                1,
            )
            .unwrap();
        let failed = rig.repo.find_by(UserField::Id, b"1");
        assert!(
            matches!(failed, Err(UserError::Hook(ref e)) if e == "boom"),
            "{failed:?}"
        );
        assert_eq!(take_hook_error().map(|e| e.message), Some("boom".into()));
        let failed = rig.repo.find_many(&[UserId(1)]);
        assert!(matches!(failed, Err(UserError::Hook(_))), "{failed:?}");
        assert!(take_hook_error().is_some());
    });
}

/// The writes' statements are RC2's byte for byte, each sent once through the `query` filter: `$wpdb->insert()` and
/// `$wpdb->update()` with no formats (user.php L2662-L2669), `$wpdb->delete()` (wp-admin/includes/user.php L452) and
/// the nicename lookup (user.php L2392-L2396).
#[test]
fn write_statement_text() {
    use speedyspec_php_serialize::PhpValue;
    use speedyspec_wp_users_contracts::UserChanges;
    on(Engine::Sqlite, Shape::Multisite, |rig| {
        let sent: Rc<RefCell<Vec<String>>> = Rc::default();
        let log = sent.clone();
        rig.hooks
            .add_filter(
                &HookName::from("query"),
                Callback::rust("record", move |args: &[WpValue]| {
                    let query = args.first().cloned().unwrap_or(WpValue::Null);
                    if let WpValue::Str(text) = &query {
                        log.borrow_mut().push(text.clone());
                    }
                    Ok(query)
                }),
                &WpValue::Int(10),
                1,
            )
            .unwrap();
        let s = |t: &str| PhpValue::Str(t.as_bytes().to_vec());
        let row = UserChanges(vec![
            (b"user_pass".to_vec(), s("$wp$2y$10$hash")),
            (b"user_nicename".to_vec(), s("o-brien")),
            (b"user_email".to_vec(), s("o@example.org")),
            (b"user_url".to_vec(), s("")),
            (b"user_registered".to_vec(), s("2026-01-01 00:00:00")),
            (b"user_activation_key".to_vec(), s("")),
            (b"display_name".to_vec(), s("O'Brien")),
            (b"user_login".to_vec(), s("o'brien")),
            (b"spam".to_vec(), PhpValue::Bool(false)),
        ]);
        let id = rig.repo.insert(&row).unwrap();
        assert_eq!(id, UserId(1));
        rig.repo
            .update(
                UserId(1),
                &UserChanges(vec![
                    (b"display_name".to_vec(), s("Ed")),
                    (b"spam".to_vec(), PhpValue::Bool(true)),
                ]),
            )
            .unwrap();
        assert_eq!(
            rig.repo.nicename_owner(b"o-brien", b"someone").unwrap(),
            Some(UserId(1))
        );
        assert!(rig.repo.delete(UserId(1)).unwrap());
        assert!(!rig.repo.delete(UserId(1)).unwrap());
        let sent: Vec<String> = sent
            .borrow()
            .iter()
            .filter(|q| !q.starts_with("SHOW ") && !q.starts_with("DESCRIBE "))
            .cloned()
            .collect();
        assert_eq!(
            sent,
            [
                "INSERT INTO `wp_users` (`user_pass`, `user_nicename`, `user_email`, `user_url`, `user_registered`, \
                 `user_activation_key`, `display_name`, `user_login`, `spam`) VALUES ('$wp$2y$10$hash', 'o-brien', \
                 'o@example.org', '', '2026-01-01 00:00:00', '', 'O\\'Brien', 'o\\'brien', '')",
                "UPDATE `wp_users` SET `display_name` = 'Ed', `spam` = '1' WHERE `ID` = '1'",
                "SELECT ID FROM wp_users WHERE user_nicename = 'o-brien' AND user_login != 'someone' LIMIT 1",
                "DELETE FROM `wp_users` WHERE `ID` = '1'",
                "DELETE FROM `wp_users` WHERE `ID` = '1'",
            ]
        );
    });
}
