//! `terms` POST (`create_item()` over `wp_admin_insert_term()`): the order of its checks, what it sends to
//! `wp_insert_term()`, its refusals, its answers and its hooks.

mod support;

use std::rc::Rc;

use speedyspec_admin_contracts::{AdminError, AdminReply, PlainRouteHandler};
use speedyspec_admin_shell::ShellFailure;
use speedyspec_admin_terms::{TERMS_CREATE, terms_operations};
use speedyspec_operation_contracts::Value;
use speedyspec_php_serialize::{PhpKey, PhpValue};
use speedyspec_wp_list_tables_contracts::ListPart;
use speedyspec_wp_taxonomy_contracts::TermRefusal;
use support::fakes::{TermWriteAnswer, World, call, default_term_caps, s, term};

/// `category` (hierarchical), `post_tag` (flat) and a hidden taxonomy registered; the term ports and the list tables
/// bound; the user allowed to manage and edit categories.
fn world() -> Rc<World> {
    let world = World::default();
    world.bind(&["terms", "list-tables"]);
    world.taxonomies.add_core_term_taxonomies();
    world
        .taxonomies
        .add_term_taxonomy("hidden", false, false, default_term_caps("hidden"));
    world
        .identity
        .allow(&["manage_categories", "edit_categories"]);
    Rc::new(world)
}

fn route(world: &Rc<World>) -> Rc<dyn PlainRouteHandler> {
    terms_operations(world.factory())
        .into_iter()
        .find(|o| o.spec.name.as_str() == TERMS_CREATE)
        .unwrap()
        .handler
}

