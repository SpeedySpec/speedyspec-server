//! `terms/{id}` DELETE (`delete_item()` over `wp_admin_delete_term()`): its permission checks, the results it
//! answers, the answers for the list and the term edit screen, its hooks and an unbound area.

mod support;

use std::rc::Rc;

use speedyspec_admin_contracts::{AdminError, AdminReply, PlainRouteHandler};
use speedyspec_admin_terms::{TERMS_DELETE, terms_operations};
use speedyspec_operation_contracts::Value;
use speedyspec_php_serialize::PhpValue;
use speedyspec_wp_list_tables_contracts::ListPart;
use speedyspec_wp_taxonomy_contracts::{TermDeleted, TermRefusal};
use support::fakes::{TermWriteAnswer, World, call, s, term};

/// `category` and `post_tag` registered; the term ports and the list tables bound; the user allowed to manage and
/// edit categories and to delete terms; term 5 of `category` stored.
fn world() -> Rc<World> {
    let world = World::default();
    world.bind(&["terms", "list-tables"]);
    world.taxonomies.add_core_term_taxonomies();
    world
        .identity
        .allow(&["manage_categories", "edit_categories", "delete_term"]);
    world.terms.insert(term(5, "category", "News", 0));
    Rc::new(world)
}

fn route(world: &Rc<World>) -> Rc<dyn PlainRouteHandler> {
    terms_operations(world.factory())
        .into_iter()
        .find(|o| o.spec.name.as_str() == TERMS_DELETE)
        .unwrap()
        .handler
}

fn delete(world: &Rc<World>, body: Value) -> Result<AdminReply, AdminError> {
    route(world).handle(&call(body, &[], &[("id", s("5"))]))
}

fn handler(error: AdminError) -> (String, u16, String) {
    match error {
        AdminError::Handler {
            code,
            message,
            status,
        } => (code, status, message),
        other => panic!("not a handler error: {other:?}"),
    }
}

fn parts(code: &str, status: u16, message: &str) -> (String, u16, String) {
    (code.to_owned(), status, message.to_owned())
}

fn list_body() -> Value {
    Value::map([("taxonomy", s("category"))])
}

fn term_body() -> Value {
    Value::map([("taxonomy", s("category")), ("screen", s("term"))])
}

// --- permissions ---

#[test]
fn delete_term_screen_needs_manage_terms_first() {
    let world = world();
    world.identity.allow(&["delete_term"]);
    let error = delete(&world, term_body()).unwrap_err();
    assert_eq!(
        handler(error),
        parts(
            "term_forbidden",
            403,
            "Sorry, you are not allowed to manage terms in this taxonomy."
        )
    );
    assert!(!world.identity.checked().contains(&"delete_term".to_owned()));
    assert_eq!(world.term_writes.count("delete"), 0);
}

#[test]
fn delete_list_needs_no_manage_terms() {
    let world = world();
    world.identity.allow(&["delete_term"]);
    delete(&world, list_body()).unwrap();
    // The first capability asked is delete_term (the list's answer asks manage_terms later).
    assert_eq!(world.identity.checked()[0], "delete_term");
    assert_eq!(world.term_writes.count("delete"), 1);
}

#[test]
fn delete_default_term_403() {
    // map_meta_cap() refuses delete_term for a default term (the users lane): the fake refuses id 5.
    let world = world();
    world.identity.refused_ids.borrow_mut().push(5);
    let error = delete(&world, list_body()).unwrap_err();
    assert_eq!(
        handler(error),
        parts(
            "term_forbidden",
            403,
            "Sorry, you are not allowed to delete this item."
        )
    );
    assert_eq!(world.term_writes.count("delete"), 0);
    assert!(world.terms.calls.borrow().is_empty());
}

#[test]
fn delete_term_rechecks_delete_term_inside_the_write() {
    use speedyspec_admin_content_testing::{FakeTermWrites, FakeTerms};
    use speedyspec_admin_terms::delete::delete_term;
    let world = world();
    let p = world.ports();
    let terms = FakeTerms::default();
    let writes = FakeTermWrites::default();
    world.identity.allowed.borrow_mut().clear();
    let error = delete_term(&p, Some(1), &terms, &writes, 5, "category").unwrap_err();
    assert_eq!(
        handler(error),
        parts(
            "term_forbidden",
            403,
            "Sorry, you are not allowed to delete this item."
        )
    );
    assert_eq!(writes.count("delete"), 0);
    assert!(terms.calls.borrow().is_empty());
}

