//! The four core comment answer builders (`dashboard`, `edit-comments`, `comment`, `comment-moderate`) and the
//! classic `*comment` handlers' redirect, as the reference builds them.

mod support;

use speedyspec_admin_comments::answer::{AnswerArgs, answer};
use speedyspec_admin_comments::builders::{
    edit_answer, list_answer, listed_row, moderate_answer, moderation_answer,
};
use speedyspec_admin_comments::redirect::{CommentRef, action_redirect};
use speedyspec_operation_contracts::Value;
use speedyspec_wp_comments_contracts::CommentCounts;
use speedyspec_wp_hooks_contracts::HookValue;
use speedyspec_wp_list_tables_contracts::{ListPart, ListTable};
use support::fakes::{World, call, comment, s};

fn args(id: u64, action: &str) -> AnswerArgs {
    AnswerArgs {
        id,
        post_id: 3,
        changed: true,
        action: action.to_owned(),
        list: Value::List(Vec::new()),
        parent_id: 0,
        referer: String::new(),
    }
}

/// A world with `comments` bound, comment 5 on post 3 with `approved`, two comments awaiting moderation.
fn world(approved: &str) -> World {
    let world = World::default();
    world.bind(&["comments"]);
    world.comments.insert(comment(5, 3, approved));
    *world.comments.counts.borrow_mut() = CommentCounts {
        approved: 4,
        moderated: 2,
        all: 6,
        ..CommentCounts::default()
    };
    world
}

fn keys(answer: &Value) -> Vec<String> {
    match answer {
        Value::Map(map) => map.keys().cloned().collect(),
        other => panic!("not a map: {other:?}"),
    }
}

fn get<'a>(answer: &'a Value, key: &str) -> &'a Value {
    match answer {
        Value::Map(map) => map
            .get(key)
            .unwrap_or_else(|| panic!("no {key} in {answer:?}")),
        other => panic!("not a map: {other:?}"),
    }
}

#[test]
fn dashboard_answer_shape() {
    let world = world("1");
    world.identity.allow(&["edit_posts", "read_post"]);
    let got = moderation_answer(&world.ports(), Some(1), &args(5, "approve")).unwrap();
    assert_eq!(
        keys(&got),
        [
            "id",
            "postId",
            "status",
            "changed",
            "row",
            "undo",
            "views",
            "viewsHtml",
            "glance",
            "pending",
            "menuCounts"
        ]
    );
    assert_eq!(get(&got, "id"), &Value::Int(5));
    assert_eq!(get(&got, "postId"), &Value::Int(3));
    assert_eq!(get(&got, "status"), &s("approved"));
    assert_eq!(get(&got, "changed"), &Value::Bool(true));
    assert_eq!(get(&got, "row").get("id").cloned(), Some(Value::Int(5)));
    assert_eq!(get(&got, "undo"), &Value::Null);
    assert!(matches!(get(&got, "views"), Value::List(v) if !v.is_empty()));
    assert_eq!(get(&got, "pending"), &Value::Int(2));
    assert_eq!(
        get(&got, "menuCounts"),
        &Value::map([("edit-comments.php", Value::Int(2))])
    );
}

#[test]
fn dashboard_answer_for_a_deleted_comment() {
    let world = world("1");
    world.identity.allow(&["edit_posts"]);
    let got = moderation_answer(&world.ports(), Some(1), &args(9, "delete")).unwrap();
    assert_eq!(get(&got, "postId"), &Value::Int(0));
    assert_eq!(get(&got, "status"), &s("deleted"));
    assert_eq!(get(&got, "row"), &Value::Null);
}

#[test]
fn dashboard_answer_without_edit_posts_has_no_views() {
    let world = world("1");
    let got = moderation_answer(&world.ports(), Some(1), &args(5, "approve")).unwrap();
    assert_eq!(get(&got, "views"), &Value::List(Vec::new()));
    assert_eq!(get(&got, "viewsHtml"), &Value::Null);
}

#[test]
fn dashboard_answer_names_the_unbound_areas_it_needed() {
    let world = world("1");
    world.identity.allow(&["edit_posts", "read_post"]);
    world
        .options
        .values
        .borrow_mut()
        .insert("show_avatars".to_owned(), HookValue::Str("1".into()));
    world.helpers.hook(&["views_dashboard"]);
    let got = moderation_answer(&world.ports(), Some(1), &args(5, "approve")).unwrap();
    assert_eq!(
        get(&got, "unavailable"),
        &Value::List(vec![s("avatars"), s("list-tables")])
    );
    assert_eq!(get(&got, "viewsHtml"), &Value::Null);
}

