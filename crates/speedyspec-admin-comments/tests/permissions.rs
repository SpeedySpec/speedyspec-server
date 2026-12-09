//! The comment routes' permission checks, in the controller's order (`WP_REST_Admin_Comments_Controller`), their
//! arguments' `screen` check, and their registration.

mod support;

use std::rc::Rc;

use speedyspec_admin::{MemoryPageRegistry, MemoryRouteRegistry};
use speedyspec_admin_comments::permissions::{
    can_moderate, check_edit, check_list, check_moderation, check_screen_post, get_comment,
};
use speedyspec_admin_comments::{
    COMMENTS_BULK, COMMENTS_ITEM, COMMENTS_LIST, COMMENTS_REPLY, COMMENTS_STATUS,
    comments_operations, comments_registrar,
};
use speedyspec_admin_contracts::{
    AdminCall, AdminError, AdminReply, RouteHandler, RouteName, RouteRegistry,
};
use speedyspec_operation_contracts::{Kind, Value};
use speedyspec_rest_contracts::RestMethod;
use speedyspec_wp_posts_contracts::{Post, PostId, PostStatusName};
use support::fakes::{World, call, comment, s};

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

/// A call on comment `id` with `body`, signed in as user 1 (or signed out).
fn on(id: &str, body: Value, user: Option<u64>) -> AdminCall {
    let mut call = call(body, &[], &[("id", s(id))]);
    call.user = user;
    call
}

fn screen(name: &str) -> Value {
    Value::map([("screen", s(name))])
}

/// Comments bound, with comment 7 on post 3 (published) pending.
fn comment_world() -> World {
    let world = World::default();
    world.bind(&["comments"]);
    world.comments.insert(comment(7, 3, "0"));
    world.posts.insert(Post {
        id: PostId(3),
        ..Post::default()
    });
    world
}

const MODERATE_OR_EDIT: &str = "Sorry, you are not allowed to moderate or edit this comment.";

#[test]
fn signed_out_401_before_lookup() {
    let world = comment_world();
    let p = world.ports();
    let signed_out = on("7", Value::Null, None);
    for result in [
        check_moderation(&p, &signed_out, "approve").map(drop),
        check_edit(&p, &signed_out).map(drop),
        get_comment(&p, &signed_out).map(drop),
        check_list(&p, &signed_out),
    ] {
        assert_eq!(
            handler(result.unwrap_err()),
            parts(
                "rest_not_logged_in",
                401,
                "You are not currently logged in."
            )
        );
    }
    assert_eq!(world.comments.gets.get(), 0);
    assert!(world.identity.checked().is_empty());
}

#[test]
fn unknown_comment_404_message() {
    let world = comment_world();
    world.identity.allow(&["edit_comment"]);
    let p = world.ports();
    for id in ["99", "0"] {
        let error = check_moderation(&p, &on(id, Value::Null, Some(1)), "approve").unwrap_err();
        assert_eq!(
            handler(error),
            parts("rest_comment_invalid_id", 404, "Invalid comment ID.")
        );
    }
    // `(int) $request['id'] > 0` before the lookup: id 0 is not looked up.
    assert_eq!(world.comments.gets.get(), 1);
    assert!(world.identity.checked().is_empty(), "404 before 403");
}

#[test]
fn moderator_may_only_approve_and_unapprove() {
    let world = comment_world();
    world.identity.allow(&["moderate_comments"]);
    let p = world.ports();
    let c = on("7", Value::Null, Some(1));
    for action in ["approve", "unapprove"] {
        let found = check_moderation(&p, &c, action).unwrap();
        assert_eq!(found.map(|c| c.id), Some(7), "{action}");
    }
    for action in ["spam", "trash", "delete"] {
        let error = check_moderation(&p, &c, action).unwrap_err();
        assert_eq!(
            handler(error),
            parts("rest_cannot_edit", 403, MODERATE_OR_EDIT),
            "{action}"
        );
    }
    assert!(can_moderate(&p, Some(1), 7, "approve"));
    assert!(!can_moderate(&p, Some(1), 7, "untrash"));
    // `edit_comment` with the comment's id, first.
    let checks = world.identity.checks.borrow();
    assert_eq!(checks[0], ("edit_comment".to_owned(), vec![Value::Int(7)]));
    assert_eq!(checks[1], ("moderate_comments".to_owned(), vec![]));
}

#[test]
fn comment_moderate_screen_needs_edit_comment() {
    let world = comment_world();
    world.identity.allow(&["moderate_comments"]);
    let p = world.ports();
    let error =
        check_moderation(&p, &on("7", screen("comment-moderate"), Some(1)), "approve").unwrap_err();
    assert_eq!(
        handler(error),
        parts("rest_cannot_edit", 403, MODERATE_OR_EDIT)
    );
    assert_eq!(world.identity.checked(), ["edit_comment"]);

    world.identity.allow(&["edit_comment"]);
    check_moderation(&p, &on("7", screen("comment-moderate"), Some(1)), "spam").unwrap();
}

