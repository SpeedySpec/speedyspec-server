//! `terms/{id}/inline` POST (`inline_item()` over `wp_admin_inline_save_term()`): its permission checks, what it
//! sends to `wp_update_term()`, its refusals, its answers and an unbound area.

mod support;

use std::rc::Rc;

use speedyspec_admin_contracts::{AdminError, AdminReply, PlainRouteHandler};
use speedyspec_admin_terms::{TERMS_INLINE, terms_operations};
use speedyspec_operation_contracts::Value;
use speedyspec_php_serialize::{PhpKey, PhpValue};
use speedyspec_wp_list_tables_contracts::ListPart;
use speedyspec_wp_taxonomy_contracts::{Term, TermRefusal};
use support::fakes::{TermWriteAnswer, World, call, s, term};

/// `category` (hierarchical) and `post_tag` (flat) registered; the term ports and the list tables bound; the user
/// allowed to manage and edit categories and to edit terms; term 5 of `category` stored.
fn world() -> Rc<World> {
    let world = World::default();
    world.bind(&["terms", "list-tables"]);
    world.taxonomies.add_core_term_taxonomies();
    world
        .identity
        .allow(&["manage_categories", "edit_categories", "edit_term"]);
    world.terms.insert(term(5, "category", "News", 0));
    Rc::new(world)
}

fn route(world: &Rc<World>) -> Rc<dyn PlainRouteHandler> {
    terms_operations(world.factory())
        .into_iter()
        .find(|o| o.spec.name.as_str() == TERMS_INLINE)
        .unwrap()
        .handler
}

