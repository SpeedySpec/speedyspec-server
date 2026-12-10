//! `POST users/bulk` (the Users list's bulk actions), `POST users/delete` (`wp_admin_delete_users()`) and
//! `POST users/remove` (`wp_admin_remove_users()`), over counting fakes: a batch with one refused ID is refused whole,
//! with nothing written.

mod support;

use std::collections::BTreeMap;
use std::rc::Rc;

use speedyspec_admin_contracts::{AdminError, AdminReply, BulkOutcome};
use speedyspec_admin_users::{USERS_BULK, USERS_DELETE, USERS_REMOVE, absint_ids};
use speedyspec_operation_contracts::Value;
use speedyspec_rest_contracts::RestMethod;
use support::{ADMIN, World, area, refusal, s};

const NOT_EDITABLE: &str = "Sorry, you are not allowed to edit this user.";

/// Users 1 (`admin`, the caller), 2 (`editor`) and 3 (`author`); a single site unless `multisite`.
fn world(multisite: bool, grants: &[&str]) -> Rc<World> {
    let mut world = World::new();
    world.multisite = multisite;
    world.users.as_ref().unwrap().add(3, "author");
    let world = Rc::new(world);
    world.grant(&["exist"]);
    world.grant(grants);
    world
}

fn ids(list: &[i64]) -> Value {
    Value::List(list.iter().map(|id| Value::Int(*id)).collect())
}

fn bulk(world: &Rc<World>, body: &[(&str, Value)]) -> AdminReply {
    world.call(USERS_BULK, RestMethod::Post, Some(1), &[], body)
}

fn delete(world: &Rc<World>, body: &[(&str, Value)]) -> AdminReply {
    world.call(USERS_DELETE, RestMethod::Post, Some(1), &[], body)
}

fn remove(world: &Rc<World>, body: &[(&str, Value)]) -> AdminReply {
    world.call(USERS_REMOVE, RestMethod::Post, Some(1), &[], body)
}

fn redirect(reply: &AdminReply) -> String {
    assert_eq!(reply.status, 200, "{:?}", reply.body);
    match reply.body.get("redirect") {
        Some(Value::String(location)) => location.clone(),
        other => panic!("no redirect: {other:?} in {:?}", reply.body),
    }
}

fn set_roles(world: &World) -> Vec<(i64, String)> {
    world.role_writes.as_ref().unwrap().set.borrow().clone()
}

fn deleted(world: &World) -> Vec<(i64, Option<i64>)> {
    world.writes.as_ref().unwrap().deleted.borrow().clone()
}

fn removed(world: &World) -> Vec<(i64, u64)> {
    world.membership.as_ref().unwrap().removed.borrow().clone()
}

fn object(entries: &[(&str, Value)]) -> Value {
    Value::map(entries.iter().map(|(k, v)| (*k, v.clone())))
}

const PROMOTER: &[&str] = &["list_users", "promote_users", "promote_user"];

// ---- users/bulk -------------------------------------------------------------------------------------------------

#[test]
fn bulk_no_ids_answers_list() {
    let world = world(false, PROMOTER);
    let list = object(&[("role", s("editor")), ("update", s("del"))]);
    for (action, given) in [
        ("promote", ids(&[])),
        ("-1", ids(&[2, 3])),
        ("", ids(&[2, 3])),
        ("acme", ids(&[0])),
    ] {
        let reply = bulk(
            &world,
            &[
                ("action", s(action)),
                ("ids", given),
                ("role", s("author")),
                ("list", list.clone()),
            ],
        );
        assert_eq!(redirect(&reply), "users.php?role=editor", "{action}");
    }
    assert!(set_roles(&world).is_empty());
    assert!(world.bulk.runs.borrow().is_empty());
    assert!(world.scope.runs.borrow().is_empty());
}

