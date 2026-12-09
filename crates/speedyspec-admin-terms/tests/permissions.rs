//! The term routes' permission checks, in the controller's order, and their registration.

mod support;

use std::rc::Rc;

use speedyspec_admin::{MemoryPageRegistry, MemoryRouteRegistry};
use speedyspec_admin_contracts::{AdminError, RouteHandler, RouteName, RouteRegistry};
use speedyspec_admin_terms::permissions::{
    check, check_bulk, check_create, check_delete, check_inline, check_manage_terms,
    check_taxonomy, check_update,
};
use speedyspec_admin_terms::{
    TERMS_BULK, TERMS_CREATE, TERMS_DELETE, TERMS_INLINE, TERMS_SEARCH, TERMS_UPDATE,
    terms_operations, terms_registrar,
};
use speedyspec_operation_contracts::{Kind, Value};
use support::fakes::{World, call, s};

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

/// `category` and `post_tag` registered (the registry alone bound), and a hidden taxonomy.
fn term_world() -> World {
    let world = World::default();
    world.bind(&["taxonomies"]);
    world.taxonomies.add_core_term_taxonomies();
    world.taxonomies.add_term_taxonomy(
        "hidden",
        false,
        false,
        support::fakes::default_term_caps("hidden"),
    );
    world
}

#[test]
fn signed_out_401() {
    let world = term_world();
    let error = check_taxonomy(&world.ports(), None, &s("category")).unwrap_err();
    assert_eq!(
        handler(error),
        parts(
            "rest_not_logged_in",
            401,
            "You are not currently logged in."
        )
    );
    assert!(world.identity.checked().is_empty());
}

#[test]
fn unknown_taxonomy_400() {
    let world = term_world();
    let error = check_taxonomy(&world.ports(), Some(1), &s("nope")).unwrap_err();
    assert_eq!(
        handler(error),
        parts("invalid_taxonomy", 400, "Invalid taxonomy.")
    );
}

#[test]
fn empty_or_non_string_taxonomy_400() {
    // Refused before the registry is read: the same with it unbound.
    for bound in [true, false] {
        let world = term_world();
        if !bound {
            world.unbind("taxonomies");
        }
        for given in [
            s(""),
            Value::Int(5),
            Value::Null,
            Value::List(vec![s("category")]),
        ] {
            let error = check_taxonomy(&world.ports(), Some(1), &given).unwrap_err();
            assert_eq!(
                handler(error),
                parts("invalid_taxonomy", 400, "Invalid taxonomy."),
                "{given:?}, bound {bound}"
            );
        }
    }
}

#[test]
fn show_ui_false_403() {
    let world = term_world();
    world.identity.allow(&["manage_categories"]);
    let error = check_manage_terms(&world.ports(), Some(1), &s("hidden")).unwrap_err();
    assert_eq!(
        handler(error),
        parts(
            "term_forbidden",
            403,
            "Sorry, you are not allowed to edit terms in this taxonomy."
        )
    );
    assert!(
        world.identity.checked().is_empty(),
        "refused before the capability"
    );
}

#[test]
fn manage_terms_403() {
    let world = term_world();
    let error = check_manage_terms(&world.ports(), Some(1), &s("category")).unwrap_err();
    assert_eq!(
        handler(error),
        parts(
            "term_forbidden",
            403,
            "Sorry, you are not allowed to manage terms in this taxonomy."
        )
    );
}

#[test]
fn check_reads_cap_from_taxonomy() {
    let world = term_world();
    world.identity.allow(&["manage_categories"]);
    let facts = check_manage_terms(&world.ports(), Some(1), &s("category")).unwrap();
    assert_eq!(world.identity.checked(), ["manage_categories"]);
    assert_eq!(facts.name, "category");
    assert!(facts.show_ui && facts.hierarchical);
    assert_eq!(facts.caps.edit_terms, "edit_categories");
    assert_eq!(facts.caps.delete_terms, "delete_categories");
    assert_eq!(facts.caps.assign_terms, "assign_categories");
    assert_eq!(facts.not_found, "No category found.");

    let world = support::fakes::World::default();
    world.bind(&["taxonomies"]);
    world.taxonomies.add_core_term_taxonomies();
    world.identity.allow(&["manage_post_tags"]);
    let facts = check_manage_terms(&world.ports(), Some(1), &s("post_tag")).unwrap();
    assert!(!facts.hierarchical);
    assert_eq!(world.identity.checked(), ["manage_post_tags"]);
}

