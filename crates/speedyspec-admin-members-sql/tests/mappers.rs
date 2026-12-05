//! The three Repositories over `NativeWpdb`: SQLite in memory, and MySQL when `SPEEDYSPEC_TEST_MYSQL_URL` is set.

mod support;

use speedyspec_admin_members_contracts::{
    Grant, Link, MemberGrants, MemberId, MemberLinks, MemberRegistry, MembersError,
};
use speedyspec_admin_members_sql::{
    MembersSchema, SqlMemberGrants, SqlMemberLinks, SqlMemberRegistry,
};
use speedyspec_wp_db_contracts::WpValue;
use support::{CountingOptions, Engine, Rig, database_member, network_member, rig, token_member};

fn ready(engine: Engine) -> Option<Rig> {
    let rig = rig(engine)?;
    MembersSchema::ensure_for(rig.db.as_ref(), &CountingOptions::default(), rig.sequence).unwrap();
    Some(rig)
}

fn registry(rig: &Rig, multisite: bool) -> SqlMemberRegistry {
    SqlMemberRegistry::new(rig.db.clone(), multisite, rig.sequence)
}

fn id(n: u64) -> MemberId {
    MemberId::new(n).unwrap()
}

fn grant(user: u64, member: u64) -> Grant {
    Grant {
        user,
        member: id(member),
        role: Some("editor".into()),
        local_login: None,
        read_only: false,
        revision: 0,
    }
}

#[test]
fn a_single_site_hub_allocates_two_then_three() {
    let rig = ready(Engine::Sqlite).unwrap();
    let registry = registry(&rig, false);
    assert_eq!(registry.add(&database_member(1)).unwrap(), id(2));
    assert_eq!(registry.add(&database_member(2)).unwrap(), id(3));
}

#[test]
fn a_multisite_hub_allocates_above_the_blogs_and_raises_the_blogs_sequence() {
    let rig = ready(Engine::Sqlite).unwrap();
    rig.blogs(5);
    let registry = registry(&rig, true);
    assert_eq!(registry.add(&database_member(1)).unwrap(), id(6));
    assert_eq!(
        rig.next_blog_id(),
        7,
        "a blog created later never takes the member's id"
    );
    // The probe took 7; the next member skips past it.
    assert_eq!(registry.add(&database_member(2)).unwrap(), id(8));
}

#[test]
fn mysql_multisite_raises_the_blogs_auto_increment() {
    let Some(rig) = ready(Engine::MySql) else {
        println!("skip: SPEEDYSPEC_TEST_MYSQL_URL is not set");
        return;
    };
    rig.blogs(5);
    let registry = registry(&rig, true);
    assert_eq!(registry.add(&database_member(1)).unwrap(), id(6));
    assert_eq!(rig.next_blog_id(), 7);
}

#[test]
fn a_member_round_trips_with_its_connection_and_network() {
    let rig = ready(Engine::Sqlite).unwrap();
    let registry = registry(&rig, false);
    for new in [database_member(1), network_member(2), token_member(3)] {
        let added = registry.add(&new).unwrap();
        let member = registry.get(added).unwrap().unwrap();
        assert_eq!(member.id, added);
        assert_eq!(member.installation, new.installation);
        assert_eq!(member.name, new.name);
        assert_eq!(member.home, new.home);
        assert_eq!(member.site_url, new.site_url);
        assert_eq!(member.network, new.network);
        assert_eq!(member.connection, new.connection);
        assert_eq!(member.revision, 1);
    }
    assert!(registry.get(id(99)).unwrap().is_none());
}

#[test]
fn the_kind_column_follows_the_connection() {
    let rig = ready(Engine::Sqlite).unwrap();
    let registry = registry(&rig, false);
    for new in [database_member(1), network_member(2), token_member(3)] {
        registry.add(&new).unwrap();
    }
    let kinds = rig
        .db
        .query_bytes(b"SELECT kind FROM wp_speedyspec_members ORDER BY id")
        .unwrap();
    let speedyspec_wp_db_contracts::QueryOutcome::Rows(rows) = kinds else {
        panic!("rows")
    };
    let kinds: Vec<String> = rows
        .iter()
        .map(|r| String::from_utf8(r.get("kind").unwrap().clone().unwrap()).unwrap())
        .collect();
    assert_eq!(kinds, ["installation", "network", "token"]);
}

#[test]
fn list_is_ordered_by_id_and_is_member_is_one_lookup() {
    let rig = ready(Engine::Sqlite).unwrap();
    let registry = registry(&rig, false);
    registry.add(&database_member(1)).unwrap();
    registry.add(&database_member(2)).unwrap();
    let ids: Vec<u64> = registry
        .list()
        .unwrap()
        .iter()
        .map(|m| m.id.get())
        .collect();
    assert_eq!(ids, [2, 3]);
    assert!(registry.is_member(2).unwrap());
    assert!(!registry.is_member(4).unwrap());
    assert!(!registry.is_member(0).unwrap());
}