#[test]
fn bulk_list_keeps_its_order_and_scalars_only() {
    let world = world(false, PROMOTER);
    let reply = bulk(
        &world,
        &[
            ("action", s("promote")),
            ("ids", ids(&[3])),
            ("role", s("editor")),
            (
                "list",
                object(&[
                    ("role", s("subscriber")),
                    ("update", s("del")),
                    ("paged", s("2")),
                    ("s", s("a b&c")),
                    ("orderby", Value::List(vec![s("x")])),
                    ("_wpnonce", s("abc")),
                    ("wp_http_referer", s("/x")),
                ]),
            ),
        ],
    );
    assert_eq!(
        redirect(&reply),
        "users.php?role=subscriber&paged=2&s=a+b%26c&update=promote"
    );
}

#[test]
fn bulk_needs_list_users() {
    let world = world(false, &["promote_users", "promote_user"]);
    let reply = bulk(&world, &[("action", s("promote")), ("ids", ids(&[3]))]);
    assert_eq!(
        refusal(&reply),
        (
            403,
            "user_forbidden".into(),
            "Sorry, you are not allowed to list users.".into()
        )
    );
    // Signed out: 401.
    let reply = world.call(
        USERS_BULK,
        RestMethod::Post,
        None,
        &[],
        &[("action", s("promote"))],
    );
    assert_eq!(reply.status, 401);
    assert!(set_roles(&world).is_empty());
}

#[test]
fn bulk_args_checked_before_permission() {
    let world = world(false, &[]);
    let reply = bulk(&world, &[("ids", ids(&[3]))]);
    assert_eq!(reply.status, 400, "{:?}", reply.body);
    assert_eq!(
        reply.body.get("code"),
        Some(&s("rest_missing_callback_param"))
    );
    let reply = bulk(
        &world,
        &[
            ("action", Value::Int(5)),
            ("ids", ids(&[3])),
            ("role", Value::Int(1)),
            ("list", Value::Int(2)),
        ],
    );
    assert_eq!(reply.status, 400, "{:?}", reply.body);
    assert_eq!(reply.body.get("code"), Some(&s("rest_invalid_param")));
    let params = reply
        .body
        .get("data")
        .and_then(|d| d.get("params"))
        .unwrap();
    let Value::Map(params) = params else {
        panic!("{params:?}")
    };
    assert_eq!(
        params.keys().cloned().collect::<Vec<_>>(),
        vec!["action", "role", "list"]
    );
}

#[test]
fn promote_refuses_whole_batch_no_set_role() {
    let world = world(false, PROMOTER);
    world.deny("promote_user", 2);
    let reply = bulk(
        &world,
        &[
            ("action", s("promote")),
            ("ids", ids(&[3, 2])),
            ("role", s("editor")),
        ],
    );
    assert_eq!(
        refusal(&reply),
        (403, "promote_user".into(), NOT_EDITABLE.into())
    );
    assert!(set_roles(&world).is_empty());
}

#[test]
fn promote_role_outside_editable_roles_403() {
    let world = world(false, PROMOTER);
    for role in ["acme", "", "0"] {
        let reply = bulk(
            &world,
            &[
                ("action", s("promote")),
                ("ids", ids(&[3])),
                ("role", s(role)),
            ],
        );
        assert_eq!(
            refusal(&reply),
            (
                403,
                "role_forbidden".into(),
                "Sorry, you are not allowed to give users that role.".into()
            ),
            "{role:?}"
        );
    }
    assert!(set_roles(&world).is_empty());
}

#[test]
fn promote_without_promote_users_403() {
    let world = world(false, &["list_users", "promote_user"]);
    let reply = bulk(
        &world,
        &[
            ("action", s("promote")),
            ("ids", ids(&[3])),
            ("role", s("editor")),
        ],
    );
    assert_eq!(
        refusal(&reply),
        (403, "promote_users".into(), NOT_EDITABLE.into())
    );
    assert!(set_roles(&world).is_empty());
}