#[test]
fn dashboard_answer_enters_dashboard_screen() {
    let world = world("1");
    world.identity.allow(&["edit_posts", "read_post"]);
    moderation_answer(&world.ports(), Some(1), &args(5, "approve")).unwrap();
    let fired = world.fired();
    assert_eq!(
        fired
            .iter()
            .filter(|h| h.as_str() == "enter_screen:dashboard")
            .count(),
        1
    );
    // The row is built inside the screen.
    let enter = fired
        .iter()
        .position(|h| h == "enter_screen:dashboard")
        .unwrap();
    let exit = fired
        .iter()
        .position(|h| h == "exit_screen:dashboard")
        .unwrap();
    let row = fired.iter().position(|h| h == "global_comment:5").unwrap();
    assert!(enter < row && row < exit);
}

#[test]
fn dashboard_undo_only_when_action_is_status() {
    let world = world("trash");
    let got = moderation_answer(&world.ports(), Some(1), &args(5, "trash")).unwrap();
    assert_eq!(
        get(&got, "undo"),
        &Value::map([
            ("kind", s("trash")),
            ("message", s("Comment by %s moved to the Trash.")),
            ("author", s("Ann & Co")),
            (
                "request",
                Value::map([
                    ("method", s("POST")),
                    ("route", s("ss-admin-api/v1/comments/5/status")),
                    ("body", Value::map([("status", s("untrash"))])),
                ])
            ),
        ])
    );

    let mut unchanged = args(5, "trash");
    unchanged.changed = false;
    let got = moderation_answer(&world.ports(), Some(1), &unchanged).unwrap();
    assert_eq!(get(&got, "undo"), &Value::Null);

    // Spam asked, but the comment is in the Trash: no undo.
    let got = moderation_answer(&world.ports(), Some(1), &args(5, "spam")).unwrap();
    assert_eq!(get(&got, "undo"), &Value::Null);

    let world = world_spam();
    let got = moderation_answer(&world.ports(), Some(1), &args(5, "spam")).unwrap();
    assert_eq!(
        get(&got, "undo").get("message").cloned(),
        Some(s("Comment by %s marked as spam."))
    );
}

fn world_spam() -> World {
    world("spam")
}

#[test]
fn dashboard_parent_row_only_with_parent_id() {
    let world = world("1");
    world.identity.allow(&["edit_posts", "read_post"]);
    world.comments.insert(comment(4, 3, "1"));
    let got = moderation_answer(&world.ports(), Some(1), &args(5, "reply")).unwrap();
    assert!(!keys(&got).contains(&"parentRow".to_owned()));

    let mut reply = args(5, "reply");
    reply.parent_id = 4;
    let got = moderation_answer(&world.ports(), Some(1), &reply).unwrap();
    assert_eq!(keys(&got).last().map(String::as_str), Some("parentRow"));
    assert_eq!(
        get(&got, "parentRow").get("id").cloned(),
        Some(Value::Int(4))
    );
}

#[test]
fn listed_row_pending_needs_edit_posts() {
    let world = world("0");
    world.identity.allow(&["read_post"]);
    let c = comment(5, 3, "0");
    assert_eq!(listed_row(&world.ports(), Some(1), &c).unwrap(), None);
    world.identity.allow(&["read_post", "edit_posts"]);
    assert!(listed_row(&world.ports(), Some(1), &c).unwrap().is_some());
    // A comment the user cannot see is not listed.
    world.identity.allow(&["edit_posts"]);
    assert_eq!(listed_row(&world.ports(), Some(1), &c).unwrap(), None);
    // Spam is never listed.
    world.comments.insert(comment(6, 3, "spam"));
    world.identity.allow(&["read_post", "edit_posts"]);
    assert_eq!(
        listed_row(&world.ports(), Some(1), &comment(6, 3, "spam")).unwrap(),
        None
    );
}

