//! The comment pieces the Dashboard and the comment routes share: a moderation route's request, the Recent Comments
//! row and At a Glance's comment counts (reference `dashboard-page.php`, `comment-moderation.php`).

mod support;

use speedyspec_admin_content::comments::{
    comment_request, dashboard_comment_list_views, dashboard_comment_row, glance_comments,
    row_avatars_unavailable, user_sees_comment,
};
use speedyspec_admin_contracts::AdminError;
use speedyspec_operation_contracts::Value;
use speedyspec_wp_comments_contracts::CommentCounts;
use speedyspec_wp_hooks_contracts::HookValue;
use support::fakes::{World, comment, s};

fn keys(value: &Value) -> Vec<String> {
    match value {
        Value::Map(map) => map.keys().cloned().collect(),
        other => panic!("not a map: {other:?}"),
    }
}

fn comment_world() -> World {
    let world = World::default();
    world.bind(&["comments"]);
    world
}

#[test]
fn comment_request_status_delete_reply() {
    assert_eq!(
        comment_request(7, "delete"),
        Value::map([
            ("method", s("DELETE")),
            ("route", s("ss-admin-api/v1/comments/7")),
            ("body", Value::List(Vec::new())),
        ])
    );
    assert_eq!(
        comment_request(7, "reply"),
        Value::map([
            ("method", s("POST")),
            ("route", s("ss-admin-api/v1/comments/7/reply")),
            ("body", Value::List(Vec::new())),
        ])
    );
    assert_eq!(
        comment_request(7, "unspam"),
        Value::map([
            ("method", s("POST")),
            ("route", s("ss-admin-api/v1/comments/7/status")),
            ("body", Value::map([("status", s("unspam"))])),
        ])
    );
}

#[test]
fn dashboard_row_shape_keys_in_order() {
    let world = comment_world();
    world.identity.allow(&["edit_comment"]);
    let c = comment(7, 3, "1");
    world.comments.insert(c.clone());
    world
        .helpers
        .titles
        .borrow_mut()
        .insert(3, "Hello &amp; welcome".to_owned());
    let row = dashboard_comment_row(&world.ports(), Some(1), &c).unwrap();
    assert_eq!(
        keys(&row),
        [
            "id",
            "postId",
            "status",
            "classes",
            "type",
            "typeLabel",
            "post",
            "author",
            "avatar",
            "avatarHtml",
            "excerpt",
            "actions",
            "actionsHtml"
        ]
    );
    assert_eq!(row.get("id"), Some(&Value::Int(7)));
    assert_eq!(row.get("status"), Some(&s("approved")));
    assert_eq!(
        row.get("classes"),
        Some(&Value::List(vec![
            s("comment-item"),
            s("approved"),
            s("comment")
        ]))
    );
    assert_eq!(row.get("typeLabel"), Some(&Value::Null));
    assert_eq!(
        row.get("post"),
        Some(&Value::map([
            ("title", s("Hello & welcome")),
            ("url", s("https://example.test/?p=3")),
        ]))
    );
    let author = row.get("author").unwrap();
    assert_eq!(keys(author), ["name", "url", "rel", "html"]);
    assert_eq!(author.get("name"), Some(&s("Ann & Co")));
    assert_eq!(author.get("url"), Some(&s("https://ann.test")));
    assert_eq!(author.get("html"), Some(&Value::Null));
    // Avatars are off (`show_avatars` unset): no avatar, and nothing is unavailable.
    assert_eq!(row.get("avatar"), Some(&Value::Null));
    assert!(!row_avatars_unavailable(&world.ports()).unwrap());
    assert_eq!(row.get("excerpt"), Some(&s("Comment 7")));
    assert_eq!(row.get("actionsHtml"), Some(&Value::Null));
    let Some(Value::List(actions)) = row.get("actions") else {
        panic!("no actions: {row:?}");
    };
    let names: Vec<&Value> = actions.iter().map(|a| a.get("action").unwrap()).collect();
    assert_eq!(
        names,
        [
            &s("approve"),
            &s("unapprove"),
            &s("reply"),
            &s("edit"),
            &s("spam"),
            &s("trash"),
            &s("view")
        ]
    );
    let reply = &actions[2];
    assert_eq!(
        keys(reply),
        [
            "action",
            "url",
            "hidden",
            "request",
            "removes",
            "approveParent",
            "separator"
        ]
    );
    assert_eq!(reply.get("approveParent"), Some(&Value::Bool(false)));
    assert_eq!(
        actions[0].get("url"),
        Some(&s(
            "comment.php?action=approvecomment&p=3&c=7&_wpnonce=nonce-approve-comment_7"
        ))
    );
    assert_eq!(actions[0].get("separator"), Some(&Value::Bool(false)));
    assert_eq!(actions[1].get("separator"), Some(&Value::Bool(false)));
    assert_eq!(actions[2].get("separator"), Some(&Value::Bool(true)));
    assert_eq!(actions[3].get("request"), Some(&Value::Null));
    assert_eq!(actions[4].get("request"), Some(&comment_request(7, "spam")));
    assert_eq!(actions[4].get("removes"), Some(&Value::Bool(true)));
    assert_eq!(actions[6].get("hidden"), Some(&Value::Bool(false)));
    // The filters the row fires, in the reference's order.
    let applied: Vec<String> = world
        .helpers
        .applied
        .borrow()
        .iter()
        .map(|(hook, _)| hook.clone())
        .collect();
    assert_eq!(applied, ["comment_author_link_rel", "comment_excerpt"]);
}