#[test]
fn promote_own_role_none_403() {
    let world = world(false, PROMOTER);
    let reply = bulk(
        &world,
        &[
            ("action", s("promote")),
            ("ids", ids(&[3, 1])),
            ("role", s("none")),
        ],
    );
    assert_eq!(
        refusal(&reply),
        (
            403,
            "own_role".into(),
            "Sorry, you cannot remove your own role.".into()
        )
    );
    assert!(set_roles(&world).is_empty());
}

#[test]
fn promote_own_role_without_promote_users_err_admin_role() {
    let world = world(false, PROMOTER);
    let reply = bulk(
        &world,
        &[
            ("action", s("promote")),
            ("ids", ids(&[3, 1])),
            ("role", s("editor")),
        ],
    );
    assert_eq!(redirect(&reply), "users.php?update=err_admin_role");
    // One's own role is never changed in bulk.
    assert_eq!(set_roles(&world), vec![(3, "editor".to_owned())]);

    // A role that promotes: one's own role is still kept, and the message is promote.
    let reply = bulk(
        &world,
        &[
            ("action", s("promote")),
            ("ids", ids(&[1, 2])),
            ("role", s("administrator")),
        ],
    );
    assert_eq!(redirect(&reply), "users.php?update=promote");
    assert_eq!(
        set_roles(&world),
        vec![(3, "editor".to_owned()), (2, "administrator".to_owned())]
    );
    assert_eq!(*world.scope.runs.borrow(), vec!["user", "user"]);
}

#[test]
fn promote_none_clears_role() {
    let world = world(false, PROMOTER);
    let reply = bulk(
        &world,
        &[
            ("action", s("promote")),
            ("ids", ids(&[3])),
            ("role", s("none")),
        ],
    );
    assert_eq!(redirect(&reply), "users.php?update=promote");
    assert_eq!(set_roles(&world), vec![(3, String::new())]);
}

#[test]
fn promote_on_network_refuses_a_non_member() {
    let world = world(true, PROMOTER);
    world
        .membership
        .as_ref()
        .unwrap()
        .members
        .borrow_mut()
        .insert(3, vec![1]);
    let reply = bulk(
        &world,
        &[
            ("action", s("promote")),
            ("ids", ids(&[3, 2])),
            ("role", s("editor")),
        ],
    );
    assert_eq!(
        refusal(&reply),
        (
            403,
            "not_member".into(),
            "One of the selected users is not a member of this site.".into()
        )
    );
    assert!(set_roles(&world).is_empty());
}

#[test]
fn promote_unbound_role_writes_501_after_permission() {
    let mut inner = World::new();
    inner.role_writes = None;
    let world = Rc::new(inner);
    let body = [
        ("action", s("promote")),
        ("ids", ids(&[2])),
        ("role", s("editor")),
    ];
    assert_eq!(bulk(&world, &body).status, 403);
    world.grant(PROMOTER);
    assert_eq!(area(&bulk(&world, &body)), "users");
}

#[test]
fn resetpassword_skips_self_counts() {
    let world = world(false, &["list_users"]);
    world.editable(&[1, 3]);
    let reply = bulk(
        &world,
        &[("action", s("resetpassword")), ("ids", ids(&[3, 1]))],
    );
    assert_eq!(
        redirect(&reply),
        "users.php?reset_count=1&update=resetpassword"
    );
    assert_eq!(
        *world.reset.as_ref().unwrap().asked.borrow(),
        vec!["author"]
    );
}

#[test]
fn resetpassword_refuses_whole_batch() {
    let world = world(false, &["list_users"]);
    world.editable(&[3]);
    let reply = bulk(
        &world,
        &[("action", s("resetpassword")), ("ids", ids(&[3, 2]))],
    );
    assert_eq!(
        refusal(&reply),
        (403, "edit_user".into(), NOT_EDITABLE.into())
    );
    assert!(world.reset.as_ref().unwrap().asked.borrow().is_empty());

    // A link that could not be sent is not counted.
    world.editable(&[2]);
    *world.reset.as_ref().unwrap().error.borrow_mut() =
        Some(support::wp_error("retrieve_password_email_failure", "No."));
    let reply = bulk(
        &world,
        &[("action", s("resetpassword")), ("ids", ids(&[3, 2]))],
    );
    assert_eq!(
        redirect(&reply),
        "users.php?reset_count=0&update=resetpassword"
    );
}