fn create(world: &Rc<World>, body: Value) -> Result<AdminReply, AdminError> {
    route(world).handle(&call(body, &[], &[]))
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

fn php(pairs: &[(&str, &str)]) -> PhpValue {
    PhpValue::Array(
        pairs
            .iter()
            .map(|(k, v)| {
                (
                    PhpKey::Str(k.as_bytes().to_vec()),
                    PhpValue::Str(v.as_bytes().to_vec()),
                )
            })
            .collect(),
    )
}

fn refuse(world: &World, code: &str, message: &str, data: PhpValue) {
    *world.term_writes.answer.borrow_mut() = TermWriteAnswer::Refused(TermRefusal {
        code: code.to_owned(),
        message: message.to_owned(),
        data,
    });
}

fn body(name: &str) -> Value {
    Value::map([("taxonomy", s("category")), ("name", s(name))])
}

// --- the order of the checks ---

#[test]
fn create_missing_taxonomy_400_before_401() {
    let world = world();
    let mut signed_out = call(Value::map([("name", s("A"))]), &[], &[]);
    signed_out.user = None;
    let reply = route(&world).handle(&signed_out).unwrap();
    assert_eq!(reply.status, 400);
    assert_eq!(
        reply.body.get("code"),
        Some(&s("rest_missing_callback_param"))
    );
    assert_eq!(world.term_writes.count("insert"), 0);
}

#[test]
fn create_signed_out_401_not_501() {
    // Nothing bound: still 401, not 501.
    let world = Rc::new(World::default());
    let mut signed_out = call(body("A"), &[], &[]);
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
fn create_show_ui_false_403() {
    let world = world();
    let error = create(
        &world,
        Value::map([("taxonomy", s("hidden")), ("name", s("A"))]),
    )
    .unwrap_err();
    assert_eq!(
        handler(error),
        parts(
            "term_forbidden",
            403,
            "Sorry, you are not allowed to edit terms in this taxonomy."
        )
    );
    assert_eq!(world.term_writes.count("insert"), 0);
}

#[test]
fn create_without_edit_terms_403_message() {
    let world = world();
    world.identity.allow(&["manage_categories"]);
    let error = create(&world, body("A")).unwrap_err();
    assert_eq!(
        handler(error),
        parts(
            "term_forbidden",
            403,
            "Sorry, you are not allowed to create terms in this taxonomy."
        )
    );
    assert_eq!(world.term_writes.count("insert"), 0);
}

#[test]
fn create_terms_unbound_501_after_403_checks() {
    let world = World::default();
    world.bind(&["taxonomies", "list-tables"]);
    world.taxonomies.add_core_term_taxonomies();
    let world = Rc::new(world);
    // Without edit_terms: 403 first.
    let error = create(&world, body("A")).unwrap_err();
    assert_eq!(handler(error).1, 403);
    // With it: 501 area terms, nothing written.
    world.identity.allow(&["edit_categories"]);
    match create(&world, body("A")).unwrap_err() {
        AdminError::Unavailable { area } => assert_eq!(area, "terms"),
        other => panic!("not a 501: {other:?}"),
    }
    assert_eq!(world.term_writes.count("insert"), 0);
    assert!(world.write_scope.used.borrow().is_empty());
}

// --- what is sent ---

#[test]
fn create_sends_slashed_name_and_args() {
    let world = world();
    create(
        &world,
        Value::map([
            ("taxonomy", s("category")),
            ("name", s("O'x \\ y")),
            ("slug", s("o-x")),
            ("parent", Value::Int(5)),
            ("description", s("It's")),
        ]),
    )
    .unwrap();
    let calls = world.term_writes.calls.borrow();
    assert_eq!(calls.len(), 1);
    assert_eq!(calls[0].method, "insert");
    assert_eq!(calls[0].name, "O\\'x \\\\ y");
    assert_eq!(calls[0].taxonomy, "category");
    assert_eq!(
        calls[0].args,
        php(&[
            ("name", "O\\'x \\\\ y"),
            ("slug", "o-x"),
            ("parent", "5"),
            ("description", "It\\'s"),
        ])
    );
    assert_eq!(world.write_scope.used.borrow().as_slice(), ["run:term"]);
}

#[test]
fn create_parent_none_sends_string_minus_one() {
    let world = world();
    create(
        &world,
        Value::map([
            ("taxonomy", s("category")),
            ("name", s("A")),
            ("parent", Value::Int(-1)),
        ]),
    )
    .unwrap();
    assert_eq!(
        world.term_writes.calls.borrow()[0].args,
        php(&[("name", "A"), ("parent", "-1")])
    );
}

#[test]
fn create_ignores_fields_outside_allowlist() {
    let world = world();
    create(
        &world,
        Value::map([
            ("taxonomy", s("category")),
            ("name", s("A")),
            ("alias_of", s("news")),
            ("term_group", Value::Int(3)),
        ]),
    )
    .unwrap();
    assert_eq!(
        world.term_writes.calls.borrow()[0].args,
        php(&[("name", "A")])
    );
}

#[test]
fn create_without_name_sends_empty_name() {
    let world = world();
    refuse(
        &world,
        "empty_term_name",
        "A name is required for this term.",
        PhpValue::Null,
    );
    let _ = create(&world, Value::map([("taxonomy", s("category"))]));
    let calls = world.term_writes.calls.borrow();
    // `name` defaults to '' and is a field like the others.
    assert_eq!(calls[0].name, "");
    assert_eq!(calls[0].args, php(&[("name", "")]));
}

// --- refusals ---

#[test]
fn create_empty_name_400() {
    let world = world();
    refuse(
        &world,
        "empty_term_name",
        "A name is required for this term.",
        PhpValue::Null,
    );
    let error = create(&world, body("")).unwrap_err();
    assert_eq!(
        handler(error),
        parts("empty_term_name", 400, "A name is required for this term.")
    );
}

#[test]
fn create_term_exists_400_text_decoded() {
    let world = world();
    // wp_insert_term()'s `term_exists` carries the existing term's id as its data: not a status.
    refuse(
        &world,
        "term_exists",
        "A term with the name provided already exists in this taxonomy.",
        PhpValue::Int(7),
    );
    let error = create(&world, body("News")).unwrap_err();
    assert_eq!(
        handler(error),
        parts(
            "term_exists",
            400,
            "A term with the name provided already exists in this taxonomy."
        )
    );

    // The message is made text: tags stripped, entities decoded.
    refuse(
        &world,
        "term_exists",
        "<b>Tom &amp; Jerry</b> &#8220;exists&#8221;",
        PhpValue::Int(7),
    );
    let error = create(&world, body("News")).unwrap_err();
    assert_eq!(
        handler(error),
        parts("term_exists", 400, "Tom & Jerry \u{201c}exists\u{201d}")
    );
}

#[test]
fn create_refusal_status_from_data() {
    let world = world();
    refuse(
        &world,
        "acme_refused",
        "No.",
        PhpValue::Array(vec![(PhpKey::Str(b"status".to_vec()), PhpValue::Int(409))]),
    );
    let error = create(&world, body("A")).unwrap_err();
    assert_eq!(handler(error), parts("acme_refused", 409, "No."));
}

#[test]
fn create_refusal_without_code_or_message_falls_back() {
    let world = world();
    refuse(&world, "", "", PhpValue::Null);
    let error = create(&world, body("A")).unwrap_err();
    assert_eq!(
        handler(error),
        parts(
            "error",
            400,
            "An error has occurred. Please reload the page and try again."
        )
    );
}

#[test]
fn create_failed_500_term_write_failed() {
    let world = world();
    *world.term_writes.answer.borrow_mut() = TermWriteAnswer::Failed;
    let error = create(&world, body("A")).unwrap_err();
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
fn create_died_term_write_died() {
    let world = world();
    *world.write_scope.die.borrow_mut() = Some(("<p>Tom &amp; Jerry died.</p>".to_owned(), 200));
    let error = create(&world, body("A")).unwrap_err();
    assert_eq!(
        handler(error),
        parts("term_write_died", 500, "Tom & Jerry died.")
    );
    *world.write_scope.die.borrow_mut() = Some(("Gone.".to_owned(), 410));
    assert_eq!(
        handler(create(&world, body("A")).unwrap_err()),
        parts("term_write_died", 410, "Gone.")
    );
}

#[test]
fn create_insert_rechecks_edit_terms_inside_the_write() {
    use speedyspec_admin_content_testing::FakeTermWrites;
    use speedyspec_admin_terms::create::insert_term;
    let world = world();
    let p = world.ports();
    let writes = FakeTermWrites::default();
    let fields = indexmap_of(&[("name", "A")]);
    world.identity.allowed.borrow_mut().clear();
    let error = insert_term(&p, Some(1), &writes, "category", &fields).unwrap_err();
    assert_eq!(
        handler(error),
        parts(
            "term_forbidden",
            403,
            "Sorry, you are not allowed to create terms in this taxonomy."
        )
    );
    let error = insert_term(&p, Some(1), &writes, "nope", &fields).unwrap_err();
    assert_eq!(
        handler(error),
        parts("invalid_taxonomy", 400, "Invalid taxonomy.")
    );
    assert_eq!(writes.count("insert"), 0);
}

fn indexmap_of(pairs: &[(&str, &str)]) -> indexmap::IndexMap<String, String> {
    pairs
        .iter()
        .map(|(k, v)| ((*k).to_owned(), (*v).to_owned()))
        .collect()
}

// --- answers ---

#[test]
fn create_edit_tags_answer() {
    let world = world();
    // The next insert is term 101, two levels down.
    world.terms.insert(term(101, "category", "Fresh", 3));
    world.terms.ancestors.borrow_mut().insert(101, vec![3, 1]);
    world
        .list_tables
        .parts
        .borrow_mut()
        .insert("row".to_owned(), s("<tr>Fresh</tr>"));
    let reply = create(
        &world,
        Value::map([
            ("taxonomy", s("category")),
            ("name", s("Fresh")),
            ("list", Value::map([("orderby", s("name"))])),
        ]),
    )
    .unwrap();
    assert_eq!(reply.status, 200);
    assert_eq!(reply.body.get("id"), Some(&Value::Int(101)));
    assert_eq!(
        reply.body.get("notice"),
        Some(&Value::map([("markup", s("Category added."))]))
    );
    assert_eq!(reply.body.get("row"), Some(&s("<tr>Fresh</tr>")));
    let requests = world.list_tables.requests.borrow();
    assert_eq!(requests.len(), 1);
    assert_eq!(requests[0].screen_id, "edit-category");
    assert!(requests[0].parts.contains(&ListPart::Row {
        id: 101,
        level: Some(2)
    }));
    assert!(
        requests[0]
            .parts
            .contains(&ListPart::Extra("parentRow".to_owned()))
    );
    // The builder had the write's arguments.
    let built = world.answers.built.borrow();
    assert_eq!(built.len(), 1);
    assert_eq!(built[0].0, "edit-tags");
    assert_eq!(built[0].2.get("write"), Some(&s("add")));
    assert_eq!(built[0].2.get("id"), Some(&Value::Int(101)));
}

#[test]
fn create_term_screen_redirect() {
    let world = world();
    world.terms.insert(term(101, "category", "Fresh", 0));
    let reply = create(
        &world,
        Value::map([
            ("taxonomy", s("category")),
            ("name", s("Fresh")),
            ("screen", s("term")),
        ]),
    )
    .unwrap();
    assert_eq!(
        reply.body,
        Value::map([
            (
                "redirect",
                s("term.php?taxonomy=category&tag_ID=101&post_type=post")
            ),
            ("location", Value::Null),
        ])
    );
}

#[test]
fn create_list_tables_unbound_saves_and_marks_unavailable() {
    let world = world();
    world.unbind("list-tables");
    let reply = create(&world, body("Fresh")).unwrap();
    assert_eq!(world.term_writes.count("insert"), 1);
    assert_eq!(reply.body.get("row"), Some(&Value::Null));
    assert_eq!(
        reply.body.get("unavailable"),
        Some(&Value::List(vec![s("list-tables")]))
    );
}

#[test]
fn create_message_helper_failure_is_not_a_route_error() {
    let world = world();
    let helpers = world.helpers.clone();
    *world.hooks.respond.borrow_mut() = Some(Rc::new(move |hook: &str, _: &[Value]| {
        if hook == "term_updated_messages" {
            *helpers.failure.borrow_mut() = Some(ShellFailure::Died {
                message: "no".to_owned(),
                status: 500,
            });
        }
        None
    }));
    let reply = create(&world, body("Fresh")).unwrap();
    assert_eq!(reply.status, 200);
    assert_eq!(reply.body.get("id"), Some(&Value::Int(101)));
    // The capture answered its default, null: no notice.
    assert_eq!(reply.body.get("notice"), Some(&Value::Null));
    assert!(
        world.helpers.failure.borrow().is_none(),
        "the message's capture keeps its failure"
    );
}

// --- hooks ---

#[test]
fn create_hooks_in_order() {
    let world = world();
    create(&world, body("Fresh")).unwrap();
    assert_eq!(
        world.fired(),
        [
            "wp_admin_term_answer_builders",
            "run:term:enter",
            "insert_term",
            "run:term:exit",
            "wp_admin_term_answer_builders",
            "term_updated_messages",
        ]
    );
}