#[test]
fn edit_needs_edit_comment_message() {
    let world = comment_world();
    world.identity.allow(&["moderate_comments"]);
    let p = world.ports();
    let error = check_edit(&p, &on("7", Value::Null, Some(1))).unwrap_err();
    assert_eq!(
        handler(error),
        parts(
            "rest_cannot_edit",
            403,
            "Sorry, you are not allowed to edit this comment."
        )
    );
    world.identity.allow(&["edit_comment"]);
    let found = check_edit(&p, &on("7", Value::Null, Some(1))).unwrap();
    assert_eq!(found.map(|c| c.id), Some(7));
}

#[test]
fn list_needs_edit_posts() {
    let world = World::default();
    let p = world.ports();
    let error = check_list(&p, &on("7", Value::Null, Some(1))).unwrap_err();
    assert_eq!(
        handler(error),
        parts(
            "rest_forbidden",
            403,
            "Sorry, you are not allowed to edit comments."
        )
    );
    let error = check_list(&p, &on("7", Value::Null, None)).unwrap_err();
    assert_eq!(handler(error).1, 401);
    world.identity.allow(&["edit_posts"]);
    check_list(&p, &on("7", Value::Null, Some(1))).unwrap();
}

/// Ruling C2: with `comments` unbound the 404 cannot be told, so `Identity` answers first (an unknown id maps to
/// `do_not_allow`): 401, then 403, then 501.
#[test]
fn unbound_comments_401_then_403_then_501() {
    let world = World::default();
    let p = world.ports();
    let error = check_moderation(&p, &on("7", Value::Null, None), "approve").unwrap_err();
    assert_eq!(handler(error).1, 401);
    let error = check_moderation(&p, &on("7", Value::Null, Some(1)), "spam").unwrap_err();
    assert_eq!(
        handler(error),
        parts("rest_cannot_edit", 403, MODERATE_OR_EDIT)
    );
    let error = check_edit(&p, &on("7", Value::Null, Some(1))).unwrap_err();
    assert_eq!(handler(error).0, "rest_cannot_edit");

    world.identity.allow(&["edit_comment"]);
    for error in [
        check_moderation(&p, &on("7", Value::Null, Some(1)), "spam").unwrap_err(),
        check_edit(&p, &on("7", Value::Null, Some(1))).unwrap_err(),
    ] {
        assert_eq!(
            error,
            AdminError::Unavailable {
                area: "comments".into()
            }
        );
    }
    // The id goes to Identity as the reference's `$comment->comment_ID`.
    assert!(
        world
            .identity
            .checks
            .borrow()
            .iter()
            .all(|(cap, args)| cap != "edit_comment" || args == &[Value::Int(7)])
    );
}

#[test]
fn screen_post_trashed_400_only_on_comment_screens() {
    let world = comment_world();
    world.posts.insert(Post {
        id: PostId(3),
        status: PostStatusName::new("trash"),
        ..Post::default()
    });
    let p = world.ports();
    let c = comment(7, 3, "0");
    for name in ["comment", "comment-moderate"] {
        assert_eq!(
            handler(check_screen_post(&p, name, &c).unwrap_err()),
            parts(
                "rest_comment_post_trashed",
                400,
                "You cannot edit this comment because the associated post is in the Trash. Please restore the post first, then try again."
            ),
            "{name}"
        );
    }
    let reads = world.posts.reads.get();
    for name in ["dashboard", "edit-comments"] {
        check_screen_post(&p, name, &c).unwrap();
    }
    assert_eq!(world.posts.reads.get(), reads, "other screens read no post");

    // A published post passes; posts unbound answers 501 `posts` on the comment screens only.
    world.posts.insert(Post {
        id: PostId(3),
        ..Post::default()
    });
    check_screen_post(&p, "comment", &c).unwrap();
    let mut world = comment_world();
    world.posts_unbound = true;
    let p = world.ports();
    assert_eq!(
        check_screen_post(&p, "comment", &c),
        Err(AdminError::Unavailable {
            area: "posts".into()
        })
    );
    check_screen_post(&p, "dashboard", &c).unwrap();
}

fn route(world: &Rc<World>, name: &str) -> Rc<dyn speedyspec_admin_contracts::PlainRouteHandler> {
    comments_operations(world.factory())
        .into_iter()
        .find(|o| o.spec.name.as_str() == name)
        .unwrap()
        .handler
}

fn reply(result: Result<AdminReply, AdminError>) -> AdminReply {
    result.expect("a reply")
}

#[test]
fn invalid_screen_400_lists_core_builders() {
    let world = Rc::new(comment_world());
    world.identity.allow(&["edit_comment"]);
    let bodies = [
        (
            COMMENTS_STATUS,
            RestMethod::Post,
            Value::map([("status", s("approve")), ("screen", s("nope"))]),
        ),
        (
            COMMENTS_REPLY,
            RestMethod::Post,
            Value::map([("content", s("Hi")), ("screen", s("nope"))]),
        ),
        (COMMENTS_ITEM, RestMethod::Delete, screen("nope")),
    ];
    for (name, method, body) in bodies {
        let mut c = on("7", body, None);
        c.method = method;
        // Signed out: the arguments are checked first, as the REST server checks them before the permission.
        let answer = reply(route(&world, name).handle(&c));
        assert_eq!(answer.status, 400, "{name}");
        assert_eq!(
            answer.body.get("message"),
            Some(&s("Invalid parameter(s): screen"))
        );
        assert_eq!(
            answer.body.get("data").unwrap().get("params"),
            Some(&Value::map([(
                "screen",
                s("screen is not one of dashboard, edit-comments, comment, comment-moderate.")
            )]))
        );
    }
    assert_eq!(world.comments.gets.get(), 0);
}

