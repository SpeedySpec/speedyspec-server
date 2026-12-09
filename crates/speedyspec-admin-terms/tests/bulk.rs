//! `terms/bulk` POST (`bulk_items()` over `wp_admin_deletable_term_ids()` and `wp_admin_bulk_terms()`): delete of
//! the ids the user may delete, a plugin's action in the `edit-{taxonomy}` screen, where each answers, its hooks and
//! an unbound area.

mod support;

use std::rc::Rc;

use speedyspec_admin_contracts::{AdminError, AdminReply, PlainRouteHandler};
use speedyspec_admin_terms::bulk::absint_ids;
use speedyspec_admin_terms::{TERMS_BULK, terms_operations};
use speedyspec_operation_contracts::Value;
use support::fakes::{BulkHandler, World, call, s, term};

/// `category` and `post_tag` registered; the term ports bound; the user allowed to manage and delete categories
/// and to delete each term; terms 3, 4 and 5 of `category` stored.
fn world() -> Rc<World> {
    let world = World::default();
    world.bind(&["terms"]);
    world.taxonomies.add_core_term_taxonomies();
    world
        .identity
        .allow(&["manage_categories", "delete_categories", "delete_term"]);
    for id in [3, 4, 5] {
        world.terms.insert(term(id, "category", "T", 0));
    }
    Rc::new(world)
}

/// The same, with only the taxonomy registry bound (no term reads or writes).
fn registry_only() -> Rc<World> {
    let world = World::default();
    world.bind(&["taxonomies"]);
    world.taxonomies.add_core_term_taxonomies();
    world
        .identity
        .allow(&["manage_categories", "delete_categories", "delete_term"]);
    Rc::new(world)
}

fn route(world: &Rc<World>) -> Rc<dyn PlainRouteHandler> {
    terms_operations(world.factory())
        .into_iter()
        .find(|o| o.spec.name.as_str() == TERMS_BULK)
        .unwrap()
        .handler
}

fn bulk(world: &Rc<World>, body: Value) -> Result<AdminReply, AdminError> {
    route(world).handle(&call(body, &[], &[]))
}

fn map(entries: &[(&str, Value)]) -> Value {
    Value::map(entries.iter().map(|(k, v)| (*k, v.clone())))
}

fn ints(ids: &[i64]) -> Value {
    Value::List(ids.iter().map(|id| Value::Int(*id)).collect())
}

fn body(action: &str, ids: &[i64]) -> Value {
    map(&[
        ("taxonomy", s("category")),
        ("action", s(action)),
        ("ids", ints(ids)),
    ])
}

fn with_list(action: &str, ids: &[i64], list: Value) -> Value {
    map(&[
        ("taxonomy", s("category")),
        ("action", s(action)),
        ("ids", ints(ids)),
        ("list", list),
    ])
}

fn redirect_of(reply: Result<AdminReply, AdminError>) -> String {
    let reply = reply.expect("an answer");
    assert_eq!(reply.status, 200, "{:?}", reply.body);
    assert_eq!(
        reply.body.get("location"),
        Some(&Value::Null),
        "{:?}",
        reply.body
    );
    match reply.body.get("redirect") {
        Some(Value::String(redirect)) => redirect.clone(),
        other => panic!("redirect: {other:?}"),
    }
}

fn handler(reply: Result<AdminReply, AdminError>) -> (u16, String, String) {
    match reply {
        Err(AdminError::Handler {
            code,
            message,
            status,
        }) => (status, code, message),
        other => panic!("not a handler error: {other:?}"),
    }
}

fn err(status: u16, code: &str, message: &str) -> (u16, String, String) {
    (status, code.to_owned(), message.to_owned())
}

fn deleted(world: &Rc<World>) -> Vec<u64> {
    world
        .term_writes
        .calls
        .borrow()
        .iter()
        .filter(|c| c.method == "delete")
        .map(|c| c.term_id)
        .collect()
}

fn count(world: &Rc<World>, hook: &str) -> usize {
    world.fired().iter().filter(|h| *h == hook).count()
}

// --- deletable ids ---

#[test]
fn bulk_delete_drops_undeletable_ids_still_message_6() {
    // map_meta_cap() refuses delete_term for a default term (the users lane): the fake refuses id 4.
    let world = world();
    world.identity.refused_ids.borrow_mut().push(4);
    let reply = bulk(&world, body("delete", &[3, 4, 5]));
    assert_eq!(
        redirect_of(reply),
        "edit-tags.php?taxonomy=category&message=6"
    );
    assert_eq!(deleted(&world), [3, 5]);
    assert!(
        world
            .term_writes
            .calls
            .borrow()
            .iter()
            .all(|c| c.taxonomy == "category")
    );
    assert_eq!(
        world.fired(),
        [
            "run:term:enter",
            "current_screen",
            "delete_term",
            "delete_term",
            "run:term:exit",
            "redirect_term_location",
        ]
    );
}