#[test]
fn check_refuses_with_the_message_given() {
    let world = term_world();
    let refused = check(
        &world.ports(),
        Some(1),
        &s("category"),
        &|facts| facts.name == "post_tag",
        "Sorry, you may not.",
    )
    .unwrap_err();
    assert_eq!(
        handler(refused),
        parts("term_forbidden", 403, "Sorry, you may not.")
    );
}

#[test]
fn registry_unbound_501_after_401() {
    let world = World::default();
    let error = check_taxonomy(&world.ports(), None, &s("category")).unwrap_err();
    assert_eq!(handler(error).1, 401);
    let error = check_taxonomy(&world.ports(), Some(1), &s("category")).unwrap_err();
    match error {
        AdminError::Unavailable { area } => assert_eq!(area, "terms"),
        other => panic!("not a 501: {other:?}"),
    }
}

// --- each route's check ---

#[test]
fn create_needs_edit_terms() {
    let world = term_world();
    world.identity.allow(&["manage_categories"]);
    let error = check_create(&world.ports(), Some(1), &s("category")).unwrap_err();
    assert_eq!(
        handler(error),
        parts(
            "term_forbidden",
            403,
            "Sorry, you are not allowed to create terms in this taxonomy."
        )
    );
    world.identity.allow(&["edit_categories"]);
    check_create(&world.ports(), Some(1), &s("category")).unwrap();
}

#[test]
fn inline_needs_edit_term_of_the_id() {
    let world = term_world();
    world.identity.allow(&["edit_term"]);
    check_inline(&world.ports(), Some(1), &s("category"), 7).unwrap();
    assert_eq!(
        world.identity.checks.borrow().as_slice(),
        [("edit_term".to_owned(), vec![Value::Int(7)])]
    );
    world.identity.refused_ids.borrow_mut().push(7);
    let error = check_inline(&world.ports(), Some(1), &s("category"), 7).unwrap_err();
    assert_eq!(
        handler(error),
        parts(
            "term_forbidden",
            403,
            "Sorry, you are not allowed to edit this item."
        )
    );
}

#[test]
fn update_checks_manage_terms_then_edit_term() {
    let world = term_world();
    world.identity.allow(&["edit_term"]);
    let error = check_update(&world.ports(), Some(1), &s("category"), 7).unwrap_err();
    assert_eq!(
        handler(error).2,
        "Sorry, you are not allowed to manage terms in this taxonomy."
    );
    assert_eq!(world.identity.checked(), ["manage_categories"]);

    let world = term_world();
    world.identity.allow(&["manage_categories", "edit_term"]);
    check_update(&world.ports(), Some(1), &s("category"), 7).unwrap();
    assert_eq!(world.identity.checked(), ["manage_categories", "edit_term"]);
}

#[test]
fn delete_from_the_term_screen_checks_manage_terms_first() {
    let world = term_world();
    world.identity.allow(&["delete_term"]);
    check_delete(&world.ports(), Some(1), &s("category"), 7, "edit-tags").unwrap();
    assert_eq!(world.identity.checked(), ["delete_term"]);
    let error = check_delete(&world.ports(), Some(1), &s("category"), 7, "term").unwrap_err();
    assert_eq!(
        handler(error).2,
        "Sorry, you are not allowed to manage terms in this taxonomy."
    );

    let world = term_world();
    world.identity.allow(&["manage_categories"]);
    let error = check_delete(&world.ports(), Some(1), &s("category"), 7, "term").unwrap_err();
    assert_eq!(
        handler(error),
        parts(
            "term_forbidden",
            403,
            "Sorry, you are not allowed to delete this item."
        )
    );
    assert_eq!(
        world.identity.checked(),
        ["manage_categories", "delete_term"]
    );
}

