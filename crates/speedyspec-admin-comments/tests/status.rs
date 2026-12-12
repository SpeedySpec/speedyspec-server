//! `POST comments/{id}/status`: `update_status()`, over `wp_admin_moderate_comment()` and, on the moderation
//! confirmation page (`comment-moderate`), `wp_admin_run_comment_handler()`.

mod support;

use std::rc::Rc;

use speedyspec_admin::{MemoryPageRegistry, MemoryRouteRegistry};
use speedyspec_admin_comments::status::{STATUSES, moderate_comment, run_comment_handler};
use speedyspec_admin_comments::{
    COMMENTS_ITEM, COMMENTS_LIST, COMMENTS_REPLY, COMMENTS_STATUS, comments_operations,
    comments_registrar,
};
use speedyspec_admin_contracts::{
    AdminCall, AdminError, AdminReply, PlainRouteHandler, RouteName, RouteRegistry,
};
use speedyspec_operation_contracts::Value;
use speedyspec_wp_comments_contracts::{CommentWriteError, SetStatus};
use speedyspec_wp_posts_contracts::{Post, PostId, PostStatusName};
use support::fakes::{CommentWriteCall, World, call, comment, s};

/// Comments bound, with comment 7 on post 3 (published) whose `comment_approved` is `approved`; the user may edit
/// comments and posts.
fn world(approved: &str) -> Rc<World> {
    let world = World::default();
    world.bind(&["comments"]);
    world.comments.insert(comment(7, 3, approved));
    world.posts.insert(Post {
        id: PostId(3),
        ..Post::default()
    });
    world.identity.allow(&["edit_comment", "edit_posts"]);
    Rc::new(world)
}

fn trash_post(world: &World) {
    world.posts.insert(Post {
        id: PostId(3),
        status: PostStatusName::new("trash"),
        ..Post::default()
    });
}

fn status_call(status: Option<&str>, screen: Option<&str>) -> AdminCall {
    let mut body = Vec::new();
    if let Some(status) = status {
        body.push(("status", s(status)));
    }
    if let Some(screen) = screen {
        body.push(("screen", s(screen)));
    }
    call(Value::map(body), &[], &[("id", s("7"))])
}

fn route(world: &Rc<World>) -> Rc<dyn PlainRouteHandler> {
    comments_operations(world.factory())
        .into_iter()
        .find(|o| o.spec.name.as_str() == COMMENTS_STATUS)
        .unwrap()
        .handler
}

fn post_status(
    world: &Rc<World>,
    status: &str,
    screen: Option<&str>,
) -> Result<AdminReply, AdminError> {
    route(world).handle(&status_call(Some(status), screen))
}

