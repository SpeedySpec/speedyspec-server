//! The plain `sites` route over fakes (`WP_REST_Admin_Sites_Controller` at 11dbcaa3c8): the current site on a single
//! site, the user's sites on a network with `include` for a super admin, and the sites area unbound.

#[macro_use]
#[path = "support/stubs.rs"]
mod stubs;
#[path = "support/meta.rs"]
mod meta_support;
#[path = "support/plain.rs"]
mod plain;

use std::rc::Rc;

use plain::{World, header, json, s};
use speedyspec_admin_contracts::AdminReply;
use speedyspec_admin_members_contracts::Access;
use speedyspec_admin_shell::SITES;
use speedyspec_operation_contracts::Value;

fn get(world: &Rc<World>, user: Option<u64>, query: &[(&str, Value)]) -> AdminReply {
    world.get(SITES, user, query, &[])
}

fn network() -> Rc<World> {
    let mut world = World::new();
    world.multisite = true;
    let world = Rc::new(world);
    let sites = world.my_sites.as_ref().unwrap();
    sites.add(1, "Main");
    sites.add(3, "Shop");
    sites.add(5, "Archive");
    sites.members.borrow_mut().insert(7, vec![1, 3]);
    sites.members.borrow_mut().insert(9, vec![3]);
    world
}

fn site(id: u64, name: &str) -> serde_json::Value {
    serde_json::json!({
        "id": id,
        "name": name,
        "home": format!("https://site{id}.test/"),
        "restRoot": format!("https://site{id}.test/wp-json/"),
        "kind": "site",
        "access": "read-write",
        // The world's current blog is 1, whose REST root is the helpers'.
        "adminRoot": if id == 1 {
            "https://site.test/wp-json/ss-admin-api/v1/".to_owned()
        } else {
            format!("https://site{id}.test/wp-json/ss-admin-api/v1/")
        },
    })
}

#[test]
fn single_site_list() {
    let mut world = World::new();
    world.my_sites = None;
    world.members = None;
    let world = Rc::new(world);
    let reply = get(&world, Some(7), &[]);
    assert_eq!(reply.status, 200);
    assert_eq!(
        json(&reply.body),
        serde_json::json!([{
            "id": 1,
            "name": "My Site",
            "home": "https://site.test/",
            "restRoot": "https://site.test/wp-json/",
            "kind": "site",
            "access": "read-write",
            "adminRoot": "https://site.test/wp-json/ss-admin-api/v1/",
        }])
    );
    // The members area is unbound: the answer is the same, and says so.
    assert_eq!(header(&reply, "X-SS-Admin-Unavailable"), Some("members"));
    // `include` adds nothing on a single site.
    let reply = get(&world, Some(7), &[("include", s("5"))]);
    assert_eq!(json(&reply.body).as_array().unwrap().len(), 1);

    // The sites area answers the URLs when it is bound.
    let world = Rc::new(World::new());
    let reply = get(&world, Some(7), &[]);
    assert_eq!(json(&reply.body), serde_json::json!([site(1, "My Site")]));

    let reply = get(&world, None, &[]);
    assert_eq!(reply.status, 401);
    assert_eq!(json(&reply.body)["code"], "rest_not_logged_in");
}

