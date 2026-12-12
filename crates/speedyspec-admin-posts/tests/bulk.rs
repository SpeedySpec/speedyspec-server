//! `posts/bulk`: the Posts list's bulk actions, as `WP_REST_Admin_Posts_Controller::bulk_items()` runs them
//! (`wp_admin_bulk_posts()` in the list's screen; the reference cases of `wpAdminPostsWrites.php`, "bulk same as
//! classic loop").

mod support;

use std::rc::Rc;

use speedyspec_admin_contracts::{AdminError, AdminReply};
use speedyspec_admin_posts::{POSTS_BULK, posts_operations};
use speedyspec_operation_contracts::Value;
use speedyspec_php_serialize::{PhpKey, PhpValue};
use speedyspec_wp_posts_contracts::{BulkEditDone, EditRefused};
use support::fakes::{BulkHandler, World, call, s};

fn map(entries: &[(&str, Value)]) -> Value {
    Value::map(entries.iter().map(|(k, v)| (*k, v.clone())))
}

fn ints(ids: &[i64]) -> Value {
    Value::List(ids.iter().map(|id| Value::Int(*id)).collect())
}

/// A world with posts 3, 4 and 5 (`post`) and attachment 9, an editor who may delete them, `post-editing` and
/// `media` bound.
fn world() -> Rc<World> {
    let world = World::with_types();
    for id in [3, 4, 5] {
        world.posts.add(id, "post");
    }
    world.posts.add(9, "attachment");
    world
        .identity
        .allow(&["edit_posts", "edit_pages", "delete_post"]);
    world.bind(&["post-editing", "media"]);
    Rc::new(world)
}

fn bulk(world: &Rc<World>, body: Value) -> Result<AdminReply, AdminError> {
    let operations = posts_operations(world.factory());
    let operation = operations
        .iter()
        .find(|o| o.route.as_str() == POSTS_BULK)
        .expect("the bulk operation");
    operation.handler.handle(&call(body, &[], &[]))
}

fn redirect_of(reply: Result<AdminReply, AdminError>) -> String {
    let reply = reply.expect("an answer");
    assert_eq!(reply.status, 200, "{:?}", reply.body);
    assert_eq!(
        reply.body.get("location"),
        Some(&Value::Null),
        "{:?}",
        reply.body
    );
    match reply.body.get("redirect") {
        Some(Value::String(redirect)) => redirect.clone(),
        other => panic!("redirect: {other:?}"),
    }
}

fn handler_error(reply: Result<AdminReply, AdminError>) -> (u16, String, String) {
    match reply {
        Err(AdminError::Handler {
            code,
            message,
            status,
        }) => (status, code, message),
        other => panic!("not a handler error: {other:?}"),
    }
}

fn err(status: u16, code: &str, message: &str) -> (u16, String, String) {
    (status, code.to_owned(), message.to_owned())
}

fn unavailable(reply: Result<AdminReply, AdminError>) -> String {
    match reply {
        Err(AdminError::Unavailable { area }) => area,
        other => panic!("not a 501: {other:?}"),
    }
}

fn text(value: &str) -> PhpValue {
    PhpValue::Str(value.as_bytes().to_vec())
}

fn key(name: &str) -> PhpKey {
    PhpKey::Str(name.as_bytes().to_vec())
}

#[test]
fn bulk_no_action_redirects_sendback() {
    let world = world();
    let reply = bulk(
        &world,
        map(&[
            ("postType", s("post")),
            ("action", s("-1")),
            ("ids", ints(&[3])),
        ]),
    )
    .unwrap();
    assert_eq!(
        reply.body,
        map(&[
            ("redirect", s("edit.php?paged=1")),
            ("location", Value::Null)
        ])
    );
    assert_eq!(world.posts.reads.get(), 0);
    assert!(world.post_writes.calls.borrow().is_empty());
    assert!(world.bulk.screens.borrow().is_empty());
    assert!(world.fired().is_empty(), "{:?}", world.fired());
}

#[test]
fn bulk_empty_action_redirects_sendback() {
    let world = world();
    let reply = bulk(&world, map(&[("postType", s("post")), ("action", s(""))]));
    assert_eq!(redirect_of(reply), "edit.php?paged=1");
    assert!(world.bulk.screens.borrow().is_empty());
}

