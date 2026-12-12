//! `media/bulk`: the Media Library's bulk actions, as `WP_REST_Admin_Media_Controller::bulk_items()` runs them
//! (`wp_admin_bulk_media()` in the `upload` screen; the reference cases of `wpAdminMediaWrites.php` and
//! `rest-admin-media-controller.php`).

mod support;

use std::rc::Rc;

use speedyspec_admin_contracts::{AdminError, AdminReply};
use speedyspec_admin_media::{MEDIA_BULK, media_operations};
use speedyspec_admin_shell::ShellFailure;
use speedyspec_operation_contracts::Value;
use support::fakes::{ADMIN, BulkHandler, World, call, s};

fn map(entries: &[(&str, Value)]) -> Value {
    Value::map(entries.iter().map(|(k, v)| (*k, v.clone())))
}

fn ints(ids: &[i64]) -> Value {
    Value::List(ids.iter().map(|id| Value::Int(*id)).collect())
}

/// A world with attachments 3 and 4, a user who may upload and delete them, `media` bound.
fn world() -> Rc<World> {
    let world = World::with_types();
    for id in [3, 4] {
        world.posts.add(id, "attachment");
    }
    world
        .identity
        .allow(&["upload_files", "delete_post", "edit_post"]);
    world.bind(&["media"]);
    Rc::new(world)
}

fn bulk(world: &Rc<World>, body: Value) -> Result<AdminReply, AdminError> {
    let operations = media_operations(world.factory());
    let operation = operations
        .iter()
        .find(|o| o.route.as_str() == MEDIA_BULK)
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
        other => panic!("not unavailable: {other:?}"),
    }
}

#[test]
fn media_bulk_arguments_before_permission() {
    let world = world();
    let mut signed_out = call(map(&[]), &[], &[]);
    signed_out.user = None;
    let operations = media_operations(world.factory());
    let operation = operations
        .iter()
        .find(|o| o.route.as_str() == MEDIA_BULK)
        .unwrap();
    let reply = operation.handler.handle(&signed_out).unwrap();
    assert_eq!(reply.status, 400);
    assert_eq!(
        reply.body.get("code"),
        Some(&s("rest_missing_callback_param"))
    );
    signed_out.body = map(&[("action", s("trash"))]);
    assert_eq!(handler_error(operation.handler.handle(&signed_out)).0, 401);
    world.identity.allow(&[]);
    assert_eq!(
        handler_error(bulk(&world, map(&[("action", s("trash"))]))),
        err(
            403,
            "rest_forbidden",
            "Sorry, you are not allowed to upload files."
        )
    );
    assert!(world.bulk.screens.borrow().is_empty());
}

#[test]
fn media_bulk_no_action_location() {
    let world = world();
    for action in ["", "-1"] {
        let reply = bulk(&world, map(&[("action", s(action)), ("ids", ints(&[3]))]));
        assert_eq!(redirect_of(reply), "upload.php");
    }
    assert!(world.bulk.screens.borrow().is_empty());
    assert!(world.post_writes.calls.borrow().is_empty());
    assert!(world.attachments.calls.borrow().is_empty());
}

#[test]
fn media_bulk_no_action_keeps_the_list() {
    let world = world();
    let reply = bulk(
        &world,
        map(&[
            ("action", s("-1")),
            ("list", map(&[("mode", s("list")), ("trashed", s("1"))])),
        ]),
    );
    assert_eq!(redirect_of(reply), "upload.php?mode=list");
}

#[test]
fn media_bulk_trash_counts() {
    let world = world();
    let reply = bulk(
        &world,
        map(&[("action", s("trash")), ("ids", ints(&[3, 4]))]),
    );
    assert_eq!(redirect_of(reply), "upload.php?trashed=2&ids=3,4");
    assert_eq!(*world.post_writes.calls.borrow(), ["trash:3", "trash:4"]);
    assert_eq!(
        world
            .identity
            .checks
            .borrow()
            .iter()
            .filter(|(cap, _)| cap == "delete_post")
            .map(|(_, args)| args.clone())
            .collect::<Vec<_>>(),
        [vec![Value::Int(3)], vec![Value::Int(4)]]
    );
}

#[test]
fn media_bulk_trash_failed_500() {
    let world = world();
    world.post_writes.falsy.borrow_mut().push(4);
    assert_eq!(
        handler_error(bulk(
            &world,
            map(&[("action", s("trash")), ("ids", ints(&[3, 4]))])
        )),
        err(
            500,
            "admin_bulk_media_failed",
            "Error in moving the item to Trash."
        )
    );
    assert_eq!(*world.post_writes.calls.borrow(), ["trash:3", "trash:4"]);
}

