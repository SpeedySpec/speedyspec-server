//! `terms/{id}` POST (`update_item()` over `wp_admin_update_term()`): its permission checks, its errors, the
//! saves it answers 200 with a redirect, where it redirects, what it sends, its hooks and an unbound area.

mod support;

use std::rc::Rc;

use speedyspec_admin_content::HookArg;
use speedyspec_admin_contracts::{AdminError, AdminReply, PlainRouteHandler};
use speedyspec_admin_terms::{TERMS_UPDATE, terms_operations};
use speedyspec_operation_contracts::Value;
use speedyspec_php_serialize::{PhpKey, PhpValue};
use speedyspec_wp_taxonomy_contracts::TermLookup;
use speedyspec_wp_taxonomy_contracts::TermRefusal;
use support::fakes::{ADMIN, TermWriteAnswer, World, call, s, term};

/// `category` and `post_tag` registered; the term ports bound; the user allowed to manage categories and to edit
/// terms; term 5 of `category` stored.
fn world() -> Rc<World> {
    let world = World::default();
    world.bind(&["terms"]);
    world.taxonomies.add_core_term_taxonomies();
    world.identity.allow(&["manage_categories", "edit_term"]);
    world.terms.insert(term(5, "category", "News", 0));
    Rc::new(world)
}

fn route(world: &Rc<World>) -> Rc<dyn PlainRouteHandler> {
    terms_operations(world.factory())
        .into_iter()
        .find(|o| o.spec.name.as_str() == TERMS_UPDATE)
        .unwrap()
        .handler
}