#[test]
fn resetpassword_unbound_501() {
    let mut inner = World::new();
    inner.reset = None;
    let world = Rc::new(inner);
    world.grant(&["list_users"]);
    world.editable(&[2]);
    let reply = bulk(
        &world,
        &[("action", s("resetpassword")), ("ids", ids(&[2]))],
    );
    assert_eq!(area(&reply), "password-reset");
}

#[test]
fn delete_confirmation_url_on_single_site() {
    let world = world(false, &["list_users"]);
    let reply = bulk(
        &world,
        &[
            ("action", s("delete")),
            ("ids", ids(&[2, 3])),
            (
                "list",
                object(&[("role", s("subscriber")), ("update", s("promote"))]),
            ),
        ],
    );
    assert_eq!(
        redirect(&reply),
        "users.php?action=delete&users[]=2&users[]=3&wp_http_referer=%2Fwp-admin%2Fusers.php%3Frole%3Dsubscriber"
    );
    assert!(deleted(&world).is_empty());

    // Delete on a network is refused.
    let world = self::world(true, &["list_users"]);
    let reply = bulk(&world, &[("action", s("delete")), ("ids", ids(&[2]))]);
    assert_eq!(
        refusal(&reply),
        (
            400,
            "delete_users".into(),
            "User deletion is not allowed from this screen.".into()
        )
    );
}

#[test]
fn remove_confirmation_refused_single_site_400() {
    let world = world(false, &["list_users"]);
    let reply = bulk(&world, &[("action", s("remove")), ("ids", ids(&[2]))]);
    assert_eq!(
        refusal(&reply),
        (
            400,
            "remove_users".into(),
            "You cannot remove users.".into()
        )
    );

    let world = self::world(true, &["list_users"]);
    let reply = bulk(&world, &[("action", s("remove")), ("ids", ids(&[2]))]);
    assert_eq!(
        redirect(&reply),
        "users.php?action=remove&users[]=2&wp_http_referer=%2Fwp-admin%2Fusers.php"
    );
    assert!(removed(&world).is_empty());
}

#[test]
fn plugin_action_redirect_captured() {
    let world = world(false, &["list_users"]);
    *world.bulk.outcome.borrow_mut() = BulkOutcome {
        result: Value::Null,
        redirect: Some(format!("{ADMIN}users.php?acme=redirected")),
    };
    let reply = bulk(
        &world,
        &[
            ("action", s("acme_bulk")),
            ("ids", ids(&[2, 3])),
            (
                "list",
                object(&[("role", s("subscriber")), ("update", s("del"))]),
            ),
        ],
    );
    assert_eq!(redirect(&reply), "users.php?acme=redirected");
    let runs = world.bulk.runs.borrow();
    assert_eq!(
        *runs,
        vec![(
            "users".to_owned(),
            BTreeMap::from([("role".to_owned(), "subscriber".to_owned())]),
            vec![
                s(&format!("{ADMIN}users.php?role=subscriber")),
                s("acme_bulk"),
                ids(&[2, 3]),
            ],
        )]
    );
    assert_eq!(*world.scope.runs.borrow(), vec!["user"]);
}