fn inline(world: &Rc<World>, body: Value) -> Result<AdminReply, AdminError> {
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

fn php(pairs: &[(&str, PhpValue)]) -> PhpValue {
    PhpValue::Array(
        pairs
            .iter()
            .map(|(k, v)| (PhpKey::Str(k.as_bytes().to_vec()), v.clone()))
            .collect(),
    )
}

fn str(value: &str) -> PhpValue {
    PhpValue::Str(value.as_bytes().to_vec())
}

fn refuse(world: &World, code: &str, message: &str) {
    *world.term_writes.answer.borrow_mut() = TermWriteAnswer::Refused(TermRefusal {
        code: code.to_owned(),
        message: message.to_owned(),
        data: PhpValue::Null,
    });
}

fn body(name: &str) -> Value {
    Value::map([("taxonomy", s("category")), ("name", s(name))])
}

fn described(id: u64, description: &str) -> Term {
    Term {
        description: description.to_owned(),
        ..term(id, "category", "News", 0)
    }
}

// --- permissions ---

#[test]
fn inline_edit_term_403_message() {
    let world = world();
    world
        .identity
        .allow(&["manage_categories", "edit_categories"]);
    let error = inline(&world, body("A")).unwrap_err();
    assert_eq!(
        handler(error),
        parts(
            "term_forbidden",
            403,
            "Sorry, you are not allowed to edit this item."
        )
    );
    assert_eq!(world.term_writes.count("update"), 0);
}

#[test]
fn inline_meta_cap_args_carry_id() {
    let world = world();
    inline(&world, body("A")).unwrap();
    let checks = world.identity.checks.borrow();
    let edit_term: Vec<_> = checks.iter().filter(|(c, _)| c == "edit_term").collect();
    // The permission check, then the Transaction Script's own.
    assert_eq!(edit_term.len(), 2);
    for (_, args) in edit_term {
        assert_eq!(args.as_slice(), [Value::Int(5)]);
    }
}

#[test]
fn inline_signed_out_401() {
    let world = Rc::new(World::default());
    let mut signed_out = call(body("A"), &[], &[("id", s("5"))]);
    signed_out.user = None;
    let error = route(&world).handle(&signed_out).unwrap_err();
    assert_eq!(
        handler(error),
        parts(
            "rest_not_logged_in",
            401,
            "You are not currently logged in."
        )
    );
}

#[test]
fn inline_save_term_rechecks_inside_the_write() {
    use speedyspec_admin_content_testing::{FakeTermWrites, FakeTerms};
    use speedyspec_admin_terms::inline::inline_save_term;
    let world = world();
    let p = world.ports();
    let terms = FakeTerms::default();
    let writes = FakeTermWrites::default();
    let fields = indexmap::IndexMap::new();
    let error = inline_save_term(&p, Some(1), &terms, &writes, 5, "nope", &fields).unwrap_err();
    assert_eq!(
        handler(error),
        parts("invalid_taxonomy", 400, "Invalid taxonomy.")
    );
    let error = inline_save_term(&p, Some(1), &terms, &writes, 0, "category", &fields).unwrap_err();
    assert_eq!(
        handler(error),
        parts(
            "term_forbidden",
            403,
            "Sorry, you are not allowed to edit this item."
        )
    );
    world.identity.allowed.borrow_mut().clear();
    let error = inline_save_term(&p, Some(1), &terms, &writes, 5, "category", &fields).unwrap_err();
    assert_eq!(handler(error).1, 403);
    assert_eq!(writes.count("update"), 0);
    assert!(terms.calls.borrow().is_empty());
}

// --- what is sent ---

#[test]
fn inline_drops_parent_and_description_fields() {
    let world = world();
    world.terms.insert(described(5, "Stored"));
    inline(
        &world,
        Value::map([
            ("taxonomy", s("category")),
            ("name", s("A")),
            ("slug", s("a")),
            ("parent", Value::Int(3)),
            ("description", s("Given")),
        ]),
    )
    .unwrap();
    let calls = world.term_writes.calls.borrow();
    assert_eq!(calls.len(), 1);
    assert_eq!(calls[0].method, "update");
    assert_eq!(calls[0].term_id, 5);
    assert_eq!(calls[0].taxonomy, "category");
    assert_eq!(
        calls[0].args,
        php(&[
            ("name", str("A")),
            ("slug", str("a")),
            ("description", str("Stored")),
        ])
    );
    assert_eq!(world.write_scope.used.borrow().as_slice(), ["run:term"]);
}

#[test]
fn inline_description_passed_unslashed() {
    let world = world();
    world.terms.insert(described(5, "a\\b"));
    inline(&world, body("O\\'x")).unwrap();
    assert_eq!(
        world.term_writes.calls.borrow()[0].args,
        php(&[("name", str("O\\\\\\'x")), ("description", str("a\\b"))])
    );
}

#[test]
fn inline_description_null_for_missing_term() {
    // No such term: get_term() gives null.
    let world = world();
    world.terms.terms.borrow_mut().clear();
    let _ = inline(&world, body("A"));
    assert_eq!(
        world.term_writes.calls.borrow()[0].args,
        php(&[("name", str("A")), ("description", PhpValue::Null)])
    );

    // get_term() gives a WP_Error: null too.
    let world = self::world();
    *world.terms.refusal.borrow_mut() = Some(TermRefusal {
        code: "invalid_taxonomy".to_owned(),
        message: "Invalid taxonomy.".to_owned(),
        data: PhpValue::Null,
    });
    let _ = inline(&world, body("A"));
    assert_eq!(
        world.term_writes.calls.borrow()[0].args,
        php(&[("name", str("A")), ("description", PhpValue::Null)])
    );
}

// --- refusals ---

#[test]
fn inline_duplicate_slug_400_curly_quotes() {
    let world = world();
    refuse(
        &world,
        "duplicate_term_slug",
        "The slug &#8220;x&#8221; is already in use by another term.",
    );
    let error = inline(&world, body("A")).unwrap_err();
    assert_eq!(
        handler(error),
        parts(
            "duplicate_term_slug",
            400,
            "The slug \u{201c}x\u{201d} is already in use by another term."
        )
    );
}

#[test]
fn inline_empty_message_term_not_updated() {
    let world = world();
    refuse(&world, "acme_refused", "");
    let error = inline(&world, body("A")).unwrap_err();
    assert_eq!(
        handler(error),
        parts("term_not_updated", 400, "Item not updated.")
    );

    // Updated, but the term cannot be read back.
    let world = self::world();
    world.terms.terms.borrow_mut().clear();
    let error = inline(&world, body("A")).unwrap_err();
    assert_eq!(
        handler(error),
        parts("term_not_updated", 400, "Item not updated.")
    );
}

#[test]
fn inline_failed_500_term_write_failed() {
    let world = world();
    *world.term_writes.answer.borrow_mut() = TermWriteAnswer::Failed;
    let error = inline(&world, body("A")).unwrap_err();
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
fn inline_died_term_write_died() {
    let world = world();
    *world.write_scope.die.borrow_mut() = Some(("<p>Tom &amp; Jerry died.</p>".to_owned(), 200));
    let error = inline(&world, body("A")).unwrap_err();
    assert_eq!(
        handler(error),
        parts("term_write_died", 500, "Tom & Jerry died.")
    );
}

// --- answers ---

#[test]
fn inline_row_at_ancestor_level_no_parent_row() {
    let world = world();
    world.terms.ancestors.borrow_mut().insert(5, vec![3, 1]);
    world
        .list_tables
        .parts
        .borrow_mut()
        .insert("row".to_owned(), s("<tr>A</tr>"));
    let reply = inline(&world, body("A")).unwrap();
    assert_eq!(reply.status, 200);
    assert_eq!(reply.body.get("id"), Some(&Value::Int(5)));
    assert_eq!(reply.body.get("row"), Some(&s("<tr>A</tr>")));
    // Only an add has a notice.
    assert_eq!(reply.body.get("notice"), Some(&Value::Null));
    let requests = world.list_tables.requests.borrow();
    assert_eq!(requests.len(), 1);
    assert!(requests[0].parts.contains(&ListPart::Row {
        id: 5,
        level: Some(2)
    }));
    assert!(
        !requests[0]
            .parts
            .contains(&ListPart::Extra("parentRow".to_owned()))
    );
    let built = world.answers.built.borrow();
    assert_eq!(built.len(), 1);
    assert_eq!(built[0].0, "edit-tags");
    assert_eq!(built[0].2.get("write"), Some(&s("inline")));
    assert_eq!(built[0].2.get("id"), Some(&Value::Int(5)));
}

#[test]
fn inline_hooks_in_order() {
    let world = world();
    inline(&world, body("A")).unwrap();
    assert_eq!(
        world.fired(),
        [
            "wp_admin_term_answer_builders",
            "run:term:enter",
            "update_term",
            "run:term:exit",
            "wp_admin_term_answer_builders",
        ]
    );
}

// --- unbound ---

#[test]
fn inline_unbound_501_after_permission() {
    let world = World::default();
    world.bind(&["taxonomies", "list-tables"]);
    world.taxonomies.add_core_term_taxonomies();
    let world = Rc::new(world);
    // Without edit_term: 403 first.
    let error = inline(&world, body("A")).unwrap_err();
    assert_eq!(handler(error).1, 403);
    // With it: 501 area terms, nothing read or written.
    world.identity.allow(&["edit_term"]);
    match inline(&world, body("A")).unwrap_err() {
        AdminError::Unavailable { area } => assert_eq!(area, "terms"),
        other => panic!("not a 501: {other:?}"),
    }
    assert_eq!(world.term_writes.count("update"), 0);
    assert!(world.terms.calls.borrow().is_empty());
    assert!(world.write_scope.used.borrow().is_empty());
}