#[test]
fn list_answer_without_edit_posts_five_keys() {
    let world = world("trash");
    let got = list_answer(&world.ports(), Some(1), &args(5, "trash")).unwrap();
    assert_eq!(keys(&got), ["id", "postId", "status", "changed", "undo"]);
    assert_eq!(
        get(&got, "undo").get("author").cloned(),
        Some(s("Ann & Co"))
    );
    assert!(world.list_tables.requests.borrow().is_empty());
}

#[test]
fn list_answer_list_tables_unbound_base_plus_unavailable() {
    let world = world("trash");
    world.identity.allow(&["edit_posts"]);
    let got = list_answer(&world.ports(), Some(1), &args(5, "trash")).unwrap();
    assert_eq!(
        keys(&got),
        [
            "id",
            "postId",
            "status",
            "changed",
            "row",
            "undo",
            "views",
            "viewsHtml",
            "pagination",
            "bubble",
            "title",
            "menuCounts",
            "extra",
            "unavailable"
        ]
    );
    assert_eq!(get(&got, "status"), &s("trash"));
    assert_eq!(get(&got, "row"), &Value::Null);
    assert_eq!(get(&got, "views"), &Value::List(Vec::new()));
    assert_eq!(get(&got, "pagination"), &Value::Null);
    assert_eq!(get(&got, "extra"), &Value::List(Vec::new()));
    assert_eq!(get(&got, "title"), &s("Comments (2)"));
    assert_eq!(get(&got, "undo").get("kind").cloned(), Some(s("trash")));
    assert_eq!(
        get(&got, "menuCounts"),
        &Value::map([("edit-comments.php", Value::Int(2))])
    );
    assert_eq!(
        get(&got, "unavailable"),
        &Value::List(vec![s("list-tables")])
    );
}

#[test]
fn list_answer_parts_from_the_table() {
    let world = world("1");
    world.identity.allow(&["edit_posts"]);
    world.bind(&["list-tables"]);
    let row = Value::map([("id", Value::Int(5))]);
    world.list_tables.parts.borrow_mut().extend([
        ("rows".to_owned(), Value::map([("5", row.clone())])),
        ("views".to_owned(), Value::List(vec![s("all")])),
        (
            "pagination".to_owned(),
            Value::map([("total", Value::Int(1))]),
        ),
        ("extra".to_owned(), Value::List(vec![s("x")])),
        (
            "bubble".to_owned(),
            Value::map([("pending", Value::Int(0))]),
        ),
        ("title".to_owned(), s("Comments (9) from the table")),
        ("author".to_owned(), s("Ann from the table")),
    ]);
    let mut a = args(5, "approve");
    a.list = Value::map([
        ("comment_status", s("approved")),
        ("approved", s("1")),
        ("paged", s("2")),
    ]);
    let got = list_answer(&world.ports(), Some(1), &a).unwrap();
    assert_eq!(get(&got, "row"), &row);
    assert_eq!(get(&got, "views"), &Value::List(vec![s("all")]));
    assert_eq!(
        get(&got, "bubble").get("pending").cloned(),
        Some(Value::Int(0))
    );
    assert_eq!(get(&got, "extra"), &Value::List(vec![s("x")]));
    // Built by the table, in its screen.
    assert_eq!(get(&got, "title"), &s("Comments (9) from the table"));
    assert!(!keys(&got).contains(&"unavailable".to_owned()));
    assert!(!keys(&got).contains(&"replyRow".to_owned()));
    // The comment's author link is not read in Rust: the table built it.
    assert!(
        !world
            .helpers
            .applied
            .borrow()
            .iter()
            .any(|(hook, _)| hook == "comment_author_link_rel")
    );

    let requests = world.list_tables.requests.borrow();
    let request = &requests[0];
    assert_eq!(request.table, ListTable::Comments);
    assert_eq!(request.screen_id, "edit-comments");
    // The message arguments are not the list's.
    assert_eq!(
        request.query,
        [
            ("comment_status".to_owned(), "approved".to_owned()),
            ("paged".to_owned(), "2".to_owned())
        ]
    );
    assert_eq!(
        request.parts,
        [
            ListPart::Rows { ids: vec![5] },
            ListPart::Views,
            ListPart::Pagination {
                path: "edit-comments.php?comment_status=approved&paged=2".to_owned()
            },
            ListPart::Extra("extra".to_owned()),
            ListPart::Extra("title".to_owned()),
            ListPart::Extra("author".to_owned()),
            ListPart::Extra("bubble".to_owned()),
        ]
    );
}