#[test]
fn media_bulk_untrash_counts_and_refusals() {
    let world = world();
    let reply = bulk(
        &world,
        map(&[("action", s("untrash")), ("ids", ints(&[3, 4]))]),
    );
    assert_eq!(redirect_of(reply), "upload.php?untrashed=2");

    world.identity.refused_ids.borrow_mut().push(4);
    assert_eq!(
        handler_error(bulk(
            &world,
            map(&[("action", s("untrash")), ("ids", ints(&[3, 4]))])
        )),
        err(
            403,
            "admin_bulk_media_forbidden",
            "Sorry, you are not allowed to restore this item from the Trash."
        )
    );
    world.identity.refused_ids.borrow_mut().clear();
    world.post_writes.falsy.borrow_mut().push(3);
    assert_eq!(
        handler_error(bulk(
            &world,
            map(&[("action", s("untrash")), ("ids", ints(&[3]))])
        )),
        err(
            500,
            "admin_bulk_media_failed",
            "Error in restoring the item from Trash."
        )
    );
}

#[test]
fn media_bulk_trash_forbidden_message() {
    let world = world();
    world.identity.refused_ids.borrow_mut().push(3);
    assert_eq!(
        handler_error(bulk(
            &world,
            map(&[("action", s("trash")), ("ids", ints(&[3]))])
        )),
        err(
            403,
            "admin_bulk_media_forbidden",
            "Sorry, you are not allowed to move this item to the Trash."
        )
    );
    assert!(world.post_writes.calls.borrow().is_empty());
}

#[test]
fn media_bulk_delete_stops_at_first_forbidden() {
    let world = world();
    world.identity.refused_ids.borrow_mut().push(4);
    assert_eq!(
        handler_error(bulk(
            &world,
            map(&[("action", s("delete")), ("ids", ints(&[3, 4]))])
        )),
        err(
            403,
            "admin_bulk_media_forbidden",
            "Sorry, you are not allowed to delete this item."
        )
    );
    assert_eq!(
        *world.attachments.calls.borrow(),
        ["attachment_delete:3:false"]
    );
}

#[test]
fn media_bulk_delete_never_forces() {
    let world = world();
    let reply = bulk(&world, map(&[("action", s("delete")), ("ids", ints(&[3]))]));
    assert_eq!(redirect_of(reply), "upload.php?deleted=1");
    assert_eq!(
        *world.attachments.calls.borrow(),
        ["attachment_delete:3:false"]
    );
    assert!(world.post_writes.calls.borrow().is_empty());
}

#[test]
fn media_bulk_delete_failed_500() {
    let world = world();
    world.attachments.falsy.borrow_mut().push(3);
    assert_eq!(
        handler_error(bulk(
            &world,
            map(&[("action", s("delete")), ("ids", ints(&[3, 4]))])
        )),
        err(
            500,
            "admin_bulk_media_failed",
            "Error in deleting the attachment."
        )
    );
    assert_eq!(
        *world.attachments.calls.borrow(),
        ["attachment_delete:3:false"]
    );
}

#[test]
fn media_bulk_delete_all_trash_ids() {
    let world = world();
    *world.attachments.in_trash.borrow_mut() = vec![7, 8];
    let reply = bulk(
        &world,
        map(&[("action", s("delete_all")), ("ids", ints(&[3]))]),
    );
    assert_eq!(redirect_of(reply), "upload.php?deleted=2");
    assert_eq!(
        *world.attachments.calls.borrow(),
        [
            "trash_ids",
            "attachment_delete:7:false",
            "attachment_delete:8:false"
        ]
    );
}

#[test]
fn media_bulk_delete_unbound_501_no_screen() {
    let world = world();
    world.unbind("media");
    for action in ["delete", "delete_all"] {
        let reply = bulk(&world, map(&[("action", s(action)), ("ids", ints(&[3]))]));
        assert_eq!(unavailable(reply), "media");
    }
    assert!(world.bulk.screens.borrow().is_empty());
    assert!(world.attachments.calls.borrow().is_empty());
    assert!(!world.fired().contains(&"current_screen".to_owned()));
}

#[test]
fn media_bulk_trash_unbound_posts_501_no_screen() {
    let mut world = World::with_types();
    world.identity.allow(&["upload_files", "delete_post"]);
    world.posts_unbound = true;
    let world = Rc::new(world);
    for action in ["trash", "untrash"] {
        let reply = bulk(&world, map(&[("action", s(action)), ("ids", ints(&[3]))]));
        assert_eq!(unavailable(reply), "posts");
    }
    assert!(world.bulk.screens.borrow().is_empty());
    assert!(world.post_writes.calls.borrow().is_empty());
}

#[test]
fn media_bulk_empty_ids_enters_screen_returns_location() {
    let world = world();
    for action in ["trash", "untrash", "delete"] {
        let reply = bulk(&world, map(&[("action", s(action)), ("ids", ints(&[0]))]));
        assert_eq!(redirect_of(reply), "upload.php");
    }
    assert_eq!(world.bulk.screens.borrow().len(), 3);
    assert!(world.post_writes.calls.borrow().is_empty());
    assert!(world.attachments.calls.borrow().is_empty());
}

