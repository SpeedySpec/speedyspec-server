//! `POST comments/{id}/reply`: `create_reply_permissions_check()` (`wp_admin_can_reply_to_comment()`) and
//! `create_reply()`, over `wp_admin_reply_to_comment()`.

mod support;

use std::rc::Rc;

use speedyspec_admin_comments::reply::{can_reply, reply_to_comment};
use speedyspec_admin_comments::{COMMENTS_REPLY, comments_operations};
use speedyspec_admin_contracts::{AdminCall, AdminError, AdminReply, PlainRouteHandler};
use speedyspec_operation_contracts::Value;
use speedyspec_php_serialize::{PhpKey, PhpValue};
use speedyspec_wp_comments_contracts::{CommentWriteError, SetStatus};
use speedyspec_wp_posts_contracts::{Post, PostId, PostStatusName};
use support::fakes::{CommentWriteCall, World, call, comment, s};

/// Comments and users bound, with comment 7 on post 3 (published) whose `comment_approved` is `approved`; user 1 is
/// "Jo"; the user may edit the post and the comment; the reply is comment 9.
fn world(approved: &str) -> Rc<World> {
    let world = World::default();
    world.bind(&["comments", "users"]);
    world.comments.insert(comment(7, 3, approved));
    world.posts.insert(Post {
        id: PostId(3),
        ..Post::default()
    });
    world.users.names.borrow_mut().insert(1, "Jo".to_owned());
    world
        .identity
        .allow(&["edit_post", "edit_comment", "edit_posts"]);
    world.comment_writes.new_id.set(9);
    Rc::new(world)
}

fn post_status(world: &World, status: &str) {
    world.posts.insert(Post {
        id: PostId(3),
        status: PostStatusName::new(status),
        ..Post::default()
    });
}

fn reply_call(content: &str, screen: Option<&str>) -> AdminCall {
    let mut body = vec![("content", s(content))];
    if let Some(screen) = screen {
        body.push(("screen", s(screen)));
    }
    call(Value::map(body), &[], &[("id", s("7"))])
}

fn route(world: &Rc<World>) -> Rc<dyn PlainRouteHandler> {
    comments_operations(world.factory())
        .into_iter()
        .find(|o| o.spec.name.as_str() == COMMENTS_REPLY)
        .unwrap()
        .handler
}

fn reply(world: &Rc<World>, c: &AdminCall) -> Result<AdminReply, AdminError> {
    route(world).handle(c)
}

fn writes(world: &World) -> Vec<CommentWriteCall> {
    world.comment_writes.calls.borrow().clone()
}