#[test]
fn dashboard_row_hooked_parts_and_avatars() {
    let world = comment_world();
    world.bind(&["avatars"]);
    world.identity.allow(&["edit_comment"]);
    world
        .options
        .values
        .borrow_mut()
        .insert("show_avatars".to_owned(), HookValue::Str("1".into()));
    world.helpers.hook(&[
        "comment_row_actions",
        "get_avatar",
        "get_comment_author_link",
    ]);
    let mut c = comment(7, 3, "0");
    c.comment_type = "pingback".to_owned();
    world.comments.insert(c.clone());
    let row = dashboard_comment_row(&world.ports(), Some(1), &c).unwrap();
    assert_eq!(row.get("typeLabel"), Some(&s("Pingback")));
    // A pingback has no avatar (`get_avatar_comment_types` is `comment` alone); its HTML is the hooked one.
    assert_eq!(row.get("avatar"), Some(&Value::Null));
    assert_eq!(row.get("avatarHtml"), Some(&s("")));
    assert_eq!(
        row.get("author").unwrap().get("html"),
        Some(&s("<a href='https://ann.test'>Ann &amp; Co</a>"))
    );
    assert_eq!(
        row.get("actionsHtml"),
        Some(&s("<span class=\"approve\">7</span>"))
    );
    let Some(Value::List(actions)) = row.get("actions") else {
        panic!("no actions");
    };
    assert_eq!(actions[2].get("approveParent"), Some(&Value::Bool(true)));
    assert_eq!(actions[6].get("hidden"), Some(&Value::Bool(true)));

    let c = comment(8, 3, "1");
    world.comments.insert(c.clone());
    let row = dashboard_comment_row(&world.ports(), Some(1), &c).unwrap();
    assert_eq!(
        row.get("avatar"),
        Some(&s("https://avatars.test/ann@example.test?s=50"))
    );
    assert!(!row_avatars_unavailable(&world.ports()).unwrap());

    world.unbind("avatars");
    let row = dashboard_comment_row(&world.ports(), Some(1), &c).unwrap();
    assert_eq!(row.get("avatar"), Some(&Value::Null));
    assert!(row_avatars_unavailable(&world.ports()).unwrap());
}