#[test]
fn routes_501_after_permission_until_their_task() {
    let world = Rc::new(comment_world());
    world.identity.allow(&["edit_comment", "edit_posts"]);
    let cases = [
        (COMMENTS_LIST, RestMethod::Get, Value::Null),
        (
            COMMENTS_BULK,
            RestMethod::Post,
            Value::map([("action", s("approve"))]),
        ),
        (COMMENTS_ITEM, RestMethod::Delete, Value::Null),
        (
            COMMENTS_ITEM,
            RestMethod::Post,
            Value::map([
                ("author", s("A")),
                ("email", s("a@example.test")),
                ("url", s("")),
                ("content", s("C")),
            ]),
        ),
        (
            COMMENTS_STATUS,
            RestMethod::Post,
            Value::map([("status", s("spam"))]),
        ),
        (
            COMMENTS_REPLY,
            RestMethod::Post,
            Value::map([("content", s("Hi"))]),
        ),
    ];
    for (name, method, body) in cases {
        let mut c = on("7", body.clone(), None);
        c.method = method;
        let error = route(&world, name).handle(&c).unwrap_err();
        assert_eq!(handler(error).1, 401, "{name} {method:?}");
        c.user = Some(1);
        assert_eq!(
            route(&world, name).handle(&c),
            Err(AdminError::Unavailable {
                area: "comments".into()
            }),
            "{name} {method:?}"
        );
    }
    // A missing required argument is the REST server's 400, signed out too.
    let mut c = on("7", Value::Null, None);
    c.method = RestMethod::Put;
    let answer = reply(route(&world, COMMENTS_ITEM).handle(&c));
    assert_eq!(answer.status, 400);
    assert_eq!(
        answer.body.get("code"),
        Some(&s("rest_missing_callback_param"))
    );
    assert_eq!(
        answer.body.get("message"),
        Some(&s("Missing parameter(s): author, email, url, content"))
    );
    let c = on("7", Value::map([("status", s("delete"))]), None);
    let answer = reply(route(&world, COMMENTS_STATUS).handle(&c));
    assert_eq!(answer.body.get("code"), Some(&s("rest_invalid_param")));
}

#[test]
fn registrar_registers_five_routes_with_their_methods() {
    let world = Rc::new(World::default());
    let pages = MemoryPageRegistry::new();
    let routes = MemoryRouteRegistry::new();
    comments_registrar(world.factory())(&pages, &routes);
    let expected: [(&str, &str, Vec<RestMethod>); 5] = [
        (COMMENTS_LIST, "/comments", vec![RestMethod::Get]),
        (COMMENTS_BULK, "/comments/bulk", vec![RestMethod::Post]),
        (
            COMMENTS_ITEM,
            "/comments/(?P<id>[\\d]+)",
            vec![
                RestMethod::Delete,
                RestMethod::Post,
                RestMethod::Put,
                RestMethod::Patch,
            ],
        ),
        (
            COMMENTS_STATUS,
            "/comments/(?P<id>[\\d]+)/status",
            vec![RestMethod::Post],
        ),
        (
            COMMENTS_REPLY,
            "/comments/(?P<id>[\\d]+)/reply",
            vec![RestMethod::Post],
        ),
    ];
    let registered = routes.routes();
    assert_eq!(registered.len(), expected.len());
    for ((name, pattern, methods), route) in expected.into_iter().zip(registered.iter()) {
        assert_eq!(route.name, RouteName::new(name).unwrap());
        assert_eq!(route.route, pattern);
        assert_eq!(route.methods, methods);
        let RouteHandler::Operation(operation) = &route.handler else {
            panic!("{name} is not an operation");
        };
        assert_eq!(operation, name);
    }

    let got: Vec<(String, Kind, Vec<String>)> = comments_operations(world.factory())
        .iter()
        .map(|o| {
            let params = match &o.spec.input.schema.kind {
                speedyspec_operation_contracts::SchemaKind::Object { properties, .. } => {
                    properties.keys().cloned().collect()
                }
                other => panic!("{other:?}"),
            };
            (o.spec.name.as_str().to_owned(), o.spec.kind, params)
        })
        .collect();
    let id = || vec!["id".to_owned()];
    assert_eq!(
        got,
        [
            (COMMENTS_LIST.to_owned(), Kind::Query, vec![]),
            (COMMENTS_BULK.to_owned(), Kind::Command, vec![]),
            (COMMENTS_ITEM.to_owned(), Kind::Command, id()),
            (COMMENTS_STATUS.to_owned(), Kind::Command, id()),
            (COMMENTS_REPLY.to_owned(), Kind::Command, id()),
        ]
    );
}
