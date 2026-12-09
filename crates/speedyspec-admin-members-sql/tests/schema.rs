//! `MembersSchema::ensure`: the tables, and the version option that makes a second call free.

mod support;

use speedyspec_admin_members_sql::MembersSchema;
use speedyspec_wp_db_contracts::WpValue;
use support::{CountingOptions, Engine, rig};

#[test]
fn ensure_creates_the_three_tables_and_records_the_version() {
    let rig = rig(Engine::Sqlite).unwrap();
    let options = CountingOptions::default();
    MembersSchema::ensure(rig.db.as_ref(), &options).unwrap();
    for table in [
        "speedyspec_members",
        "speedyspec_member_grants",
        "speedyspec_member_links",
    ] {
        assert!(rig.exists(table), "{table} exists");
    }
    assert_eq!(
        options.values.borrow().get("speedyspec_members_db_version"),
        Some(&WpValue::Int(1))
    );
}

#[test]
fn a_second_ensure_reads_the_option_once_and_runs_no_ddl() {
    let rig = rig(Engine::Sqlite).unwrap();
    let options = CountingOptions::default();
    MembersSchema::ensure(rig.db.as_ref(), &options).unwrap();
    let (reads, writes) = (options.reads.get(), options.writes.get());
    // Dropping a table proves the second call runs no DDL: it is not made again.
    rig.db
        .query("DROP TABLE wp_speedyspec_member_links")
        .unwrap();
    MembersSchema::ensure(rig.db.as_ref(), &options).unwrap();
    assert_eq!(options.reads.get(), reads + 1, "one option read");
    assert_eq!(options.writes.get(), writes, "no option write");
    assert!(!rig.exists("speedyspec_member_links"), "no DDL ran");
}

#[test]
fn ensure_is_idempotent_over_existing_tables() {
    let rig = rig(Engine::Sqlite).unwrap();
    MembersSchema::ensure(rig.db.as_ref(), &CountingOptions::default()).unwrap();
    // A fresh option store (version unset) over tables that exist: CREATE TABLE IF NOT EXISTS is harmless.
    MembersSchema::ensure_for(rig.db.as_ref(), &CountingOptions::default(), rig.sequence).unwrap();
    assert!(rig.exists("speedyspec_members"));
}

#[test]
fn mysql_ensure_creates_the_tables() {
    let Some(rig) = rig(Engine::MySql) else {
        println!("skip: SPEEDYSPEC_TEST_MYSQL_URL is not set");
        return;
    };
    MembersSchema::ensure_for(rig.db.as_ref(), &CountingOptions::default(), rig.sequence).unwrap();
    assert!(rig.exists("speedyspec_members"));
}