#[test]
fn dashboard_row_brackets_the_global_comment() {
    let world = comment_world();
    world.identity.allow(&["edit_comment"]);
    world.helpers.hook(&["comment_row_actions"]);
    world.helpers.global_comment.set(Some(99));
    let c = comment(7, 3, "1");
    world.comments.insert(c.clone());
    world.helpers.journal.borrow_mut().clear();
    dashboard_comment_row(&world.ports(), Some(1), &c).unwrap();
    // Every filter the row fires sees the row's comment as `$GLOBALS['comment']`.
    let seen = world.helpers.seen_comment.borrow();
    assert!(
        seen.iter()
            .any(|(hook, _)| hook == "comment_author_link_rel"),
        "{seen:?}"
    );
    assert!(seen.iter().all(|(_, id)| *id == Some(7)), "{seen:?}");
    // The previous one is back after, though the hooked actionsHtml path left the row's there.
    assert_eq!(world.helpers.global_comment.get(), Some(99));
    let journal = world.helpers.journal.borrow();
    assert_eq!(
        journal.first().map(String::as_str),
        Some("global_comment:7")
    );
    assert_eq!(
        journal.last().map(String::as_str),
        Some("restore_global_comment:Some(99)")
    );
}

#[test]
fn dashboard_row_no_actions_without_edit_comment() {
    let world = comment_world();
    world.helpers.hook(&["comment_row_actions"]);
    let c = comment(7, 3, "1");
    world.comments.insert(c.clone());
    let row = dashboard_comment_row(&world.ports(), Some(1), &c).unwrap();
    assert_eq!(row.get("actions"), Some(&Value::Null));
    assert_eq!(row.get("actionsHtml"), Some(&Value::Null));
    assert_eq!(world.identity.checked(), ["edit_comment"]);
}

#[test]
fn dashboard_row_trash_or_delete_by_empty_trash_days() {
    let world = comment_world();
    world.identity.allow(&["edit_comment"]);
    let c = comment(7, 3, "1");
    world.comments.insert(c.clone());
    let sixth = |world: &World| {
        let row = dashboard_comment_row(&world.ports(), Some(1), &c).unwrap();
        let Some(Value::List(actions)) = row.get("actions").cloned() else {
            panic!("no actions");
        };
        actions[5].clone()
    };
    let trash = sixth(&world);
    assert_eq!(trash.get("action"), Some(&s("trash")));
    assert_eq!(
        trash.get("url"),
        Some(&s(
            "comment.php?action=trashcomment&p=3&c=7&_wpnonce=nonce-delete-comment_7"
        ))
    );
    assert_eq!(trash.get("request"), Some(&comment_request(7, "trash")));

    world.helpers.trash_days.set(Some(0));
    let delete = sixth(&world);
    assert_eq!(delete.get("action"), Some(&s("delete")));
    assert_eq!(
        delete.get("url"),
        Some(&s(
            "comment.php?action=deletecomment&p=3&c=7&_wpnonce=nonce-delete-comment_7"
        ))
    );
    assert_eq!(delete.get("request"), Some(&comment_request(7, "delete")));
    assert_eq!(delete.get("removes"), Some(&Value::Bool(true)));
}

#[test]
fn dashboard_row_rel_external_for_foreign_url() {
    let world = comment_world();
    let c = comment(7, 3, "1");
    world.comments.insert(c.clone());
    let row = dashboard_comment_row(&world.ports(), Some(1), &c).unwrap();
    assert_eq!(
        row.get("author").unwrap().get("rel"),
        Some(&s("external nofollow ugc"))
    );

    let mut own = comment(8, 3, "1");
    own.author_url = "https://example.test/about".to_owned();
    world.comments.insert(own.clone());
    let row = dashboard_comment_row(&world.ports(), Some(1), &own).unwrap();
    assert_eq!(row.get("author").unwrap().get("rel"), Some(&s("ugc")));

    // `comment_author_link_rel` gets the list and the comment.
    let applied = world.helpers.applied.borrow();
    let (hook, args) = &applied[0];
    assert_eq!(hook, "comment_author_link_rel");
    assert_eq!(
        args[1],
        speedyspec_admin_content::HookArg::Comment(7),
        "{args:?}"
    );
}

#[test]
fn dashboard_row_unbound_comments_501() {
    let world = World::default();
    let c = comment(7, 3, "1");
    assert_eq!(
        dashboard_comment_row(&world.ports(), Some(1), &c),
        Err(AdminError::Unavailable {
            area: "comments".into()
        })
    );
}

#[test]
fn user_sees_comment_edit_post_or_readable() {
    let world = comment_world();
    let c = comment(7, 3, "1");
    world.identity.allow(&["edit_post"]);
    assert!(user_sees_comment(&world.ports(), Some(1), &c));
    world.identity.allow(&["read_post"]);
    assert!(user_sees_comment(&world.ports(), Some(1), &c));
    world.helpers.password_required.borrow_mut().push(3);
    assert!(!user_sees_comment(&world.ports(), Some(1), &c));
}

