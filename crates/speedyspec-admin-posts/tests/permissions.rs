//! The posts routes' permission checks, their arguments and their registration.

mod support;

use std::rc::Rc;

use speedyspec_admin::{MemoryPageRegistry, MemoryRouteRegistry};
use speedyspec_admin_content::{ArgSpec, ArgType, parse_args};
use speedyspec_admin_contracts::{AdminError, AdminReply, RouteRegistry};
use speedyspec_admin_posts::permissions::{
    PostAction, check_action, check_inline, check_list, check_upload_files,
};
use speedyspec_admin_posts::posts_registrar;
use speedyspec_operation_contracts::Value;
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

fn unavailable_area(error: AdminError) -> String {
    match error {
        AdminError::Unavailable { area } => area,
        other => panic!("not a 501: {other:?}"),
    }
}

fn parts(code: &str, status: u16, message: &str) -> (String, u16, String) {
    (code.to_owned(), status, message.to_owned())
}

// --- posts/locks and the list routes: check_list ---

#[test]
fn check_list_signed_out_401() {
    let world = World::with_types();
    let error = check_list(&world.ports(), None, &s("post")).unwrap_err();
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
fn check_list_empty_type_400() {
    let world = World::with_types();
    for given in [s(""), Value::Int(5), Value::Null] {
        let error = check_list(&world.ports(), Some(1), &given).unwrap_err();
        assert_eq!(
            handler(error),
            parts("rest_invalid_post_type", 400, "Invalid post type."),
            "{given:?}"
        );
    }
}

#[test]
fn check_list_unknown_type_400() {
    let world = World::with_types();
    let error = check_list(&world.ports(), Some(1), &s("nope")).unwrap_err();
    assert_eq!(
        handler(error),
        parts("rest_invalid_post_type", 400, "Invalid post type.")
    );
}

#[test]
fn check_list_attachment_400() {
    let world = World::with_types();
    world.identity.allow(&["edit_posts"]);
    let error = check_list(&world.ports(), Some(1), &s("attachment")).unwrap_err();
    assert_eq!(
        handler(error),
        parts("rest_invalid_post_type", 400, "Invalid post type.")
    );
    assert!(
        world.identity.checked().is_empty(),
        "refused before any capability check"
    );
}

#[test]
fn check_list_no_show_ui_403() {
    let world = World::with_types();
    world.identity.allow(&["edit_posts"]);
    world.helpers.types.borrow_mut()[0].show_ui = false;
    let error = check_list(&world.ports(), Some(1), &s("post")).unwrap_err();
    assert_eq!(
        handler(error),
        parts(
            "rest_forbidden",
            403,
            "Sorry, you are not allowed to edit posts in this post type."
        )
    );
}

#[test]
fn check_list_without_the_cap_403() {
    let world = World::with_types();
    let error = check_list(&world.ports(), Some(1), &s("post")).unwrap_err();
    assert_eq!(handler(error).1, 403);
}

#[test]
fn check_list_cap_from_type_caps() {
    let world = World::with_types();
    world.helpers.types.borrow_mut().push({
        let mut book = support::fakes::post_type("book", "edit_books");
        book.label = "Books".to_owned();
        book
    });
    world.identity.allow(&["edit_books"]);
    let info = check_list(&world.ports(), Some(1), &s("book")).unwrap();
    assert_eq!(info.name, "book");
    assert_eq!(world.identity.checked(), ["edit_books"]);
}

// --- posts/{id}/inline: check_inline ---

#[test]
fn inline_signed_out_401() {
    let world = World::with_types();
    let error = check_inline(&world.ports(), None, 5).unwrap_err();
    assert_eq!(handler(error).1, 401);
    assert_eq!(world.posts.reads.get(), 0);
}

#[test]
fn inline_unknown_404() {
    let world = World::with_types();
    world.identity.allow(&["edit_post"]);
    for id in [5, 0, -3] {
        let error = check_inline(&world.ports(), Some(1), id).unwrap_err();
        assert_eq!(
            handler(error),
            parts("rest_post_invalid_id", 404, "Invalid post ID."),
            "id {id}"
        );
    }
}

#[test]
fn inline_post_checks_edit_post() {
    let world = World::with_types();
    world.posts.add(5, "post");
    let error = check_inline(&world.ports(), Some(1), 5).unwrap_err();
    assert_eq!(
        handler(error),
        parts(
            "admin_inline_save_forbidden",
            403,
            "Sorry, you are not allowed to edit this post."
        )
    );
    assert_eq!(world.identity.checked(), ["edit_post"]);
    assert_eq!(world.identity.checks.borrow()[0].1, [Value::Int(5)]);
    world.identity.allow(&["edit_post"]);
    assert_eq!(check_inline(&world.ports(), Some(1), 5).unwrap().id.0, 5);
}

#[test]
fn inline_page_message() {
    let world = World::with_types();
    world.posts.add(7, "page");
    world.identity.allow(&["edit_post"]);
    let error = check_inline(&world.ports(), Some(1), 7).unwrap_err();
    assert_eq!(
        handler(error),
        parts(
            "admin_inline_save_forbidden",
            403,
            "Sorry, you are not allowed to edit this page."
        )
    );
    assert_eq!(world.identity.checked(), ["edit_page"]);
}

#[test]
fn inline_posts_unbound_cap_then_501() {
    let mut world = World::with_types();
    world.posts_unbound = true;
    let error = check_inline(&world.ports(), Some(1), 5).unwrap_err();
    assert_eq!(handler(error).0, "admin_inline_save_forbidden");
    world.identity.allow(&["edit_post"]);
    let error = check_inline(&world.ports(), Some(1), 5).unwrap_err();
    assert_eq!(unavailable_area(error), "posts");
    assert_eq!(world.posts.reads.get(), 0);
}

// --- posts/{id}/{action}: check_action ---

#[test]
fn action_missing_410_message_per_action() {
    let world = World::with_types();
    world.identity.allow(&["delete_post"]);
    for (action, message) in [
        (
            PostAction::Trash,
            "The item you are trying to move to the Trash no longer exists.",
        ),
        (
            PostAction::Untrash,
            "The item you are trying to restore from the Trash no longer exists.",
        ),
        (PostAction::Delete, "This item has already been deleted."),
    ] {
        let error = check_action(&world.ports(), Some(1), 9, action).unwrap_err();
        assert_eq!(
            handler(error),
            parts("rest_post_invalid_id", 410, message),
            "{}",
            action.as_str()
        );
    }
    assert!(
        world.identity.checked().is_empty(),
        "a missing post is refused before the capability"
    );
}

#[test]
fn action_forbidden_403_message_per_action() {
    let world = World::with_types();
    world.posts.add(9, "post");
    for (action, message) in [
        (
            PostAction::Trash,
            "Sorry, you are not allowed to move this item to the Trash.",
        ),
        (
            PostAction::Untrash,
            "Sorry, you are not allowed to restore this item from the Trash.",
        ),
        (
            PostAction::Delete,
            "Sorry, you are not allowed to delete this item.",
        ),
    ] {
        let error = check_action(&world.ports(), Some(1), 9, action).unwrap_err();
        assert_eq!(
            handler(error),
            parts("admin_post_handler_forbidden", 403, message)
        );
    }
    world.identity.allow(&["delete_post"]);
    assert_eq!(
        check_action(&world.ports(), Some(1), 9, PostAction::Trash)
            .unwrap()
            .id
            .0,
        9
    );
}

#[test]
fn action_order_401_before_410() {
    let world = World::with_types();
    let error = check_action(&world.ports(), None, 9, PostAction::Delete).unwrap_err();
    assert_eq!(handler(error).1, 401);
    assert_eq!(world.posts.reads.get(), 0);
}

#[test]
fn action_posts_unbound_cap_then_501() {
    let mut world = World::with_types();
    world.posts_unbound = true;
    let error = check_action(&world.ports(), Some(1), 9, PostAction::Trash).unwrap_err();
    assert_eq!(handler(error).0, "admin_post_handler_forbidden");
    world.identity.allow(&["delete_post"]);
    let error = check_action(&world.ports(), Some(1), 9, PostAction::Trash).unwrap_err();
    assert_eq!(unavailable_area(error), "posts");
}

#[test]
fn post_action_parse_round_trips() {
    for name in ["trash", "untrash", "delete"] {
        assert_eq!(PostAction::parse(name).unwrap().as_str(), name);
    }
    assert!(PostAction::parse("publish").is_none());
    assert!(PostAction::parse("").is_none());
}

// --- posts/find: check_upload_files ---

#[test]
fn upload_files_401_then_403() {
    let world = World::with_types();
    let error = check_upload_files(&world.ports(), None).unwrap_err();
    assert_eq!(handler(error).1, 401);
    let error = check_upload_files(&world.ports(), Some(1)).unwrap_err();
    assert_eq!(
        handler(error),
        parts(
            "rest_forbidden",
            403,
            "Sorry, you are not allowed to upload files."
        )
    );
    world.identity.allow(&["upload_files"]);
    assert!(check_upload_files(&world.ports(), Some(1)).is_ok());
}

// --- the arguments the routes read before any of the above ---

fn refused(reply: AdminReply) -> (u16, String, Value) {
    let Value::Map(body) = &reply.body else {
        panic!("not an error body: {:?}", reply.body);
    };
    let code = match body.get("code") {
        Some(Value::String(code)) => code.clone(),
        other => panic!("no code: {other:?}"),
    };
    (reply.status, code, body.get("data").cloned().unwrap())
}

fn route_specs() -> Vec<ArgSpec> {
    vec![
        ArgSpec::new("id", ArgType::Integer),
        ArgSpec::new("fields", ArgType::Object).required(),
        ArgSpec::new("ids", ArgType::Array(Some(Box::new(ArgType::Integer)))),
    ]
}

#[test]
fn args_missing_fields_400() {
    let world = World::with_types();
    let call = call(Value::map([("other", s("x"))]), &[], &[("id", s("5"))]);
    let (status, code, data) =
        refused(parse_args(&world.ports(), &call, &route_specs()).unwrap_err());
    assert_eq!(
        (status, code.as_str()),
        (400, "rest_missing_callback_param")
    );
    let Value::Map(data) = data else { panic!() };
    assert_eq!(data.get("params"), Some(&Value::List(vec![s("fields")])));
}

#[test]
fn args_ids_not_integers_400() {
    let world = World::with_types();
    let call = call(
        Value::map([
            ("fields", Value::map([("a", s("b"))])),
            ("ids", Value::List(vec![Value::Int(1), s("x")])),
        ]),
        &[],
        &[],
    );
    let (status, code, data) =
        refused(parse_args(&world.ports(), &call, &route_specs()).unwrap_err());
    assert_eq!((status, code.as_str()), (400, "rest_invalid_param"));
    let Value::Map(data) = data else { panic!() };
    let Some(Value::Map(params)) = data.get("params") else {
        panic!("no params: {data:?}")
    };
    assert!(params.contains_key("ids"), "{params:?}");
}

#[test]
fn args_integer_from_numeric_string() {
    let world = World::with_types();
    let call = call(
        Value::map([("fields", Value::map([("a", s("b"))]))]),
        &[],
        &[("id", s("5"))],
    );
    let args = parse_args(&world.ports(), &call, &route_specs()).unwrap();
    assert_eq!(args.int("id"), Some(5));
}

// --- registration ---

#[test]
fn routes_registered() {
    let world = Rc::new(World::with_types());
    let (pages, routes) = (MemoryPageRegistry::new(), MemoryRouteRegistry::new());
    posts_registrar(world.factory())(&pages, &routes);
    let mut registered: Vec<(String, Vec<String>)> = routes
        .routes()
        .iter()
        .map(|r| {
            (
                r.route.clone(),
                r.methods.iter().map(|m| m.as_str().to_owned()).collect(),
            )
        })
        .collect();
    registered.sort();
    let inventory: serde_json::Value =
        serde_json::from_str(include_str!("../../speedyspec-admin-parity/inventory.json")).unwrap();
    let rows = inventory
        .as_array()
        .or_else(|| inventory["routes"].as_array())
        .unwrap();
    let mut expected: Vec<(String, Vec<String>)> = rows
        .iter()
        .filter(|r| r["controller"] == "posts")
        .map(|r| {
            (
                r["path"].as_str().unwrap().to_owned(),
                r["methods"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .map(|m| m.as_str().unwrap().to_owned())
                    .collect(),
            )
        })
        .collect();
    expected.sort();
    assert_eq!(registered.len(), 5);
    assert_eq!(registered, expected);
}

#[test]
fn operations_are_the_two_hook_routes() {
    let world = Rc::new(World::with_types());
    let names: Vec<String> = speedyspec_admin_posts::posts_operations(world.factory())
        .iter()
        .map(|o| o.spec.name.as_str().to_owned())
        .collect();
    assert_eq!(
        names,
        [
            speedyspec_admin_posts::POSTS_INLINE,
            speedyspec_admin_posts::POSTS_BULK
        ]
    );
}