#[test]
fn bulk_no_ids_redirects_sendback() {
    let world = world();
    let reply = bulk(
        &world,
        map(&[
            ("postType", s("post")),
            ("action", s("trash")),
            ("ids", ints(&[0])),
        ]),
    );
    assert_eq!(redirect_of(reply), "edit.php?paged=1");
    assert!(world.post_writes.calls.borrow().is_empty());
    assert!(world.bulk.screens.borrow().is_empty());
}

#[test]
fn bulk_trash_counts_and_ids() {
    let world = world();
    world.locks.held.borrow_mut().insert(4, 7);
    let reply = bulk(
        &world,
        map(&[
            ("postType", s("post")),
            ("action", s("trash")),
            ("ids", ints(&[3, 4, 5])),
        ]),
    );
    assert_eq!(
        redirect_of(reply),
        "edit.php?paged=1&trashed=2&ids=3,4,5&locked=1"
    );
    assert_eq!(*world.post_writes.calls.borrow(), ["trash:3", "trash:5"]);
    assert_eq!(
        world.write_scope.used.borrow().as_slice(),
        ["without_posted_body"]
    );
    // The screen is entered inside the bracket; core actions never apply the plugins' filter.
    assert_eq!(
        world.fired(),
        [
            "without_posted_body:enter",
            "current_screen",
            "trash:3",
            "trash:5",
            "without_posted_body:exit"
        ]
    );
}

#[test]
fn bulk_trash_stops_at_first_forbidden() {
    let world = world();
    world.identity.refused_ids.borrow_mut().push(4);
    let reply = bulk(
        &world,
        map(&[
            ("postType", s("post")),
            ("action", s("trash")),
            ("ids", ints(&[3, 4, 5])),
        ]),
    );
    assert_eq!(
        handler_error(reply),
        err(
            403,
            "admin_bulk_posts_forbidden",
            "Sorry, you are not allowed to move this item to the Trash."
        )
    );
    assert_eq!(*world.post_writes.calls.borrow(), ["trash:3"]);
}

#[test]
fn bulk_trash_failed_500() {
    let world = world();
    world.post_writes.falsy.borrow_mut().push(4);
    let reply = bulk(
        &world,
        map(&[
            ("postType", s("post")),
            ("action", s("trash")),
            ("ids", ints(&[3, 4, 5])),
        ]),
    );
    assert_eq!(
        handler_error(reply),
        err(
            500,
            "admin_bulk_posts_failed",
            "Error in moving the item to Trash."
        )
    );
    assert_eq!(*world.post_writes.calls.borrow(), ["trash:3", "trash:4"]);
}

#[test]
fn bulk_trash_unbound_locks_501_nothing_called() {
    let world = world();
    world.unbind("post-editing");
    let reply = bulk(
        &world,
        map(&[
            ("postType", s("post")),
            ("action", s("trash")),
            ("ids", ints(&[3, 4])),
        ]),
    );
    assert_eq!(unavailable(reply), "post-editing");
    assert_eq!(world.post_writes.count("trash"), 0);
    assert!(world.bulk.screens.borrow().is_empty());
    assert!(world.write_scope.used.borrow().is_empty());
}

#[test]
fn bulk_trash_signed_out_401_before_501() {
    let world = world();
    world.unbind("post-editing");
    let operations = posts_operations(world.factory());
    let operation = operations
        .iter()
        .find(|o| o.route.as_str() == POSTS_BULK)
        .unwrap();
    let mut request = call(
        map(&[
            ("postType", s("post")),
            ("action", s("trash")),
            ("ids", ints(&[3])),
        ]),
        &[],
        &[],
    );
    request.user = None;
    assert_eq!(handler_error(operation.handler.handle(&request)).0, 401);
}

#[test]
fn bulk_untrash_undo_adds_and_removes_core_callback() {
    let world = world();
    let reply = bulk(
        &world,
        map(&[
            ("postType", s("post")),
            ("action", s("untrash")),
            ("ids", ints(&[3, 4])),
            ("undo", Value::Bool(true)),
        ]),
    );
    assert_eq!(redirect_of(reply), "edit.php?paged=1&untrashed=2");
    assert_eq!(
        world.fired(),
        [
            "without_posted_body:enter",
            "current_screen",
            "previous_status_on_untrash:true",
            "untrash:3",
            "untrash:4",
            "previous_status_on_untrash:false",
            "without_posted_body:exit"
        ]
    );
}