#[test]
fn list_views_in_order_with_counts() {
    let world = comment_world();
    *world.comments.counts.borrow_mut() = CommentCounts {
        approved: 1200,
        moderated: 2,
        spam: 0,
        trash: 1,
        all: 1202,
        ..CommentCounts::default()
    };
    world.comments.count_answer.set(4);
    let lists = dashboard_comment_list_views(&world.ports(), Some(1)).unwrap();
    assert_eq!(keys(&lists), ["views", "viewsHtml"]);
    assert_eq!(lists.get("viewsHtml"), Some(&Value::Null));
    let Some(Value::List(views)) = lists.get("views") else {
        panic!("no views");
    };
    let got: Vec<(Value, Value, Value)> = views
        .iter()
        .map(|v| {
            (
                v.get("key").unwrap().clone(),
                v.get("label").unwrap().clone(),
                v.get("url").unwrap().clone(),
            )
        })
        .collect();
    assert_eq!(
        got,
        [
            (
                s("all"),
                s("All (1,202)"),
                s("edit-comments.php?comment_status=all")
            ),
            (
                s("mine"),
                s("Mine (4)"),
                s("edit-comments.php?comment_status=mine&user_id=1")
            ),
            (
                s("moderated"),
                s("Pending (2)"),
                s("edit-comments.php?comment_status=moderated")
            ),
            (
                s("approved"),
                s("Approved (1,200)"),
                s("edit-comments.php?comment_status=approved")
            ),
            (
                s("spam"),
                s("Spam (0)"),
                s("edit-comments.php?comment_status=spam")
            ),
            (
                s("trash"),
                s("Trash (1)"),
                s("edit-comments.php?comment_status=trash")
            ),
        ]
    );
    assert_eq!(
        keys(&views[2]),
        [
            "key",
            "label",
            "format",
            "countText",
            "countClass",
            "count",
            "url",
            "current"
        ]
    );
    assert_eq!(views[2].get("countClass"), Some(&s("pending-count")));
    assert_eq!(
        views[2].get("format"),
        Some(&s("Pending <span class=\"count\">(%s)</span>"))
    );

    world.helpers.trash_days.set(Some(0));
    let lists = dashboard_comment_list_views(&world.ports(), Some(1)).unwrap();
    let Some(Value::List(views)) = lists.get("views") else {
        panic!("no views");
    };
    assert_eq!(views.len(), 5, "no trash view with the trash off");
}

#[test]
fn glance_counts_texts() {
    let world = comment_world();
    *world.comments.counts.borrow_mut() = CommentCounts {
        approved: 1,
        moderated: 0,
        ..CommentCounts::default()
    };
    assert_eq!(
        glance_comments(&world.ports(), Some(1)).unwrap(),
        Value::map([
            (
                "approved",
                Value::map([("text", s("1 Comment")), ("url", s("edit-comments.php"))])
            ),
            (
                "moderated",
                Value::map([
                    ("text", s("0 Comments in moderation")),
                    ("url", s("edit-comments.php?comment_status=moderated")),
                    ("hidden", Value::Bool(true)),
                ])
            ),
        ])
    );
}

/// The brief's `glance_null_without_moderate_comments`: the reference (`_wp_admin_dashboard_glance_comments()`)
/// checks no capability. It answers null when there is no approved and no moderated comment, whoever asks, and
/// counts for a user without `moderate_comments` too.
#[test]
fn glance_null_without_approved_or_moderated_comments() {
    let world = comment_world();
    assert_eq!(
        glance_comments(&world.ports(), Some(1)).unwrap(),
        Value::Null
    );
    world.comments.counts.borrow_mut().moderated = 3;
    let glance = glance_comments(&world.ports(), Some(1)).unwrap();
    assert_eq!(
        glance.get("moderated").unwrap().get("text"),
        Some(&s("3 Comments in moderation"))
    );
    assert!(
        world.identity.checked().is_empty(),
        "no capability is checked"
    );
}
