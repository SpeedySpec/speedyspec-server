//! A `NativeWpdb` over in-memory SQLite (or a MySQL server when `SPEEDYSPEC_TEST_MYSQL_URL` is set), the hub's blogs
//! table, and a counting `NetworkOptions` fake.

#![allow(dead_code)]

use std::cell::{Cell, RefCell};
use std::collections::{BTreeMap, HashMap};
use std::rc::Rc;

use speedyspec_admin_members_contracts::{
    Access, Connection, DatabaseConnection, InstallationId, NetworkFacts, NewMember,
    TokenConnection,
};
use speedyspec_admin_members_sql::BlogSequence;
use speedyspec_data::{EngineConfig, EngineFactory};
use speedyspec_data_mysql::MySqlEngineFactory;
use speedyspec_data_query::EngineRegistry;
use speedyspec_data_sqlite::SqliteEngineFactory;
use speedyspec_wp_db::{MemoryWpdbHost, MemoryWpdbState, NativeWpdb, WpDbConfig, WpDbParts};
use speedyspec_wp_db_contracts::{QueryOutcome, WpValue};
use speedyspec_wp_hooks::{IgnoreDeprecations, WpHookApi};
use speedyspec_wp_hooks_memory::MemoryHookStore;
use speedyspec_wp_options_contracts::{NetworkOptions, OptionsError};

pub const PREFIX: &str = "wp_";

pub enum Engine {
    Sqlite,
    MySql,
}

pub struct Rig {
    pub db: Rc<NativeWpdb>,
    pub sequence: BlogSequence,
}

/// A fresh database with a `wp_users` placeholder, or `None` when the engine's URL is unset.
pub fn rig(engine: Engine) -> Option<Rig> {
    let (factory, url, options, sequence): (
        Rc<dyn EngineFactory>,
        String,
        BTreeMap<String, String>,
        _,
    ) = match engine {
        Engine::MySql => (
            Rc::new(MySqlEngineFactory),
            std::env::var("SPEEDYSPEC_TEST_MYSQL_URL").ok()?,
            BTreeMap::new(),
            BlogSequence::MySql,
        ),
        Engine::Sqlite => (
            Rc::new(SqliteEngineFactory),
            "sqlite://:memory:".into(),
            BTreeMap::from([("database".into(), "speedyspec_test".into())]),
            BlogSequence::Sqlite,
        ),
    };
    let name = match engine {
        Engine::MySql => url.rsplit('/').next().unwrap_or_default().to_string(),
        Engine::Sqlite => "speedyspec_test".to_string(),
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
            name,
            host: "localhost".into(),
            charset: Some("utf8mb4".into()),
            collate: None,
            table_prefix: PREFIX.into(),
        },
    }));
    db.db_connect(true).unwrap();
    db.set_prefix(PREFIX, true).unwrap();
    for table in [
        "speedyspec_members",
        "speedyspec_member_grants",
        "speedyspec_member_links",
        "blogs",
    ] {
        db.query(&format!("DROP TABLE IF EXISTS {PREFIX}{table}"))
            .unwrap();
    }
    Some(Rig { db, sequence })
}

impl Rig {
    /// A `wp_blogs` table holding blogs 1 to `count`.
    pub fn blogs(&self, count: u64) {
        // WordPress's own DDL: the SQLite engine translates `auto_increment` to `AUTOINCREMENT`.
        let ddl = format!(
            "CREATE TABLE {PREFIX}blogs (blog_id bigint(20) NOT NULL auto_increment, \
             domain varchar(200) NOT NULL default '', PRIMARY KEY (blog_id))"
        );
        self.db.query(&ddl).unwrap();
        for _ in 0..count {
            self.db
                .query(&format!("INSERT INTO {PREFIX}blogs (domain) VALUES ('x')"))
                .unwrap();
        }
    }