#[test]
fn plugin_action_string_result() {
    let world = world(false, &["list_users"]);
    *world.bulk.outcome.borrow_mut() = BulkOutcome {
        result: s(&format!("{ADMIN}users.php?acme=2")),
        redirect: None,
    };
    let body = [("action", s("acme_bulk")), ("ids", ids(&[2, 3]))];
    assert_eq!(redirect(&bulk(&world, &body)), "users.php?acme=2");

    // No location left: the list.
    for result in [Value::Bool(false), s(""), Value::Int(3)] {
        world.bulk.outcome.borrow_mut().result = result;
        assert_eq!(redirect(&bulk(&world, &body)), "users.php");
    }

    // An off-site location: the list.
    world.bulk.outcome.borrow_mut().result = s("https://evil.example/");
    assert_eq!(redirect(&bulk(&world, &body)), "users.php");
}

#[test]
fn plugin_action_failure_is_the_scopes_error() {
    let world = world(false, &["list_users"]);
    *world.bulk.error.borrow_mut() = Some(AdminError::Handler {
        code: "user_write_died".into(),
        message: "<p>Stopped &amp; gone.</p>".into(),
        status: 500,
    });
    let reply = bulk(&world, &[("action", s("acme_bulk")), ("ids", ids(&[2]))]);
    assert_eq!(
        refusal(&reply),
        (500, "user_write_died".into(), "Stopped & gone.".into())
    );
    assert!(reply.body.get("redirect").is_none());
}

// ---- users/delete -----------------------------------------------------------------------------------------------

const DELETER: &[&str] = &["list_users", "delete_users", "delete_user"];

#[test]
fn delete_multisite_400_before_cap() {
    // A site administrator: list_users, not delete_users.
    let world = world(true, &["list_users"]);
    let body = [
        ("ids", ids(&[2])),
        ("options", object(&[("2", s("delete"))])),
    ];
    assert_eq!(
        refusal(&delete(&world, &body)),
        (
            400,
            "delete_users".into(),
            "User deletion is not allowed from this screen.".into()
        )
    );

    // Without list_users, the list's 403 first.
    let world = self::world(true, &[]);
    assert_eq!(
        refusal(&delete(&world, &body)),
        (
            403,
            "user_forbidden".into(),
            "Sorry, you are not allowed to list users.".into()
        )
    );

    // A single site without delete_users.
    let world = self::world(false, &["list_users"]);
    assert_eq!(
        refusal(&delete(&world, &body)),
        (
            403,
            "user_forbidden".into(),
            "Sorry, you are not allowed to delete users.".into()
        )
    );
    assert!(deleted(&world).is_empty());
}

#[test]
fn delete_missing_option_redirect_error_true() {
    let world = world(false, DELETER);
    for options in [object(&[("2", s("delete"))]), object(&[]), Value::Null] {
        let reply = delete(
            &world,
            &[("ids", ids(&[2, 3])), ("options", options.clone())],
        );
        assert_eq!(
            redirect(&reply),
            "users.php?action=delete&users[]=2&users[]=3&error=true",
            "{options:?}"
        );
    }
    // An option that is neither delete nor reassign is missing too.
    let reply = delete(
        &world,
        &[("ids", ids(&[2])), ("options", object(&[("2", s("keep"))]))],
    );
    assert_eq!(
        redirect(&reply),
        "users.php?action=delete&users[]=2&error=true"
    );
    assert!(deleted(&world).is_empty());
}

#[test]
fn delete_refusal_deletes_nobody() {
    let world = world(false, DELETER);
    world.deny("delete_user", 3);
    let reply = delete(
        &world,
        &[
            ("ids", ids(&[2, 3])),
            ("options", object(&[("2", s("delete")), ("3", s("delete"))])),
        ],
    );
    assert_eq!(
        refusal(&reply),
        (
            403,
            "delete_user".into(),
            "Sorry, you are not allowed to delete that user.".into()
        )
    );
    assert!(deleted(&world).is_empty());
}

#[test]
fn delete_self_err_admin_del() {
    let world = world(false, DELETER);
    let reply = delete(
        &world,
        &[
            ("ids", ids(&[2, 1])),
            ("options", object(&[("2", s("delete"))])),
        ],
    );
    assert_eq!(
        redirect(&reply),
        "users.php?delete_count=1&update=err_admin_del"
    );
    assert_eq!(deleted(&world), vec![(2, None)]);
}