#[test]
fn bulk_delete_empty_after_filter_still_message_6() {
    let world = world();
    world.identity.refused_ids.borrow_mut().extend([3, 4]);
    let reply = bulk(&world, body("bulk-delete", &[3, 4]));
    assert_eq!(
        redirect_of(reply),
        "edit-tags.php?taxonomy=category&message=6"
    );
    assert!(deleted(&world).is_empty());
    // delete_terms is still checked, once, inside the write.
    let checked = world.identity.checked();
    assert_eq!(
        checked.iter().filter(|c| *c == "delete_categories").count(),
        1
    );
    assert_eq!(world.bulk.screens.borrow().len(), 1);
}

#[test]
fn bulk_delete_without_delete_terms_403_nothing_deleted() {
    let world = world();
    world.identity.allow(&["manage_categories", "delete_term"]);
    let reply = bulk(&world, body("delete", &[3, 4]));
    assert_eq!(
        handler(reply),
        err(
            403,
            "term_forbidden",
            "Sorry, you are not allowed to delete these items."
        )
    );
    assert!(deleted(&world).is_empty());
    assert_eq!(count(&world, "redirect_term_location"), 0);
}

#[test]
fn bulk_delete_failed_write_500() {
    use support::fakes::TermWriteAnswer;
    let world = world();
    *world.term_writes.answer.borrow_mut() = TermWriteAnswer::Failed;
    let reply = bulk(&world, body("delete", &[3, 4]));
    assert_eq!(
        handler(reply),
        err(
            500,
            "term_write_failed",
            "An error has occurred. Please reload the page and try again."
        )
    );
    // The first failure stops the batch, as the throw does.
    assert_eq!(deleted(&world), [3]);
}

#[test]
fn bulk_delete_refused_write_is_ignored() {
    use speedyspec_php_serialize::PhpValue;
    use speedyspec_wp_taxonomy_contracts::TermRefusal;
    use support::fakes::TermWriteAnswer;
    let world = world();
    *world.term_writes.answer.borrow_mut() = TermWriteAnswer::Refused(TermRefusal {
        code: "nope".to_owned(),
        message: "No.".to_owned(),
        data: PhpValue::Null,
    });
    let reply = bulk(&world, body("delete", &[3, 4]));
    assert_eq!(
        redirect_of(reply),
        "edit-tags.php?taxonomy=category&message=6"
    );
    assert_eq!(deleted(&world), [3, 4]);
}

// --- redirects ---

#[test]
fn bulk_delete_redirect_paged() {
    let world = world();
    let reply = bulk(&world, with_list("delete", &[3], map(&[("paged", s("2"))])));
    assert_eq!(
        redirect_of(reply),
        "edit-tags.php?taxonomy=category&message=6&paged=2"
    );
}

#[test]
fn bulk_without_action_or_ids_runs_nothing() {
    for body in [
        body("-1", &[3]),
        body("", &[3]),
        body("delete", &[]),
        body("acme", &[0]),
    ] {
        let world = world();
        let reply = bulk(&world, body);
        assert_eq!(redirect_of(reply), "edit-tags.php?taxonomy=category");
        assert!(world.bulk.screens.borrow().is_empty());
        assert!(world.bulk.applied.borrow().is_empty());
        assert!(world.term_writes.calls.borrow().is_empty());
        assert!(world.write_scope.used.borrow().is_empty());
        assert_eq!(count(&world, "redirect_term_location"), 1);
    }
}

// --- plugin actions ---

#[test]
fn bulk_plugin_action_redirect_captured() {
    let world = world();
    *world.bulk.handler.borrow_mut() =
        BulkHandler::Redirect("edit-tags.php?taxonomy=category&acme=1".to_owned());
    let reply = bulk(&world, with_list("acme", &[3], map(&[("paged", s("2"))])));
    assert_eq!(redirect_of(reply), "edit-tags.php?taxonomy=category&acme=1");
    assert_eq!(count(&world, "redirect_term_location"), 0);
    assert_eq!(
        world.fired(),
        [
            "run:term:enter",
            "current_screen",
            "handle_bulk_actions-edit-category",
            "run:term:exit",
        ]
    );
}

#[test]
fn bulk_plugin_action_string_result_gets_paged() {
    let world = world();
    *world.bulk.handler.borrow_mut() = BulkHandler::Answer(s(
        "https://example.test/wp-admin/edit-tags.php?taxonomy=category&done=1",
    ));
    let reply = bulk(&world, with_list("acme", &[3], map(&[("paged", s("3"))])));
    assert_eq!(
        redirect_of(reply),
        "edit-tags.php?taxonomy=category&done=1&paged=3"
    );
    assert_eq!(count(&world, "redirect_term_location"), 1);
}

#[test]
fn bulk_plugin_action_false_result_list_path() {
    for answer in [
        BulkHandler::None,
        BulkHandler::Fails,
        BulkHandler::Answer(Value::Bool(false)),
        BulkHandler::Answer(s("")),
        BulkHandler::Answer(Value::Int(7)),
    ] {
        let world = world();
        *world.bulk.handler.borrow_mut() = answer;
        let reply = bulk(
            &world,
            with_list("acme", &[3], map(&[("orderby", s("name"))])),
        );
        assert_eq!(
            redirect_of(reply),
            "edit-tags.php?taxonomy=category&orderby=name"
        );
    }
}