#[test]
fn list_answer_author_and_title_from_the_table() {
    let world = world("trash");
    world.identity.allow(&["edit_posts"]);
    world.bind(&["list-tables"]);
    world.list_tables.parts.borrow_mut().extend([
        ("title".to_owned(), s("Comments (2)")),
        ("author".to_owned(), s("Ann in the screen")),
    ]);
    let got = list_answer(&world.ports(), Some(1), &args(5, "trash")).unwrap();
    assert_eq!(get(&got, "title"), &s("Comments (2)"));
    assert_eq!(
        get(&got, "undo").get("author").cloned(),
        Some(s("Ann in the screen"))
    );
}

#[test]
fn list_answer_missing_author_and_title_parts_are_the_reference_defaults() {
    let world = world("trash");
    world.identity.allow(&["edit_posts"]);
    world.bind(&["list-tables"]);
    let got = list_answer(&world.ports(), Some(1), &args(5, "trash")).unwrap();
    assert_eq!(get(&got, "title"), &s(""));
    assert_eq!(get(&got, "undo").get("author").cloned(), Some(s("")));
    assert!(!keys(&got).contains(&"unavailable".to_owned()));
}

#[test]
fn list_answer_deleted_comment_asks_no_author() {
    let world = world("1");
    world.identity.allow(&["edit_posts"]);
    world.bind(&["list-tables"]);
    list_answer(&world.ports(), Some(1), &args(9, "delete")).unwrap();
    let requests = world.list_tables.requests.borrow();
    assert!(
        requests[0]
            .parts
            .contains(&ListPart::Extra("title".to_owned()))
    );
    assert!(
        !requests[0]
            .parts
            .contains(&ListPart::Extra("author".to_owned()))
    );
}

#[test]
fn a_comment_without_a_status_answers_as_each_reference_builder() {
    // `wp_get_comment_status()` is false for an unknown `comment_approved`.
    let world = world("weird");
    world.identity.allow(&["edit_posts"]);
    let got = edit_answer(&world.ports(), &args(5, "approve")).unwrap();
    assert_eq!(get(&got, "status"), &s(""));
    let got = moderate_answer(&world.ports(), &args(5, "approve")).unwrap();
    assert_eq!(get(&got, "status"), &s(""));
    let got = list_answer(&world.ports(), Some(1), &args(5, "approve")).unwrap();
    assert_eq!(get(&got, "status"), &s("deleted"));
    let got = moderation_answer(&world.ports(), Some(1), &args(5, "approve")).unwrap();
    assert_eq!(get(&got, "status"), &s("deleted"));
}

#[test]
fn list_answer_row_absent_when_no_longer_listed() {
    let world = world("spam");
    world.identity.allow(&["edit_posts"]);
    world.bind(&["list-tables"]);
    world
        .list_tables
        .parts
        .borrow_mut()
        .insert("rows".to_owned(), Value::Map(Default::default()));
    let got = list_answer(&world.ports(), Some(1), &args(5, "spam")).unwrap();
    assert_eq!(get(&got, "row"), &Value::Null);
    assert_eq!(get(&got, "undo").get("kind").cloned(), Some(s("spam")));
}

#[test]
fn list_answer_table_failed_is_the_base_answer() {
    let world = world("trash");
    world.identity.allow(&["edit_posts"]);
    world.bind(&["list-tables"]);
    world.list_tables.fail.set(true);
    let got = list_answer(&world.ports(), Some(1), &args(5, "trash")).unwrap();
    assert_eq!(get(&got, "title"), &s(""));
    assert_eq!(get(&got, "undo"), &Value::Null);
    assert!(!keys(&got).contains(&"unavailable".to_owned()));
}

