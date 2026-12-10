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

use plain::{World, header, json, member_site, s};
use speedyspec_admin_contracts::AdminReply;
use speedyspec_admin_shell::{MemberNetwork, MemberSitesError, SITES};
use speedyspec_operation_contracts::Value;
use speedyspec_wp_tokens_contracts::{BlogScope, TokenAccess, TokenScope};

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

/// A single-site hub whose members port lists members 20, 25 and 31 to a super admin (user 7) and only 25 to user 9.
fn hub_with_members() -> Rc<World> {
    let world = World::new();
    let members = world.members.as_ref().unwrap();
    members.all.borrow_mut().extend([
        member_site(20, "installation", "read-only"),
        member_site(25, "network", "read-write"),
        member_site(31, "token", "token"),
    ]);
    members
        .granted
        .borrow_mut()
        .insert(9, vec![member_site(25, "network", "read-write")]);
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
fn members_follow_the_hub_blogs_as_the_port_shapes_them() {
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
            (20, "installation", "read-only"),
            (25, "network", "read-write"),
            (31, "token", "token"),
        ]
    );
    // The exact key set: nothing of a connection can be in an entry.
    assert_eq!(
        all[1],
        serde_json::json!({
            "id": 20,
            "name": "M20",
            "home": "https://member20.test/",
            "restRoot": "https://member20.test/wp-json/",
            "kind": "installation",
            "access": "read-only",
            "adminRoot": "https://site.test/wp-json/ss-admin-api/v1/sites/20/",
        })
    );
    // The port is told who is asking, whether they are a super admin, and the hub's admin API root.
    assert_eq!(
        *world.members.as_ref().unwrap().asked.borrow(),
        [(
            7,
            true,
            "https://site.test/wp-json/ss-admin-api/v1/".to_owned()
        )]
    );
}

#[test]
fn a_user_who_is_not_a_super_admin_gets_what_the_port_lists_for_them() {
    let world = hub_with_members();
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
    assert!(!world.members.as_ref().unwrap().asked.borrow()[0].1);
    // `include` naming a member adds nothing for them, and asks nobody twice.
    let reply = get(&world, Some(9), &[("include", s("20"))]);
    assert_eq!(json(&reply.body).as_array().unwrap().len(), 2);
    let reply = get(&world, Some(8), &[("include", s("20"))]);
    assert_eq!(json(&reply.body).as_array().unwrap().len(), 1);
    // A super admin naming a member gets it once.
    let reply = get(&world, Some(7), &[("include", s("20"))]);
    assert_eq!(json(&reply.body).as_array().unwrap().len(), 4);
}

#[test]
fn a_network_hub_lists_its_blogs_then_the_members() {
    let world = network();
    world
        .members
        .as_ref()
        .unwrap()
        .granted
        .borrow_mut()
        .insert(9, vec![member_site(40, "installation", "read-write")]);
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
    // Another blog's admin API is under its own REST root.
    assert_eq!(
        body[0]["adminRoot"],
        "https://site3.test/wp-json/ss-admin-api/v1/"
    );
}