#[test]
fn bulk_plugin_handler_args() {
    let world = world();
    bulk(&world, body("acme", &[3, 0, 4])).unwrap();
    assert_eq!(
        *world.bulk.applied.borrow(),
        [vec![Value::Bool(false), s("acme"), ints(&[3, 4])]]
    );
    let screens = world.bulk.screens.borrow();
    assert_eq!(screens.len(), 1);
    assert_eq!(screens[0].0, "edit-category");
    assert_eq!(screens[0].2, None);
    // No term is deleted, nothing of `delete_term` asked.
    assert!(world.term_writes.calls.borrow().is_empty());
    assert!(!world.identity.checked().contains(&"delete_term".to_owned()));
}

#[test]
fn bulk_plugin_action_needs_no_terms_port() {
    let world = registry_only();
    *world.bulk.handler.borrow_mut() = BulkHandler::Answer(s(
        "https://example.test/wp-admin/edit-tags.php?taxonomy=category&done=1",
    ));
    let reply = bulk(&world, body("acme", &[3]));
    assert_eq!(redirect_of(reply), "edit-tags.php?taxonomy=category&done=1");
}

#[test]
fn bulk_plugin_wp_error_is_a_fatal() {
    let world = world();
    *world.bulk.handler.borrow_mut() = BulkHandler::Error(AdminError::Handler {
        code: "acme_refused".to_owned(),
        message: "<b>No</b>".to_owned(),
        status: 409,
    });
    let reply = bulk(&world, body("acme", &[3]));
    // Standing ruling 4: a plugin bulk handler's WP_Error answers as WordPress's fatal error handler.
    assert_eq!(
        handler(reply),
        err(
            500,
            "internal_server_error",
            "There has been a critical error on this website."
        )
    );
    assert_eq!(count(&world, "redirect_term_location"), 0);
}

// --- unbound ---

#[test]
fn bulk_delete_unbound_501_nothing_deleted() {
    let world = registry_only();
    let reply = bulk(&world, body("delete", &[3]));
    match reply {
        Err(AdminError::Unavailable { area }) => assert_eq!(area, "terms"),
        other => panic!("not a 501: {other:?}"),
    }
    assert!(world.bulk.screens.borrow().is_empty());
    assert!(world.write_scope.used.borrow().is_empty());
}

#[test]
fn bulk_registry_unbound_501_after_401() {
    let world = Rc::new(World::default());
    let mut signed_out = call(body("delete", &[3]), &[], &[]);
    signed_out.user = None;
    match route(&world).handle(&signed_out) {
        Err(AdminError::Handler { status, .. }) => assert_eq!(status, 401),
        other => panic!("not a 401: {other:?}"),
    }
    match bulk(&world, body("delete", &[3])) {
        Err(AdminError::Unavailable { area }) => assert_eq!(area, "terms"),
        other => panic!("not a 501: {other:?}"),
    }
}

// --- ids and list query ---

#[test]
fn ids_absint_filtered() {
    let given = Value::List(vec![
        s("3"),
        Value::Int(-2),
        Value::Int(0),
        s("x"),
        Value::Int(5),
    ]);
    assert_eq!(absint_ids(&given), [3, 2, 5]);
}

#[test]
fn bulk_list_query_always_names_taxonomy() {
    let world = world();
    bulk(
        &world,
        with_list(
            "acme",
            &[3],
            map(&[
                ("paged", s("2")),
                ("taxonomy", s("post_tag")),
                ("message", s("6")),
            ]),
        ),
    )
    .unwrap();
    bulk(
        &world,
        with_list("acme", &[3], map(&[("orderby", s("name"))])),
    )
    .unwrap();
    let screens = world.bulk.screens.borrow();
    let pairs = |p: &[(&str, &str)]| -> Vec<(String, String)> {
        p.iter()
            .map(|(k, v)| ((*k).to_owned(), (*v).to_owned()))
            .collect()
    };
    assert_eq!(
        screens[0].1,
        pairs(&[("paged", "2"), ("taxonomy", "category")])
    );
    assert_eq!(
        screens[1].1,
        pairs(&[("taxonomy", "category"), ("orderby", "name")])
    );
}

// --- permissions ---

#[test]
fn bulk_subscriber_403_manage_text() {
    let world = world();
    world.identity.allow(&[]);
    let reply = bulk(&world, body("delete", &[3]));
    assert_eq!(
        handler(reply),
        err(
            403,
            "term_forbidden",
            "Sorry, you are not allowed to manage terms in this taxonomy."
        )
    );
    assert!(world.bulk.screens.borrow().is_empty());
    assert!(world.term_writes.calls.borrow().is_empty());
}

#[test]
fn bulk_missing_action_400_before_401() {
    let world = world();
    let mut signed_out = call(map(&[("taxonomy", s("category"))]), &[], &[]);
    signed_out.user = None;
    let reply = route(&world).handle(&signed_out).expect("a reply");
    assert_eq!(reply.status, 400);
}