#[test]
fn adding_the_same_installation_twice_conflicts_and_burns_nothing() {
    let rig = ready(Engine::Sqlite).unwrap();
    let registry = registry(&rig, false);
    registry.add(&database_member(1)).unwrap();
    assert_eq!(
        registry.add(&database_member(1)),
        Err(MembersError::Conflict)
    );
    assert_eq!(registry.add(&database_member(2)).unwrap(), id(3));
}

#[test]
fn update_swaps_on_the_revision_and_a_stale_one_conflicts() {
    let rig = ready(Engine::Sqlite).unwrap();
    let registry = registry(&rig, false);
    let added = registry.add(&database_member(1)).unwrap();
    let mut member = registry.get(added).unwrap().unwrap();
    member.name = "Renamed".into();
    let stored = registry.update(&member).unwrap();
    assert_eq!(stored.name, "Renamed");
    assert_eq!(stored.revision, 2);
    // The same revision again is now stale.
    assert_eq!(registry.update(&member), Err(MembersError::Conflict));
    assert_eq!(registry.get(added).unwrap().unwrap().revision, 2);
    // A member that is not there.
    let mut missing = stored.clone();
    missing.id = id(50);
    assert_eq!(registry.update(&missing), Err(MembersError::NotFound));
}

#[test]
fn remove_deletes_the_members_grants_and_links_too() {
    let rig = ready(Engine::Sqlite).unwrap();
    let registry = registry(&rig, false);
    let grants = SqlMemberGrants::new(rig.db.clone());
    let links = SqlMemberLinks::new(rig.db.clone());
    let one = registry.add(&database_member(1)).unwrap();
    let two = registry.add(&database_member(2)).unwrap();
    for member in [one, two] {
        grants.put(&grant(7, member.get())).unwrap();
        links
            .put(&Link {
                user: 7,
                member,
                local_user: 70,
            })
            .unwrap();
    }
    assert!(registry.remove(one).unwrap());
    assert!(!registry.remove(one).unwrap());
    assert!(registry.get(one).unwrap().is_none());
    assert!(grants.get(7, one).unwrap().is_none());
    assert_eq!(links.get(7, one).unwrap(), None);
    assert!(
        grants.get(7, two).unwrap().is_some(),
        "another member's grant stays"
    );
    assert_eq!(links.get(7, two).unwrap(), Some(70));
}

#[test]
fn grants_order_by_member_then_user_and_put_raises_the_revision() {
    let rig = ready(Engine::Sqlite).unwrap();
    let grants = SqlMemberGrants::new(rig.db.clone());
    for (user, member) in [(9, 3), (5, 3), (5, 2), (8, 2)] {
        let stored = grants.put(&grant(user, member)).unwrap();
        assert_eq!(stored.revision, 1);
    }
    let for_user: Vec<u64> = grants
        .for_user(5)
        .unwrap()
        .iter()
        .map(|g| g.member.get())
        .collect();
    assert_eq!(for_user, [2, 3]);
    let for_member: Vec<u64> = grants
        .for_member(id(2))
        .unwrap()
        .iter()
        .map(|g| g.user)
        .collect();
    assert_eq!(for_member, [5, 8]);
}

#[test]
fn a_grant_round_trips_and_a_stale_put_conflicts() {
    let rig = ready(Engine::Sqlite).unwrap();
    let grants = SqlMemberGrants::new(rig.db.clone());
    let mut first = grant(5, 2);
    first.role = None;
    first.local_login = Some("jo".into());
    first.read_only = true;
    let stored = grants.put(&first).unwrap();
    assert_eq!(grants.get(5, id(2)).unwrap().unwrap(), stored);
    assert_eq!(stored.role, None);
    assert_eq!(stored.local_login.as_deref(), Some("jo"));
    assert!(stored.read_only);

    let mut next = stored.clone();
    next.role = Some("author".into());
    let second = grants.put(&next).unwrap();
    assert_eq!(second.revision, 2);
    assert_eq!(
        grants.put(&next),
        Err(MembersError::Conflict),
        "revision 1 is stale now"
    );
    assert_eq!(grants.put(&grant(6, 2)).unwrap().revision, 1);
    let mut ahead = grant(6, 9);
    ahead.revision = 4;
    assert_eq!(
        grants.put(&ahead),
        Err(MembersError::Conflict),
        "no such grant at that revision"
    );

    assert!(grants.remove(5, id(2)).unwrap());
    assert!(!grants.remove(5, id(2)).unwrap());
}

#[test]
fn links_store_replace_and_drop_by_member_and_by_user() {
    let rig = ready(Engine::Sqlite).unwrap();
    let links = SqlMemberLinks::new(rig.db.clone());
    let link = |user, member, local_user| Link {
        user,
        member: id(member),
        local_user,
    };
    links.put(&link(1, 2, 10)).unwrap();
    links.put(&link(1, 3, 11)).unwrap();
    links.put(&link(2, 2, 12)).unwrap();
    links.put(&link(1, 2, 13)).unwrap();
    assert_eq!(links.get(1, id(2)).unwrap(), Some(13), "put replaces");
    links.put(&link(3, 4, -5)).unwrap();
    assert_eq!(links.get(3, id(4)).unwrap(), Some(-5));
    links.remove_member(id(2)).unwrap();
    assert_eq!(links.get(1, id(2)).unwrap(), None);
    assert_eq!(links.get(2, id(2)).unwrap(), None);
    assert_eq!(links.get(1, id(3)).unwrap(), Some(11));
    links.remove_user(1).unwrap();
    assert_eq!(links.get(1, id(3)).unwrap(), None);
    assert_eq!(links.get(3, id(4)).unwrap(), Some(-5));
}

