//! `posts/{id}/(trash|untrash|delete)`: the Posts list's row actions, as
//! `WP_REST_Admin_Posts_Controller::action_item()` runs them (`wp_admin_post_handler_redirect()` before
//! `wp_admin_run_post_handler()`, inside `_wp_admin_without_posted_body()`; the reference cases of
//! `rest-admin-posts-controller.php`).

mod support;

use std::rc::Rc;

use speedyspec_admin::{MemoryPageRegistry, MemoryRouteRegistry};
use speedyspec_admin_contracts::{AdminError, AdminReply, RouteHandler, RouteRegistry};
use speedyspec_admin_posts::{POSTS_ACTION, posts_registrar};
use speedyspec_operation_contracts::Value;
use support::fakes::{World, call, s};

/// A world with post 5 (`post`) and attachment 9, an editor who may delete them, `post-editing`, `users` and `media`
/// bound.
fn world() -> Rc<World> {
    let world = World::with_types();
    world.posts.add(5, "post");
    world.posts.add(9, "attachment");
    world.identity.allow(&["delete_post"]);
    world.bind(&["post-editing", "users", "media"]);
    Rc::new(world)
}

fn run(world: &Rc<World>, id: &str, action: &str, body: Value) -> Result<AdminReply, AdminError> {
    let (pages, routes) = (MemoryPageRegistry::new(), MemoryRouteRegistry::new());
    posts_registrar(world.factory())(&pages, &routes);
    let route = routes
        .routes()
        .into_iter()
        .find(|r| r.name.as_str() == POSTS_ACTION)
        .expect("the action route");
    let RouteHandler::Plain(handler) = route.handler else {
        panic!("the action route is a plain route");
    };
    handler.handle(&call(body, &[], &[("id", s(id)), ("action", s(action))]))
}

fn with_referer(referer: &str) -> Value {
    Value::map([("referer", s(referer))])
}