#[test]
fn bulk_untrash_error_still_removes_callback() {
    let world = world();
    world.post_writes.falsy.borrow_mut().push(3);
    let reply = bulk(
        &world,
        map(&[
            ("postType", s("post")),
            ("action", s("untrash")),
            ("ids", ints(&[3, 4])),
        ]),
    );
    assert_eq!(
        handler_error(reply),
        err(
            500,
            "admin_bulk_posts_failed",
            "Error in restoring the item from Trash."
        )
    );
    // Without Undo the reference still removes the core callback.
    assert_eq!(
        world.fired(),
        [
            "without_posted_body:enter",
            "current_screen",
            "untrash:3",
            "previous_status_on_untrash:false",
            "without_posted_body:exit"
        ]
    );
}

#[test]
fn bulk_untrash_forbidden_still_removes_callback() {
    let world = world();
    world.identity.refused_ids.borrow_mut().push(3);
    let reply = bulk(
        &world,
        map(&[
            ("postType", s("post")),
            ("action", s("untrash")),
            ("ids", ints(&[3])),
            ("undo", Value::Bool(true)),
        ]),
    );
    assert_eq!(
        handler_error(reply),
        err(
            403,
            "admin_bulk_posts_forbidden",
            "Sorry, you are not allowed to restore this item from the Trash."
        )
    );
    assert_eq!(world.post_writes.count("untrash"), 0);
    assert!(
        world
            .fired()
            .contains(&"previous_status_on_untrash:false".to_owned())
    );
}

#[test]
fn bulk_untrash_without_post_editing_restores() {
    let world = world();
    world.unbind("post-editing");
    let reply = bulk(
        &world,
        map(&[
            ("postType", s("post")),
            ("action", s("untrash")),
            ("ids", ints(&[3])),
        ]),
    );
    assert_eq!(redirect_of(reply), "edit.php?paged=1&untrashed=1");
    // R-7A3: the route did not add the core callback and has nothing to remove it with.
    assert!(
        !world
            .fired()
            .iter()
            .any(|h| h.starts_with("previous_status_on_untrash"))
    );
}

#[test]
fn bulk_untrash_undo_without_post_editing_501() {
    let world = world();
    world.unbind("post-editing");
    let reply = bulk(
        &world,
        map(&[
            ("postType", s("post")),
            ("action", s("untrash")),
            ("ids", ints(&[3])),
            ("undo", Value::Bool(true)),
        ]),
    );
    assert_eq!(unavailable(reply), "post-editing");
    assert_eq!(world.post_writes.count("untrash"), 0);
}

#[test]
fn bulk_delete_attachment_through_attachments() {
    let world = world();
    let reply = bulk(
        &world,
        map(&[
            ("postType", s("post")),
            ("action", s("delete")),
            ("ids", ints(&[3, 9])),
        ]),
    );
    assert_eq!(redirect_of(reply), "edit.php?paged=1&deleted=2");
    assert_eq!(*world.post_writes.calls.borrow(), ["delete:3:false"]);
    assert_eq!(
        *world.attachments.calls.borrow(),
        ["attachment_delete:9:false"]
    );
}

#[test]
fn bulk_delete_attachment_failed_500() {
    let world = world();
    world.attachments.falsy.borrow_mut().push(9);
    let reply = bulk(
        &world,
        map(&[
            ("postType", s("post")),
            ("action", s("delete")),
            ("ids", ints(&[9, 3])),
        ]),
    );
    assert_eq!(
        handler_error(reply),
        err(
            500,
            "admin_bulk_posts_failed",
            "Error in deleting the attachment."
        )
    );
    assert!(world.post_writes.calls.borrow().is_empty());
}

#[test]
fn bulk_delete_with_attachment_media_unbound_501() {
    let world = world();
    world.unbind("media");
    let reply = bulk(
        &world,
        map(&[
            ("postType", s("post")),
            ("action", s("delete")),
            ("ids", ints(&[3, 9])),
        ]),
    );
    assert_eq!(unavailable(reply), "media");
    assert!(world.post_writes.calls.borrow().is_empty());
    assert!(world.bulk.screens.borrow().is_empty());
}

#[test]
fn bulk_delete_posts_unbound_501_nothing_read() {
    let world = World::with_types();
    world.identity.allow(&["edit_posts", "delete_post"]);
    let world = Rc::new(World {
        posts_unbound: true,
        ..world
    });
    let reply = bulk(
        &world,
        map(&[
            ("postType", s("post")),
            ("action", s("delete")),
            ("ids", ints(&[3])),
        ]),
    );
    assert_eq!(unavailable(reply), "posts");
    assert_eq!(world.posts.reads.get(), 0);
}

