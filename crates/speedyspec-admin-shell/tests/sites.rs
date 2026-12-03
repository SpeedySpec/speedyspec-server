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
    })
}

#[test]
fn single_site_list() {
    let mut world = World::new();
    world.my_sites = None;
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
        }])
    );
    assert!(header(&reply, "X-SS-Admin-Unavailable").is_none());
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
    // Only the include check asks who is a super admin.
    assert_eq!(
        *world.capabilities.as_ref().unwrap().asked.borrow(),
        [7, 7, 7]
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
