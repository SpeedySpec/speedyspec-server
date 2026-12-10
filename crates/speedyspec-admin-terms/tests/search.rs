//! `terms/search` GET (`get_items()` over `wp_admin_search_terms()`): its checks, the search it makes, its two
//! filters, and an unbound area.

mod support;

use std::rc::Rc;

use speedyspec_admin_content::HookArg;
use speedyspec_admin_contracts::{AdminError, AdminReply, PlainRouteHandler};
use speedyspec_admin_terms::{TERMS_SEARCH, terms_operations};
use speedyspec_operation_contracts::Value;
use support::fakes::{World, call, s};

/// `category` and `post_tag` registered and a hidden taxonomy; the term ports bound; the user allowed to assign
/// tags; the names the search looks in.
fn world() -> Rc<World> {
    let world = World::default();
    world.bind(&["terms"]);
    world.taxonomies.add_core_term_taxonomies();
    world.taxonomies.add_term_taxonomy(
        "hidden",
        false,
        false,
        support::fakes::default_term_caps("hidden"),
    );
    world.identity.allow(&["assign_post_tags", "edit_posts"]);
    *world.terms.names.borrow_mut() =
        vec!["Books".to_owned(), "Bonsai".to_owned(), "Cars".to_owned()];
    Rc::new(world)
}

fn route(world: &Rc<World>) -> Rc<dyn PlainRouteHandler> {
    terms_operations(world.factory())
        .into_iter()
        .find(|o| o.spec.name.as_str() == TERMS_SEARCH)
        .unwrap()
        .handler
}

fn search(world: &Rc<World>, query: &[(&str, Value)]) -> Result<AdminReply, AdminError> {
    let mut call = call(Value::Map(Default::default()), query, &[]);
    call.method = speedyspec_rest_contracts::RestMethod::Get;
    route(world).handle(&call)
}