#[test]
fn bulk_delete_all_uses_list_status() {
    let world = world();
    *world.editing.to_empty.borrow_mut() = vec![3, 5];
    let reply = bulk(
        &world,
        map(&[
            ("postType", s("post")),
            ("action", s("delete_all")),
            ("ids", ints(&[4])),
            ("list", map(&[("post_status", s("trash"))])),
        ]),
    );
    assert_eq!(
        redirect_of(reply),
        "edit.php?post_status=trash&paged=1&deleted=2"
    );
    assert_eq!(
        *world.editing.emptied.borrow(),
        [("post".to_owned(), "trash".to_owned())]
    );
    assert_eq!(
        *world.post_writes.calls.borrow(),
        ["delete:3:false", "delete:5:false"]
    );
}

#[test]
fn bulk_delete_all_unknown_status_no_ids() {
    let world = world();
    *world.editing.to_empty.borrow_mut() = vec![3];
    let reply = bulk(
        &world,
        map(&[
            ("postType", s("post")),
            ("action", s("delete_all")),
            ("emptyStatus", s("bogus")),
        ]),
    );
    assert_eq!(redirect_of(reply), "edit.php?paged=1");
    assert!(world.editing.emptied.borrow().is_empty());
    assert!(world.post_writes.calls.borrow().is_empty());
    assert!(world.bulk.screens.borrow().is_empty());
}

#[test]
fn bulk_delete_all_strips_status() {
    let world = world();
    let reply = bulk(
        &world,
        map(&[
            ("postType", s("post")),
            ("action", s("delete_all")),
            ("emptyStatus", s("tr<ash>")),
            ("list", map(&[("post_status", s("draft"))])),
        ]),
    );
    assert_eq!(redirect_of(reply), "edit.php?post_status=draft&paged=1");
    assert_eq!(
        *world.editing.emptied.borrow(),
        [("post".to_owned(), "trash".to_owned())]
    );
}

#[test]
fn bulk_delete_all_unbound_post_editing_501() {
    let world = world();
    world.unbind("post-editing");
    let reply = bulk(
        &world,
        map(&[
            ("postType", s("post")),
            ("action", s("delete_all")),
            ("emptyStatus", s("trash")),
        ]),
    );
    assert_eq!(unavailable(reply), "post-editing");
    assert!(world.editing.emptied.borrow().is_empty());
    assert!(world.post_writes.calls.borrow().is_empty());
    assert!(world.bulk.screens.borrow().is_empty());
}

#[test]
fn bulk_delete_all_unbound_post_editing_unknown_status_redirects() {
    let world = world();
    world.unbind("post-editing");
    let reply = bulk(
        &world,
        map(&[
            ("postType", s("post")),
            ("action", s("delete_all")),
            ("emptyStatus", s("bogus")),
        ]),
    );
    // As the reference: the status is checked first, so there is nothing to empty and nothing unbound is called.
    assert_eq!(redirect_of(reply), "edit.php?paged=1");
    assert!(world.editing.emptied.borrow().is_empty());
    assert!(world.post_writes.calls.borrow().is_empty());
    assert!(world.bulk.screens.borrow().is_empty());
}

#[test]
fn bulk_edit_fields_never_empty() {
    let world = world();
    let reply = bulk(
        &world,
        map(&[
            ("postType", s("post")),
            ("action", s("edit")),
            ("ids", ints(&[3])),
        ]),
    );
    assert_eq!(
        redirect_of(reply),
        "edit.php?paged=1&updated=0&skipped=0&locked=0"
    );
    assert_eq!(
        *world.editing.bulk_edits.borrow(),
        [PhpValue::Array(vec![
            (key("_status"), text("-1")),
            // wp_admin_bulk_posts() sets `post` to its ids, integers, over the route's strings.
            (
                key("post"),
                PhpValue::Array(vec![(PhpKey::Int(0), PhpValue::Int(3))])
            ),
            (key("post_type"), text("post")),
            (key("bulk_edit"), text("Update")),
        ])]
    );
}