#[test]
fn delete_reassign_passes_target() {
    let world = world(false, DELETER);
    let reply = delete(
        &world,
        &[
            ("ids", ids(&[2, 3])),
            (
                "options",
                object(&[("2", s("reassign")), ("3", s("reassign"))]),
            ),
            ("reassign", object(&[("2", s("1")), ("x", Value::Int(4))])),
            (
                "referer",
                s("/wp-admin/users.php?role=author&updated=1&delete_count=9"),
            ),
        ],
    );
    assert_eq!(
        redirect(&reply),
        "users.php?role=author&delete_count=1&update=err_missing_reassign"
    );
    assert_eq!(deleted(&world), vec![(2, Some(1))]);
}

#[test]
fn delete_referer_other_host_falls_back() {
    let world = world(false, DELETER);
    let reply = delete(&world, &[("referer", s("https://evil.example/"))]);
    assert_eq!(redirect(&reply), "users.php");
    let reply = delete(&world, &[("referer", s("users.php?role=editor"))]);
    assert_eq!(redirect(&reply), "users.php?role=editor");
    let reply = delete(
        &world,
        &[
            ("ids", ids(&[2])),
            ("options", object(&[("2", s("delete"))])),
            ("referer", s("https://evil.example/users.php")),
        ],
    );
    assert_eq!(redirect(&reply), "users.php?delete_count=1&update=del");
}

#[test]
fn delete_unbound_writes_501_after_permission() {
    let mut inner = World::new();
    inner.writes = None;
    let world = Rc::new(inner);
    let body = [
        ("ids", ids(&[2])),
        ("options", object(&[("2", s("delete"))])),
    ];
    assert_eq!(delete(&world, &body).status, 403);
    world.grant(DELETER);
    assert_eq!(area(&delete(&world, &body)), "users");
}

#[test]
fn delete_args_checked_before_permission() {
    let world = world(false, &[]);
    let reply = delete(
        &world,
        &[
            ("ids", Value::List(vec![Value::Int(2), s("abc")])),
            ("options", s("x")),
            ("referer", Value::Int(1)),
        ],
    );
    assert_eq!(reply.status, 400, "{:?}", reply.body);
    assert_eq!(reply.body.get("code"), Some(&s("rest_invalid_param")));
    let data = reply.body.get("data").unwrap();
    assert_eq!(
        data.get("params").and_then(|p| p.get("ids")),
        Some(&s("ids[1] is not of type integer."))
    );
    assert_eq!(
        data.get("params").and_then(|p| p.get("options")),
        Some(&s("options is not of type object."))
    );
    assert_eq!(
        data.get("params").and_then(|p| p.get("referer")),
        Some(&s("referer is not of type string."))
    );
}

// ---- users/remove -----------------------------------------------------------------------------------------------

#[test]
fn remove_skips_refused_err_admin_remove() {
    let world = world(true, &["list_users", "remove_users", "remove_user"]);
    world.deny("remove_user", 1);
    let reply = remove(
        &world,
        &[
            ("ids", ids(&[2, 1])),
            ("referer", s("/wp-admin/users.php?role=subscriber")),
        ],
    );
    assert_eq!(
        redirect(&reply),
        "users.php?role=subscriber&update=err_admin_remove"
    );
    assert_eq!(removed(&world), vec![(2, 1)]);

    let reply = remove(&world, &[("ids", ids(&[3]))]);
    assert_eq!(redirect(&reply), "users.php?update=remove");
}