fn none() -> Value {
    Value::map(Vec::<(&str, Value)>::new())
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

#[test]
fn action_trash_redirect_default() {
    let world = world();
    let reply = run(&world, "5", "trash", none()).unwrap();
    assert_eq!(
        reply.body,
        Value::map([
            ("redirect", s("edit.php?post_type=post&trashed=1&ids=5")),
            ("location", Value::Null),
        ])
    );
    assert_eq!(*world.post_writes.calls.borrow(), ["trash:5"]);
    assert_eq!(*world.write_scope.used.borrow(), ["without_posted_body"]);
    // The write runs inside the bracket.
    assert_eq!(
        world.fired(),
        [
            "without_posted_body:enter",
            "trash:5",
            "without_posted_body:exit"
        ]
    );
}

#[test]
fn action_delete_referer_kept() {
    let world = world();
    let reply = run(
        &world,
        "5",
        "delete",
        with_referer("edit.php?post_status=trash&deleted=3"),
    );
    assert_eq!(redirect_of(reply), "edit.php?post_status=trash&deleted=1");
}

#[test]
fn action_untrash_referer_drops_message_args() {
    let world = world();
    let reply = run(
        &world,
        "5",
        "untrash",
        with_referer("edit.php?post_status=trash&trashed=2&ids=3,4&untrashed=1&paged=2"),
    );
    assert_eq!(
        redirect_of(reply),
        "edit.php?post_status=trash&paged=2&untrashed=1&ids=5"
    );
}

#[test]
fn action_referer_post_php_uses_default() {
    for referer in [
        "post.php?post=5&action=edit",
        "post-new.php",
        "https://example.test/wp-admin/post.php?post=5&action=edit",
    ] {
        let world = world();
        let reply = run(&world, "5", "trash", with_referer(referer));
        assert_eq!(
            redirect_of(reply),
            "edit.php?post_type=post&trashed=1&ids=5",
            "{referer}"
        );
    }
}

#[test]
fn action_referer_relative_made_admin() {
    let world = world();
    let reply = run(
        &world,
        "5",
        "trash",
        with_referer("edit.php?post_status=draft"),
    );
    assert_eq!(
        redirect_of(reply),
        "edit.php?post_status=draft&trashed=1&ids=5"
    );

    // A path from the root is not made relative to the admin: it is checked as it is, and a hostless root path
    // passes `wp_validate_redirect()` (its host check runs only when there is a host), so it is kept (the redirect target then reads it relative to the admin).
    let world = self::world();
    let reply = run(
        &world,
        "5",
        "trash",
        with_referer("/wp-admin/edit.php?post_status=draft"),
    );
    assert_eq!(
        redirect_of(reply),
        "edit.php?post_status=draft&trashed=1&ids=5"
    );
}

#[test]
fn action_referer_offsite_uses_default() {
    for referer in ["//evil.example/x", "https://evil.example/wp-admin/"] {
        let world = world();
        let reply = run(&world, "5", "trash", with_referer(referer));
        assert_eq!(
            redirect_of(reply),
            "edit.php?post_type=post&trashed=1&ids=5",
            "{referer}"
        );
    }
}

#[test]
fn action_attachment_redirect_upload_php() {
    let world = world();
    let reply = run(&world, "9", "delete", none());
    assert_eq!(redirect_of(reply), "upload.php?deleted=1");

    let world = self::world();
    let reply = run(&world, "9", "trash", with_referer("post.php?post=9"));
    assert_eq!(redirect_of(reply), "upload.php?trashed=1&ids=9");
}

#[test]
fn action_trash_locked_409_raw_name() {
    let world = world();
    world.locks.holder.set(Some(7));
    world.users.names.borrow_mut().insert(7, "A & B".to_owned());
    let reply = run(&world, "5", "trash", none());
    assert_eq!(
        handler_error(reply),
        err(
            409,
            "admin_post_handler_locked",
            "You cannot move this item to the Trash. A & B is currently editing."
        )
    );
    assert!(world.post_writes.calls.borrow().is_empty());
}

#[test]
fn action_trash_locked_through_php_sprintf() {
    let world = world();
    world.helpers.translations.borrow_mut().insert(
        "You cannot move this item to the Trash. %s is currently editing.".to_owned(),
        "[%-7s] is editing.".to_owned(),
    );
    world.locks.holder.set(Some(7));
    world.users.names.borrow_mut().insert(7, "A & B".to_owned());
    let reply = run(&world, "5", "trash", none());
    assert_eq!(
        handler_error(reply),
        err(409, "admin_post_handler_locked", "[A & B  ] is editing.")
    );
}

#[test]
fn action_trash_locked_sprintf_throw_500() {
    let world = world();
    world.helpers.translations.borrow_mut().insert(
        "You cannot move this item to the Trash. %s is currently editing.".to_owned(),
        "%s and %s".to_owned(),
    );
    world.locks.holder.set(Some(7));
    world.users.names.borrow_mut().insert(7, "A & B".to_owned());
    let reply = run(&world, "5", "trash", none());
    assert_eq!(
        handler_error(reply),
        err(
            500,
            "internal_server_error",
            "There has been a critical error on this website."
        )
    );
    assert!(world.post_writes.calls.borrow().is_empty());
}

#[test]
fn action_trash_locked_by_deleted_user() {
    let world = world();
    world.locks.holder.set(Some(8));
    let reply = run(&world, "5", "trash", none());
    assert_eq!(
        handler_error(reply),
        err(
            409,
            "admin_post_handler_locked",
            "You cannot move this item to the Trash.  is currently editing."
        )
    );
    assert!(world.post_writes.calls.borrow().is_empty());
}

#[test]
fn action_trash_locked_name_made_text_once() {
    let world = world();
    world.locks.holder.set(Some(7));
    world
        .users
        .names
        .borrow_mut()
        .insert(7, "<b>A</b> &amp;lt; B".to_owned());
    let reply = run(&world, "5", "trash", none());
    assert_eq!(
        handler_error(reply),
        err(
            409,
            "admin_post_handler_locked",
            "You cannot move this item to the Trash. A &lt; B is currently editing."
        )
    );
}

#[test]
fn action_delete_forces() {
    let world = world();
    let reply = run(&world, "5", "delete", none());
    assert_eq!(redirect_of(reply), "edit.php?post_type=post&deleted=1");
    assert_eq!(*world.post_writes.calls.borrow(), ["delete:5:true"]);
    assert!(world.attachments.calls.borrow().is_empty());
}

#[test]
fn action_delete_attachment_media_trash() {
    let world = world();
    world.attachments.media_trash.set(true);
    run(&world, "9", "delete", none()).unwrap();
    assert_eq!(
        *world.attachments.calls.borrow(),
        ["attachment_delete:9:false"]
    );
    assert!(world.post_writes.calls.borrow().is_empty());

    let world = self::world();
    run(&world, "9", "delete", none()).unwrap();
    assert_eq!(
        *world.attachments.calls.borrow(),
        ["attachment_delete:9:true"]
    );
}

#[test]
fn action_untrash_no_previous_status_callback() {
    let world = world();
    let reply = run(&world, "5", "untrash", none());
    assert_eq!(
        redirect_of(reply),
        "edit.php?post_type=post&untrashed=1&ids=5"
    );
    assert_eq!(*world.post_writes.calls.borrow(), ["untrash:5"]);
    assert!(
        !world
            .fired()
            .iter()
            .any(|f| f.starts_with("previous_status_on_untrash")),
        "{:?}",
        world.fired()
    );
}

#[test]
fn action_failed_500() {
    let cases = [
        ("5", "trash", "Error in moving the item to Trash."),
        ("5", "untrash", "Error in restoring the item from Trash."),
        ("5", "delete", "Error in deleting the item."),
        ("9", "delete", "Error in deleting the attachment."),
    ];
    for (id, action, message) in cases {
        let world = world();
        world.post_writes.falsy.borrow_mut().push(5);
        world.attachments.falsy.borrow_mut().push(9);
        let reply = run(&world, id, action, none());
        assert_eq!(
            handler_error(reply),
            err(500, "admin_post_handler_failed", message),
            "{action} {id}"
        );
    }
}

#[test]
fn action_invalid_type_400() {
    let world = world();
    world.posts.add(6, "ghost");
    let reply = run(&world, "6", "trash", none());
    assert_eq!(
        handler_error(reply),
        err(400, "admin_post_handler_invalid_type", "Invalid post type.")
    );
    assert!(world.post_writes.calls.borrow().is_empty());
}

#[test]
fn action_missing_post_410() {
    let world = world();
    let reply = run(&world, "77", "untrash", none());
    assert_eq!(
        handler_error(reply),
        err(
            410,
            "rest_post_invalid_id",
            "The item you are trying to restore from the Trash no longer exists."
        )
    );
}

#[test]
fn action_forbidden_403() {
    let world = world();
    world.identity.refused_ids.borrow_mut().push(5);
    let reply = run(&world, "5", "delete", none());
    assert_eq!(
        handler_error(reply),
        err(
            403,
            "admin_post_handler_forbidden",
            "Sorry, you are not allowed to delete this item."
        )
    );
    assert!(world.post_writes.calls.borrow().is_empty());
}

#[test]
fn action_signed_out_401() {
    let world = world();
    let (pages, routes) = (MemoryPageRegistry::new(), MemoryRouteRegistry::new());
    posts_registrar(world.factory())(&pages, &routes);
    let route = routes
        .routes()
        .into_iter()
        .find(|r| r.name.as_str() == POSTS_ACTION)
        .unwrap();
    let RouteHandler::Plain(handler) = route.handler else {
        panic!()
    };
    let mut signed_out = call(none(), &[], &[("id", s("5")), ("action", s("trash"))]);
    signed_out.user = None;
    let (status, code, _) = handler_error(handler.handle(&signed_out));
    assert_eq!((status, code.as_str()), (401, "rest_not_logged_in"));
}

#[test]
fn action_referer_not_string_400() {
    let world = world();
    let reply = run(
        &world,
        "5",
        "trash",
        Value::map([("referer", Value::List(vec![s("x")]))]),
    )
    .unwrap();
    assert_eq!(reply.status, 400);
    assert_eq!(reply.body.get("code"), Some(&s("rest_invalid_param")));
    assert!(world.post_writes.calls.borrow().is_empty());
}

#[test]
fn action_trash_locks_unbound_501_after_403() {
    // Refused first: 403, nothing else.
    let world = world();
    world.unbind("post-editing");
    world.identity.refused_ids.borrow_mut().push(5);
    let (status, code, _) = handler_error(run(&world, "5", "trash", none()));
    assert_eq!(
        (status, code.as_str()),
        (403, "admin_post_handler_forbidden")
    );

    // Allowed: 501 `post-editing`, nothing written, no lock read.
    let world = self::world();
    world.unbind("post-editing");
    assert_eq!(
        unavailable(run(&world, "5", "trash", none())),
        "post-editing"
    );
    assert!(world.post_writes.calls.borrow().is_empty());
    assert_eq!(world.locks.checks.get(), 0);
    assert!(world.write_scope.used.borrow().is_empty());

    // Untrash and delete do not need it.
    let world = self::world();
    world.unbind("post-editing");
    run(&world, "5", "untrash", none()).unwrap();
    run(&world, "5", "delete", none()).unwrap();
}

#[test]
fn action_trash_users_unbound_501() {
    let world = world();
    world.unbind("users");
    assert_eq!(unavailable(run(&world, "5", "trash", none())), "users");
    assert_eq!(world.locks.checks.get(), 0);
    assert!(world.post_writes.calls.borrow().is_empty());
}

#[test]
fn action_delete_attachment_media_unbound_501() {
    let world = world();
    world.unbind("media");
    assert_eq!(unavailable(run(&world, "9", "delete", none())), "media");
    assert!(world.attachments.calls.borrow().is_empty());
    assert!(world.write_scope.used.borrow().is_empty());

    // A post's delete does not need it.
    run(&world, "5", "delete", none()).unwrap();
}

#[test]
fn action_posts_unbound_501_after_403() {
    let mut world = World::with_types();
    world.posts_unbound = true;
    world.identity.allow(&["delete_post"]);
    let world = Rc::new(world);
    assert_eq!(unavailable(run(&world, "5", "trash", none())), "posts");
    assert_eq!(world.posts.reads.get(), 0);
}