#[test]
fn list_answer_reply_rows() {
    let world = world("1");
    world.identity.allow(&["edit_posts"]);
    world.bind(&["list-tables"]);
    let mut reply = comment(6, 3, "1");
    reply.parent = 5;
    world.comments.insert(reply);
    let parent_row = Value::map([("id", Value::Int(5))]);
    let listed_reply = Value::map([("id", Value::Int(6)), ("listed", Value::Bool(true))]);
    let reply_row = Value::map([("id", Value::Int(6))]);
    world.list_tables.parts.borrow_mut().insert(
        "rows".to_owned(),
        Value::map([("6", listed_reply.clone()), ("5", parent_row.clone())]),
    );
    *world.list_tables.row.borrow_mut() = Some(reply_row.clone());
    let mut a = args(6, "reply");
    a.parent_id = 5;
    let got = list_answer(&world.ports(), Some(1), &a).unwrap();
    assert_eq!(get(&got, "row"), &listed_reply);
    assert_eq!(get(&got, "parentRow"), &parent_row);
    assert_eq!(get(&got, "replyRow"), &reply_row);
    let k = keys(&got);
    assert_eq!(&k[k.len() - 2..], ["parentRow", "replyRow"]);

    let requests = world.list_tables.requests.borrow();
    assert_eq!(requests[0].parts[0], ListPart::Rows { ids: vec![6, 5] });
    assert!(
        requests[0]
            .parts
            .contains(&ListPart::Row { id: 6, level: None })
    );
}

#[test]
fn list_answer_reply_parent_not_listed_is_null() {
    let world = world("1");
    world.identity.allow(&["edit_posts"]);
    world.bind(&["list-tables"]);
    world.comments.insert(comment(6, 3, "1"));
    world
        .list_tables
        .parts
        .borrow_mut()
        .insert("rows".to_owned(), Value::Map(Default::default()));
    let mut a = args(6, "reply");
    a.parent_id = 5;
    let got = list_answer(&world.ports(), Some(1), &a).unwrap();
    assert_eq!(get(&got, "parentRow"), &Value::Null);
    // The table answered no `row`: the reply's row is null.
    assert_eq!(get(&got, "replyRow"), &Value::Null);
}

#[test]
fn edit_answer_edit_anchor_and_filter() {
    let world = world("1");
    let got = edit_answer(&world.ports(), &args(5, "edit")).unwrap();
    let calls = world.hooks.calls.borrow();
    assert_eq!(
        calls
            .iter()
            .find(|(hook, _)| hook == "comment_edit_redirect")
            .map(|(_, args)| args.clone()),
        Some(vec![s("edit-comments.php?p=3#comment-5"), Value::Int(5)])
    );
    assert_eq!(
        got,
        Value::map([
            ("id", Value::Int(5)),
            ("postId", Value::Int(3)),
            ("status", s("approved")),
            ("changed", Value::Bool(true)),
            ("redirect", s("edit-comments.php?p=3#comment-5")),
            ("location", Value::Null),
        ])
    );
}

#[test]
fn edit_answer_edit_uses_the_referer() {
    let world = world("1");
    let mut a = args(5, "edit");
    a.referer = "https://example.test/wp-admin/edit-comments.php?comment_status=all".to_owned();
    let got = edit_answer(&world.ports(), &a).unwrap();
    assert_eq!(
        get(&got, "redirect"),
        &s("edit-comments.php?comment_status=all#comment-5")
    );
}

#[test]
fn edit_answer_hostile_referredby_falls_back() {
    let world = world("1");
    let mut a = args(5, "edit");
    a.referer = "//evil.example/".to_owned();
    let got = edit_answer(&world.ports(), &a).unwrap();
    assert_eq!(get(&got, "redirect"), &s("edit-comments.php"));
}

#[test]
fn edit_answer_status_actions_redirect_as_the_handlers() {
    let world = world("trash");
    let got = edit_answer(&world.ports(), &args(5, "trash")).unwrap();
    assert_eq!(
        get(&got, "redirect"),
        &s("edit-comments.php?trashed=1&ids=5")
    );
    assert_eq!(get(&got, "status"), &s("trash"));

    // A deleted comment: its stub's post, status `deleted`.
    let got = edit_answer(&world.ports(), &args(9, "approve")).unwrap();
    assert_eq!(
        get(&got, "redirect"),
        &s("edit-comments.php?p=3&approved=1")
    );
    assert_eq!(get(&got, "status"), &s("deleted"));

    // The page's referer, unless it is comment.php.
    let mut a = args(5, "delete");
    a.referer = "https://example.test/wp-admin/edit-comments.php?deleted=3&paged=2".to_owned();
    let got = edit_answer(&world.ports(), &a).unwrap();
    assert_eq!(
        get(&got, "redirect"),
        &s("edit-comments.php?paged=2&deleted=1")
    );
    a.referer = "https://example.test/wp-admin/comment.php?action=editcomment&c=5".to_owned();
    let got = edit_answer(&world.ports(), &a).unwrap();
    assert_eq!(get(&got, "redirect"), &s("edit-comments.php?deleted=1"));
}