#[test]
fn multisite_include_super_admin_only() {
    let world = network();
    let reply = get(&world, Some(7), &[]);
    assert_eq!(
        json(&reply.body),
        serde_json::json!([site(1, "Main"), site(3, "Shop")])
    );
    // Not a super admin: `include` is ignored.
    let reply = get(&world, Some(7), &[("include", s("5"))]);
    assert_eq!(
        json(&reply.body),
        serde_json::json!([site(1, "Main"), site(3, "Shop")])
    );
    world
        .capabilities
        .as_ref()
        .unwrap()
        .super_admins
        .borrow_mut()
        .push(7);
    let reply = get(&world, Some(7), &[("include", s("5"))]);
    assert_eq!(
        json(&reply.body),
        serde_json::json!([site(1, "Main"), site(3, "Shop"), site(5, "Archive")])
    );
    // A site the user is a member of is not repeated; one that does not exist is not added.
    for include in ["3", "42"] {
        let reply = get(&world, Some(7), &[("include", s(include))]);
        assert_eq!(json(&reply.body).as_array().unwrap().len(), 2, "{include}");
    }
    // Who is a super admin is asked once per request, by the include check or by the members listing (5 requests).
    assert_eq!(
        *world.capabilities.as_ref().unwrap().asked.borrow(),
        [7, 7, 7, 7, 7]
    );

    // `include` is a positive integer.
    for bad in ["x", "1.5", "0", "-2"] {
        let reply = get(&world, Some(7), &[("include", s(bad))]);
        assert_eq!(reply.status, 400, "{bad}: {:?}", reply.body);
        let body = json(&reply.body);
        assert_eq!(body["code"], "rest_invalid_param");
        let expected = if ["x", "1.5"].contains(&bad) {
            "rest_invalid_type"
        } else {
            "rest_out_of_bounds"
        };
        assert_eq!(
            body["data"]["details"]["include"]["code"], expected,
            "{bad}"
        );
    }
    let reply = get(&world, Some(9), &[("include", s("2.0"))]);
    assert_eq!(json(&reply.body), serde_json::json!([site(3, "Shop")]));
}

#[test]
fn sites_unbound_header() {
    let world = network();
    let mut unbound = World::new();
    unbound.multisite = true;
    unbound.my_sites = None;
    let unbound = Rc::new(unbound);
    let reply = get(&unbound, Some(7), &[]);
    assert_eq!(reply.status, 200);
    assert_eq!(reply.body, Value::List(Vec::new()));
    assert_eq!(header(&reply, "X-SS-Admin-Unavailable"), Some("sites"));
    // Bound, no header.
    let reply = get(&world, Some(7), &[]);
    assert!(header(&reply, "X-SS-Admin-Unavailable").is_none());
}

fn member(entry: &serde_json::Value) -> (u64, &str, &str) {
    (
        entry["id"].as_u64().unwrap(),
        entry["kind"].as_str().unwrap(),
        entry["access"].as_str().unwrap(),
    )
}

/// A single-site hub with two members: a database installation (id 20) and a token site (id 31); a network (id 25).
fn hub_with_members() -> Rc<World> {
    let world = World::new();
    let members = world.members.as_ref().unwrap();
    members.token(31, "Token site");
    members.database(20, "Installation", false, Access::ReadWrite);
    members.database(25, "Network", true, Access::ReadWrite);
    world
        .capabilities
        .as_ref()
        .unwrap()
        .super_admins
        .borrow_mut()
        .push(7);
    Rc::new(world)
}

#[test]
fn super_admin_lists_every_member_after_the_hub_by_id() {
    let world = hub_with_members();
    let reply = get(&world, Some(7), &[]);
    assert_eq!(reply.status, 200);
    assert!(header(&reply, "X-SS-Admin-Unavailable").is_none());
    let body = json(&reply.body);
    let all = body.as_array().unwrap();
    assert_eq!(
        all.iter().map(member).collect::<Vec<_>>(),
        [
            (1, "site", "read-write"),
            (20, "installation", "read-write"),
            (25, "network", "read-write"),
            (31, "token", "token"),
        ]
    );
    assert_eq!(
        all[1],
        serde_json::json!({
            "id": 20,
            "name": "Installation",
            "home": "https://member20.test/",
            "restRoot": "https://member20.test/wp-json/",
            "kind": "installation",
            "access": "read-write",
            "adminRoot": "https://site.test/wp-json/ss-admin-api/v1/sites/20/",
        })
    );
    // A token member's REST root is its admin API's and its own.
    assert_eq!(all[3]["restRoot"], "https://member31.test/wp-json/");
    assert_eq!(
        all[3]["adminRoot"],
        "https://site.test/wp-json/ss-admin-api/v1/sites/31/"
    );
    // Nothing of the connection leaks.
    let text = body.to_string();
    for secret in ["db.internal", "member\"", "password", "token\":"] {
        assert!(!text.contains(secret), "{secret}");
    }
}