fn names(list: &[&str]) -> Value {
    Value::map([("names", Value::List(list.iter().map(|n| s(n)).collect()))])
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

fn respond(world: &World, hook: &'static str, value: Value) {
    *world.helpers.respond.borrow_mut() = Some(Rc::new(move |h: &str| {
        (h == hook).then(|| Ok(value.clone()))
    }));
}

fn applied(world: &World) -> Vec<(String, Vec<HookArg>)> {
    world.helpers.applied.borrow().clone()
}

// --- checks ---

#[test]
fn search_signed_out_401() {
    let world = world();
    let mut call = call(
        Value::Map(Default::default()),
        &[("taxonomy", s("post_tag")), ("q", s("bo"))],
        &[],
    );
    call.user = None;
    let error = route(&world).handle(&call).unwrap_err();
    assert_eq!(
        handler(error),
        (
            "rest_not_logged_in".to_owned(),
            401,
            "You are not currently logged in.".to_owned()
        )
    );
    assert!(world.terms.calls.borrow().is_empty());
}

#[test]
fn search_sanitizes_taxonomy() {
    let world = world();
    world.identity.allow(&["assign_categories"]);
    let reply = search(&world, &[("taxonomy", s("Category!")), ("q", s("bo"))]).unwrap();
    assert_eq!(reply.status, 200);
    assert_eq!(*world.terms.calls.borrow(), ["search:category:bo:0"]);
}

#[test]
fn search_unknown_taxonomy_400() {
    let world = world();
    let error = search(&world, &[("taxonomy", s("genre")), ("q", s("bo"))]).unwrap_err();
    assert_eq!(
        handler(error),
        (
            "admin_terms_search_invalid_taxonomy".to_owned(),
            400,
            "Invalid taxonomy.".to_owned()
        )
    );
    assert!(world.terms.calls.borrow().is_empty());
    assert!(applied(&world).is_empty());
}

#[test]
fn search_hidden_taxonomy_allowed() {
    let world = world();
    let reply = search(&world, &[("taxonomy", s("hidden")), ("q", s("bo"))]).unwrap();
    assert_eq!(reply.status, 200);
    assert_eq!(*world.terms.calls.borrow(), ["search:hidden:bo:0"]);
}

#[test]
fn search_assign_terms_403() {
    let world = world();
    world
        .identity
        .allow(&["manage_post_tags", "edit_post_tags"]);
    let error = search(&world, &[("taxonomy", s("post_tag")), ("q", s("bo"))]).unwrap_err();
    assert_eq!(
        handler(error),
        (
            "admin_terms_search_forbidden".to_owned(),
            403,
            "Sorry, you are not allowed to assign terms in this taxonomy.".to_owned()
        )
    );
    assert!(world.terms.calls.borrow().is_empty());
    assert!(applied(&world).is_empty());
}

#[test]
fn search_number_negative_400() {
    let world = world();
    let reply = search(
        &world,
        &[
            ("taxonomy", s("post_tag")),
            ("q", s("bo")),
            ("number", Value::Int(-1)),
        ],
    )
    .unwrap();
    assert_eq!(reply.status, 400);
    assert_eq!(reply.body.get("code"), Some(&s("rest_invalid_param")));
    let params = reply
        .body
        .get("data")
        .and_then(|d| d.get("params"))
        .unwrap();
    assert_eq!(
        params.get("number"),
        Some(&s("number must be greater than or equal to 0"))
    );
    assert!(world.terms.calls.borrow().is_empty());
}

#[test]
fn search_number_is_passed() {
    let world = world();
    let reply = search(
        &world,
        &[
            ("taxonomy", s("post_tag")),
            ("q", s("bo")),
            ("number", Value::Int(1)),
        ],
    )
    .unwrap();
    assert_eq!(*world.terms.calls.borrow(), ["search:post_tag:bo:1"]);
    assert_eq!(reply.body, names(&["Books"]));
}

// --- the delimiter ---

#[test]
fn search_last_segment_after_comma() {
    let world = world();
    let reply = search(&world, &[("taxonomy", s("post_tag")), ("q", s("a, bo"))]).unwrap();
    assert_eq!(*world.terms.calls.borrow(), ["search:post_tag:bo:0"]);
    assert_eq!(reply.body, names(&["Books", "Bonsai"]));
}

#[test]
fn search_translated_delimiter() {
    let world = world();
    world.helpers.with_context.borrow_mut().insert(
        (",".to_owned(), "tag delimiter".to_owned()),
        "\u{3001}".to_owned(),
    );
    search(
        &world,
        &[("taxonomy", s("post_tag")), ("q", s("a\u{3001} bo"))],
    )
    .unwrap();
    assert_eq!(*world.terms.calls.borrow(), ["search:post_tag:bo:0"]);
    // A comma still splits.
    world.terms.calls.borrow_mut().clear();
    search(
        &world,
        &[("taxonomy", s("post_tag")), ("q", s("x\u{3001}a,ca"))],
    )
    .unwrap();
    assert_eq!(*world.terms.calls.borrow(), ["search:post_tag:ca:0"]);
}

#[test]
fn search_empty_translated_delimiter_leaves_the_search() {
    // `str_replace( '', ',', $search )` answers the subject unchanged.
    let world = world();
    world
        .helpers
        .with_context
        .borrow_mut()
        .insert((",".to_owned(), "tag delimiter".to_owned()), String::new());
    search(&world, &[("taxonomy", s("post_tag")), ("q", s("a, bo"))]).unwrap();
    assert_eq!(*world.terms.calls.borrow(), ["search:post_tag:bo:0"]);
}

// --- the minimum length ---

#[test]
fn search_min_chars_short_returns_empty_no_query() {
    let world = world();
    let reply = search(&world, &[("taxonomy", s("post_tag")), ("q", s("a, b "))]).unwrap();
    assert_eq!(reply.body, names(&[]));
    assert!(world.terms.calls.borrow().is_empty());
    assert_eq!(
        applied(&world),
        [(
            "term_search_min_chars".to_owned(),
            vec![
                HookArg::Value(Value::Int(2)),
                HookArg::Taxonomy("post_tag".to_owned()),
                HookArg::Value(s("b")),
            ]
        )]
    );
    // strlen counts bytes: one two-byte character is long enough.
    search(&world, &[("taxonomy", s("post_tag")), ("q", s("\u{e9}"))]).unwrap();
    assert_eq!(*world.terms.calls.borrow(), ["search:post_tag:\u{e9}:0"]);
}

#[test]
fn search_min_chars_zero_disables() {
    let world = world();
    respond(&world, "term_search_min_chars", s("0"));
    let reply = search(&world, &[("taxonomy", s("post_tag")), ("q", s("bonsai"))]).unwrap();
    assert_eq!(reply.body, names(&[]));
    assert!(world.terms.calls.borrow().is_empty());
    // A larger minimum, cast as `(int)`.
    respond(&world, "term_search_min_chars", s("4 chars"));
    search(&world, &[("taxonomy", s("post_tag")), ("q", s("bon"))]).unwrap();
    assert!(world.terms.calls.borrow().is_empty());
    search(&world, &[("taxonomy", s("post_tag")), ("q", s("bons"))]).unwrap();
    assert_eq!(*world.terms.calls.borrow(), ["search:post_tag:bons:0"]);
}

// --- the results filter ---

#[test]
fn search_results_filtered() {
    let world = world();
    respond(
        &world,
        "ajax_term_search_results",
        Value::List(vec![s("Filtered")]),
    );
    let reply = search(&world, &[("taxonomy", s("post_tag")), ("q", s("bo"))]).unwrap();
    assert_eq!(reply.body, names(&["Filtered"]));
    let hooks = applied(&world);
    assert_eq!(hooks.len(), 2);
    assert_eq!(hooks[0].0, "term_search_min_chars");
    assert_eq!(
        hooks[1],
        (
            "ajax_term_search_results".to_owned(),
            vec![
                HookArg::Value(Value::List(vec![s("Books"), s("Bonsai")])),
                HookArg::Taxonomy("post_tag".to_owned()),
                HookArg::Value(s("bo")),
            ]
        )
    );
}

#[test]
fn search_results_non_array_empty() {
    let world = world();
    respond(&world, "ajax_term_search_results", s("Books"));
    let reply = search(&world, &[("taxonomy", s("post_tag")), ("q", s("bo"))]).unwrap();
    assert_eq!(reply.body, names(&[]));
    respond(&world, "ajax_term_search_results", Value::Null);
    let reply = search(&world, &[("taxonomy", s("post_tag")), ("q", s("bo"))]).unwrap();
    assert_eq!(reply.body, names(&[]));
}

#[test]
fn search_results_strval_reindexed() {
    let world = world();
    respond(
        &world,
        "ajax_term_search_results",
        Value::map([
            ("7", Value::Int(3)),
            ("a", Value::Bool(true)),
            ("b", Value::Float(1.5)),
            ("c", Value::Bool(false)),
        ]),
    );
    let reply = search(&world, &[("taxonomy", s("post_tag")), ("q", s("bo"))]).unwrap();
    assert_eq!(reply.body, names(&["3", "1", "1.5", ""]));
}

#[test]
fn search_query_failure_500() {
    let world = world();
    world.terms.fail.set(true);
    let error = search(&world, &[("taxonomy", s("post_tag")), ("q", s("bo"))]).unwrap_err();
    assert_eq!(handler(error).0, "ss_admin_error");
    assert_eq!(applied(&world).len(), 1);
}

#[test]
fn search_filter_failure_answers_it() {
    let world = world();
    *world.helpers.respond.borrow_mut() = Some(Rc::new(|h: &str| {
        (h == "term_search_min_chars").then(|| {
            Err(speedyspec_admin_shell::ShellFailure::Died {
                message: "No.".to_owned(),
                status: 403,
            })
        })
    }));
    let error = search(&world, &[("taxonomy", s("post_tag")), ("q", s("bo"))]).unwrap_err();
    assert_eq!(handler(error), ("wp_die".to_owned(), 403, "No.".to_owned()));
    assert!(world.terms.calls.borrow().is_empty());
}

// --- an unbound area ---

#[test]
fn search_terms_unbound_unavailable_after_403() {
    let world = World::default();
    world.bind(&["taxonomies"]);
    world.taxonomies.add_core_term_taxonomies();
    let world = Rc::new(world);
    // 400 and 403 first.
    let error = search(&world, &[("taxonomy", s("genre")), ("q", s("bo"))]).unwrap_err();
    assert_eq!(handler(error).1, 400);
    let error = search(&world, &[("taxonomy", s("post_tag")), ("q", s("bo"))]).unwrap_err();
    assert_eq!(handler(error).1, 403);
    // Then the read rule: no names, `terms` unavailable, neither filter fired.
    world.identity.allow(&["assign_post_tags"]);
    let reply = search(&world, &[("taxonomy", s("post_tag")), ("q", s("bo"))]).unwrap();
    assert_eq!(reply.status, 200);
    assert_eq!(
        reply.body,
        Value::map([
            ("names", Value::List(Vec::new())),
            ("unavailable", Value::List(vec![s("terms")])),
        ])
    );
    assert!(applied(&world).is_empty());
    assert!(world.terms.calls.borrow().is_empty());
}
