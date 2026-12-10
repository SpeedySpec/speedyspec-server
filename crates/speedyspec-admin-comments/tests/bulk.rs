//! `POST comments/bulk` (`bulk_items()` over `wp_admin_bulk_comments()` in the `edit-comments` screen): no action,
//! the core actions, a plugin's action, Empty Spam or Trash, where each answers, its hooks and an unbound area.

mod support;

use std::rc::Rc;

use speedyspec_admin_comments::bulk::{BulkCounts, bulk_redirect_to};
use speedyspec_admin_comments::{COMMENTS_BULK, comments_operations};
use speedyspec_admin_content::ScalarQuery;
use speedyspec_admin_contracts::{AdminError, AdminReply, PlainRouteHandler};
use speedyspec_operation_contracts::Value;
use speedyspec_wp_comments_contracts::SetStatus;
use support::fakes::{BulkHandler, CommentWriteCall, World, call, comment, s};

/// Comments bound, comments 3 and 4 on post 9 awaiting moderation; the user may open the list and edit comments.
fn world() -> Rc<World> {
    let world = World::default();
    world.bind(&["comments"]);
    world.comments.insert(comment(3, 9, "0"));
    world.comments.insert(comment(4, 9, "0"));
    world.identity.allow(&["edit_posts", "edit_comment"]);
    Rc::new(world)
}

/// The same, with the comments area unbound.
fn unbound() -> Rc<World> {
    let world = World::default();
    world.identity.allow(&["edit_posts", "edit_comment"]);
    Rc::new(world)
}

fn route(world: &Rc<World>) -> Rc<dyn PlainRouteHandler> {
    comments_operations(world.factory())
        .into_iter()
        .find(|o| o.spec.name.as_str() == COMMENTS_BULK)
        .unwrap()
        .handler
}

fn bulk(world: &Rc<World>, body: Vec<(&str, Value)>) -> Result<AdminReply, AdminError> {
    route(world).handle(&call(Value::map(body), &[], &[]))
}

fn ints(ids: &[i64]) -> Value {
    Value::List(ids.iter().map(|id| Value::Int(*id)).collect())
}

fn map(entries: &[(&str, Value)]) -> Value {
    Value::map(entries.iter().map(|(k, v)| (*k, v.clone())))
}