    /// The id the next `wp_blogs` insert gets.
    pub fn next_blog_id(&self) -> u64 {
        self.db
            .query(&format!(
                "INSERT INTO {PREFIX}blogs (domain) VALUES ('probe')"
            ))
            .unwrap();
        let sql = format!("SELECT MAX(blog_id) AS n FROM {PREFIX}blogs");
        match self.db.query_bytes(sql.as_bytes()).unwrap() {
            QueryOutcome::Rows(rows) => {
                let n = rows[0].get("n").unwrap().clone().unwrap();
                String::from_utf8(n).unwrap().parse().unwrap()
            }
            other => panic!("not rows: {other:?}"),
        }
    }

    /// The rows in a table.
    pub fn count(&self, table: &str) -> u64 {
        let sql = format!("SELECT COUNT(*) AS n FROM {PREFIX}{table}");
        match self.db.query_bytes(sql.as_bytes()).unwrap() {
            QueryOutcome::Rows(rows) => {
                let n = rows[0].get("n").unwrap().clone().unwrap();
                String::from_utf8(n).unwrap().parse().unwrap()
            }
            other => panic!("not rows: {other:?}"),
        }
    }

    pub fn exists(&self, table: &str) -> bool {
        self.db
            .query_bytes(format!("SELECT 1 FROM {PREFIX}{table} LIMIT 1").as_bytes())
            .is_ok()
    }
}

pub fn installation(n: u8) -> InstallationId {
    InstallationId::parse(&format!("00000000-0000-4000-8000-0000000000{n:02x}")).unwrap()
}

pub fn database_member(n: u8) -> NewMember {
    NewMember {
        installation: installation(n),
        name: format!("Member {n}"),
        home: format!("https://m{n}.example.test"),
        site_url: format!("https://m{n}.example.test"),
        network: None,
        connection: Connection::Database(DatabaseConnection {
            host: "db.internal".into(),
            database: format!("m{n}"),
            user: "hub".into(),
            table_prefix: "wp_".into(),
            charset: Some("utf8mb4".into()),
            collate: None,
            access: Access::ReadWrite,
        }),
    }
}

pub fn network_member(n: u8) -> NewMember {
    let mut member = database_member(n);
    member.network = Some(NetworkFacts {
        subdomain_install: true,
        domain: "net.example.test".into(),
        path: "/".into(),
        site_id: 1,
        blog_id: 1,
    });
    member
}

pub fn token_member(n: u8) -> NewMember {
    let mut member = database_member(n);
    member.connection = Connection::Token(TokenConnection {
        admin_api: "https://api.example.test".into(),
        rest_root: "/wp-json/".into(),
    });
    member
}

/// `NetworkOptions` as a map that counts its reads and writes.
#[derive(Default)]
pub struct CountingOptions {
    pub values: RefCell<HashMap<String, WpValue>>,
    pub reads: Cell<u32>,
    pub writes: Cell<u32>,
}

impl NetworkOptions for CountingOptions {
    fn get_network_option(
        &self,
        _: Option<u64>,
        name: &str,
        default: Option<WpValue>,
    ) -> Result<WpValue, OptionsError> {
        self.reads.set(self.reads.get() + 1);
        Ok(self
            .values
            .borrow()
            .get(name)
            .cloned()
            .unwrap_or_else(|| default.unwrap_or(WpValue::Bool(false))))
    }

    fn add_network_option(
        &self,
        id: Option<u64>,
        name: &str,
        value: WpValue,
    ) -> Result<bool, OptionsError> {
        if self.values.borrow().contains_key(name) {
            return Ok(false);
        }
        self.update_network_option(id, name, value)
    }

    fn update_network_option(
        &self,
        _: Option<u64>,
        name: &str,
        value: WpValue,
    ) -> Result<bool, OptionsError> {
        self.writes.set(self.writes.get() + 1);
        self.values.borrow_mut().insert(name.to_string(), value);
        Ok(true)
    }

    fn delete_network_option(&self, _: Option<u64>, name: &str) -> Result<bool, OptionsError> {
        Ok(self.values.borrow_mut().remove(name).is_some())
    }
}