#[test]
fn other_users_see_the_members_they_hold_a_grant_for() {
    let world = hub_with_members();
    world.members.as_ref().unwrap().grant(9, 25, false);
    let reply = get(&world, Some(9), &[]);
    let body = json(&reply.body);
    assert_eq!(
        body.as_array()
            .unwrap()
            .iter()
            .map(member)
            .collect::<Vec<_>>(),
        [(1, "site", "read-write"), (25, "network", "read-write")]
    );
    // No grant: the hub's site only.
    let reply = get(&world, Some(8), &[]);
    assert_eq!(json(&reply.body).as_array().unwrap().len(), 1);
}

#[test]
fn a_read_only_connection_or_grant_shows_read_only() {
    let world = hub_with_members();
    let members = world.members.as_ref().unwrap();
    members.database(22, "Reader", false, Access::ReadOnly);
    members.grant(9, 20, true);
    members.grant(9, 22, false);
    members.grant(9, 31, true);
    // A super admin's own read-only grant narrows them too.
    members.grant(7, 25, true);
    let access = |user| {
        json(&get(&world, Some(user), &[]).body)
            .as_array()
            .unwrap()
            .iter()
            .map(|e| {
                (
                    e["id"].as_u64().unwrap(),
                    e["access"].as_str().unwrap().to_owned(),
                )
            })
            .collect::<Vec<_>>()
    };
    assert_eq!(
        access(9),
        [
            (1, "read-write".to_owned()),
            (20, "read-only".to_owned()),
            (22, "read-only".to_owned()),
            (31, "token".to_owned()),
        ]
    );
    assert_eq!(
        access(7),
        [
            (1, "read-write".to_owned()),
            (20, "read-write".to_owned()),
            (22, "read-only".to_owned()),
            (25, "read-only".to_owned()),
            (31, "token".to_owned()),
        ]
    );
}

#[test]
fn include_naming_a_member_adds_nothing_for_other_users() {
    let world = hub_with_members();
    world.members.as_ref().unwrap().grant(9, 25, false);
    for user in [8, 9] {
        let reply = get(&world, Some(user), &[("include", s("20"))]);
        assert_eq!(reply.status, 200);
        let ids: Vec<u64> = json(&reply.body)
            .as_array()
            .unwrap()
            .iter()
            .map(|e| e["id"].as_u64().unwrap())
            .collect();
        assert_eq!(ids, if user == 9 { vec![1, 25] } else { vec![1] }, "{user}");
    }
    // A super admin names a member and gets it once.
    let reply = get(&world, Some(7), &[("include", s("20"))]);
    assert_eq!(json(&reply.body).as_array().unwrap().len(), 4);
}

#[test]
fn a_network_hub_lists_its_blogs_then_the_members() {
    let world = network();
    let members = world.members.as_ref().unwrap();
    members.database(40, "Installation", false, Access::ReadWrite);
    members.grant(9, 40, false);
    let reply = get(&world, Some(9), &[]);
    let body = json(&reply.body);
    assert_eq!(
        body.as_array()
            .unwrap()
            .iter()
            .map(member)
            .collect::<Vec<_>>(),
        [
            (3, "site", "read-write"),
            (40, "installation", "read-write")
        ]
    );
    // Another blog's admin API is under its own REST root; the member's is the hub's.
    assert_eq!(
        body[0]["adminRoot"],
        "https://site3.test/wp-json/ss-admin-api/v1/"
    );
    assert_eq!(
        body[1]["adminRoot"],
        "https://site.test/wp-json/ss-admin-api/v1/sites/40/"
    );
}

#[test]
fn members_unbound_is_the_reference_answer_with_the_header() {
    let mut world = World::new();
    world.members = None;
    let world = Rc::new(world);
    let reply = get(&world, Some(7), &[]);
    assert_eq!(reply.status, 200);
    assert_eq!(header(&reply, "X-SS-Admin-Unavailable"), Some("members"));
    assert_eq!(json(&reply.body), serde_json::json!([site(1, "My Site")]));
}