fn update(world: &Rc<World>, body: Value) -> Result<AdminReply, AdminError> {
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

fn body(name: &str) -> Value {
    Value::map([("taxonomy", s("category")), ("name", s(name))])
}

fn with_referer(name: &str, referer: &str) -> Value {
    Value::map([
        ("taxonomy", s("category")),
        ("name", s(name)),
        ("referer", s(referer)),
    ])
}

fn redirect(reply: &AdminReply) -> Option<&Value> {
    reply.body.get("redirect")
}

// --- permissions ---

#[test]
fn update_needs_manage_terms_first() {
    let world = world();
    world.identity.allow(&["edit_term"]);
    let error = update(&world, body("A")).unwrap_err();
    assert_eq!(
        handler(error),
        parts(
            "term_forbidden",
            403,
            "Sorry, you are not allowed to manage terms in this taxonomy."
        )
    );
    assert!(!world.identity.checked().contains(&"edit_term".to_owned()));
    assert_eq!(world.term_writes.count("update"), 0);
}

#[test]
fn update_edit_term_403() {
    let world = world();
    world.identity.allow(&["manage_categories"]);
    let error = update(&world, body("A")).unwrap_err();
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
fn update_term_rechecks_edit_term_inside_the_write() {
    use speedyspec_admin_content_testing::{FakeTermWrites, FakeTerms};
    use speedyspec_admin_terms::update::update_term;
    let world = world();
    let p = world.ports();
    let terms = FakeTerms::default();
    let writes = FakeTermWrites::default();
    let fields = indexmap::IndexMap::new();
    world.identity.allowed.borrow_mut().clear();
    let error = update_term(&p, Some(1), &terms, &writes, 5, "category", &fields).unwrap_err();
    assert_eq!(
        handler(error),
        parts(
            "term_forbidden",
            403,
            "Sorry, you are not allowed to edit this item."
        )
    );
    assert_eq!(writes.count("update"), 0);
    assert!(terms.calls.borrow().is_empty());
}

#[test]
fn update_term_zero_asks_edit_term() {
    // `wp_admin_update_term()` has no `! $term_id` test: a plugin's `map_meta_cap` grant lets id 0 on to
    // `get_term()`, whose `WP_Error` ("Empty Term.") is truthy, and so to the update.
    use speedyspec_admin_content_testing::{FakeTermWrites, FakeTerms};
    use speedyspec_admin_terms::update::update_term;
    let world = world();
    let p = world.ports();
    let terms = FakeTerms::default();
    *terms.refusal.borrow_mut() = Some(TermRefusal {
        code: "invalid_term".to_owned(),
        message: "Empty Term.".to_owned(),
        data: PhpValue::Null,
    });
    let writes = FakeTermWrites::default();
    let fields = indexmap::IndexMap::new();
    let _ = update_term(&p, Some(1), &terms, &writes, 0, "category", &fields);
    assert_eq!(writes.count("update"), 1);
}

// --- errors ---

#[test]
fn update_missing_term_404() {
    let world = world();
    world.terms.terms.borrow_mut().clear();
    let error = update(&world, body("A")).unwrap_err();
    assert_eq!(
        handler(error),
        parts(
            "term_missing",
            404,
            "You attempted to edit an item that does not exist. Perhaps it was deleted?"
        )
    );
    assert_eq!(world.term_writes.count("update"), 0);
}

#[test]
fn update_refused_lookup_passes_on_to_the_update() {
    // get_term()'s WP_Error is truthy: the update runs, and the read back is not a term.
    let world = world();
    *world.terms.refusal.borrow_mut() = Some(TermRefusal {
        code: "invalid_taxonomy".to_owned(),
        message: "Invalid taxonomy.".to_owned(),
        data: PhpValue::Null,
    });
    let reply = update(&world, body("A")).unwrap();
    assert_eq!(world.term_writes.count("update"), 1);
    assert_eq!(
        redirect(&reply),
        Some(&s("edit-tags.php?taxonomy=category&error=1&message=5"))
    );
}

#[test]
fn update_died_500() {
    let world = world();
    *world.write_scope.die.borrow_mut() = Some(("<p>Tom &amp; Jerry died.</p>".to_owned(), 200));
    let error = update(&world, body("A")).unwrap_err();
    assert_eq!(
        handler(error),
        parts("term_write_died", 500, "Tom & Jerry died.")
    );
}

#[test]
fn update_failed_500() {
    let world = world();
    *world.term_writes.answer.borrow_mut() = TermWriteAnswer::Failed;
    let error = update(&world, body("A")).unwrap_err();
    assert_eq!(
        handler(error),
        parts(
            "term_write_failed",
            500,
            "An error has occurred. Please reload the page and try again."
        )
    );
}

// --- saves answered 200 ---

#[test]
fn update_duplicate_slug_answers_error_1_message_5() {
    let world = world();
    *world.term_writes.answer.borrow_mut() = TermWriteAnswer::Refused(TermRefusal {
        code: "duplicate_term_slug".to_owned(),
        message: "The slug &#8220;x&#8221; is already in use by another term.".to_owned(),
        data: PhpValue::Null,
    });
    let reply = update(&world, body("A")).unwrap();
    assert_eq!(reply.status, 200);
    assert_eq!(
        reply.body,
        Value::map([
            (
                "redirect",
                s("edit-tags.php?taxonomy=category&error=1&message=5")
            ),
            ("location", Value::Null),
        ])
    );
}

#[test]
fn update_not_read_back_answers_error_1_message_5() {
    // Found before the update; gone when read back: `term_not_updated`, answered as a refusal.
    let world = world();
    world.terms.lookups.borrow_mut().extend([
        TermLookup::Found(term(5, "category", "News", 0)),
        TermLookup::Missing,
    ]);
    let reply = update(&world, body("A")).unwrap();
    assert_eq!(world.terms.count("get"), 2);
    assert_eq!(
        redirect(&reply),
        Some(&s("edit-tags.php?taxonomy=category&error=1&message=5"))
    );
}

#[test]
fn update_refusal_with_an_error_code_is_an_error_answer() {
    // A WP_Error coded as one of the four error answers is answered as an error, its text made once.
    let world = world();
    *world.term_writes.answer.borrow_mut() = TermWriteAnswer::Refused(TermRefusal {
        code: "term_missing".to_owned(),
        message: "Gone &amp; away.".to_owned(),
        data: PhpValue::Null,
    });
    let error = update(&world, body("A")).unwrap_err();
    assert_eq!(handler(error), parts("term_missing", 400, "Gone & away."));
}

#[test]
fn update_success_message_3_drops_paged() {
    let world = world();
    let reply = update(
        &world,
        with_referer("A", "edit-tags.php?taxonomy=category&paged=2&s=x"),
    )
    .unwrap();
    assert_eq!(reply.status, 200);
    assert_eq!(
        redirect(&reply),
        Some(&s("edit-tags.php?taxonomy=category&s=x&message=3"))
    );
}

#[test]
fn update_answers_through_the_term_builder() {
    let world = world();
    update(&world, body("A")).unwrap();
    let built = world.answers.built.borrow();
    assert_eq!(built.len(), 1);
    assert_eq!(built[0].0, "term");
    assert_eq!(built[0].2.get("id"), Some(&Value::Int(5)));
    assert_eq!(built[0].2.get("write"), Some(&s("edit")));
    assert_eq!(built[0].2.get("taxonomy"), Some(&s("category")));
    assert_eq!(
        built[0].2.get("location"),
        Some(&s(&format!(
            "{ADMIN}edit-tags.php?taxonomy=category&message=3"
        )))
    );
}

// --- redirects ---

#[test]
fn update_referer_other_host_falls_back() {
    let world = world();
    let reply = update(
        &world,
        with_referer("A", "https://evil.example/wp-admin/x.php"),
    )
    .unwrap();
    assert_eq!(
        redirect(&reply),
        Some(&s("edit-tags.php?taxonomy=category&message=3"))
    );
}

#[test]
fn update_redirect_term_location_honoured() {
    let world = world();
    *world.helpers.respond.borrow_mut() = Some(Rc::new(|hook: &str| {
        (hook == "redirect_term_location").then(|| Ok(s(&format!("{ADMIN}term.php?tag_ID=5"))))
    }));
    let reply = update(&world, body("A")).unwrap();
    assert_eq!(redirect(&reply), Some(&s("term.php?tag_ID=5")));
    let applied = world.helpers.applied.borrow();
    let (hook, args) = applied
        .iter()
        .find(|(hook, _)| hook == "redirect_term_location")
        .unwrap();
    assert_eq!(hook, "redirect_term_location");
    assert_eq!(
        args.as_slice(),
        [
            HookArg::Value(s(&format!(
                "{ADMIN}edit-tags.php?taxonomy=category&message=3"
            ))),
            HookArg::Taxonomy("category".to_owned()),
        ]
    );
}

// --- what is sent ---

#[test]
fn update_parent_none_sends_minus_one() {
    let world = world();
    update(
        &world,
        Value::map([
            ("taxonomy", s("category")),
            ("name", s("O\\'x")),
            ("slug", s("a")),
            ("parent", Value::Int(-1)),
            ("description", s("D")),
        ]),
    )
    .unwrap();
    let calls = world.term_writes.calls.borrow();
    assert_eq!(calls.len(), 1);
    assert_eq!(calls[0].method, "update");
    assert_eq!(calls[0].term_id, 5);
    assert_eq!(calls[0].taxonomy, "category");
    let str = |v: &str| PhpValue::Str(v.as_bytes().to_vec());
    assert_eq!(
        calls[0].args,
        PhpValue::Array(
            [
                ("name", str("O\\\\\\'x")),
                ("slug", str("a")),
                ("parent", str("-1")),
                ("description", str("D")),
            ]
            .into_iter()
            .map(|(k, v)| (PhpKey::Str(k.as_bytes().to_vec()), v))
            .collect()
        )
    );
    assert_eq!(world.write_scope.used.borrow().as_slice(), ["run:term"]);
}

// --- hooks ---

#[test]
fn update_never_validates_screen() {
    let world = world();
    update(&world, body("A")).unwrap();
    assert_eq!(
        world.fired(),
        [
            "run:term:enter",
            "update_term",
            "run:term:exit",
            "redirect_term_location",
            "wp_admin_term_answer_builders",
        ]
    );
}

// --- unbound ---

#[test]
fn update_unbound_501_after_permission() {
    let world = World::default();
    world.bind(&["taxonomies"]);
    world.taxonomies.add_core_term_taxonomies();
    let world = Rc::new(world);
    // Without the capabilities: 403 first.
    let error = update(&world, body("A")).unwrap_err();
    assert_eq!(handler(error).1, 403);
    // With them: 501 area terms, nothing read or written.
    world.identity.allow(&["manage_categories", "edit_term"]);
    match update(&world, body("A")).unwrap_err() {
        AdminError::Unavailable { area } => assert_eq!(area, "terms"),
        other => panic!("not a 501: {other:?}"),
    }
    assert_eq!(world.term_writes.count("update"), 0);
    assert!(world.terms.calls.borrow().is_empty());
    assert!(world.write_scope.used.borrow().is_empty());
}