#[test]
fn media_bulk_screen_is_upload() {
    let world = world();
    let reply = bulk(
        &world,
        map(&[
            ("action", s("trash")),
            ("ids", ints(&[3])),
            (
                "list",
                map(&[
                    ("mode", s("list")),
                    ("trashed", s("1")),
                    ("_wpnonce", s("x")),
                    ("m", Value::Int(0)),
                    ("deep", map(&[("a", s("b"))])),
                ]),
            ),
        ]),
    );
    assert_eq!(
        redirect_of(reply),
        "upload.php?mode=list&m=0&trashed=1&ids=3"
    );
    assert_eq!(
        *world.bulk.screens.borrow(),
        [(
            "upload".to_owned(),
            vec![
                ("mode".to_owned(), "list".to_owned()),
                ("m".to_owned(), "0".to_owned())
            ],
            None
        )]
    );
    assert_eq!(*world.write_scope.used.borrow(), ["without_posted_body"]);
}

#[test]
fn media_bulk_plugin_action_through_the_filter() {
    let world = world();
    *world.bulk.handler.borrow_mut() =
        BulkHandler::Answer(s(&format!("{ADMIN}upload.php?acme_done=1")));
    let reply = bulk(
        &world,
        map(&[("action", s("acme_mark")), ("ids", ints(&[3]))]),
    );
    assert_eq!(redirect_of(reply), "upload.php?acme_done=1");
    assert_eq!(
        *world.bulk.applied.borrow(),
        [vec![
            s(&format!("{ADMIN}upload.php")),
            s("acme_mark"),
            ints(&[3])
        ]]
    );
    assert_eq!(
        world.fired(),
        [
            "without_posted_body:enter",
            "current_screen",
            "handle_bulk_actions-upload",
            "without_posted_body:exit"
        ]
    );
}

#[test]
fn media_bulk_plugin_redirect_captured() {
    let world = world();
    *world.bulk.handler.borrow_mut() =
        BulkHandler::Redirect(format!("{ADMIN}upload.php?redirected=1"));
    let reply = bulk(
        &world,
        map(&[("action", s("acme_mark")), ("ids", ints(&[3]))]),
    );
    assert_eq!(redirect_of(reply), "upload.php?redirected=1");
}

#[test]
fn media_bulk_plugin_error_is_a_fatal() {
    let world = world();
    *world.bulk.handler.borrow_mut() = BulkHandler::Error(AdminError::Handler {
        code: "acme".to_owned(),
        message: "No.".to_owned(),
        status: 400,
    });
    assert_eq!(
        handler_error(bulk(
            &world,
            map(&[("action", s("acme_mark")), ("ids", ints(&[3]))])
        )),
        err(
            500,
            "internal_server_error",
            "There has been a critical error on this website."
        )
    );
}

#[test]
fn media_bulk_plugin_redirect_then_error_is_a_fatal() {
    // `wp_admin_bulk_in_screen()` is try/finally with no catch: the later handler's throw wins, the earlier
    // handler's captured redirect is lost.
    let world = world();
    *world.bulk.handler.borrow_mut() = BulkHandler::RedirectThenError(
        format!("{ADMIN}upload.php?redirected=1"),
        AdminError::Handler {
            code: "acme".to_owned(),
            message: "No.".to_owned(),
            status: 400,
        },
    );
    assert_eq!(
        handler_error(bulk(
            &world,
            map(&[("action", s("acme_mark")), ("ids", ints(&[3]))])
        )),
        err(
            500,
            "internal_server_error",
            "There has been a critical error on this website."
        )
    );
}

#[test]
fn media_bulk_undo_ignored() {
    let world = world();
    for undo in [true, false] {
        let reply = bulk(
            &world,
            map(&[
                ("action", s("untrash")),
                ("ids", ints(&[3])),
                ("undo", Value::Bool(undo)),
            ]),
        );
        assert_eq!(redirect_of(reply), "upload.php?untrashed=1");
    }
    // `post-editing` is unbound: nothing but the restore is called.
    assert_eq!(
        *world.post_writes.calls.borrow(),
        ["untrash:3", "untrash:3"]
    );
}

#[test]
fn media_bulk_attach_takes_the_parent() {
    let world = world();
    world.posts.add(10, "post");
    let reply = bulk(
        &world,
        map(&[
            ("action", s("attach")),
            ("ids", ints(&[3])),
            ("parentId", Value::Int(10)),
        ]),
    );
    assert_eq!(redirect_of(reply), "upload.php?attached=1");
    assert_eq!(
        *world.attachments.calls.borrow(),
        ["set_parent:3:10", "clean_cache:3"]
    );
}

#[test]
fn media_bulk_attach_action_die_answers_wp_die() {
    let world = world();
    world.posts.add(10, "post");
    *world.hooks.fail.borrow_mut() = Some((
        "wp_media_attach_action".to_owned(),
        ShellFailure::Died {
            message: "Stop.".to_owned(),
            status: 409,
        },
    ));
    assert_eq!(
        handler_error(bulk(
            &world,
            map(&[
                ("action", s("attach")),
                ("ids", ints(&[3, 4])),
                ("parentId", Value::Int(10)),
            ]),
        )),
        err(409, "wp_die", "Stop.")
    );
    assert_eq!(*world.attachments.calls.borrow(), ["set_parent:3,4:10"]);
}