#[test]
fn the_port_failing_is_the_header_or_a_500() {
    let world = hub_with_members();
    *world.members.as_ref().unwrap().failure.borrow_mut() =
        Some(MemberSitesError::Unavailable { area: "members" });
    let reply = get(&world, Some(7), &[]);
    assert_eq!(reply.status, 200);
    assert_eq!(header(&reply, "X-SS-Admin-Unavailable"), Some("members"));
    assert_eq!(json(&reply.body).as_array().unwrap().len(), 1);
    *world.members.as_ref().unwrap().failure.borrow_mut() = Some(MemberSitesError::Failed);
    let reply = get(&world, Some(7), &[]);
    assert_eq!(reply.status, 500);
    assert_eq!(json(&reply.body)["code"], "ss_admin_error");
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

fn token(blogs: BlogScope) -> Option<Vec<TokenScope>> {
    Some(vec![
        TokenScope::new(vec!["ss-admin-api/sites".into()], TokenAccess::Read, blogs).unwrap(),
    ])
}

fn ids(reply: &AdminReply) -> Vec<u64> {
    json(&reply.body)
        .as_array()
        .unwrap()
        .iter()
        .map(|entry| entry["id"].as_u64().unwrap())
        .collect()
}

#[test]
fn a_token_lists_the_users_blogs_its_scopes_reach() {
    let mut world = World::new();
    world.multisite = true;
    world.token_scopes = token(BlogScope::Only(vec![2, 5]));
    let world = Rc::new(world);
    let sites = world.my_sites.as_ref().unwrap();
    sites.add(1, "Main");
    sites.add(2, "Blog");
    sites.add(3, "Shop");
    sites.add(5, "Archive");
    sites.members.borrow_mut().insert(7, vec![1, 2, 3]);
    let reply = get(&world, Some(7), &[]);
    assert_eq!(reply.status, 200);
    // Blog 5 is in scope but not the user's: the intersection, not the scope.
    assert_eq!(ids(&reply), [2]);
}

#[test]
fn a_token_scope_reaches_members_by_their_ids_too() {
    let mut world = World::new();
    world.token_scopes = token(BlogScope::Only(vec![25]));
    world.members.as_ref().unwrap().all.borrow_mut().extend([
        member_site(20, "installation", "read-only"),
        member_site(25, "network", "read-write"),
    ]);
    world
        .capabilities
        .as_ref()
        .unwrap()
        .super_admins
        .borrow_mut()
        .push(7);
    let reply = get(&Rc::new(world), Some(7), &[]);
    assert_eq!(ids(&reply), [25]);
}

#[test]
fn a_token_for_all_blogs_lists_what_the_user_has() {
    let mut world = World::new();
    world.multisite = true;
    world.token_scopes = token(BlogScope::All);
    let world = Rc::new(world);
    let sites = world.my_sites.as_ref().unwrap();
    sites.add(1, "Main");
    sites.add(3, "Shop");
    sites.members.borrow_mut().insert(7, vec![1, 3]);
    assert_eq!(ids(&get(&world, Some(7), &[])), [1, 3]);
    // No scopes reach nothing.
    let mut none = World::new();
    none.token_scopes = Some(Vec::new());
    assert!(ids(&get(&Rc::new(none), Some(7), &[])).is_empty());
}

#[test]
fn a_member_network_lists_its_blogs_under_the_hubs_member_root() {
    let world = network();
    let root = "https://hub.example/wp-json/ss-admin-api/v1/sites/12/";
    *world.helpers.network.borrow_mut() =
        MemberNetwork::Rooted(speedyspec_admin_shell::MemberNetworkRoot {
            root: root.into(),
            main_blog: 1,
        });
    let reply = get(&world, Some(7), &[]);
    assert_eq!(reply.status, 200);
    let roots: Vec<(u64, String)> = json(&reply.body)
        .as_array()
        .unwrap()
        .iter()
        .map(|site| {
            (
                site["id"].as_u64().unwrap(),
                site["adminRoot"].as_str().unwrap().to_owned(),
            )
        })
        .collect();
    assert_eq!(
        roots,
        [(1, root.to_owned()), (3, format!("{root}sites/3/")),]
    );
    // Everything else is phase 2's.
    assert_eq!(
        json(&reply.body)[1]["restRoot"],
        "https://site3.test/wp-json/"
    );
}

#[test]
fn a_member_network_without_the_hubs_origin_lists_its_blogs_without_admin_roots() {
    let world = network();
    *world.helpers.network.borrow_mut() = MemberNetwork::Unrooted;
    let reply = get(&world, Some(7), &[]);
    assert_eq!(reply.status, 200);
    let body = json(&reply.body);
    let sites = body.as_array().unwrap();
    assert_eq!(sites.len(), 2, "{body}");
    for site in sites {
        // Omitted, not guessed: no phase 2 root that bypasses the hub.
        assert!(site.get("adminRoot").is_none(), "{site}");
        assert!(site["restRoot"].is_string(), "{site}");
    }
    // Asked once for the whole list.
    assert_eq!(world.helpers.network_asks.get(), 1);
}

#[test]
fn live_calls_name_unavailable_areas_in_the_body() {
    let mut unbound = World::new();
    unbound.multisite = true;
    unbound.my_sites = None;
    let unbound = Rc::new(unbound);
    let reply = unbound.get(SITES, Some(7), &[], &[("X-SS-Live", "websocket")]);
    assert_eq!(reply.status, 200);
    assert_eq!(
        json(&reply.body),
        serde_json::json!({"sites": [], "unavailable": ["sites"]})
    );
    assert!(header(&reply, "X-SS-Admin-Unavailable").is_none());

    // Every area answered: the list is empty, and the sites are the REST body.
    let world = network();
    let rest = get(&world, Some(7), &[]);
    let live = world.get(SITES, Some(7), &[], &[("X-SS-Live", "webtransport")]);
    assert_eq!(
        json(&live.body),
        serde_json::json!({"sites": json(&rest.body), "unavailable": []})
    );
}
