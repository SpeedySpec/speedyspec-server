//! The journal store on SQLite, through the native `Wpdb` (MySQL runs in the runtime test).

use std::collections::BTreeMap;
use std::rc::Rc;

use speedyspec_admin_contracts::AdminReply;
use speedyspec_admin_journal_contracts::{
    CLAIM_TTL_SECS, Claim, EntryId, EntryResult, EntryStatus, EntryTransaction, JournalEntry,
    JournalStore,
};
use speedyspec_admin_journal_sql::{
    JournalSchema, SCHEMA_VERSION, SqlEntryTransaction, SqlJournalStore, TABLE, VERSION_OPTION,
    create_table_sql,
};
use speedyspec_data::{EngineConfig, EngineFactory};
use speedyspec_data_query::EngineRegistry;
use speedyspec_data_sqlite::SqliteEngineFactory;
use speedyspec_operation_contracts::Value;
use speedyspec_wp_db::{MemoryWpdbHost, MemoryWpdbState, NativeWpdb, WpDbConfig, WpDbParts};
use speedyspec_wp_hooks::{IgnoreDeprecations, WpHookApi};
use speedyspec_wp_hooks_memory::MemoryHookStore;

const PREFIX: &str = "wpj_";

struct Fixture {
    db: Rc<NativeWpdb>,
    store: SqlJournalStore,
}

/// A fresh in-memory database with the options table, the journal migrated and a store over it.
fn fixture() -> Fixture {
    let f = bare();
    assert!(JournalSchema::new(f.db.clone()).migrate().unwrap());
    f
}