#[test]
fn storage_errors_carry_no_sql_text() {
    let rig = ready(Engine::Sqlite).unwrap();
    let registry = registry(&rig, false);
    let grants = SqlMemberGrants::new(rig.db.clone());
    let links = SqlMemberLinks::new(rig.db.clone());
    // Break the tables: every statement now fails in the engine.
    for table in [
        "speedyspec_members",
        "speedyspec_member_grants",
        "speedyspec_member_links",
    ] {
        rig.db.query(&format!("DROP TABLE wp_{table}")).unwrap();
    }
    let errors = [
        registry.list().unwrap_err(),
        registry.add(&database_member(1)).unwrap_err(),
        registry.is_member(1).unwrap_err(),
        grants.for_user(1).unwrap_err(),
        links.get(1, id(1)).unwrap_err(),
    ];
    for error in errors {
        let MembersError::Storage(text) = &error else {
            panic!("not a storage error: {error:?}")
        };
        let shown = error.to_string();
        for forbidden in [
            "SELECT",
            "INSERT",
            "wp_",
            "speedyspec_member",
            "no such table",
        ] {
            assert!(
                !text.contains(forbidden) && !shown.contains(forbidden),
                "{shown}"
            );
        }
    }
}

#[test]
fn the_tables_sit_under_the_base_prefix_even_with_a_custom_users_table() {
    let rig = rig(Engine::Sqlite).unwrap();
    assert!(
        rig.db
            .set_property("users", &WpValue::Str("hubusers".into()))
    );
    MembersSchema::ensure(rig.db.as_ref(), &CountingOptions::default()).unwrap();
    let registry = registry(&rig, false);
    assert_eq!(registry.add(&database_member(1)).unwrap(), id(2));
    for table in [
        "speedyspec_members",
        "speedyspec_member_grants",
        "speedyspec_member_links",
    ] {
        assert!(rig.exists(table), "wp_{table}");
    }
}

#[test]
fn deleted_blog_ids_are_never_reused() {
    let rig = ready(Engine::Sqlite).unwrap();
    rig.blogs(5);
    rig.db
        .query("DELETE FROM wp_blogs WHERE blog_id > 2")
        .unwrap();
    let registry = registry(&rig, true);
    // MAX(blog_id) is 2, but the counter still stands at 5: the member takes 6.
    assert_eq!(registry.add(&database_member(1)).unwrap(), id(6));
    assert_eq!(rig.next_blog_id(), 7);
}

#[test]
fn a_failed_insert_never_lowers_the_counter() {
    let rig = ready(Engine::Sqlite).unwrap();
    rig.blogs(5);
    let registry = registry(&rig, true);
    assert_eq!(registry.add(&database_member(1)).unwrap(), id(6));
    assert_eq!(
        registry.add(&database_member(1)),
        Err(MembersError::Conflict)
    );
    // No compensating delete is needed: the raise sits in the transaction on SQLite, so the rollback undoes it
    // along with the failed insert (on MySQL the raise commits at once and only leaves a gap).
    assert_eq!(rig.next_blog_id(), 7);
    assert_eq!(registry.add(&database_member(2)).unwrap(), id(8));
}

#[test]
fn mysql_never_reuses_a_deleted_blog_id_and_the_counter_only_rises() {
    // Note: a cold information_schema cache cannot show a stale-counter regression here; the fresh-statistics
    // `SET SESSION` is guarded by review, not by this test.
    let Some(rig) = ready(Engine::MySql) else {
        println!("skip: SPEEDYSPEC_TEST_MYSQL_URL is not set");
        return;
    };
    rig.blogs(5);
    rig.db
        .query("DELETE FROM wp_blogs WHERE blog_id > 2")
        .unwrap();
    let registry = registry(&rig, true);
    assert_eq!(registry.add(&database_member(1)).unwrap(), id(6));
    assert_eq!(registry.add(&database_member(2)).unwrap(), id(7));
    assert_eq!(
        rig.next_blog_id(),
        8,
        "the counter stands above both members"
    );
}

#[test]
fn mysql_two_adds_in_a_row_give_distinct_ids() {
    let Some(rig) = ready(Engine::MySql) else {
        println!("skip: SPEEDYSPEC_TEST_MYSQL_URL is not set");
        return;
    };
    let registry = registry(&rig, false);
    let first = registry.add(&database_member(1)).unwrap();
    let second = registry.add(&database_member(2)).unwrap();
    assert!(second > first);
}