fn writes(world: &World) -> Vec<CommentWriteCall> {
    world.comment_writes.calls.borrow().clone()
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

#[test]
fn statuses_are_the_moderation_statuses() {
    assert_eq!(
        STATUSES,
        ["approve", "unapprove", "spam", "unspam", "trash", "untrash"]
    );
}

// The brief names this test `unapprove_on_pending_approves`. The reference (`wp_admin_moderate_comment()`, and its
// `test_nothing_to_do` "unapprove a pending comment") makes `unapprove` on a pending comment a no-op; it is `spam`
// that `unapprove` approves. See `unapprove_on_pending_noop`.
#[test]
fn unapprove_on_spam_approves() {
    let world = world("spam");
    let answer = post_status(&world, "unapprove", None).unwrap();
    assert_eq!(answer.status, 200);
    assert_eq!(
        writes(&world),
        [CommentWriteCall::SetStatus(7, SetStatus::Approve)]
    );
    assert_eq!(answer.body.get("changed"), Some(&Value::Bool(true)));
    assert_eq!(answer.body.get("status"), Some(&s("approved")));
}

#[test]
fn unapprove_on_pending_noop() {
    let world = world("0");
    let answer = post_status(&world, "unapprove", None).unwrap();
    assert_eq!(answer.status, 200);
    assert!(writes(&world).is_empty());
    assert_eq!(answer.body.get("changed"), Some(&Value::Bool(false)));
    assert_eq!(answer.body.get("status"), Some(&s("unapproved")));
}

#[test]
fn approve_on_pending_approves_and_unapprove_on_approved_holds() {
    let world = world("0");
    let answer = post_status(&world, "approve", None).unwrap();
    assert_eq!(answer.body.get("status"), Some(&s("approved")));
    let answer = post_status(&world, "unapprove", None).unwrap();
    assert_eq!(answer.body.get("status"), Some(&s("unapproved")));
    assert_eq!(
        writes(&world),
        [
            CommentWriteCall::SetStatus(7, SetStatus::Approve),
            CommentWriteCall::SetStatus(7, SetStatus::Hold),
        ]
    );
}

#[test]
fn approve_on_trash_holds() {
    let world = world("trash");
    let answer = post_status(&world, "approve", None).unwrap();
    assert_eq!(answer.status, 200);
    assert_eq!(
        writes(&world),
        [CommentWriteCall::SetStatus(7, SetStatus::Hold)]
    );
    assert_eq!(answer.body.get("changed"), Some(&Value::Bool(true)));
    assert_eq!(answer.body.get("status"), Some(&s("unapproved")));
}

#[test]
fn approve_on_approved_noop_200() {
    let world = world("1");
    let answer = post_status(&world, "approve", None).unwrap();
    assert_eq!(answer.status, 200);
    assert!(writes(&world).is_empty());
    assert_eq!(answer.body.get("changed"), Some(&Value::Bool(false)));
    assert_eq!(answer.body.get("status"), Some(&s("approved")));
    assert_eq!(answer.body.get("undo"), Some(&Value::Null));
}

#[test]
fn trash_already_trash_noop() {
    let world = world("trash");
    let answer = post_status(&world, "trash", None).unwrap();
    assert_eq!(answer.status, 200);
    assert!(writes(&world).is_empty());
    assert_eq!(answer.body.get("changed"), Some(&Value::Bool(false)));
}

#[test]
fn each_nothing_to_do_of_the_reference_writes_nothing() {
    // `data_nothing_to_do` of the reference's controller test.
    for (approved, status) in [
        ("1", "approve"),
        ("0", "unapprove"),
        ("trash", "trash"),
        ("1", "untrash"),
        ("spam", "spam"),
        ("0", "unspam"),
    ] {
        let world = world(approved);
        let answer = post_status(&world, status, None).unwrap();
        assert_eq!(answer.status, 200, "{approved} {status}");
        assert_eq!(answer.body.get("changed"), Some(&Value::Bool(false)));
        assert_eq!(answer.body.get("undo"), Some(&Value::Null));
        assert!(writes(&world).is_empty(), "{approved} {status}");
    }
}

#[test]
fn each_status_makes_its_write() {
    for (approved, status, write, after) in [
        ("1", "trash", CommentWriteCall::Trash(7), "trash"),
        (
            "trash",
            "untrash",
            CommentWriteCall::Untrash(7),
            "unapproved",
        ),
        ("1", "spam", CommentWriteCall::Spam(7), "spam"),
        ("spam", "unspam", CommentWriteCall::Unspam(7), "unapproved"),
    ] {
        let world = world(approved);
        let answer = post_status(&world, status, None).unwrap();
        assert_eq!(writes(&world), [write], "{status}");
        assert_eq!(answer.body.get("changed"), Some(&Value::Bool(true)));
        assert_eq!(answer.body.get("status"), Some(&s(after)), "{status}");
    }
}

#[test]
fn trash_answers_the_undo_of_the_dashboard() {
    let world = world("1");
    let answer = post_status(&world, "trash", None).unwrap();
    let undo = answer.body.get("undo").unwrap();
    assert_eq!(undo.get("kind"), Some(&s("trash")));
    assert_eq!(
        undo.get("message"),
        Some(&s("Comment by %s moved to the Trash."))
    );
}

#[test]
fn failed_write_500_message() {
    let world = world("0");
    world.comment_writes.falsy.set(true);
    let error = post_status(&world, "spam", None).unwrap_err();
    assert_eq!(
        handler(error),
        parts(
            "rest_comment_failed_edit",
            500,
            "Updating comment status failed."
        )
    );
    assert_eq!(writes(&world), [CommentWriteCall::Spam(7)]);
}

#[test]
fn set_status_refused_500_keeps_code() {
    let world = world("0");
    *world.comment_writes.refuse.borrow_mut() = Some(CommentWriteError::Refused {
        code: "db_update_error".to_owned(),
        message: "Could not update comment status.".to_owned(),
        status: None,
        data: speedyspec_php_serialize::PhpValue::Null,
    });
    let error = post_status(&world, "approve", None).unwrap_err();
    assert_eq!(
        handler(error),
        parts("db_update_error", 500, "Could not update comment status.")
    );
}

/// `$result->add_data( array( 'status' => 500 ) )` over `wp_set_comment_status()`'s `WP_Error`, whose data is the
/// database's last error: kept as `additional_data`.
#[test]
fn set_status_refused_keeps_its_data_as_additional_data() {
    let world = world("0");
    *world.comment_writes.refuse.borrow_mut() = Some(CommentWriteError::Refused {
        code: "db_update_error".to_owned(),
        message: "Could not update comment status.".to_owned(),
        status: None,
        data: speedyspec_php_serialize::PhpValue::Str(b"Deadlock found".to_vec()),
    });
    let answer = post_status(&world, "approve", None).unwrap();
    assert_eq!(answer.status, 500);
    assert_eq!(
        answer.body,
        Value::map([
            ("code", s("db_update_error")),
            ("message", s("Could not update comment status.")),
            ("data", Value::map([("status", Value::Int(500))])),
            ("additional_data", Value::List(vec![s("Deadlock found")])),
        ])
    );
}

#[test]
fn a_write_that_cannot_run_is_a_port_failure() {
    let world = world("1");
    *world.comment_writes.refuse.borrow_mut() = Some(CommentWriteError::Failed(
        speedyspec_wp_comments_contracts::CommentError::Database("down".to_owned()),
    ));
    let error = post_status(&world, "trash", None).unwrap_err();
    assert_eq!(
        handler(error),
        parts("ss_admin_error", 500, "The request could not be processed.")
    );
}

#[test]
fn comment_moderate_runs_handler_unconditionally() {
    let world = world("1");
    let answer = post_status(&world, "approve", Some("comment-moderate")).unwrap();
    assert_eq!(answer.status, 200);
    assert_eq!(
        writes(&world),
        [CommentWriteCall::SetStatus(7, SetStatus::Approve)]
    );
    assert_eq!(answer.body.get("changed"), Some(&Value::Bool(false)));
    assert_eq!(answer.body.get("status"), Some(&s("approved")));
    // The confirmation page's answer: where its handler redirects.
    assert!(answer.body.get("location").is_some());
}

#[test]
fn comment_moderate_changed_when_the_status_moved() {
    let world = world("1");
    let answer = post_status(&world, "spam", Some("comment-moderate")).unwrap();
    assert_eq!(writes(&world), [CommentWriteCall::Spam(7)]);
    assert_eq!(answer.body.get("changed"), Some(&Value::Bool(true)));
    assert_eq!(answer.body.get("status"), Some(&s("spam")));
}

#[test]
fn comment_moderate_ignores_a_falsy_handler() {
    // `wp_admin_run_comment_handler()` drops what the core function returns.
    let world = world("1");
    world.comment_writes.falsy.set(true);
    let answer = post_status(&world, "trash", Some("comment-moderate")).unwrap();
    assert_eq!(answer.status, 200);
    assert_eq!(answer.body.get("changed"), Some(&Value::Bool(false)));
}

#[test]
fn comment_moderate_needs_edit_comment_even_to_approve() {
    let world = world("0");
    world.identity.allow(&["moderate_comments", "edit_posts"]);
    let error = post_status(&world, "approve", Some("comment-moderate")).unwrap_err();
    assert_eq!(handler(error).1, 403);
    // Elsewhere `moderate_comments` may approve.
    let answer = post_status(&world, "approve", None).unwrap();
    assert_eq!(answer.status, 200);
    assert_eq!(
        writes(&world),
        [CommentWriteCall::SetStatus(7, SetStatus::Approve)]
    );
}

#[test]
fn status_trashed_post_400_on_comment_screens() {
    for screen in ["comment", "comment-moderate"] {
        let world = world("0");
        trash_post(&world);
        let error = post_status(&world, "approve", Some(screen)).unwrap_err();
        assert_eq!(
            handler(error),
            parts(
                "rest_comment_post_trashed",
                400,
                "You cannot edit this comment because the associated post is in the Trash. Please restore the \
                 post first, then try again."
            ),
            "{screen}"
        );
        assert!(writes(&world).is_empty(), "{screen}");
    }
}

#[test]
fn status_trashed_post_writes_on_dashboard() {
    for screen in [None, Some("dashboard"), Some("edit-comments")] {
        let world = world("0");
        trash_post(&world);
        let answer = post_status(&world, "approve", screen).unwrap();
        assert_eq!(answer.status, 200, "{screen:?}");
        assert_eq!(
            writes(&world),
            [CommentWriteCall::SetStatus(7, SetStatus::Approve)],
            "{screen:?}"
        );
    }
}

#[test]
fn status_unbound_501_after_403() {
    let world = World::default();
    let world = Rc::new(world);
    let error = post_status(&world, "spam", None).unwrap_err();
    assert_eq!(
        handler(error),
        parts(
            "rest_cannot_edit",
            403,
            "Sorry, you are not allowed to moderate or edit this comment."
        )
    );
    world.identity.allow(&["edit_comment"]);
    assert_eq!(
        post_status(&world, "spam", None),
        Err(AdminError::Unavailable {
            area: "comments".into()
        })
    );
    assert!(writes(&world).is_empty());
    assert_eq!(world.comments.gets.get(), 0);
}

#[test]
fn status_unknown_comment_404() {
    let world = world("1");
    let c = call(
        Value::map([("status", s("approve"))]),
        &[],
        &[("id", s("99"))],
    );
    let error = route(&world).handle(&c).unwrap_err();
    assert_eq!(
        handler(error),
        parts("rest_comment_invalid_id", 404, "Invalid comment ID.")
    );
}

#[test]
fn missing_status_400() {
    let world = world("1");
    let mut c = status_call(None, None);
    c.user = None;
    let answer = route(&world).handle(&c).unwrap();
    assert_eq!(answer.status, 400);
    assert_eq!(
        answer.body.get("code"),
        Some(&s("rest_missing_callback_param"))
    );
    assert_eq!(
        answer.body.get("message"),
        Some(&s("Missing parameter(s): status"))
    );
    assert!(writes(&world).is_empty());
}

#[test]
fn unknown_status_400() {
    let world = world("1");
    let answer = post_status(&world, "delete", None).unwrap();
    assert_eq!(answer.status, 400);
    assert_eq!(answer.body.get("code"), Some(&s("rest_invalid_param")));
    assert!(writes(&world).is_empty());
}

#[test]
fn the_answer_goes_through_the_screens_builder() {
    let world = world("0");
    post_status(&world, "approve", Some("comment")).unwrap();
    let built = world.answers.built.borrow();
    assert_eq!(built.len(), 1);
    let (screen, fallback, args) = &built[0];
    assert_eq!(screen, "comment");
    assert_eq!(fallback, "_wp_admin_dashboard_comment_answer");
    assert_eq!(
        args,
        &Value::map([
            ("id", Value::Int(7)),
            ("postId", Value::Int(3)),
            ("changed", Value::Bool(true)),
            ("action", s("approve")),
            ("list", Value::List(Vec::new())),
            ("parentId", Value::Int(0)),
            ("referer", s("")),
        ])
    );
}

#[test]
fn moderate_comment_unknown_status_400() {
    let world = world("1");
    let p = world.ports();
    let error = moderate_comment(
        &p,
        world.comment_writes.as_ref(),
        world.comments.as_ref(),
        7,
        "delete",
    )
    .unwrap_err();
    let speedyspec_admin_comments::refused::Refusal::Error(error) = error else {
        panic!("not an error: {error:?}");
    };
    assert_eq!(
        handler(error),
        parts("rest_invalid_param", 400, "Invalid comment status.")
    );
}

#[test]
fn run_comment_handler_maps_each_handler() {
    let world = world("1");
    let p = world.ports();
    let w = world.comment_writes.as_ref();
    for handler in [
        "deletecomment",
        "trashcomment",
        "untrashcomment",
        "spamcomment",
        "unspamcomment",
        "approvecomment",
        "unapprovecomment",
    ] {
        assert!(run_comment_handler(&p, w, 7, handler).unwrap(), "{handler}");
    }
    assert!(!run_comment_handler(&p, w, 7, "editcomment").unwrap());
    assert_eq!(
        writes(&world),
        [
            CommentWriteCall::Delete(7, false),
            CommentWriteCall::Trash(7),
            CommentWriteCall::Untrash(7),
            CommentWriteCall::Spam(7),
            CommentWriteCall::Unspam(7),
            CommentWriteCall::SetStatus(7, SetStatus::Approve),
            CommentWriteCall::SetStatus(7, SetStatus::Hold),
        ]
    );
}

/// Every hook a comment route declares, by route.
fn declared(name: &str) -> Vec<String> {
    let world = Rc::new(World::default());
    let pages = MemoryPageRegistry::new();
    let routes = MemoryRouteRegistry::new();
    comments_registrar(world.factory())(&pages, &routes);
    routes
        .routes()
        .into_iter()
        .find(|r| r.name == RouteName::new(name).unwrap())
        .unwrap()
        .hooks
}

#[test]
fn status_declares_its_hooks_in_firing_order() {
    let hooks = declared(COMMENTS_STATUS);
    let first = [
        "wp_admin_comment_answer_builders",
        "current_screen",
        "the_title",
        "comment_row_actions",
        "comment_author_link_rel",
        "get_avatar_comment_types",
        "get_avatar",
        "get_comment_author_link",
        "comment_excerpt",
        "wp_count_comments",
        "comment_status_links",
        "views_dashboard",
    ];
    assert_eq!(&hooks[..first.len()], first);
    // Then what only the Comments list's builder adds.
    assert_eq!(
        &hooks[first.len()..],
        [
            "comments_list_table_query_args",
            "comment_email",
            "comment_edit_pre",
            "views_edit-comments",
        ]
    );
    // Each once.
    let mut unique = hooks.clone();
    unique.sort();
    unique.dedup();
    assert_eq!(unique.len(), hooks.len());
}

#[test]
fn routes_share_the_answer_hooks() {
    let status = declared(COMMENTS_STATUS);
    assert_eq!(declared(COMMENTS_REPLY), status);
    let mut item = status.clone();
    item.push("comment_edit_redirect".to_owned());
    assert_eq!(declared(COMMENTS_ITEM), item);
    assert!(declared(COMMENTS_LIST).contains(&"views_edit-comments".to_owned()));
}