#[test]
fn remove_permission_order() {
    let body = [("ids", ids(&[2]))];
    // A single site refuses after list_users, before remove_users.
    let world = world(false, &["list_users"]);
    assert_eq!(
        refusal(&remove(&world, &body)),
        (
            400,
            "remove_users".into(),
            "You cannot remove users.".into()
        )
    );
    let world = self::world(false, &[]);
    assert_eq!(remove(&world, &body).status, 403);
    let world = self::world(true, &["list_users"]);
    assert_eq!(
        refusal(&remove(&world, &body)),
        (
            403,
            "user_forbidden".into(),
            "Sorry, you are not allowed to remove users.".into()
        )
    );
    assert!(removed(&world).is_empty());

    // No ids: back to the referer, nothing removed.
    let world = self::world(true, &["list_users", "remove_users", "remove_user"]);
    let reply = remove(&world, &[("referer", s("users.php?role=editor"))]);
    assert_eq!(redirect(&reply), "users.php?role=editor");
    assert!(removed(&world).is_empty());
}

#[test]
fn remove_unbound_membership_501() {
    let mut inner = World::new();
    inner.multisite = true;
    inner.membership = None;
    let world = Rc::new(inner);
    world.grant(&["list_users", "remove_users", "remove_user"]);
    assert_eq!(area(&remove(&world, &[("ids", ids(&[2]))])), "membership");
}

// ---- ids --------------------------------------------------------------------------------------------------------

#[test]
fn ids_absint_filtered() {
    assert_eq!(
        absint_ids(&Value::List(vec![
            Value::Int(0),
            Value::Int(-3),
            s("7"),
            Value::Int(5),
            s("abc"),
            s("12abc"),
            Value::Float(4.9),
            Value::Bool(true),
            Value::Null,
        ])),
        vec![3, 7, 5, 12, 4, 1]
    );
    // `(array) $ids`: a scalar is one entry (the route's schema has split a list given as text already).
    assert_eq!(absint_ids(&s("2,0,3")), vec![2]);
    assert_eq!(absint_ids(&Value::Int(4)), vec![4]);
    assert_eq!(absint_ids(&Value::Null), Vec::<u64>::new());

    // Through the route: 0 is dropped, a negative ID is its absolute value.
    let world = world(false, PROMOTER);
    let reply = bulk(
        &world,
        &[
            ("action", s("promote")),
            (
                "ids",
                Value::List(vec![Value::Int(0), Value::Int(-3), s("2")]),
            ),
            ("role", s("editor")),
        ],
    );
    assert_eq!(redirect(&reply), "users.php?update=promote");
    assert_eq!(
        set_roles(&world),
        vec![(3, "editor".to_owned()), (2, "editor".to_owned())]
    );

    // A list given as text is split as the schema splits it.
    let reply = bulk(
        &world,
        &[
            ("action", s("promote")),
            ("ids", s("3, 0,2")),
            ("role", s("subscriber")),
        ],
    );
    assert_eq!(redirect(&reply), "users.php?update=promote");
    assert_eq!(set_roles(&world).len(), 4);

    // A non-numeric entry is refused by the route's schema before anything runs.
    let reply = bulk(
        &world,
        &[
            ("action", s("promote")),
            ("ids", Value::List(vec![Value::Int(2), s("abc")])),
            ("role", s("editor")),
        ],
    );
    assert_eq!(reply.status, 400, "{:?}", reply.body);
    assert_eq!(set_roles(&world).len(), 4);
}

// ---- An unbound area never hides a refusal ----------------------------------------------------------------------