/// The answer's `redirect`, asserting a 200 with no `location`.
fn redirect_of(reply: Result<AdminReply, AdminError>) -> String {
    let reply = reply.expect("an answer");
    assert_eq!(reply.status, 200, "{:?}", reply.body);
    assert_eq!(
        reply.body,
        map(&[
            ("redirect", reply.body.get("redirect").cloned().unwrap()),
            ("location", Value::Null),
        ])
    );
    match reply.body.get("redirect") {
        Some(Value::String(redirect)) => redirect.clone(),
        other => panic!("no redirect: {other:?}"),
    }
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

#[test]
fn bulk_noop_action_list_url_nothing_run() {
    for action in ["", "-1"] {
        let world = unbound();
        let reply = bulk(
            &world,
            vec![
                ("action", s(action)),
                ("ids", ints(&[3])),
                ("list", map(&[("comment_status", s("moderated"))])),
            ],
        );
        assert_eq!(
            redirect_of(reply),
            "edit-comments.php?comment_status=moderated"
        );
        assert!(world.bulk.screens.borrow().is_empty());
        assert!(writes(&world).is_empty());
    }
}

#[test]
fn bulk_spam_counts_and_ids() {
    let world = world();
    let reply =
        bulk(&world, vec![("action", s("spam")), ("ids", ints(&[3, 4]))]).expect("an answer");
    assert_eq!(reply.status, 200);
    assert_eq!(
        reply.body,
        map(&[
            ("redirect", s("edit-comments.php?paged=1&spammed=2&ids=3,4")),
            ("location", Value::Null),
        ])
    );
    assert_eq!(
        writes(&world),
        vec![
            CommentWriteCall::DeferCounting(true),
            CommentWriteCall::Spam(3),
            CommentWriteCall::Spam(4),
            CommentWriteCall::DeferCounting(false),
        ]
    );
    // A core action enters the screen once and applies no filter.
    assert_eq!(world.bulk.screens.borrow().len(), 1);
    assert_eq!(world.bulk.screens.borrow()[0].0, "edit-comments");
    assert!(world.bulk.applied.borrow().is_empty());
}

#[test]
fn bulk_skips_ids_without_edit_comment() {
    let world = world();
    world.identity.refused_ids.borrow_mut().push(4);
    let url = redirect_of(bulk(
        &world,
        vec![("action", s("spam")), ("ids", ints(&[3, 4]))],
    ));
    // Every given id is in `ids`, the refused one included, as the reference implodes `$comment_ids`.
    assert_eq!(url, "edit-comments.php?paged=1&spammed=1&ids=3,4");
    let spams: Vec<_> = writes(&world)
        .into_iter()
        .filter(|w| matches!(w, CommentWriteCall::Spam(_)))
        .collect();
    assert_eq!(spams, vec![CommentWriteCall::Spam(3)]);
}

#[test]
fn bulk_counts_each_write_whatever_it_returns() {
    // The reference counts after each write without reading its result.
    let world = world();
    world.comment_writes.falsy.set(true);
    let url = redirect_of(bulk(
        &world,
        vec![("action", s("approve")), ("ids", ints(&[3, 4]))],
    ));
    assert_eq!(url, "edit-comments.php?paged=1&approved=2");
    assert!(writes(&world).contains(&CommentWriteCall::SetStatus(3, SetStatus::Approve)));
}

#[test]
fn bulk_untrash_writes_and_filters() {
    let world = world();
    let url = redirect_of(bulk(
        &world,
        vec![
            ("action", s("untrash")),
            ("ids", ints(&[3, 4])),
            ("list", map(&[("paged", s("2"))])),
        ],
    ));
    assert_eq!(url, "edit-comments.php?paged=2&untrashed=2");
    assert_eq!(
        writes(&world),
        vec![
            CommentWriteCall::DeferCounting(true),
            CommentWriteCall::Untrash(3),
            CommentWriteCall::Untrash(4),
            CommentWriteCall::DeferCounting(false),
        ]
    );
    // The filter runs after the writes, with the URL, the action and every id.
    assert_eq!(
        world.bulk.applied.borrow().clone(),
        vec![vec![
            s("https://example.test/wp-admin/edit-comments.php?paged=2"),
            s("untrash"),
            ints(&[3, 4]),
        ]]
    );
    assert_eq!(
        world.fired(),
        vec![
            "current_screen".to_owned(),
            "comment_writes:DeferCounting(true)".to_owned(),
            "comment_writes:Untrash(3)".to_owned(),
            "comment_writes:Untrash(4)".to_owned(),
            "handle_bulk_actions-edit-comments".to_owned(),
            "comment_writes:DeferCounting(false)".to_owned(),
        ]
    );
}

#[test]
fn bulk_plugin_action_redirect_captured() {
    let world = world();
    *world.bulk.handler.borrow_mut() =
        BulkHandler::Redirect("https://example.test/wp-admin/admin.php?page=plugin".to_owned());
    let url = redirect_of(bulk(
        &world,
        vec![("action", s("plugin_export")), ("ids", ints(&[3]))],
    ));
    assert_eq!(url, "admin.php?page=plugin");
    // The plugin's action writes no comment, but counting is deferred around it as the reference does.
    assert_eq!(
        writes(&world),
        vec![
            CommentWriteCall::DeferCounting(true),
            CommentWriteCall::DeferCounting(false),
        ]
    );
}

#[test]
fn bulk_plugin_action_answer_is_the_filtered_url() {
    let world = world();
    *world.bulk.handler.borrow_mut() = BulkHandler::Answer(s(
        "https://example.test/wp-admin/edit-comments.php?paged=1&exported=1",
    ));
    let url = redirect_of(bulk(
        &world,
        vec![("action", s("plugin_export")), ("ids", ints(&[3]))],
    ));
    assert_eq!(url, "edit-comments.php?paged=1&exported=1");
}

#[test]
fn bulk_plugin_wp_error_is_500() {
    // `(string)` of the filter's `WP_Error` throws: WordPress's fatal error handler answers.
    let world = world();
    *world.bulk.handler.borrow_mut() = BulkHandler::Error(AdminError::Handler {
        code: "plugin_refused".to_owned(),
        message: "<b>No</b>".to_owned(),
        status: 400,
    });
    let (code, status, _) = handler(
        bulk(
            &world,
            vec![("action", s("plugin_export")), ("ids", ints(&[3]))],
        )
        .unwrap_err(),
    );
    assert_eq!((code.as_str(), status), ("internal_server_error", 500));
    assert_eq!(
        writes(&world).last(),
        Some(&CommentWriteCall::DeferCounting(false))
    );
}

#[test]
fn bulk_plugin_action_runs_with_comments_unbound() {
    let world = unbound();
    let url = redirect_of(bulk(
        &world,
        vec![("action", s("plugin_export")), ("ids", ints(&[3]))],
    ));
    assert_eq!(url, "edit-comments.php?paged=1");
    assert_eq!(world.bulk.screens.borrow().len(), 1);
    assert_eq!(world.bulk.applied.borrow().len(), 1);
    // Ruling C5: no comment write, so no counting deferral.
    assert!(writes(&world).is_empty());
}

#[test]
fn bulk_core_action_unbound_501_no_bulk_run() {
    for action in ["approve", "untrash", "delete"] {
        let world = unbound();
        let error = bulk(&world, vec![("action", s(action)), ("ids", ints(&[3]))]).unwrap_err();
        assert!(
            matches!(&error, AdminError::Unavailable { area } if area == "comments"),
            "{error:?}"
        );
        assert!(world.bulk.screens.borrow().is_empty());
    }
}

#[test]
fn bulk_signed_out_401_before_anything() {
    let world = unbound();
    let mut c = call(
        Value::map([("action", s("approve")), ("ids", ints(&[3]))]),
        &[],
        &[],
    );
    c.user = None;
    let (code, status, _) = handler(route(&world).handle(&c).unwrap_err());
    assert_eq!((code.as_str(), status), ("rest_not_logged_in", 401));
}

#[test]
fn bulk_delete_all_missing_params_400() {
    for body in [
        vec![("action", s("delete_all")), ("emptyStatus", s("spam"))],
        vec![
            ("action", s("delete_all")),
            ("pagegenTimestamp", s("2026-12-10 09:00:00")),
        ],
        vec![
            ("action", s("delete_all")),
            ("emptyStatus", s("spam")),
            ("pagegenTimestamp", s("0")),
        ],
    ] {
        let world = world();
        let (code, status, message) = handler(bulk(&world, body).unwrap_err());
        assert_eq!(
            (code.as_str(), status, message.as_str()),
            (
                "rest_missing_callback_param",
                400,
                "Emptying needs the status and the time of the list."
            )
        );
        assert!(world.comments.to_empty.borrow().is_empty());
        assert!(world.bulk.screens.borrow().is_empty());
    }
}

#[test]
fn bulk_delete_all_keeps_newer() {
    let world = world();
    world.comments.insert(comment(5, 9, "spam"));
    // Comment 5 is older than the list; newer spam is not what the read answers.
    *world.comments.empty_ids.borrow_mut() = vec![5];
    let url = redirect_of(bulk(
        &world,
        vec![
            ("action", s("delete_all")),
            ("ids", ints(&[3, 4])),
            ("emptyStatus", s("spam")),
            ("pagegenTimestamp", s("2026-12-10 09:00:00")),
        ],
    ));
    assert_eq!(url, "edit-comments.php?paged=1&deleted=1");
    assert_eq!(
        world.comments.to_empty.borrow().clone(),
        vec![("spam".to_owned(), "2026-12-10 09:00:00".to_owned())]
    );
    // Only the emptied ids, never the request's `ids`, and never forced.
    assert_eq!(
        writes(&world),
        vec![
            CommentWriteCall::DeferCounting(true),
            CommentWriteCall::Delete(5, false),
            CommentWriteCall::DeferCounting(false),
        ]
    );
}

#[test]
fn bulk_delete_all_unbound_501() {
    let world = unbound();
    let error = bulk(
        &world,
        vec![
            ("action", s("delete_all")),
            ("emptyStatus", s("trash")),
            ("pagegenTimestamp", s("2026-12-10 09:00:00")),
        ],
    )
    .unwrap_err();
    assert!(matches!(&error, AdminError::Unavailable { area } if area == "comments"));
}

#[test]
fn bulk_counting_not_left_deferred_on_error() {
    let world = world();
    world.comment_writes.failing_ids.borrow_mut().push(3);
    let error = bulk(&world, vec![("action", s("trash")), ("ids", ints(&[3, 4]))]).unwrap_err();
    let (_, status, _) = handler(error);
    assert_eq!(status, 500);
    assert_eq!(
        writes(&world),
        vec![
            CommentWriteCall::DeferCounting(true),
            CommentWriteCall::Trash(3),
            CommentWriteCall::DeferCounting(false),
        ]
    );
}

#[test]
fn bulk_redirect_to_drops_message_args_paged_min_1() {
    let world = World::default();
    let list = ScalarQuery::from_list(&map(&[
        ("comment_status", s("spam")),
        ("spammed", s("2")),
        ("ids", s("3,4")),
        ("approved", s("1")),
        ("paged", s("0")),
        ("s", s("a b")),
    ]));
    assert_eq!(
        bulk_redirect_to(world.helpers.as_ref(), &list),
        "https://example.test/wp-admin/edit-comments.php?comment_status=spam&paged=1&s=a%20b"
    );
    let paged = ScalarQuery::from_list(&map(&[("paged", s("3"))]));
    assert_eq!(
        bulk_redirect_to(world.helpers.as_ref(), &paged),
        "https://example.test/wp-admin/edit-comments.php?paged=3"
    );
    assert_eq!(
        bulk_redirect_to(world.helpers.as_ref(), &ScalarQuery::default()),
        "https://example.test/wp-admin/edit-comments.php?paged=1"
    );
}

#[test]
fn bulk_query_drops_message_args() {
    let world = world();
    redirect_of(bulk(
        &world,
        vec![
            ("action", s("approve")),
            ("ids", ints(&[3])),
            (
                "list",
                map(&[("comment_status", s("moderated")), ("approved", s("1"))]),
            ),
        ],
    ));
    assert_eq!(
        world.bulk.screens.borrow()[0].1,
        vec![("comment_status".to_owned(), "moderated".to_owned())]
    );
}

#[test]
fn bulk_counts_query_args_in_order() {
    let counts = BulkCounts {
        approved: 1,
        unapproved: 0,
        spammed: 2,
        unspammed: 0,
        trashed: 3,
        untrashed: 0,
        deleted: 4,
    };
    assert_eq!(
        counts.query_args(),
        vec![
            ("approved".to_owned(), "1".to_owned()),
            ("spammed".to_owned(), "2".to_owned()),
            ("trashed".to_owned(), "3".to_owned()),
            ("deleted".to_owned(), "4".to_owned()),
        ]
    );
}

#[test]
fn bulk_no_ids_answers_list() {
    let world = unbound();
    let url = redirect_of(bulk(
        &world,
        vec![
            ("action", s("approve")),
            ("ids", ints(&[0])),
            ("list", map(&[("paged", s("2"))])),
        ],
    ));
    assert_eq!(url, "edit-comments.php?paged=2");
    assert!(world.bulk.screens.borrow().is_empty());
}

#[test]
fn bulk_empty_delete_enters_screen() {
    let world = world();
    let url = redirect_of(bulk(&world, vec![("action", s("delete"))]));
    assert_eq!(url, "edit-comments.php?paged=1");
    assert_eq!(world.bulk.screens.borrow().len(), 1);
    assert_eq!(
        writes(&world),
        vec![
            CommentWriteCall::DeferCounting(true),
            CommentWriteCall::DeferCounting(false),
        ]
    );
}