/// The same without the journal table: the store has to make it.
fn bare() -> Fixture {
    let registry = EngineRegistry::new();
    registry.register_factory(Rc::new(SqliteEngineFactory) as Rc<dyn EngineFactory>);
    registry
        .configure(EngineConfig {
            name: "default".into(),
            url: "sqlite://:memory:".into(),
            options: BTreeMap::from([("database".into(), "speedyspec_test".into())]),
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
    db.query(&format!(
        "CREATE TABLE {PREFIX}options (option_id bigint(20) unsigned NOT NULL auto_increment, \
         option_name varchar(191) NOT NULL default '', option_value longtext NOT NULL, \
         autoload varchar(20) NOT NULL default 'yes', PRIMARY KEY (option_id), UNIQUE KEY option_name (option_name), \
         KEY autoload (autoload)) DEFAULT CHARSET=utf8mb4 COLLATE=utf8mb4_unicode_520_ci"
    ))
    .unwrap();
    let store = SqlJournalStore::new(db.clone());
    Fixture { db, store }
}

fn uuid(n: u32) -> String {
    format!("00000000-0000-4000-8000-{n:012x}")
}

fn id(n: u32) -> EntryId {
    EntryId::parse(&uuid(n)).unwrap()
}

fn entry_with(n: u32, body: Value) -> JournalEntry {
    JournalEntry::from_value(&Value::map([
        ("id", Value::from(uuid(n))),
        ("route", Value::from("ss-admin-api/options-update")),
        ("params", Value::map([("body", body)])),
        ("createdAt", Value::from("2026-12-01T10:00:00.000Z")),
        ("clientNow", Value::from("2026-12-01T10:00:05.000Z")),
    ]))
    .unwrap()
}

fn entry(n: u32) -> JournalEntry {
    entry_with(n, Value::map([("blogname", Value::from("Hello"))]))
}

fn result(n: u32, status: EntryStatus, as_of_ms: i64) -> EntryResult {
    EntryResult {
        id: id(n),
        status,
        as_of_ms,
        result: Some(AdminReply {
            status: 200,
            body: Value::map([("ok", Value::Bool(true))]),
            headers: Vec::new(),
        }),
        diff: None,
        error: None,
    }
}

/// Claims entry `n` for `user` as of `as_of` and records it as `status`.
fn put(f: &Fixture, n: u32, user: u64, as_of: i64, status: EntryStatus, at: i64) {
    assert_eq!(
        f.store.claim(&entry(n), user, as_of, at).unwrap(),
        Claim::Claimed
    );
    f.store
        .record(&id(n), status, &result(n, status, as_of), at)
        .unwrap();
}

fn count(f: &Fixture, sql: &str) -> i64 {
    f.db.query(sql).unwrap();
    f.db.get_var(0, 0)
        .map(|v| String::from_utf8(v).unwrap().parse().unwrap())
        .unwrap_or(0)
}

#[test]
fn migrate_creates_once() {
    let f = fixture();
    let schema = JournalSchema::new(f.db.clone());
    // The fixture migrated once already.
    assert!(!schema.migrate().unwrap());
    assert!(!schema.migrate().unwrap());
    assert_eq!(f.db_option(), SCHEMA_VERSION.to_string());
    assert!(create_table_sql("t").contains("CREATE TABLE IF NOT EXISTS t ("));
    assert_eq!(TABLE, "speedyspec_admin_journal");
}

impl Fixture {
    fn db_option(&self) -> String {
        self.db
            .query(&format!(
                "SELECT option_value FROM {PREFIX}options WHERE option_name = '{VERSION_OPTION}'"
            ))
            .unwrap();
        String::from_utf8(self.db.get_var(0, 0).unwrap()).unwrap()
    }
}

#[test]
fn claim_then_duplicate() {
    let f = fixture();
    assert_eq!(
        f.store.claim(&entry(1), 7, 1000, 2000).unwrap(),
        Claim::Claimed
    );
    let Claim::Existing(existing) = f.store.claim(&entry(1), 7, 1000, 2001).unwrap() else {
        panic!("the second claim of an id must see the row");
    };
    assert_eq!(existing.status, EntryStatus::Applying);
    assert_eq!(existing.user, 7);
    assert_eq!(existing.entry, entry(1));
    assert_eq!(existing.received_ms, 2000);
}

#[test]
fn claim_stale_reclaimed_same_user_only() {
    let f = fixture();
    let ttl = CLAIM_TTL_SECS * 1000;
    assert_eq!(
        f.store.claim(&entry(1), 7, 1000, 10_000).unwrap(),
        Claim::Claimed
    );
    // Fresh: not taken over.
    assert!(matches!(
        f.store.claim(&entry(1), 7, 1000, 10_000 + ttl - 1).unwrap(),
        Claim::Existing(_)
    ));
    // Stale but another user's: left alone.
    let Claim::Existing(other) = f.store.claim(&entry(1), 8, 1000, 10_000 + ttl + 1).unwrap()
    else {
        panic!("another user must not take the claim over");
    };
    assert_eq!(other.user, 7);
    // Stale and the same user's: re-claimed, and the time moves.
    assert_eq!(
        f.store.claim(&entry(1), 7, 1000, 10_000 + ttl + 1).unwrap(),
        Claim::Claimed
    );
    assert_eq!(
        f.store.find(&id(1)).unwrap().unwrap().updated_ms,
        10_000 + ttl + 1
    );
    // And now it is fresh again.
    assert!(matches!(
        f.store.claim(&entry(1), 7, 1000, 10_000 + ttl + 2).unwrap(),
        Claim::Existing(_)
    ));
}

#[test]
fn record_and_find_round_trip() {
    let f = fixture();
    assert_eq!(f.store.find(&id(1)).unwrap(), None);
    put(&f, 1, 7, 1000, EntryStatus::Applied, 3000);
    let stored = f.store.find(&id(1)).unwrap().unwrap();
    assert_eq!(stored.entry, entry(1));
    assert_eq!(stored.user, 7);
    assert_eq!(stored.as_of_ms, 1000);
    assert_eq!(stored.status, EntryStatus::Applied);
    assert_eq!(stored.result, Some(result(1, EntryStatus::Applied, 1000)));
    assert_eq!(stored.received_ms, 3000);
    assert_eq!(stored.updated_ms, 3000);
    // The row's status is authoritative: a discarded entry keeps its held result.
    f.store
        .record(
            &id(1),
            EntryStatus::Discarded,
            &result(1, EntryStatus::NeedsReview, 1000),
            4000,
        )
        .unwrap();
    let stored = f.store.find(&id(1)).unwrap().unwrap();
    assert_eq!(stored.status, EntryStatus::Discarded);
    assert_eq!(stored.result.unwrap().status, EntryStatus::NeedsReview);
    // A row that was never claimed cannot be recorded.
    assert!(
        f.store
            .record(
                &id(9),
                EntryStatus::Applied,
                &result(9, EntryStatus::Applied, 1),
                1
            )
            .is_err()
    );
}

#[test]
fn held_pages_and_counts() {
    let f = fixture();
    // Five held rows for user 7 with as-of 500..100 (inserted out of order), one applied.
    for (n, as_of) in [(1, 500), (2, 400), (3, 300), (4, 200), (5, 100)] {
        put(&f, n, 7, as_of, EntryStatus::NeedsReview, 9000);
    }
    put(&f, 6, 7, 50, EntryStatus::Applied, 9000);
    let held = [EntryStatus::NeedsReview, EntryStatus::Refused];
    let ids = |page, per| {
        let (rows, total) = f.store.held(7, &held, page, per).unwrap();
        (
            rows.iter().map(|r| r.entry.id.clone()).collect::<Vec<_>>(),
            total,
        )
    };
    assert_eq!(ids(1, 2), (vec![id(5), id(4)], 5));
    assert_eq!(ids(2, 2), (vec![id(3), id(2)], 5));
    assert_eq!(ids(3, 2), (vec![id(1)], 5));
    assert_eq!(ids(4, 2), (vec![], 5));
    // Page 0 is page 1; per_page 0 is 1.
    assert_eq!(ids(0, 2).0, vec![id(5), id(4)]);
    assert_eq!(ids(1, 0).0, vec![id(5)]);
    // Ties on as-of order by id.
    put(&f, 7, 7, 100, EntryStatus::Refused, 9000);
    assert_eq!(ids(1, 2).0, vec![id(5), id(7)]);
    // Statuses filter; an empty list matches nothing.
    assert_eq!(
        f.store.held(7, &[EntryStatus::Applied], 1, 10).unwrap().1,
        1
    );
    assert_eq!(f.store.held(7, &[], 1, 10).unwrap().1, 0);
    // A huge page does not wrap the offset (u64 arithmetic), it is simply empty.
    assert_eq!(
        f.store.held(7, &held, u32::MAX, u32::MAX).unwrap(),
        (vec![], 6)
    );
}

#[test]
fn held_excludes_other_users() {
    let f = fixture();
    put(&f, 1, 7, 100, EntryStatus::NeedsReview, 9000);
    put(&f, 2, 8, 100, EntryStatus::NeedsReview, 9000);
    let (rows, total) = f.store.held(7, &[EntryStatus::NeedsReview], 1, 10).unwrap();
    assert_eq!((rows.len(), total), (1, 1));
    assert_eq!(rows[0].user, 7);
    assert_eq!(
        f.store
            .held(9, &[EntryStatus::NeedsReview], 1, 10)
            .unwrap()
            .1,
        0
    );
}

#[test]
fn reclaim_moves_once() {
    let f = fixture();
    put(&f, 1, 7, 100, EntryStatus::Refused, 1000);
    // Not the owner, or in another status: no.
    assert!(
        !f.store
            .reclaim(&id(1), 8, &[EntryStatus::Refused], 2000)
            .unwrap()
    );
    assert!(
        !f.store
            .reclaim(&id(1), 7, &[EntryStatus::NeedsReview], 2000)
            .unwrap()
    );
    assert!(!f.store.reclaim(&id(1), 7, &[], 2000).unwrap());
    assert!(
        !f.store
            .reclaim(&id(2), 7, &[EntryStatus::Refused], 2000)
            .unwrap()
    );
    // One of several statuses: the first call wins, the second finds the row Applying.
    let from = [EntryStatus::NeedsReview, EntryStatus::Refused];
    assert!(f.store.reclaim(&id(1), 7, &from, 2000).unwrap());
    assert!(!f.store.reclaim(&id(1), 7, &from, 2001).unwrap());
    let stored = f.store.find(&id(1)).unwrap().unwrap();
    assert_eq!(stored.status, EntryStatus::Applying);
    assert_eq!(stored.updated_ms, 2000);
}

#[test]
fn purge_removes_finished_refused_and_stale_claims() {
    let f = fixture();
    put(&f, 1, 7, 1, EntryStatus::Applied, 100);
    put(&f, 2, 7, 1, EntryStatus::Merged, 100);
    put(&f, 3, 7, 1, EntryStatus::Failed, 100);
    put(&f, 4, 7, 1, EntryStatus::Discarded, 100);
    put(&f, 5, 7, 1, EntryStatus::NeedsReview, 100);
    put(&f, 6, 7, 1, EntryStatus::Refused, 100);
    assert_eq!(f.store.claim(&entry(7), 7, 1, 100).unwrap(), Claim::Claimed);
    put(&f, 8, 7, 1, EntryStatus::Applied, 500);
    put(&f, 9, 7, 1, EntryStatus::Refused, 500);
    assert_eq!(
        f.store.claim(&entry(10), 7, 1, 500).unwrap(),
        Claim::Claimed
    );
    // Updated before 500: the finished rows, the refused one (a client that never resent it) and the abandoned claim
    // go. Rows held for review stay until resolved or discarded; the boundary rows (updated at 500) stay.
    assert_eq!(f.store.purge(500, 100).unwrap(), 6);
    for n in [1, 2, 3, 4, 6, 7] {
        assert_eq!(f.store.find(&id(n)).unwrap(), None, "row {n}");
    }
    for n in [5, 8, 9, 10] {
        assert!(f.store.find(&id(n)).unwrap().is_some(), "row {n}");
    }
    assert_eq!(f.store.purge(500, 100).unwrap(), 0);
}

#[test]
fn purge_respects_limit() {
    let f = fixture();
    for n in 1..=5 {
        put(&f, n, 7, 1, EntryStatus::Applied, 100 + i64::from(n));
    }
    assert_eq!(f.store.purge(1000, 2).unwrap(), 2);
    // The oldest go first.
    assert_eq!(f.store.find(&id(1)).unwrap(), None);
    assert_eq!(f.store.find(&id(2)).unwrap(), None);
    assert!(f.store.find(&id(3)).unwrap().is_some());
    assert_eq!(f.store.purge(1000, 0).unwrap(), 0);
    assert_eq!(f.store.purge(1000, 10).unwrap(), 3);
}

#[test]
fn transaction_rollback_drops_record() {
    let f = fixture();
    let tx = SqlEntryTransaction::new(f.db.clone());
    put(&f, 1, 7, 1, EntryStatus::Applied, 100);
    tx.begin().unwrap();
    assert_eq!(f.store.claim(&entry(2), 7, 1, 100).unwrap(), Claim::Claimed);
    f.store
        .record(
            &id(2),
            EntryStatus::Applied,
            &result(2, EntryStatus::Applied, 1),
            101,
        )
        .unwrap();
    tx.rollback();
    assert_eq!(f.store.find(&id(2)).unwrap(), None);
    assert!(f.store.find(&id(1)).unwrap().is_some());

    tx.begin().unwrap();
    assert_eq!(f.store.claim(&entry(3), 7, 1, 100).unwrap(), Claim::Claimed);
    tx.commit().unwrap();
    // A rollback after the commit has nothing to undo.
    tx.rollback();
    assert!(f.store.find(&id(3)).unwrap().is_some());
    assert_eq!(
        count(&f, &format!("SELECT COUNT(*) FROM {PREFIX}{TABLE}")),
        2
    );
}

#[test]
fn entry_json_survives_unicode_and_quotes() {
    let f = fixture();
    let text = "it's a \"quote\" \\ back\\slash 100% %s %d 🚀 Café \n line2 \t tab";
    let body = Value::map([
        ("blogname", Value::from(text)),
        (
            "list",
            Value::List(vec![
                Value::Int(1),
                Value::Null,
                Value::Bool(true),
                Value::Float(1.5),
            ]),
        ),
        ("zeta", Value::from("last")),
        ("alpha", Value::from("first")),
    ]);
    let sent = entry_with(1, body);
    assert_eq!(f.store.claim(&sent, 7, 1, 100).unwrap(), Claim::Claimed);
    let mut held = result(1, EntryStatus::NeedsReview, 1);
    held.error = Some(Value::map([("message", Value::from(text))]));
    f.store
        .record(&id(1), EntryStatus::NeedsReview, &held, 101)
        .unwrap();
    let stored = f.store.find(&id(1)).unwrap().unwrap();
    assert_eq!(stored.entry, sent);
    assert_eq!(stored.result, Some(held));
}

/// A reply holding bytes (a route that answers a file's contents): recorded with the bytes as base64 text, rather than
/// failing the record after the route succeeded.
#[test]
fn binary_in_a_result_is_stored_as_base64() {
    let f = fixture();
    assert_eq!(f.store.claim(&entry(1), 7, 1, 100).unwrap(), Claim::Claimed);
    let mut sent = result(1, EntryStatus::Applied, 1);
    sent.result = Some(AdminReply {
        status: 200,
        body: Value::map([
            ("bytes", Value::Binary(b"\x00\xffhi!".to_vec())),
            ("empty", Value::Binary(Vec::new())),
            ("one", Value::Binary(b"a".to_vec())),
            ("two", Value::Binary(b"ab".to_vec())),
        ]),
        headers: Vec::new(),
    });
    f.store
        .record(&id(1), EntryStatus::Applied, &sent, 101)
        .unwrap();
    let stored = f.store.find(&id(1)).unwrap().unwrap();
    assert_eq!(
        stored.result.unwrap().result.unwrap().body,
        Value::map([
            ("bytes", Value::from("AP9oaSE=")),
            ("empty", Value::from("")),
            ("one", Value::from("YQ==")),
            ("two", Value::from("YWI=")),
        ])
    );
}

fn table_exists(f: &Fixture, table: &str) -> bool {
    f.db.query(&format!("SELECT COUNT(*) FROM {table}")).is_ok()
}

#[test]
fn missing_table_created_on_first_claim() {
    let f = bare();
    let table = format!("{PREFIX}{TABLE}");
    assert!(!table_exists(&f, &table));
    // Reads on a missing table create it too, and the version option is left to `migrate`.
    assert_eq!(f.store.find(&id(9)).unwrap(), None);
    assert!(table_exists(&f, &table));
    f.db.query(&format!("DROP TABLE {table}")).unwrap();
    assert_eq!(
        f.store.claim(&entry(1), 7, 1000, 2000).unwrap(),
        Claim::Claimed
    );
    assert!(table_exists(&f, &table));
    assert!(f.store.find(&id(1)).unwrap().is_some());
    f.db.query(&format!(
        "SELECT option_value FROM {PREFIX}options WHERE option_name = '{VERSION_OPTION}'"
    ))
    .unwrap();
    assert_eq!(f.db.get_var(0, 0), None);
}

#[test]
fn subsite_prefix_gets_its_own_table() {
    let f = fixture();
    assert_eq!(
        f.store.claim(&entry(1), 7, 1000, 2000).unwrap(),
        Claim::Claimed
    );
    f.db.set_prefix("wpj_2_", true).unwrap();
    let sub = format!("wpj_2_{TABLE}");
    assert!(!table_exists(&f, &sub));
    assert_eq!(
        f.store.claim(&entry(1), 7, 1000, 2000).unwrap(),
        Claim::Claimed
    );
    assert!(table_exists(&f, &sub));
    // Each blog sees only its own rows.
    assert_eq!(
        f.store.held(7, &[EntryStatus::Applying], 1, 10).unwrap().1,
        1
    );
    f.db.set_prefix(PREFIX, true).unwrap();
    assert!(matches!(
        f.store.claim(&entry(1), 7, 1000, 2001).unwrap(),
        Claim::Existing(_)
    ));
}

#[test]
fn record_never_creates_the_table() {
    let f = bare();
    let table = format!("{PREFIX}{TABLE}");
    // Inside an entry's transaction a missing table is an error, and nothing is created.
    let err = f
        .store
        .record(
            &id(1),
            EntryStatus::Applied,
            &result(1, EntryStatus::Applied, 1),
            1,
        )
        .unwrap_err();
    assert!(err.to_string().contains(&table), "{err}");
    assert!(!table_exists(&f, &table));
}

#[test]
fn other_errors_return_unchanged_without_create() {
    let f = bare();
    let table = format!("{PREFIX}{TABLE}");
    // A missing table that is not the journal's: the error is not ours to fix, so no create and no retry.
    let other = SqlJournalStore::new(Rc::new(OtherTable(f.db.clone())));
    let err = other.find(&id(1)).unwrap_err();
    assert!(err.to_string().contains("nowhere"), "{err}");
    assert!(!table_exists(&f, &table));
}

/// A `Wpdb` that sends every statement against the journal table to another, missing table.
struct OtherTable(Rc<NativeWpdb>);

impl speedyspec_wp_db_contracts::Wpdb for OtherTable {
    fn table_name(&self, logical: &str) -> String {
        speedyspec_wp_db_contracts::Wpdb::table_name(&*self.0, logical)
    }
    fn query_statement(
        &self,
        stmt: speedyspec_data::Statement,
    ) -> Result<speedyspec_wp_db_contracts::QueryOutcome, speedyspec_wp_db_contracts::WpDbError>
    {
        self.0.query_statement(stmt)
    }
    fn query_bytes(
        &self,
        sql: &[u8],
    ) -> Result<speedyspec_wp_db_contracts::QueryOutcome, speedyspec_wp_db_contracts::WpDbError>
    {
        let text = String::from_utf8_lossy(sql).replace(&format!("{PREFIX}{TABLE}"), "nowhere");
        self.0.query_bytes(text.as_bytes())
    }
    fn prepare(
        &self,
        query: Option<&[u8]>,
        args: &[speedyspec_wp_db_contracts::WpValue],
    ) -> Option<Vec<u8>> {
        speedyspec_wp_db_contracts::Wpdb::prepare(&*self.0, query, args)
    }
    fn process_fields(
        &self,
        table: &str,
        data: &[(String, speedyspec_wp_db_contracts::WpValue)],
        format: Option<&[String]>,
    ) -> Result<Vec<speedyspec_wp_db_contracts::Field>, speedyspec_wp_db_contracts::WpDbError> {
        self.0.process_fields(table, data, format)
    }
    fn insert(
        &self,
        table: &str,
        data: &[(String, speedyspec_wp_db_contracts::WpValue)],
        format: Option<&[String]>,
    ) -> Result<u64, speedyspec_wp_db_contracts::WpDbError> {
        speedyspec_wp_db_contracts::Wpdb::insert(&*self.0, table, data, format)
    }
    fn update(
        &self,
        table: &str,
        data: &[(String, speedyspec_wp_db_contracts::WpValue)],
        conditions: &[(String, speedyspec_wp_db_contracts::WpValue)],
        format: Option<&[String]>,
        where_format: Option<&[String]>,
    ) -> Result<u64, speedyspec_wp_db_contracts::WpDbError> {
        speedyspec_wp_db_contracts::Wpdb::update(
            &*self.0,
            table,
            data,
            conditions,
            format,
            where_format,
        )
    }
    fn delete(
        &self,
        table: &str,
        conditions: &[(String, speedyspec_wp_db_contracts::WpValue)],
        where_format: Option<&[String]>,
    ) -> Result<u64, speedyspec_wp_db_contracts::WpDbError> {
        speedyspec_wp_db_contracts::Wpdb::delete(&*self.0, table, conditions, where_format)
    }
    fn insert_id(&self) -> u64 {
        speedyspec_wp_db_contracts::Wpdb::insert_id(&*self.0)
    }
    fn suppress_errors(&self, suppress: bool) -> bool {
        speedyspec_wp_db_contracts::Wpdb::suppress_errors(&*self.0, suppress)
    }
    fn charset(&self) -> String {
        speedyspec_wp_db_contracts::Wpdb::charset(&*self.0)
    }
}