#[test]
fn bulk_edit_keeps_only_the_forms_fields_slashed() {
    let world = world();
    let reply = bulk(
        &world,
        map(&[
            ("postType", s("post")),
            ("action", s("edit")),
            ("ids", ints(&[3, 4])),
            (
                "fields",
                map(&[
                    ("post_author", s("O'Neil")),
                    ("post_title", s("ignored")),
                    ("_status", s("draft")),
                    ("post", ints(&[99])),
                    ("post_category", ints(&[2])),
                ]),
            ),
        ]),
    );
    redirect_of(reply);
    assert_eq!(
        *world.editing.bulk_edits.borrow(),
        [PhpValue::Array(vec![
            (key("_status"), text("draft")),
            (key("post_author"), text("O\\'Neil")),
            (
                key("post_category"),
                PhpValue::Array(vec![(PhpKey::Int(0), text("2"))])
            ),
            (
                key("post"),
                PhpValue::Array(vec![
                    (PhpKey::Int(0), PhpValue::Int(3)),
                    (PhpKey::Int(1), PhpValue::Int(4))
                ])
            ),
            (key("post_type"), text("post")),
            (key("bulk_edit"), text("Update")),
        ])]
    );
}

#[test]
fn bulk_edit_field_shape_400() {
    let world = world();
    let reply = bulk(
        &world,
        map(&[
            ("postType", s("post")),
            ("action", s("edit")),
            ("ids", ints(&[3])),
            ("fields", map(&[("tax_input", s("x"))])),
        ]),
    );
    assert_eq!(
        handler_error(reply),
        err(
            400,
            "rest_invalid_param",
            "The field tax_input does not have the form's shape."
        )
    );
    assert!(world.editing.bulk_edits.borrow().is_empty());
}

#[test]
fn bulk_edit_counts() {
    let world = world();
    *world.editing.bulk_done.borrow_mut() = BulkEditDone {
        updated: vec![3, 4],
        skipped: Vec::new(),
        locked: vec![5],
    };
    let reply = bulk(
        &world,
        map(&[
            ("postType", s("post")),
            ("action", s("edit")),
            ("ids", ints(&[3, 4, 5])),
        ]),
    );
    assert_eq!(
        redirect_of(reply),
        "edit.php?paged=1&updated=2&skipped=0&locked=1"
    );
}

#[test]
fn bulk_edit_died_answers_as_a_die() {
    let world = world();
    *world.editing.bulk_refuse.borrow_mut() = Some(EditRefused::Died {
        message: "<p>Sorry &amp; no.</p>".to_owned(),
        status: 200,
    });
    let reply = bulk(
        &world,
        map(&[
            ("postType", s("post")),
            ("action", s("edit")),
            ("ids", ints(&[3])),
        ]),
    );
    assert_eq!(
        handler_error(reply),
        err(500, "wp_die", "<p>Sorry &amp; no.</p>")
    );
}

#[test]
fn bulk_edit_unbound_post_editing_501() {
    let world = world();
    world.unbind("post-editing");
    let reply = bulk(
        &world,
        map(&[
            ("postType", s("post")),
            ("action", s("edit")),
            ("ids", ints(&[3])),
        ]),
    );
    assert_eq!(unavailable(reply), "post-editing");
}

#[test]
fn bulk_plugin_redirect_captured() {
    let world = world();
    *world.bulk.handler.borrow_mut() = BulkHandler::Redirect("edit.php?acme=1".to_owned());
    let reply = bulk(
        &world,
        map(&[
            ("postType", s("post")),
            ("action", s("acme")),
            ("ids", ints(&[3])),
        ]),
    );
    assert_eq!(redirect_of(reply), "edit.php?acme=1");
    assert_eq!(
        world.fired(),
        [
            "without_posted_body:enter",
            "current_screen",
            "handle_bulk_actions-edit-post",
            "without_posted_body:exit"
        ]
    );
}

#[test]
fn bulk_plugin_string_result() {
    let world = world();
    *world.bulk.handler.borrow_mut() = BulkHandler::Answer(s(
        "https://example.test/wp-admin/edit.php?paged=1&action=acme&post=3&done=1",
    ));
    let reply = bulk(
        &world,
        map(&[
            ("postType", s("post")),
            ("action", s("acme")),
            ("ids", ints(&[3])),
        ]),
    );
    assert_eq!(redirect_of(reply), "edit.php?paged=1&done=1");
}

#[test]
fn bulk_plugin_error_isolated() {
    let world = world();
    *world.bulk.handler.borrow_mut() = BulkHandler::Fails;
    let reply = bulk(
        &world,
        map(&[
            ("postType", s("post")),
            ("action", s("acme")),
            ("ids", ints(&[3, 0, 4])),
        ]),
    );
    assert_eq!(redirect_of(reply), "edit.php?paged=1");
    assert_eq!(
        *world.bulk.applied.borrow(),
        [vec![
            s("https://example.test/wp-admin/edit.php?paged=1"),
            s("acme"),
            ints(&[3, 4]),
        ]]
    );
}