fn inserts(world: &World) -> usize {
    writes(world)
        .iter()
        .filter(|w| matches!(w, CommentWriteCall::InsertNew(_)))
        .count()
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
fn reply_approves_pending_parent_201() {
    let world = world("0");
    let answer = reply(&world, &reply_call("Thanks!", None)).unwrap();
    assert_eq!(answer.status, 201);
    let w = writes(&world);
    assert_eq!(w.len(), 2);
    assert_eq!(w[0], CommentWriteCall::SetStatus(7, SetStatus::Approve));
    assert!(matches!(w[1], CommentWriteCall::InsertNew(_)));
    assert_eq!(
        world.comments.comments.borrow().get(&7).unwrap().approved,
        "1"
    );
    // The answer is the reply's, for the parent's post.
    assert_eq!(answer.body.get("id"), Some(&Value::Int(9)));
    assert_eq!(answer.body.get("postId"), Some(&Value::Int(3)));
    assert_eq!(answer.body.get("changed"), Some(&Value::Bool(true)));
    let parent = answer.body.get("parent").unwrap();
    assert_eq!(parent.get("id"), Some(&Value::Int(7)));
    assert_eq!(parent.get("approved"), Some(&Value::Bool(true)));
    // The builder had the reply and the parent.
    let built = world.answers.built.borrow();
    let args = &built[0].2;
    assert_eq!(args.get("action"), Some(&s("reply")));
    assert_eq!(args.get("parentId"), Some(&Value::Int(7)));
}

#[test]
fn reply_parent_approval_that_changes_nothing_is_not_approved() {
    // `wp_set_comment_status()` falsy: the reply still goes in, and `parent.approved` is false.
    let world = world("0");
    world.comment_writes.falsy.set(true);
    let answer = reply(&world, &reply_call("Thanks!", None)).unwrap();
    assert_eq!(answer.status, 201);
    let w = writes(&world);
    assert_eq!(w[0], CommentWriteCall::SetStatus(7, SetStatus::Approve));
    assert_eq!(inserts(&world), 1);
    assert_eq!(
        answer.body.get("parent").unwrap().get("approved"),
        Some(&Value::Bool(false))
    );

    // `reply_to_comment` itself answers the reply and whether the parent was approved.
    let world = self::world("0");
    let p = world.ports();
    let replied = reply_to_comment(&p, Some(1), &comment(7, 3, "0"), "Hi").unwrap();
    assert_eq!(
        (replied.id, replied.post_id, replied.parent_approved),
        (9, 3, true)
    );
}

#[test]
fn reply_pending_parent_without_edit_comment_403_nothing_written() {
    let world = world("0");
    world.identity.allow(&["edit_post", "edit_posts"]);
    let error = reply(&world, &reply_call("Thanks!", None)).unwrap_err();
    assert_eq!(
        handler(error),
        parts(
            "rest_cannot_edit",
            403,
            "Sorry, you are not allowed to edit this comment."
        )
    );
    assert!(writes(&world).is_empty());
    assert_eq!(inserts(&world), 0);
}

#[test]
fn reply_draft_post_400_nothing_written() {
    for status in ["draft", "pending", "trash", ""] {
        let world = world("0");
        post_status(&world, status);
        let error = reply(&world, &reply_call("Thanks!", None)).unwrap_err();
        assert_eq!(
            handler(error),
            parts(
                "rest_comment_draft_post",
                400,
                "You cannot reply to a comment on a draft post."
            ),
            "{status:?}"
        );
        assert!(writes(&world).is_empty(), "{status:?}");
    }
    // Any other status replies.
    let world = world("1");
    post_status(&world, "private");
    assert_eq!(
        reply(&world, &reply_call("Thanks!", None)).unwrap().status,
        201
    );
}

#[test]
fn reply_whitespace_400() {
    let world = world("0");
    let error = reply(&world, &reply_call(" \t\n\r\0\x0B ", None)).unwrap_err();
    assert_eq!(
        handler(error),
        parts(
            "rest_comment_content_invalid",
            400,
            "Please type your comment text."
        )
    );
    assert!(writes(&world).is_empty());
    // PHP's `trim()` keeps what is not its six characters: a no-break space is content.
    let world = self::world("1");
    assert_eq!(
        reply(&world, &reply_call("\u{a0}", None)).unwrap().status,
        201
    );
}

#[test]
fn reply_duplicate_refused_400() {
    for (code, message, status) in [
        (
            "comment_duplicate",
            "Duplicate comment detected; it looks as though you&#8217;ve already said that!",
            Some(409),
        ),
        (
            "comment_flood",
            "You are posting comments too quickly. Slow down.",
            Some(429),
        ),
        ("comment_plugin", "No.", None),
    ] {
        let world = world("1");
        *world.comment_writes.refuse.borrow_mut() = Some(CommentWriteError::Refused {
            code: code.to_owned(),
            message: message.to_owned(),
            status,
            data: PhpValue::Null,
        });
        let error = reply(&world, &reply_call("Thanks!", None)).unwrap_err();
        assert_eq!(handler(error), parts(code, 400, message));
        assert_eq!(inserts(&world), 1);
        assert!(world.answers.built.borrow().is_empty());
    }
    // An insert that cannot run is a port's failure.
    let world = world("1");
    *world.comment_writes.refuse.borrow_mut() = Some(CommentWriteError::Failed(
        speedyspec_wp_comments_contracts::CommentError::Database("down".to_owned()),
    ));
    let error = reply(&world, &reply_call("Thanks!", None)).unwrap_err();
    assert_eq!(
        handler(error),
        parts("ss_admin_error", 500, "The request could not be processed.")
    );
}

/// `$comment_id->add_data( array( 'status' => 400 ) )` over a `WP_Error` that had data: the old data becomes
/// `additional_data`, as `rest_convert_error_to_response()` writes it (the `reply-duplicate` recording).
#[test]
fn reply_duplicate_keeps_its_data_as_additional_data() {
    let world = world("1");
    let message = "Duplicate comment detected; it looks as though you&#8217;ve already said that!";
    *world.comment_writes.refuse.borrow_mut() = Some(CommentWriteError::Refused {
        code: "comment_duplicate".to_owned(),
        message: message.to_owned(),
        status: None,
        data: PhpValue::Int(409),
    });
    let answer = reply(&world, &reply_call("Thanks!", None)).unwrap();
    assert_eq!(answer.status, 400);
    assert_eq!(
        answer.body,
        Value::map([
            ("code", s("comment_duplicate")),
            ("message", s(message)),
            ("data", Value::map([("status", Value::Int(400))])),
            ("additional_data", Value::List(vec![Value::Int(409)])),
        ])
    );
    assert!(world.answers.built.borrow().is_empty());
}

#[test]
fn reply_zero_500() {
    let world = world("1");
    world.comment_writes.new_id.set(0);
    let error = reply(&world, &reply_call("Thanks!", None)).unwrap_err();
    assert_eq!(
        handler(error),
        parts(
            "rest_comment_failed_create",
            500,
            "Creating comment failed."
        )
    );
    // An id `get_comment()` cannot find.
    let world = self::world("1");
    world.comment_writes.detached.set(true);
    let error = reply(&world, &reply_call("Thanks!", None)).unwrap_err();
    assert_eq!(
        handler(error),
        parts(
            "rest_comment_failed_create",
            500,
            "Creating comment failed."
        )
    );
    assert!(world.answers.built.borrow().is_empty());
}

#[test]
fn reply_no_edit_post_403_message() {
    let world = world("0");
    world.identity.allow(&["edit_comment", "edit_posts"]);
    let error = reply(&world, &reply_call("Thanks!", None)).unwrap_err();
    assert_eq!(
        handler(error),
        parts(
            "rest_cannot_reply",
            403,
            "Sorry, you are not allowed to edit this post."
        )
    );
    assert!(writes(&world).is_empty());
    // `edit_post` is asked of the comment's post.
    assert!(
        world
            .identity
            .checks
            .borrow()
            .iter()
            .any(|(cap, args)| cap == "edit_post" && args == &[Value::Int(3)])
    );

    // A post that does not exist: refused before any capability is asked.
    let world = self::world("0");
    world.posts.posts.borrow_mut().clear();
    let error = reply(&world, &reply_call("Thanks!", None)).unwrap_err();
    assert_eq!(handler(error).0, "rest_cannot_reply");
    assert!(!world.identity.checked().contains(&"edit_post".to_owned()));
    assert!(writes(&world).is_empty());

    // `can_reply` itself.
    let world = self::world("0");
    let p = world.ports();
    assert_eq!(can_reply(&p, Some(1), &comment(7, 3, "0")), Ok(true));
    assert_eq!(can_reply(&p, Some(1), &comment(7, 4, "0")), Ok(false));
}

#[test]
fn reply_signed_out_401() {
    let world = world("0");
    let mut c = reply_call("Thanks!", None);
    c.user = None;
    let error = reply(&world, &c).unwrap_err();
    assert_eq!(
        handler(error),
        parts(
            "rest_not_logged_in",
            401,
            "You are not currently logged in."
        )
    );
    assert_eq!(world.comments.gets.get(), 0);
    assert!(writes(&world).is_empty());

    // Signed in as a user that does not exist (`wp_get_current_user()`): 401 before anything is written.
    let world = self::world("0");
    world.users.names.borrow_mut().clear();
    let error = reply(&world, &reply_call("Thanks!", None)).unwrap_err();
    assert_eq!(
        handler(error),
        parts(
            "rest_comment_login_required",
            401,
            "Sorry, you must be logged in to reply to a comment."
        )
    );
    assert!(writes(&world).is_empty());
}

#[test]
fn reply_comments_unbound_501_after_401() {
    // Ruling C2: the reply's 403 needs the comment's post, so with `comments` unbound it is 401, then 501.
    let world = Rc::new(World::default());
    world.identity.allow(&[]);
    let mut c = reply_call("Thanks!", None);
    c.user = None;
    assert_eq!(handler(reply(&world, &c).unwrap_err()).1, 401);
    c.user = Some(1);
    assert_eq!(
        reply(&world, &c),
        Err(AdminError::Unavailable {
            area: "comments".into()
        })
    );
    assert!(world.identity.checks.borrow().is_empty());

    // Posts unbound: 501 `posts` after the comment's 404.
    let mut unbound = World::default();
    unbound.bind(&["comments", "users"]);
    unbound.posts_unbound = true;
    unbound.comments.insert(comment(7, 3, "0"));
    let unbound = Rc::new(unbound);
    assert_eq!(
        reply(&unbound, &reply_call("Thanks!", None)),
        Err(AdminError::Unavailable {
            area: "posts".into()
        })
    );
    let mut missing = reply_call("Thanks!", None);
    missing.path_params.insert("id".to_owned(), s("8"));
    assert_eq!(handler(reply(&unbound, &missing).unwrap_err()).1, 404);

    // Users unbound: 501 `users` after the permission check, before anything is written.
    let world = self::world("0");
    world.unbind("users");
    assert_eq!(
        reply(&world, &reply_call("Thanks!", None)),
        Err(AdminError::Unavailable {
            area: "users".into()
        })
    );
    assert!(writes(&world).is_empty());
    world.identity.allow(&["edit_comment"]);
    assert_eq!(
        handler(reply(&world, &reply_call("Thanks!", None)).unwrap_err()).0,
        "rest_cannot_reply"
    );
}

#[test]
fn reply_answer_parent_object_no_parent_row_key() {
    let world = world("1");
    let answer = reply(&world, &reply_call("Thanks!", None)).unwrap();
    assert_eq!(answer.status, 201);
    let Value::Map(body) = &answer.body else {
        panic!("not a map: {:?}", answer.body);
    };
    assert!(!body.contains_key("parentRow"));
    // `parent` is added last: id, approved, row.
    let (last, parent) = body.last().unwrap();
    assert_eq!(last, "parent");
    let Value::Map(parent) = parent else {
        panic!("parent is not a map");
    };
    assert_eq!(
        parent.keys().map(String::as_str).collect::<Vec<_>>(),
        ["id", "approved", "row"]
    );
    assert_eq!(parent.get("id"), Some(&Value::Int(7)));
    // An approved parent was not approved now.
    assert_eq!(parent.get("approved"), Some(&Value::Bool(false)));
    // Only the insert was written.
    assert_eq!(writes(&world).len(), 1);

    // A plugin's answer without `parentRow`: `row` is null.
    let world = self::world("1");
    world
        .answers
        .plugins
        .borrow_mut()
        .push(("mine".to_owned(), Value::map([("ok", Value::Bool(true))])));
    let answer = reply(&world, &reply_call("Thanks!", Some("mine"))).unwrap();
    assert_eq!(answer.status, 201);
    assert_eq!(
        answer.body,
        Value::map([
            ("ok", Value::Bool(true)),
            (
                "parent",
                Value::map([
                    ("id", Value::Int(7)),
                    ("approved", Value::Bool(false)),
                    ("row", Value::Null),
                ])
            ),
        ])
    );

    // A plugin's answer with `parentRow`: moved under `parent`.
    let world = self::world("1");
    world.answers.plugins.borrow_mut().push((
        "mine".to_owned(),
        Value::map([("parentRow", s("row")), ("ok", Value::Bool(true))]),
    ));
    let answer = reply(&world, &reply_call("Thanks!", Some("mine"))).unwrap();
    assert_eq!(answer.body.get("parentRow"), None);
    assert_eq!(
        answer.body.get("parent").unwrap().get("row"),
        Some(&s("row"))
    );
}

#[test]
fn reply_author_from_current_user() {
    let world = world("1");
    world
        .users
        .names
        .borrow_mut()
        .insert(1, "Jo O'Neil".to_owned());
    reply(&world, &reply_call("  It's \"fine\"\\  ", None)).unwrap();
    let w = writes(&world);
    let CommentWriteCall::InsertNew(data) = &w[0] else {
        panic!("not an insert: {w:?}");
    };
    let str = |v: &str| PhpValue::Str(v.as_bytes().to_vec());
    let key = |k: &str| PhpKey::Str(k.as_bytes().to_vec());
    assert_eq!(
        data,
        &PhpValue::Array(vec![
            (key("comment_post_ID"), PhpValue::Int(3)),
            (key("comment_author"), str("Jo O\\'Neil")),
            (key("comment_author_email"), str("user1@example.test")),
            (key("comment_author_url"), str("")),
            (key("comment_content"), str("It\\'s \\\"fine\\\"\\\\")),
            (key("comment_type"), str("comment")),
            (key("comment_parent"), PhpValue::Int(7)),
            (key("user_id"), PhpValue::Int(1)),
        ])
    );
    // The stored reply is the user's, under the parent.
    let stored = world.comments.comments.borrow().get(&9).cloned().unwrap();
    assert_eq!(stored.author, "Jo O'Neil");
    assert_eq!(stored.content, "It's \"fine\"\\");
    assert_eq!(stored.parent, 7);
    assert_eq!(stored.user_id, 1);
    // The user was looked up by the caller's id.
    assert!(world.users.lookups.get() >= 1);
}
