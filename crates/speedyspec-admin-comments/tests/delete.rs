//! `DELETE comments/{id}`: `delete_item()`, over `wp_admin_delete_comment()` and, on the moderation confirmation page
//! (`comment-moderate`), `wp_admin_run_comment_handler( $comment, 'deletecomment' )`.

mod support;

use std::rc::Rc;

use speedyspec_admin_comments::delete::delete_comment;
use speedyspec_admin_comments::{COMMENTS_ITEM, comments_operations};
use speedyspec_admin_contracts::{AdminCall, AdminError, AdminReply, PlainRouteHandler};
use speedyspec_operation_contracts::Value;
use speedyspec_rest_contracts::RestMethod;
use speedyspec_wp_comments_contracts::CommentWriteError;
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

fn item_call(method: RestMethod, body: Vec<(&str, Value)>) -> AdminCall {
    let mut c = call(Value::map(body), &[], &[("id", s("7"))]);
    c.method = method;
    c
}

fn route(world: &Rc<World>) -> Rc<dyn PlainRouteHandler> {
    comments_operations(world.factory())
        .into_iter()
        .find(|o| o.spec.name.as_str() == COMMENTS_ITEM)
        .unwrap()
        .handler
}

fn delete(world: &Rc<World>, screen: Option<&str>) -> Result<AdminReply, AdminError> {
    let body = screen
        .map(|screen| vec![("screen", s(screen))])
        .unwrap_or_default();
    route(world).handle(&item_call(RestMethod::Delete, body))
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
fn delete_never_forces() {
    let world = world("1");
    let answer = delete(&world, None).unwrap();
    assert_eq!(answer.status, 200);
    assert_eq!(writes(&world), [CommentWriteCall::Delete(7, false)]);
}

#[test]
fn delete_trashes_answers_trash_no_undo() {
    let world = world("1");
    let answer = delete(&world, None).unwrap();
    assert_eq!(answer.status, 200);
    assert_eq!(answer.body.get("id"), Some(&Value::Int(7)));
    assert_eq!(answer.body.get("postId"), Some(&Value::Int(3)));
    assert_eq!(answer.body.get("status"), Some(&s("trash")));
    assert_eq!(answer.body.get("changed"), Some(&Value::Bool(true)));
    assert_eq!(answer.body.get("undo"), Some(&Value::Null));
}

#[test]
fn delete_gone_answers_deleted_post_id_zero() {
    for approved in ["trash", "spam"] {
        let world = world(approved);
        let answer = delete(&world, Some("dashboard")).unwrap();
        assert_eq!(answer.status, 200, "{approved}");
        assert_eq!(writes(&world), [CommentWriteCall::Delete(7, false)]);
        assert!(world.comments.comments.borrow().is_empty(), "{approved}");
        assert_eq!(answer.body.get("status"), Some(&s("deleted")), "{approved}");
        assert_eq!(
            answer.body.get("postId"),
            Some(&Value::Int(0)),
            "{approved}"
        );
        assert_eq!(answer.body.get("row"), Some(&Value::Null), "{approved}");
        assert_eq!(answer.body.get("undo"), Some(&Value::Null), "{approved}");
    }
}

#[test]
fn delete_falsy_500() {
    let world = world("1");
    world.comment_writes.falsy.set(true);
    let error = delete(&world, None).unwrap_err();
    assert_eq!(
        handler(error),
        parts("rest_cannot_delete", 500, "The comment cannot be deleted.")
    );
    assert_eq!(writes(&world), [CommentWriteCall::Delete(7, false)]);
    assert!(world.answers.built.borrow().is_empty());
}

#[test]
fn delete_that_cannot_run_is_a_port_failure() {
    let world = world("1");
    *world.comment_writes.refuse.borrow_mut() = Some(CommentWriteError::Failed(
        speedyspec_wp_comments_contracts::CommentError::Database("down".to_owned()),
    ));
    let error = delete(&world, None).unwrap_err();
    assert_eq!(
        handler(error),
        parts("ss_admin_error", 500, "The request could not be processed.")
    );
}

#[test]
fn delete_comment_answers_the_write() {
    let world = world("1");
    let p = world.ports();
    assert_eq!(
        delete_comment(&p, world.comment_writes.as_ref(), 7),
        Ok(true)
    );
    world.comment_writes.falsy.set(true);
    assert_eq!(
        handler(delete_comment(&p, world.comment_writes.as_ref(), 7).unwrap_err()),
        parts("rest_cannot_delete", 500, "The comment cannot be deleted.")
    );
}

#[test]
fn delete_comment_moderate_ignores_result() {
    let world = world("1");
    world.comment_writes.falsy.set(true);
    let answer = delete(&world, Some("comment-moderate")).unwrap();
    assert_eq!(answer.status, 200);
    assert_eq!(writes(&world), [CommentWriteCall::Delete(7, false)]);
    // `changed` is `true` whatever the handler did.
    assert_eq!(answer.body.get("changed"), Some(&Value::Bool(true)));
    assert_eq!(answer.body.get("postId"), Some(&Value::Int(3)));
    assert!(answer.body.get("location").is_some());
}

#[test]
fn delete_comment_moderate_needs_edit_comment() {
    let world = world("1");
    world.identity.allow(&["moderate_comments", "edit_posts"]);
    let error = delete(&world, Some("comment-moderate")).unwrap_err();
    assert_eq!(handler(error).1, 403);
    assert!(writes(&world).is_empty());
}

#[test]
fn delete_needs_edit_comment_moderate_comments_is_not_enough() {
    // `wp_admin_can_moderate_comment()`: `moderate_comments` covers only approve and unapprove.
    let world = world("1");
    world.identity.allow(&["moderate_comments", "edit_posts"]);
    let error = delete(&world, None).unwrap_err();
    assert_eq!(
        handler(error),
        parts(
            "rest_cannot_edit",
            403,
            "Sorry, you are not allowed to moderate or edit this comment."
        )
    );
    assert!(writes(&world).is_empty());
}

#[test]
fn delete_trashed_post_400_on_comment_screens() {
    for screen in ["comment", "comment-moderate"] {
        let world = world("1");
        trash_post(&world);
        let error = delete(&world, Some(screen)).unwrap_err();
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
fn delete_trashed_post_writes_on_dashboard() {
    for screen in [None, Some("dashboard"), Some("edit-comments")] {
        let world = world("1");
        trash_post(&world);
        let answer = delete(&world, screen).unwrap();
        assert_eq!(answer.status, 200, "{screen:?}");
        assert_eq!(
            writes(&world),
            [CommentWriteCall::Delete(7, false)],
            "{screen:?}"
        );
    }
}

#[test]
fn delete_unbound_501() {
    let world = Rc::new(World::default());
    let error = delete(&world, None).unwrap_err();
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
        delete(&world, None),
        Err(AdminError::Unavailable {
            area: "comments".into()
        })
    );
    assert!(writes(&world).is_empty());
    assert_eq!(world.comments.gets.get(), 0);
}

#[test]
fn delete_signed_out_401() {
    let world = world("1");
    let mut c = item_call(RestMethod::Delete, Vec::new());
    c.user = None;
    let error = route(&world).handle(&c).unwrap_err();
    assert_eq!(handler(error).1, 401);
    assert!(writes(&world).is_empty());
}

#[test]
fn delete_unknown_comment_404() {
    let world = world("1");
    let mut c = call(
        Value::map(Vec::<(&str, Value)>::new()),
        &[],
        &[("id", s("99"))],
    );
    c.method = RestMethod::Delete;
    let error = route(&world).handle(&c).unwrap_err();
    assert_eq!(
        handler(error),
        parts("rest_comment_invalid_id", 404, "Invalid comment ID.")
    );
}

#[test]
fn delete_unknown_screen_400_before_401() {
    let world = world("1");
    let mut c = item_call(RestMethod::Delete, vec![("screen", s("nope"))]);
    c.user = None;
    let answer = route(&world).handle(&c).unwrap();
    assert_eq!(answer.status, 400);
    assert_eq!(answer.body.get("code"), Some(&s("rest_invalid_param")));
    assert!(writes(&world).is_empty());
}

#[test]
fn delete_answers_through_the_screens_builder() {
    let world = world("1");
    delete(&world, Some("edit-comments")).unwrap();
    let built = world.answers.built.borrow();
    assert_eq!(built.len(), 1);
    let (screen, _, args) = &built[0];
    assert_eq!(screen, "edit-comments");
    assert_eq!(
        args,
        &Value::map([
            ("id", Value::Int(7)),
            ("postId", Value::Int(3)),
            ("changed", Value::Bool(true)),
            ("action", s("delete")),
            ("list", Value::List(Vec::new())),
            ("parentId", Value::Int(0)),
            ("referer", s("")),
        ])
    );
}

#[test]
fn delete_then_untrash_restores_approved() {
    // `wp_delete_comment()` trashes an approved comment; `wp_untrash_comment()` restores `_wp_trash_meta_status`.
    let world = world("1");
    let answer = delete(&world, None).unwrap();
    assert_eq!(answer.body.get("status"), Some(&s("trash")));
    let status = comments_operations(world.factory())
        .into_iter()
        .find(|o| o.spec.name.as_str() == speedyspec_admin_comments::COMMENTS_STATUS)
        .unwrap()
        .handler;
    let answer = status
        .handle(&call(
            Value::map([("status", s("untrash"))]),
            &[],
            &[("id", s("7"))],
        ))
        .unwrap();
    assert_eq!(answer.body.get("status"), Some(&s("approved")));
}

#[test]
fn edit_methods_go_to_the_edit_branch() {
    // POST, PUT and PATCH take the edit arguments (`author`, `email`, `url`, `content` required), DELETE does not.
    let world = world("1");
    for method in [RestMethod::Post, RestMethod::Put, RestMethod::Patch] {
        let answer = route(&world)
            .handle(&item_call(method, Vec::new()))
            .unwrap();
        assert_eq!(answer.status, 400, "{method:?}");
        assert_eq!(
            answer.body.get("code"),
            Some(&s("rest_missing_callback_param")),
            "{method:?}"
        );
    }
    assert!(writes(&world).is_empty());
}