#[test]
fn promote_unbound_without_promote_users_403() {
    let body = [
        ("action", s("promote")),
        ("ids", ids(&[3, 2])),
        ("role", s("editor")),
    ];
    // RoleWrites unbound: without promote_users, the 403, not the 501.
    let mut inner = World::new();
    inner.role_writes = None;
    let world = Rc::new(inner);
    world.grant(&["exist", "list_users", "promote_user"]);
    assert_eq!(
        refusal(&bulk(&world, &body)),
        (403, "promote_users".into(), NOT_EDITABLE.into())
    );
    // An ID without promote_user, and one's own role removed, answer 403 too.
    world.grant(&["promote_users"]);
    world.deny("promote_user", 2);
    assert_eq!(
        refusal(&bulk(&world, &body)),
        (403, "promote_user".into(), NOT_EDITABLE.into())
    );
    let own = [
        ("action", s("promote")),
        ("ids", ids(&[3, 1])),
        ("role", s("none")),
    ];
    assert_eq!(refusal(&bulk(&world, &own)).1, "own_role");
    // Allowed: the 501.
    let allowed = [
        ("action", s("promote")),
        ("ids", ids(&[3])),
        ("role", s("editor")),
    ];
    assert_eq!(area(&bulk(&world, &allowed)), "users");

    // Membership unbound on a network: the same order.
    let mut inner = World::new();
    inner.multisite = true;
    inner.membership = None;
    let world = Rc::new(inner);
    world.grant(&["exist", "list_users", "promote_user"]);
    assert_eq!(refusal(&bulk(&world, &body)).0, 403);
    world.grant(&["promote_users"]);
    assert_eq!(area(&bulk(&world, &body)), "membership");
    assert!(set_roles(&world).is_empty());
    assert!(world.scope.runs.borrow().is_empty());
}

#[test]
fn promote_unbound_role_forbidden_before_promote_user() {
    // `wp_admin_change_roles()` checks `promote_users`, then the role (user-actions.php:552), then each id. With
    // RoleWrites unbound, a role the caller cannot give answers `role_forbidden`, even beside an id they cannot
    // promote.
    let mut inner = World::new();
    inner.role_writes = None;
    let world = Rc::new(inner);
    world.grant(&["exist", "list_users", "promote_users"]);
    world.deny("promote_user", 2);
    for role in ["superhero", "", "0"] {
        let body = [
            ("action", s("promote")),
            ("ids", ids(&[2])),
            ("role", s(role)),
        ];
        assert_eq!(
            refusal(&bulk(&world, &body)),
            (
                403,
                "role_forbidden".into(),
                "Sorry, you are not allowed to give users that role.".into()
            ),
            "{role:?}"
        );
    }
    // `none` is no role on this site: on to the ids.
    let none = [
        ("action", s("promote")),
        ("ids", ids(&[2])),
        ("role", s("none")),
    ];
    assert_eq!(refusal(&bulk(&world, &none)).1, "promote_user");

    // Users unbound too: the roles cannot be read, but no role (empty, `0`) is still refused first.
    let mut inner = World::new();
    inner.role_writes = None;
    inner.writes = None;
    let world = Rc::new(inner);
    world.grant(&["exist", "list_users", "promote_users"]);
    world.deny("promote_user", 2);
    let empty = [
        ("action", s("promote")),
        ("ids", ids(&[2])),
        ("role", s("")),
    ];
    assert_eq!(refusal(&bulk(&world, &empty)).1, "role_forbidden");
    assert!(world.scope.runs.borrow().is_empty());
}

#[test]
fn resetpassword_unbound_refused_id_403() {
    let mut inner = World::new();
    inner.reset = None;
    let world = Rc::new(inner);
    world.grant(&["exist", "list_users"]);
    world.editable(&[2]);
    let body = [("action", s("resetpassword")), ("ids", ids(&[2, 3]))];
    assert_eq!(
        refusal(&bulk(&world, &body)),
        (403, "edit_user".into(), NOT_EDITABLE.into())
    );
    world.editable(&[3]);
    assert_eq!(area(&bulk(&world, &body)), "password-reset");

    // The users area unbound: the same.
    let mut inner = World::new();
    inner.users = None;
    let world = Rc::new(inner);
    world.grant(&["exist", "list_users"]);
    world.editable(&[2]);
    assert_eq!(refusal(&bulk(&world, &body)).0, 403);
    assert!(world.reset.as_ref().unwrap().asked.borrow().is_empty());
    assert!(world.scope.runs.borrow().is_empty());
}
