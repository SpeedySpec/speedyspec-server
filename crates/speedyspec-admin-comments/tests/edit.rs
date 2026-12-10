//! `POST|PUT|PATCH comments/{id}`: `update_item()`, over `wp_admin_edit_comment()` (`wp_admin_prepare_comment_edit()`,
//! then `wp_update_comment()`), as Quick Edit and the Edit Comment page save.

mod support;

use std::rc::Rc;

use speedyspec_admin_comments::edit::prepare_comment_edit;
use speedyspec_admin_comments::{COMMENTS_ITEM, comments_operations};
use speedyspec_admin_contracts::{AdminCall, AdminError, AdminReply, PlainRouteHandler};
use speedyspec_operation_contracts::Value;
use speedyspec_php_serialize::semantics::get;
use speedyspec_php_serialize::{PhpKey, PhpValue};
use speedyspec_rest_contracts::RestMethod;
use speedyspec_wp_comments_contracts::{Comment, CommentWriteError};
use speedyspec_wp_hooks_contracts::HookValue;
use speedyspec_wp_posts_contracts::{Post, PostId, PostStatusName};
use support::fakes::{CommentWriteCall, World, call, comment, s};

/// Comments bound, with comment 7 on post 3 (published), approved, stored at `2026-12-01 10:20:30`; the user may edit
/// comments.
fn world() -> Rc<World> {
    let world = World::default();
    world.bind(&["comments"]);
    world.comments.insert(comment(7, 3, "1"));
    world.posts.insert(Post {
        id: PostId(3),
        ..Post::default()
    });
    world.identity.allow(&["edit_comment"]);
    Rc::new(world)
}

fn option(world: &World, name: &str, value: HookValue) {
    world
        .options
        .values
        .borrow_mut()
        .insert(name.to_owned(), value);
}

/// Threading on, `depth` levels deep at most.
fn threaded(world: &World, depth: i64) {
    option(world, "thread_comments", HookValue::Str("1".to_owned()));
    option(
        world,
        "thread_comments_depth",
        HookValue::Str(depth.to_string()),
    );
}

fn reply_to(id: u64, parent: u64, approved: &str) -> Comment {
    Comment {
        parent,
        ..comment(id, 3, approved)
    }
}

/// The four required fields, then `extra`.
fn fields(extra: Vec<(&str, Value)>) -> Vec<(&str, Value)> {
    let mut body = vec![
        ("author", s("Ann")),
        ("email", s("ann@example.test")),
        ("url", s("https://ann.test")),
        ("content", s("Edited")),
    ];
    body.extend(extra);
    body
}