#[test]
fn delete_term_of_id_0_asks_identity() {
    // No short-circuit: the reference asks current_user_can( 'delete_term', 0 ).
    use speedyspec_admin_content_testing::{FakeTermWrites, FakeTerms};
    use speedyspec_admin_terms::delete::delete_term;
    let world = world();
    let p = world.ports();
    let terms = FakeTerms::default();
    let writes = FakeTermWrites::default();
    let deleted = delete_term(&p, Some(1), &terms, &writes, 0, "category").unwrap();
    assert_eq!(deleted, 1);
    let checks = world.identity.checks.borrow();
    assert_eq!(
        checks.last(),
        Some(&("delete_term".to_owned(), vec![Value::Int(0)]))
    );
    assert_eq!(terms.count("get"), 1);
    assert_eq!(writes.count("delete"), 0);
}

// --- results ---

#[test]
fn delete_other_taxonomy_term_answers_success() {
    // get_term() of a term of another taxonomy is null: 1, nothing deleted.
    let world = world();
    world.terms.terms.borrow_mut().clear();
    world.terms.insert(term(5, "post_tag", "News", 0));
    let reply = delete(&world, list_body()).unwrap();
    assert_eq!(reply.status, 200);
    assert_eq!(world.term_writes.count("delete"), 0);
    assert_eq!(reply.body.get("id"), Some(&Value::Int(5)));
}

#[test]
fn delete_refused_lookup_answers_success() {
    // get_term()'s WP_Error: 1, nothing deleted.
    let world = world();
    *world.terms.refusal.borrow_mut() = Some(TermRefusal {
        code: "invalid_taxonomy".to_owned(),
        message: "Invalid taxonomy.".to_owned(),
        data: PhpValue::Null,
    });
    delete(&world, list_body()).unwrap();
    assert_eq!(world.term_writes.count("delete"), 0);
}

#[test]
fn delete_default_term_result_0_term_not_deleted_500() {
    let world = world();
    *world.term_writes.answer.borrow_mut() = TermWriteAnswer::Deleted(TermDeleted::DefaultTerm);
    let error = delete(&world, list_body()).unwrap_err();
    assert_eq!(
        handler(error),
        parts(
            "term_not_deleted",
            500,
            "An error occurred while processing your request. Please try again later."
        )
    );
    assert_eq!(world.term_writes.count("delete"), 1);
}

#[test]
fn delete_missing_result_0_term_not_deleted_500() {
    let world = world();
    *world.term_writes.answer.borrow_mut() = TermWriteAnswer::Deleted(TermDeleted::Missing);
    let error = delete(&world, list_body()).unwrap_err();
    assert_eq!(handler(error).0, "term_not_deleted");
}

#[test]
fn delete_refused_write_is_truthy_and_answers_success() {
    // wp_delete_term()'s WP_Error is truthy: `? 1 : 0` gives 1 (reference parity, not an error answer).
    let world = world();
    *world.term_writes.answer.borrow_mut() = TermWriteAnswer::Refused(TermRefusal {
        code: "invalid_taxonomy".to_owned(),
        message: "Invalid taxonomy.".to_owned(),
        data: PhpValue::Null,
    });
    let reply = delete(&world, list_body()).unwrap();
    assert_eq!(reply.status, 200);
    assert_eq!(world.term_writes.count("delete"), 1);
}

#[test]
fn delete_failed_500() {
    let world = world();
    *world.term_writes.answer.borrow_mut() = TermWriteAnswer::Failed;
    let error = delete(&world, list_body()).unwrap_err();
    assert_eq!(
        handler(error),
        parts(
            "term_write_failed",
            500,
            "An error has occurred. Please reload the page and try again."
        )
    );
}

#[test]
fn delete_died_500() {
    let world = world();
    *world.write_scope.die.borrow_mut() = Some(("<p>Tom &amp; Jerry died.</p>".to_owned(), 200));
    let error = delete(&world, list_body()).unwrap_err();
    assert_eq!(
        handler(error),
        parts("term_write_died", 500, "Tom & Jerry died.")
    );
}