#[test]
fn bulk_needs_manage_terms() {
    let world = term_world();
    let error = check_bulk(&world.ports(), Some(1), &s("post_tag")).unwrap_err();
    assert_eq!(handler(error).1, 403);
    assert_eq!(world.identity.checked(), ["manage_post_tags"]);
}

// --- the routes ---

#[test]
fn routes_registered_six_pairs() {
    let world = Rc::new(World::default());
    let (pages, routes) = (MemoryPageRegistry::new(), MemoryRouteRegistry::new());
    terms_registrar(world.factory())(&pages, &routes);
    let registered: Vec<(String, String, Vec<String>, String)> = routes
        .routes()
        .iter()
        .map(|r| {
            let RouteHandler::Operation(operation) = &r.handler else {
                panic!("{} is not an operation", r.name.as_str());
            };
            (
                r.name.as_str().to_owned(),
                r.route.clone(),
                r.methods.iter().map(|m| m.as_str().to_owned()).collect(),
                operation.clone(),
            )
        })
        .collect();
    let id = "/terms/(?P<id>[\\d]+)";
    let want = [
        (TERMS_CREATE, "/terms".to_owned(), "POST"),
        (TERMS_BULK, "/terms/bulk".to_owned(), "POST"),
        (TERMS_UPDATE, id.to_owned(), "POST"),
        (TERMS_DELETE, id.to_owned(), "DELETE"),
        (TERMS_INLINE, format!("{id}/inline"), "POST"),
        (TERMS_SEARCH, "/terms/search".to_owned(), "GET"),
    ];
    let want: Vec<(String, String, Vec<String>, String)> = want
        .into_iter()
        .map(|(name, route, method)| {
            (
                name.to_owned(),
                route,
                vec![method.to_owned()],
                name.to_owned(),
            )
        })
        .collect();
    assert_eq!(registered, want);
    for (name, ..) in &registered {
        assert!(RouteName::new(name).is_ok(), "{name}");
    }
    assert_eq!(
        [
            TERMS_CREATE,
            TERMS_BULK,
            TERMS_UPDATE,
            TERMS_DELETE,
            TERMS_INLINE,
            TERMS_SEARCH
        ],
        [
            "ss-admin-api/terms-create",
            "ss-admin-api/terms-bulk",
            "ss-admin-api/terms-update",
            "ss-admin-api/terms-delete",
            "ss-admin-api/terms-inline",
            "ss-admin-api/terms-search",
        ]
    );
}

#[test]
fn operations_declare_kinds_and_path_params() {
    let world = Rc::new(World::default());
    let got: Vec<(String, Kind, Vec<String>)> = terms_operations(world.factory())
        .iter()
        .map(|o| {
            let params = match &o.spec.input.schema.kind {
                speedyspec_operation_contracts::SchemaKind::Object { properties, .. } => {
                    properties.keys().cloned().collect()
                }
                other => panic!("{other:?}"),
            };
            assert_eq!(o.route.as_str(), o.spec.name.as_str());
            (o.spec.name.as_str().to_owned(), o.spec.kind, params)
        })
        .collect();
    let id = || vec!["id".to_owned()];
    assert_eq!(
        got,
        [
            (TERMS_CREATE.to_owned(), Kind::Command, vec![]),
            (TERMS_BULK.to_owned(), Kind::Command, vec![]),
            (TERMS_UPDATE.to_owned(), Kind::Command, id()),
            (TERMS_DELETE.to_owned(), Kind::Command, id()),
            (TERMS_INLINE.to_owned(), Kind::Command, id()),
            (TERMS_SEARCH.to_owned(), Kind::Query, vec![]),
        ]
    );
}