fn edit_call(method: RestMethod, body: Vec<(&str, Value)>) -> AdminCall {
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

fn edit(world: &Rc<World>, body: Vec<(&str, Value)>) -> Result<AdminReply, AdminError> {
    route(world).handle(&edit_call(RestMethod::Post, body))
}

fn writes(world: &World) -> Vec<CommentWriteCall> {
    world.comment_writes.calls.borrow().clone()
}

/// What `wp_update_comment()` was given.
fn updated(world: &World) -> Vec<(PhpKey, PhpValue)> {
    match writes(world).as_slice() {
        [CommentWriteCall::Update(PhpValue::Array(items))] => items.clone(),
        other => panic!("not one update: {other:?}"),
    }
}

fn text(items: &[(PhpKey, PhpValue)], name: &str) -> Option<String> {
    match get(items, name) {
        Some(PhpValue::Str(bytes)) => Some(String::from_utf8(bytes.clone()).unwrap()),
        Some(other) => panic!("{name} is not a string: {other:?}"),
        None => None,
    }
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
fn edit_missing_fields_400() {
    let world = world();
    let answer = edit(&world, vec![("email", s("ann@example.test"))]).unwrap();
    assert_eq!(answer.status, 400);
    assert_eq!(
        answer.body.get("code"),
        Some(&s("rest_missing_callback_param"))
    );
    assert_eq!(
        answer.body.get("message"),
        Some(&s("Missing parameter(s): author, url, content"))
    );
    assert!(writes(&world).is_empty());
    assert!(world.identity.checked().is_empty());
}

#[test]
fn edit_invalid_status_and_parent_400() {
    let world = world();
    let answer = edit(&world, fields(vec![("status", s("trash"))])).unwrap();
    assert_eq!(answer.status, 400);
    assert_eq!(answer.body.get("code"), Some(&s("rest_invalid_param")));
    let answer = edit(&world, fields(vec![("parent", Value::Int(-1))])).unwrap();
    assert_eq!(answer.body.get("code"), Some(&s("rest_invalid_param")));
    assert!(writes(&world).is_empty());
}

/// The `date` object's properties are checked as `rest_validate_object_value_from_schema()` checks them.
#[test]
fn edit_date_properties_validated() {
    let cases: [(Value, &str, &str); 4] = [
        (
            Value::map([("aa", s("2026")), ("yy", s("1"))]),
            "rest_additional_properties_forbidden",
            "yy is not a valid property of Object.",
        ),
        (
            Value::map([("hidden", Value::map([("ss", s("30"))]))]),
            "rest_additional_properties_forbidden",
            "ss is not a valid property of Object.",
        ),
        (
            Value::map([("hh", Value::Bool(true))]),
            "rest_invalid_type",
            "date[hh] is not of type string,integer.",
        ),
        (
            Value::map([("hidden", s("x"))]),
            "rest_invalid_type",
            "date[hidden] is not of type object.",
        ),
    ];
    for (date, code, message) in cases {
        let world = world();
        let answer = edit(&world, fields(vec![("date", date.clone())])).unwrap();
        assert_eq!(answer.status, 400, "{date:?}");
        assert_eq!(
            answer.body.get("code"),
            Some(&s("rest_invalid_param")),
            "{date:?}"
        );
        let data = answer.body.get("data").unwrap();
        assert_eq!(
            data.get("params").and_then(|p| p.get("date")),
            Some(&s(message)),
            "{date:?}"
        );
        assert_eq!(
            data.get("details")
                .and_then(|d| d.get("date"))
                .and_then(|d| d.get("code")),
            Some(&s(code)),
            "{date:?}"
        );
        assert!(writes(&world).is_empty(), "{date:?}");
    }
}

#[test]
fn edit_needs_edit_comment_then_unbound_501() {
    let world = world();
    world.identity.allowed.borrow_mut().clear();
    let error = edit(&world, fields(vec![])).unwrap_err();
    assert_eq!(
        handler(error),
        parts(
            "rest_cannot_edit",
            403,
            "Sorry, you are not allowed to edit this comment."
        )
    );
    let world = Rc::new(World::default());
    world.identity.allow(&["edit_comment"]);
    assert_eq!(
        edit(&world, fields(vec![])),
        Err(AdminError::Unavailable {
            area: "comments".into()
        })
    );
}

#[test]
fn edit_trashed_post_400_on_comment_screens() {
    for screen in ["comment", "comment-moderate"] {
        let world = world();
        world.posts.insert(Post {
            id: PostId(3),
            status: PostStatusName::new("trash"),
            ..Post::default()
        });
        let error = edit(&world, fields(vec![("screen", s(screen))])).unwrap_err();
        assert_eq!(handler(error).0, "rest_comment_post_trashed", "{screen}");
        assert!(writes(&world).is_empty(), "{screen}");
    }
}

#[test]
fn edit_empty_content_400_except_comment_screen() {
    for screen in [None, Some("dashboard"), Some("edit-comments")] {
        let world = world();
        let mut body = fields(vec![]);
        body[3].1 = s("");
        if let Some(screen) = screen {
            body.push(("screen", s(screen)));
        }
        let error = edit(&world, body).unwrap_err();
        assert_eq!(
            handler(error),
            parts(
                "rest_comment_content_invalid",
                400,
                "Please type your comment text."
            ),
            "{screen:?}"
        );
        assert!(writes(&world).is_empty(), "{screen:?}");
    }
    // The Edit Comment page saves an empty content.
    let world = world();
    let mut body = fields(vec![("screen", s("comment"))]);
    body[3].1 = s("");
    let answer = edit(&world, body).unwrap();
    assert_eq!(answer.status, 200);
    assert_eq!(
        text(&updated(&world), "comment_content").as_deref(),
        Some("")
    );
}

#[test]
fn edit_maps_the_fields_in_the_controllers_order() {
    let world = world();
    for method in [RestMethod::Post, RestMethod::Put, RestMethod::Patch] {
        world.comment_writes.calls.borrow_mut().clear();
        let answer = route(&world)
            .handle(&edit_call(method, fields(vec![])))
            .unwrap();
        assert_eq!(answer.status, 200, "{method:?}");
        let items = updated(&world);
        let keys: Vec<String> = items
            .iter()
            .map(|(k, _)| speedyspec_php_serialize::semantics::key_to_string(k))
            .collect();
        assert_eq!(
            keys,
            [
                "comment_ID",
                "comment_post_ID",
                "newcomment_author",
                "newcomment_author_email",
                "newcomment_author_url",
                "content",
                "comment_author",
                "comment_author_email",
                "comment_author_url",
                "comment_content",
            ],
            "{method:?}"
        );
        assert_eq!(get(&items, "comment_ID"), Some(&PhpValue::Int(7)));
        assert_eq!(get(&items, "comment_post_ID"), Some(&PhpValue::Int(3)));
        assert_eq!(text(&items, "comment_author").as_deref(), Some("Ann"));
        assert_eq!(
            text(&items, "comment_author_url").as_deref(),
            Some("https://ann.test")
        );
        // No date sent: no date fields, no new date.
        assert_eq!(get(&items, "comment_date"), None);
    }
}

#[test]
fn edit_date_unsent_parts_from_stored() {
    let world = world();
    let date = Value::map([("aa", s("2025")), ("mm", Value::Int(11))]);
    edit(&world, fields(vec![("date", date)])).unwrap();
    let items = updated(&world);
    for (part, value) in [
        ("aa", "2025"),
        ("hidden_aa", "2026"),
        ("mm", "11"),
        ("hidden_mm", "12"),
        ("jj", "01"),
        ("hidden_jj", "01"),
        ("hh", "10"),
        ("hidden_hh", "10"),
        ("mn", "20"),
        ("hidden_mn", "20"),
        ("ss", "30"),
    ] {
        assert_eq!(text(&items, part).as_deref(), Some(value), "{part}");
    }
    assert_eq!(get(&items, "hidden_ss"), None);
    assert_eq!(text(&items, "edit_date").as_deref(), Some("1"));
    assert_eq!(
        text(&items, "comment_date").as_deref(),
        Some("2025-11-01 10:20:30")
    );
}

#[test]
fn edit_date_hidden_as_loaded_keeps_the_date() {
    // The parts equal the date the page loaded (`hidden`), which differs from the stored one: no new date.
    let world = world();
    let date = Value::map([
        ("aa", s("2024")),
        ("hidden", Value::map([("aa", s("2024"))])),
    ]);
    edit(&world, fields(vec![("date", date)])).unwrap();
    let items = updated(&world);
    assert_eq!(text(&items, "hidden_aa").as_deref(), Some("2024"));
    assert_eq!(get(&items, "edit_date"), None);
    assert_eq!(get(&items, "comment_date"), None);
}

/// `$hh - 24`: an integer, so the hour has no leading zero (`wp_update_comment()` stores the date as given).
#[test]
fn edit_date_hour_24_wraps() {
    let world = world();
    let date = Value::map([
        ("jj", s("45")),
        ("hh", Value::Int(25)),
        ("mn", s("61")),
        ("ss", s("75")),
    ]);
    edit(&world, fields(vec![("date", date)])).unwrap();
    let items = updated(&world);
    assert_eq!(text(&items, "hh").as_deref(), Some("25"));
    assert_eq!(
        text(&items, "comment_date").as_deref(),
        Some("2026-12-31 1:1:15")
    );
}

#[test]
fn edit_parent_threading_off() {
    let world = world();
    world.comments.insert(comment(5, 3, "1"));
    let error = edit(&world, fields(vec![("parent", Value::Int(5))])).unwrap_err();
    assert_eq!(
        handler(error),
        parts(
            "comment_parent_invalid",
            400,
            "The comment parent cannot be changed because threaded comments are disabled."
        )
    );
    assert!(writes(&world).is_empty());
}

#[test]
fn edit_parent_unchanged_or_zero_is_not_checked() {
    let world = world();
    edit(&world, fields(vec![("parent", Value::Int(0))])).unwrap();
    assert_eq!(
        get(&updated(&world), "comment_parent"),
        Some(&PhpValue::Int(0))
    );
}

#[test]
fn edit_parent_self() {
    let world = world();
    threaded(&world, 5);
    let error = edit(&world, fields(vec![("parent", Value::Int(7))])).unwrap_err();
    assert_eq!(
        handler(error),
        parts(
            "comment_parent_invalid",
            400,
            "A comment cannot be a reply to itself."
        )
    );
}

#[test]
fn edit_parent_invalid() {
    let cases: [(&str, Option<Comment>); 6] = [
        ("missing", None),
        (
            "another post",
            Some(Comment {
                post_id: 4,
                ..comment(5, 3, "1")
            }),
        ),
        (
            "another type",
            Some(Comment {
                comment_type: "pingback".to_owned(),
                ..comment(5, 3, "1")
            }),
        ),
        ("spam", Some(comment(5, 3, "spam"))),
        ("trash", Some(comment(5, 3, "trash"))),
        ("approved under pending", Some(comment(5, 3, "0"))),
    ];
    for (case, parent) in cases {
        let world = world();
        threaded(&world, 5);
        if let Some(parent) = parent {
            world.comments.insert(parent);
        }
        let error = edit(&world, fields(vec![("parent", Value::Int(5))])).unwrap_err();
        assert_eq!(
            handler(error),
            parts("comment_parent_invalid", 400, "Invalid parent comment."),
            "{case}"
        );
        assert!(writes(&world).is_empty(), "{case}");
    }
    // A pending comment may move under a pending parent; `status` sent counts over the stored one.
    let world = world();
    threaded(&world, 5);
    world.comments.insert(comment(5, 3, "0"));
    edit(
        &world,
        fields(vec![("parent", Value::Int(5)), ("status", s("0"))]),
    )
    .unwrap();
    let items = updated(&world);
    assert_eq!(get(&items, "comment_parent"), Some(&PhpValue::Int(5)));
    assert_eq!(text(&items, "comment_approved").as_deref(), Some("0"));
}

#[test]
fn edit_parent_own_reply() {
    let world = world();
    threaded(&world, 5);
    world.comments.insert(reply_to(8, 7, "1"));
    world.comments.insert(reply_to(9, 8, "1"));
    let error = edit(&world, fields(vec![("parent", Value::Int(9))])).unwrap_err();
    assert_eq!(
        handler(error),
        parts(
            "comment_parent_invalid",
            400,
            "A comment cannot be a reply to one of its own replies."
        )
    );
}

#[test]
fn edit_parent_depth() {
    // Parent 5 is a top-level comment (depth 1); comment 7 has a reply (height 2): 3 levels.
    let world = world();
    threaded(&world, 2);
    world.comments.insert(comment(5, 3, "1"));
    world.comments.insert(reply_to(9, 7, "1"));
    let error = edit(&world, fields(vec![("parent", Value::Int(5))])).unwrap_err();
    assert_eq!(
        handler(error),
        parts(
            "comment_parent_invalid",
            400,
            "The comment cannot be moved there because it or its replies would exceed the maximum threading depth."
        )
    );
    let queries = world.comments.id_queries.borrow();
    assert_eq!(
        queries.first(),
        Some(&PhpValue::Array(vec![
            (
                PhpKey::Str(b"parent__in".to_vec()),
                PhpValue::Array(vec![(PhpKey::Int(0), PhpValue::Int(7))])
            ),
            (
                PhpKey::Str(b"status".to_vec()),
                PhpValue::Str(b"any".to_vec())
            ),
            (
                PhpKey::Str(b"orderby".to_vec()),
                PhpValue::Str(b"none".to_vec())
            ),
        ]))
    );
    drop(queries);

    // Three levels fit.
    let world = self::world();
    threaded(&world, 3);
    world.comments.insert(comment(5, 3, "1"));
    world.comments.insert(reply_to(9, 7, "1"));
    edit(&world, fields(vec![("parent", Value::Int(5))])).unwrap();
    assert_eq!(
        get(&updated(&world), "comment_parent"),
        Some(&PhpValue::Int(5))
    );
}

#[test]
fn edit_update_refused_status_400_message_unconverted() {
    let world = world();
    *world.comment_writes.refuse.borrow_mut() = Some(CommentWriteError::Refused {
        code: "comment_x".to_owned(),
        message: "<b>x</b>".to_owned(),
        status: None,
        data: PhpValue::Null,
    });
    let error = edit(&world, fields(vec![])).unwrap_err();
    assert_eq!(handler(error), parts("comment_x", 400, "<b>x</b>"));

    *world.comment_writes.refuse.borrow_mut() = Some(CommentWriteError::Refused {
        code: "comment_flood".to_owned(),
        message: "Slow &amp; down".to_owned(),
        status: Some(429),
        data: PhpValue::Array(vec![(PhpKey::Str(b"status".to_vec()), PhpValue::Int(429))]),
    });
    let error = edit(&world, fields(vec![])).unwrap_err();
    assert_eq!(
        handler(error),
        parts("comment_flood", 429, "Slow &amp; down")
    );
}

/// The controller adds `status` 400 only to data without one: such data becomes `additional_data`; data with a
/// `status` is answered whole.
#[test]
fn edit_update_refused_keeps_its_data() {
    let world = world();
    *world.comment_writes.refuse.borrow_mut() = Some(CommentWriteError::Refused {
        code: "comment_x".to_owned(),
        message: "x".to_owned(),
        status: None,
        data: PhpValue::Int(409),
    });
    let answer = edit(&world, fields(vec![])).unwrap();
    assert_eq!(answer.status, 400);
    assert_eq!(
        answer.body,
        Value::map([
            ("code", s("comment_x")),
            ("message", s("x")),
            ("data", Value::map([("status", Value::Int(400))])),
            ("additional_data", Value::List(vec![Value::Int(409)])),
        ])
    );

    let key = |k: &str| PhpKey::Str(k.as_bytes().to_vec());
    *world.comment_writes.refuse.borrow_mut() = Some(CommentWriteError::Refused {
        code: "comment_flood".to_owned(),
        message: "Slow down".to_owned(),
        status: Some(429),
        data: PhpValue::Array(vec![
            (key("status"), PhpValue::Int(429)),
            (key("retry"), PhpValue::Int(5)),
        ]),
    });
    let answer = edit(&world, fields(vec![])).unwrap();
    assert_eq!(answer.status, 429);
    assert_eq!(
        answer.body,
        Value::map([
            ("code", s("comment_flood")),
            ("message", s("Slow down")),
            (
                "data",
                Value::map([("status", Value::Int(429)), ("retry", Value::Int(5))])
            ),
        ])
    );
}

#[test]
fn edit_update_that_cannot_run_is_a_port_failure() {
    let world = world();
    *world.comment_writes.refuse.borrow_mut() = Some(CommentWriteError::Failed(
        speedyspec_wp_comments_contracts::CommentError::Database("down".to_owned()),
    ));
    let error = edit(&world, fields(vec![])).unwrap_err();
    assert_eq!(handler(error).1, 500);
}

#[test]
fn edit_unchanged_answers_changed_false() {
    let world = world();
    world.comment_writes.unchanged.set(true);
    let answer = edit(&world, fields(vec![])).unwrap();
    assert_eq!(answer.status, 200);
    assert_eq!(answer.body.get("changed"), Some(&Value::Bool(false)));

    let world = self::world();
    let answer = edit(&world, fields(vec![])).unwrap();
    assert_eq!(answer.body.get("changed"), Some(&Value::Bool(true)));
    assert_eq!(answer.body.get("id"), Some(&Value::Int(7)));
    assert_eq!(answer.body.get("postId"), Some(&Value::Int(3)));
}

#[test]
fn edit_comment_screen_redirect_anchor() {
    let world = world();
    let answer = edit(&world, fields(vec![("screen", s("comment"))])).unwrap();
    assert_eq!(answer.status, 200);
    assert_eq!(
        answer.body.get("redirect"),
        Some(&s("edit-comments.php?p=3#comment-7"))
    );
    let fired = world.hooks.calls.borrow();
    assert!(
        fired
            .iter()
            .any(|(hook, _)| hook == "comment_edit_redirect")
    );
}

#[test]
fn edit_status_field_maps_to_comment_approved() {
    let world = world();
    edit(&world, fields(vec![("status", s("spam"))])).unwrap();
    let items = updated(&world);
    assert_eq!(text(&items, "comment_status").as_deref(), Some("spam"));
    assert_eq!(text(&items, "comment_approved").as_deref(), Some("spam"));
}

#[test]
fn edit_slashes_once() {
    let world = world();
    let mut body = fields(vec![]);
    body[3].1 = s("a\\b 'q'");
    edit(&world, body).unwrap();
    let items = updated(&world);
    assert_eq!(
        text(&items, "comment_content").as_deref(),
        Some("a\\\\b \\'q\\'")
    );
    assert_eq!(text(&items, "content").as_deref(), Some("a\\\\b \\'q\\'"));
}

#[test]
fn prepare_maps_without_a_parent() {
    let world = world();
    let form = PhpValue::Array(vec![
        (
            PhpKey::Str(b"comment_ID".to_vec()),
            PhpValue::Str(b"7".to_vec()),
        ),
        (
            PhpKey::Str(b"comment_status".to_vec()),
            PhpValue::Str(b"1".to_vec()),
        ),
    ]);
    let prepared = prepare_comment_edit(&world.ports(), form).unwrap();
    let PhpValue::Array(items) = prepared else {
        panic!("not an array");
    };
    assert_eq!(get(&items, "comment_ID"), Some(&PhpValue::Int(7)));
    assert_eq!(text(&items, "comment_approved").as_deref(), Some("1"));
    assert_eq!(world.comments.gets.get(), 0);
}