#[test]
fn moderate_answer_approve_noredir() {
    let world = world("1");
    let mut a = args(5, "approve");
    a.referer = "https://example.test/wp-admin/edit-comments.php?paged=2".to_owned();
    let got = moderate_answer(&world.ports(), &a).unwrap();
    assert_eq!(
        got,
        Value::map([
            ("id", Value::Int(5)),
            ("postId", Value::Int(3)),
            ("status", s("approved")),
            ("changed", Value::Bool(true)),
            ("redirect", s("edit-comments.php?p=3&approved=1")),
            ("location", Value::Null),
        ])
    );
}

#[test]
fn moderate_answer_spam_ids() {
    let world = world("spam");
    let got = moderate_answer(&world.ports(), &args(5, "spam")).unwrap();
    assert_eq!(
        get(&got, "redirect"),
        &s("edit-comments.php?spammed=1&ids=5")
    );
}

#[test]
fn action_redirect_message_args() {
    let world = world("1");
    let p = world.ports();
    let h = p.helpers.as_ref();
    let c = CommentRef { id: 5, post_id: 3 };
    let cases = [
        ("deletecomment", "edit-comments.php?deleted=1"),
        ("trashcomment", "edit-comments.php?trashed=1&ids=5"),
        ("untrashcomment", "edit-comments.php?untrashed=1"),
        ("spamcomment", "edit-comments.php?spammed=1&ids=5"),
        ("unspamcomment", "edit-comments.php?unspammed=1"),
        ("approvecomment", "edit-comments.php?p=3&approved=1"),
        ("unapprovecomment", "edit-comments.php?p=3&unapproved=1"),
        ("editcomment", "edit-comments.php"),
    ];
    for (handler, path) in cases {
        assert_eq!(
            action_redirect(h, &c, handler, "", true),
            format!("https://example.test/wp-admin/{path}"),
            "{handler}"
        );
    }
    // noredir ignores the referer.
    assert_eq!(
        action_redirect(h, &c, "spamcomment", "https://example.test/x?ids=1", true),
        "https://example.test/wp-admin/edit-comments.php?spammed=1&ids=5"
    );
    assert_eq!(
        action_redirect(h, &c, "spamcomment", "https://example.test/x?ids=1", false),
        "https://example.test/x?spammed=1&ids=5"
    );
}

#[test]
fn plugin_builder_answer_passed_through() {
    let world = world("1");
    world
        .answers
        .plugins
        .borrow_mut()
        .push(("acme".to_owned(), Value::map([("acme", Value::Bool(true))])));
    let c = call(Value::map([("screen", s("acme"))]), &[], &[]);
    let got = answer(&world.ports(), &c, args(5, "approve")).unwrap();
    assert_eq!(got, Value::map([("acme", Value::Bool(true))]));
    assert!(world.hooks.calls.borrow().is_empty());
}

#[test]
fn core_builder_runs_for_its_screen() {
    let world = world("spam");
    let c = call(Value::map([("screen", s("comment-moderate"))]), &[], &[]);
    let got = answer(&world.ports(), &c, args(5, "spam")).unwrap();
    assert_eq!(
        get(&got, "redirect"),
        &s("edit-comments.php?spammed=1&ids=5")
    );

    // An unknown screen falls back to the Dashboard's builder.
    let c = call(Value::map([("screen", s("nope"))]), &[], &[]);
    let got = answer(&world.ports(), &c, args(5, "spam")).unwrap();
    assert!(keys(&got).contains(&"glance".to_owned()));
}

#[test]
fn dashboard_answer_names_unbound_nonces() {
    let world = world("1");
    world
        .identity
        .allow(&["edit_posts", "read_post", "edit_comment"]);
    world.helpers.hook(&["comment_row_actions"]);
    world.nonces_unbound.set(true);
    let got = moderation_answer(&world.ports(), Some(1), &args(5, "approve")).unwrap();
    // Without nonces the row's actions (and their classic HTML, whose links carry nonces) are not built.
    assert_eq!(get(&got, "row").get("actions"), Some(&Value::Null));
    assert_eq!(get(&got, "row").get("actionsHtml"), Some(&Value::Null));
    assert_eq!(get(&got, "unavailable"), &Value::List(vec![s("nonces")]));
}