/// With the term ports unbound, every route checks its arguments (400) and its permission (401, 403), then answers
/// 501 `terms`, having called no term port; the search, a read, answers no names and `terms` unavailable (R7B-3).
#[test]
fn routes_501_after_permission_with_terms_unbound() {
    let world = Rc::new(term_world());
    let handler_of = |name: &str| {
        terms_operations(world.factory())
            .into_iter()
            .find(|o| o.spec.name.as_str() == name)
            .unwrap()
            .handler
    };
    let body = Value::map([
        ("taxonomy", s("category")),
        ("action", s("delete")),
        // Bulk without ids goes back to the list and runs nothing: with one, its delete needs the term writes.
        ("ids", Value::List(vec![Value::Int(7)])),
        ("q", s("a")),
    ]);
    let path = [("id", s("7"))];
    for name in [
        TERMS_CREATE,
        TERMS_BULK,
        TERMS_UPDATE,
        TERMS_DELETE,
        TERMS_INLINE,
        TERMS_SEARCH,
    ] {
        let route = handler_of(name);
        // 400 before 401: no taxonomy.
        let mut signed_out = call(Value::map([("q", s("a"))]), &[], &path);
        signed_out.user = None;
        let reply = route.handle(&signed_out).unwrap();
        assert_eq!(reply.status, 400, "{name}");
        // 401.
        let mut signed_out = call(body.clone(), &[], &path);
        signed_out.user = None;
        assert_eq!(
            handler(route.handle(&signed_out).unwrap_err()).1,
            401,
            "{name}"
        );
        // 403 (the search's is its own `assign_terms` check).
        world.identity.allow(&[]);
        let refused = route.handle(&call(body.clone(), &[], &path));
        assert_eq!(handler(refused.unwrap_err()).1, 403, "{name}");
        world.identity.allow(&[
            "manage_categories",
            "edit_categories",
            "assign_categories",
            "edit_term",
            "delete_term",
        ]);
        let answered = route.handle(&call(body.clone(), &[], &path));
        if name == TERMS_SEARCH {
            // A read: no names, `terms` unavailable.
            assert_eq!(
                answered.unwrap().body,
                Value::map([
                    ("names", Value::List(Vec::new())),
                    ("unavailable", Value::List(vec![s("terms")])),
                ])
            );
            continue;
        }
        // 501.
        match answered.unwrap_err() {
            AdminError::Unavailable { area } => assert_eq!(area, "terms", "{name}"),
            other => panic!("{name}: not a 501: {other:?}"),
        }
    }
    assert!(world.terms.calls.borrow().is_empty());
    assert!(world.term_writes.calls.borrow().is_empty());
}

// --- the errors ---

#[test]
fn refusals_keep_code_message_and_status() {
    use speedyspec_admin_terms::errors::{refusal_error, term_forbidden, write_error};
    use speedyspec_php_serialize::{PhpKey, PhpValue};
    use speedyspec_wp_taxonomy_contracts::{TaxonomyError, TermRefusal, TermWriteError};
    let world = World::default();
    let p = world.ports();
    let refusal = |data: PhpValue| TermRefusal {
        code: "duplicate_term_slug".to_owned(),
        message: "The slug &#8220;a&#8221; is in use.".to_owned(),
        data,
    };
    // The message is kept as given: the route's one text_error pass makes it text.
    assert_eq!(
        handler(refusal_error(&p, &refusal(PhpValue::Null))),
        parts(
            "duplicate_term_slug",
            400,
            "The slug &#8220;a&#8221; is in use."
        )
    );
    let status = PhpValue::Array(vec![(PhpKey::Str(b"status".to_vec()), PhpValue::Int(409))]);
    assert_eq!(handler(refusal_error(&p, &refusal(status))).1, 409);
    assert_eq!(
        handler(write_error(
            &p,
            TermWriteError::Failed(TaxonomyError::Database("x".into()))
        )),
        parts(
            "term_write_failed",
            500,
            "An error has occurred. Please reload the page and try again."
        )
    );
    assert_eq!(
        handler(term_forbidden(&p, "No.")),
        parts("term_forbidden", 403, "No.")
    );
}