// --- answers ---

#[test]
fn delete_edit_tags_answer_row_null_pagination_asked() {
    let world = world();
    let reply = delete(&world, list_body()).unwrap();
    assert_eq!(reply.status, 200);
    assert_eq!(reply.body.get("row"), Some(&Value::Null));
    assert_eq!(reply.body.get("parentRow"), Some(&Value::Null));
    let requests = world.list_tables.requests.borrow();
    assert_eq!(requests.len(), 1);
    assert_eq!(requests[0].screen_id, "edit-category");
    assert!(
        requests[0]
            .parts
            .iter()
            .any(|part| matches!(part, ListPart::Pagination { .. }))
    );
    assert!(
        !requests[0]
            .parts
            .iter()
            .any(|part| matches!(part, ListPart::Row { .. }))
    );
    // The term is not read for a row after a delete: one read, the write's.
    assert_eq!(world.terms.count("get"), 1);
    let built = world.answers.built.borrow();
    assert_eq!(built.len(), 1);
    assert_eq!(built[0].0, "edit-tags");
    assert_eq!(built[0].2.get("write"), Some(&s("delete")));
    assert_eq!(built[0].2.get("id"), Some(&Value::Int(5)));
    assert_eq!(built[0].2.get("location"), Some(&s("")));
}

#[test]
fn delete_term_screen_lands_on_list_with_message_2() {
    let world = world();
    let reply = delete(&world, term_body()).unwrap();
    assert_eq!(reply.status, 200);
    assert_eq!(
        reply.body.get("redirect"),
        Some(&s("edit-tags.php?taxonomy=category&message=2"))
    );
    assert_eq!(world.term_writes.count("delete"), 1);
}

#[test]
fn delete_term_screen_drops_tag_id_action_and_paged() {
    let world = world();
    let reply = delete(
        &world,
        Value::map([
            ("taxonomy", s("category")),
            ("screen", s("term")),
            (
                "referer",
                s("term.php?taxonomy=category&tag_ID=5&action=edit&paged=3"),
            ),
        ]),
    )
    .unwrap();
    assert_eq!(
        reply.body.get("redirect"),
        Some(&s("term.php?taxonomy=category&message=2"))
    );
}

#[test]
fn delete_term_screen_ignores_result_0() {
    let world = world();
    *world.term_writes.answer.borrow_mut() = TermWriteAnswer::Deleted(TermDeleted::DefaultTerm);
    let reply = delete(&world, term_body()).unwrap();
    assert_eq!(reply.status, 200);
    assert_eq!(
        reply.body.get("redirect"),
        Some(&s("edit-tags.php?taxonomy=category&message=2"))
    );
}

// --- hooks ---

#[test]
fn delete_edit_tags_hooks_in_order() {
    let world = world();
    delete(&world, list_body()).unwrap();
    assert_eq!(
        world.fired(),
        [
            "wp_admin_term_answer_builders",
            "run:term:enter",
            "delete_term",
            "run:term:exit",
            "wp_admin_term_answer_builders",
        ]
    );
}

#[test]
fn delete_term_hooks_in_order() {
    let world = world();
    delete(&world, term_body()).unwrap();
    assert_eq!(
        world.fired(),
        [
            "wp_admin_term_answer_builders",
            "run:term:enter",
            "delete_term",
            "run:term:exit",
            "redirect_term_location",
            "wp_admin_term_answer_builders",
        ]
    );
}

// --- unbound ---

#[test]
fn delete_unbound_501_after_permission() {
    let world = World::default();
    world.bind(&["taxonomies", "list-tables"]);
    world.taxonomies.add_core_term_taxonomies();
    let world = Rc::new(world);
    // Without the capability: 403 first.
    let error = delete(&world, list_body()).unwrap_err();
    assert_eq!(handler(error).1, 403);
    // With it: 501 area terms, nothing read or written.
    world.identity.allow(&["delete_term"]);
    match delete(&world, list_body()).unwrap_err() {
        AdminError::Unavailable { area } => assert_eq!(area, "terms"),
        other => panic!("not a 501: {other:?}"),
    }
    assert_eq!(world.term_writes.count("delete"), 0);
    assert!(world.terms.calls.borrow().is_empty());
    assert!(world.write_scope.used.borrow().is_empty());
}