#[test]
fn bulk_plugin_wp_error_is_a_fatal() {
    let world = world();
    *world.bulk.handler.borrow_mut() = BulkHandler::Error(AdminError::Handler {
        code: "acme_refused".to_owned(),
        message: "<b>No</b> &amp;lt;".to_owned(),
        status: 409,
    });
    let reply = bulk(
        &world,
        map(&[
            ("postType", s("post")),
            ("action", s("acme")),
            ("ids", ints(&[3])),
        ]),
    );
    // `(string)` of a WP_Error throws in PHP 8; nothing catches it, so WordPress's fatal error handler answers.
    assert_eq!(
        handler_error(reply),
        err(
            500,
            "internal_server_error",
            "There has been a critical error on this website."
        )
    );
}

#[test]
fn bulk_plugin_redirect_then_error_is_a_fatal() {
    // `wp_admin_bulk_in_screen()` is try/finally with no catch: the later handler's throw wins, the earlier
    // handler's captured redirect is lost.
    let world = world();
    *world.bulk.handler.borrow_mut() = BulkHandler::RedirectThenError(
        "edit.php?acme=1".to_owned(),
        AdminError::Handler {
            code: "acme_refused".to_owned(),
            message: "No".to_owned(),
            status: 400,
        },
    );
    let reply = bulk(
        &world,
        map(&[
            ("postType", s("post")),
            ("action", s("acme")),
            ("ids", ints(&[3])),
        ]),
    );
    assert_eq!(
        handler_error(reply),
        err(
            500,
            "internal_server_error",
            "There has been a critical error on this website."
        )
    );
}

#[test]
fn bulk_page_sendback_post_type_first() {
    let world = world();
    let reply = bulk(
        &world,
        map(&[
            ("postType", s("page")),
            ("action", s("-1")),
            ("list", map(&[("orderby", s("title"))])),
        ]),
    );
    assert_eq!(
        redirect_of(reply),
        "edit.php?post_type=page&orderby=title&paged=1"
    );
}

#[test]
fn bulk_screen_query_has_post_type_for_pages() {
    let world = world();
    world.posts.add(8, "page");
    let reply = bulk(
        &world,
        map(&[
            ("postType", s("page")),
            ("action", s("trash")),
            ("ids", ints(&[8])),
            (
                "list",
                map(&[
                    ("orderby", s("title")),
                    ("trashed", s("1")),
                    ("m", Value::List(vec![])),
                ]),
            ),
        ]),
    );
    assert_eq!(
        redirect_of(reply),
        "edit.php?post_type=page&orderby=title&paged=1&trashed=1&ids=8&locked=0"
    );
    assert_eq!(
        *world.bulk.screens.borrow(),
        [(
            "edit-page".to_owned(),
            vec![
                ("orderby".to_owned(), "title".to_owned()),
                ("post_type".to_owned(), "page".to_owned()),
            ],
            None
        )]
    );
}

#[test]
fn bulk_screen_query_of_posts_has_no_post_type() {
    let world = world();
    let reply = bulk(
        &world,
        map(&[
            ("postType", s("post")),
            ("action", s("trash")),
            ("ids", ints(&[3])),
            ("list", map(&[("post_status", s("draft"))])),
        ]),
    );
    redirect_of(reply);
    assert_eq!(
        world.bulk.screens.borrow()[0].1,
        [("post_status".to_owned(), "draft".to_owned())]
    );
}

#[test]
fn bulk_attachment_type_400() {
    let world = world();
    let reply = bulk(
        &world,
        map(&[
            ("postType", s("attachment")),
            ("action", s("trash")),
            ("ids", ints(&[9])),
        ]),
    );
    assert_eq!(
        handler_error(reply),
        err(400, "rest_invalid_post_type", "Invalid post type.")
    );
    assert!(world.post_writes.calls.borrow().is_empty());
}

#[test]
fn bulk_missing_action_400() {
    let world = world();
    let reply = bulk(&world, map(&[("postType", s("post"))])).unwrap();
    assert_eq!(reply.status, 400);
    assert_eq!(
        reply.body.get("code"),
        Some(&s("rest_missing_callback_param"))
    );
}
