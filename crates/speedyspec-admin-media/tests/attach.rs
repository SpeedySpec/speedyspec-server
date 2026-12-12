//! `media/attach`: Attach and Detach, as `WP_REST_Admin_Media_Controller::attach_items()` runs them
//! (`wp_admin_media_attach()` in the `upload` screen; the reference cases of `wpAdminMediaWrites.php`, "attach same as
//! wp_media_attach_action").

mod support;

use std::rc::Rc;

use speedyspec_admin_contracts::{AdminError, AdminReply};
use speedyspec_admin_media::{MEDIA_ATTACH, media_operations};
use speedyspec_operation_contracts::Value;
use support::fakes::{World, call, s};

fn map(entries: &[(&str, Value)]) -> Value {
    Value::map(entries.iter().map(|(k, v)| (*k, v.clone())))
}

fn ints(ids: &[i64]) -> Value {
    Value::List(ids.iter().map(|id| Value::Int(*id)).collect())
}

/// A world with attachments 3 and 4 and post 10, a user who may upload and edit them, `media` bound.
fn world() -> Rc<World> {
    let world = World::with_types();
    for id in [3, 4] {
        world.posts.add(id, "attachment");
    }
    world.posts.add(10, "post");
    world.identity.allow(&["upload_files", "edit_post"]);
    world.bind(&["media"]);
    Rc::new(world)
}

fn attach(world: &Rc<World>, body: Value) -> Result<AdminReply, AdminError> {
    let operations = media_operations(world.factory());
    let operation = operations
        .iter()
        .find(|o| o.route.as_str() == MEDIA_ATTACH)
        .expect("the attach operation");
    operation.handler.handle(&call(body, &[], &[]))
}

fn body(parent: i64, ids: &[i64]) -> Value {
    map(&[("parentId", Value::Int(parent)), ("ids", ints(ids))])
}

fn redirect_of(reply: Result<AdminReply, AdminError>) -> String {
    let reply = reply.expect("an answer");
    assert_eq!(reply.status, 200, "{:?}", reply.body);
    assert_eq!(reply.body.get("location"), Some(&Value::Null));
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

fn forbidden() -> (u16, String, String) {
    (
        403,
        "admin_media_attach_forbidden".to_owned(),
        "Sorry, you are not allowed to edit this post.".to_owned(),
    )
}

/// The journal without the write scope's brackets.
fn fired(world: &World) -> Vec<String> {
    world
        .fired()
        .into_iter()
        .filter(|hook| !hook.starts_with("without_posted_body"))
        .collect()
}

#[test]
fn attach_arguments_before_permission() {
    let world = world();
    let operations = media_operations(world.factory());
    let operation = operations
        .iter()
        .find(|o| o.route.as_str() == MEDIA_ATTACH)
        .unwrap();
    let mut signed_out = call(map(&[("ids", ints(&[3]))]), &[], &[]);
    signed_out.user = None;
    let reply = operation.handler.handle(&signed_out).unwrap();
    assert_eq!(reply.status, 400);
    assert_eq!(
        reply.body.get("code"),
        Some(&s("rest_missing_callback_param"))
    );
    signed_out.body = map(&[
        ("parentId", Value::Int(10)),
        ("ids", ints(&[3])),
        ("action", s("move")),
    ]);
    let reply = operation.handler.handle(&signed_out).unwrap();
    assert_eq!(reply.body.get("code"), Some(&s("rest_invalid_param")));
    signed_out.body = body(10, &[3]);
    assert_eq!(handler_error(operation.handler.handle(&signed_out)).0, 401);
    world.identity.allow(&["edit_post"]);
    assert_eq!(handler_error(attach(&world, body(10, &[3]))).0, 403);
    assert!(world.bulk.screens.borrow().is_empty());
}

#[test]
fn attach_sets_parent_fires_action_then_cleans() {
    let world = world();
    assert_eq!(
        redirect_of(attach(&world, body(10, &[3, 4]))),
        "upload.php?attached=2"
    );
    assert_eq!(
        fired(&world),
        [
            "current_screen",
            "set_parent:3,4:10",
            "wp_media_attach_action",
            "clean_cache:3",
            "wp_media_attach_action",
            "clean_cache:4"
        ]
    );
    assert_eq!(
        *world.hooks.calls.borrow(),
        [
            (
                "wp_media_attach_action".to_owned(),
                vec![s("attach"), Value::Int(3), Value::Int(10)]
            ),
            (
                "wp_media_attach_action".to_owned(),
                vec![s("attach"), Value::Int(4), Value::Int(10)]
            ),
        ]
    );
    assert_eq!(world.bulk.screens.borrow()[0].0, "upload");
    assert!(world.bulk.applied.borrow().is_empty());
}

#[test]
fn attach_answers_the_rows_affected() {
    let world = world();
    world.attachments.rows.set(Some(1));
    assert_eq!(
        redirect_of(attach(&world, body(10, &[3, 4]))),
        "upload.php?attached=1"
    );
}

#[test]
fn attach_skips_uneditable() {
    let world = world();
    world.identity.refused_ids.borrow_mut().push(4);
    assert_eq!(
        redirect_of(attach(&world, body(10, &[3, 4]))),
        "upload.php?attached=1"
    );
    assert_eq!(
        *world.attachments.calls.borrow(),
        ["set_parent:3:10", "clean_cache:3"]
    );
}

#[test]
fn attach_none_editable_location() {
    let world = world();
    world.identity.refused_ids.borrow_mut().extend([3, 4]);
    assert_eq!(redirect_of(attach(&world, body(10, &[3, 4]))), "upload.php");
    assert!(world.attachments.calls.borrow().is_empty());
    assert!(world.hooks.calls.borrow().is_empty());
    assert_eq!(redirect_of(attach(&world, body(10, &[]))), "upload.php");
}

#[test]
fn attach_parent_zero_location() {
    let world = world();
    assert_eq!(redirect_of(attach(&world, body(0, &[3]))), "upload.php");
    assert_eq!(fired(&world), ["current_screen"]);
    assert!(world.attachments.calls.borrow().is_empty());
    assert!(
        !world.identity.checked().contains(&"edit_post".to_owned()),
        "{:?}",
        world.identity.checked()
    );
    // Without `media` too: nothing would be called.
    world.unbind("media");
    assert_eq!(redirect_of(attach(&world, body(0, &[3]))), "upload.php");
}

#[test]
fn attach_parent_forbidden_before_unbound() {
    let world = world();
    world.unbind("media");
    world.identity.refused_ids.borrow_mut().push(10);
    assert_eq!(handler_error(attach(&world, body(10, &[3]))), forbidden());
    assert!(world.bulk.screens.borrow().is_empty());
}

#[test]
fn attach_parent_forbidden_in_the_screen() {
    let world = world();
    world.identity.refused_ids.borrow_mut().push(10);
    assert_eq!(handler_error(attach(&world, body(10, &[3]))), forbidden());
    // As the reference: the screen is entered, then wp_admin_media_attach() refuses.
    assert_eq!(fired(&world), ["current_screen"]);
    assert!(world.attachments.calls.borrow().is_empty());
    assert_eq!(
        world
            .identity
            .checked()
            .iter()
            .filter(|cap| *cap == "edit_post")
            .count(),
        1
    );
}

#[test]
fn attach_redirect_relative_upload_php() {
    let world = world();
    let reply = attach(
        &world,
        map(&[
            ("parentId", Value::Int(10)),
            ("ids", ints(&[3, 4])),
            (
                "list",
                map(&[
                    ("mode", s("list")),
                    ("attached", s("5")),
                    ("detach", s("1")),
                ]),
            ),
        ]),
    );
    assert_eq!(redirect_of(reply), "upload.php?mode=list&attached=2");
    assert_eq!(
        world.bulk.screens.borrow()[0].1,
        [("mode".to_owned(), "list".to_owned())]
    );
}

#[test]
fn detach_any_other_action_sets_zero() {
    let world = world();
    let reply = attach(
        &world,
        map(&[
            ("parentId", Value::Int(10)),
            ("ids", ints(&[3])),
            ("action", s("detach")),
        ]),
    );
    assert_eq!(redirect_of(reply), "upload.php?detach=1");
    assert_eq!(
        *world.attachments.calls.borrow(),
        ["set_parent:3:0", "clean_cache:3"]
    );
    assert_eq!(
        world.hooks.calls.borrow()[0].1,
        [s("detach"), Value::Int(3), Value::Int(10)]
    );
}

#[test]
fn attach_unbound_501() {
    let world = world();
    world.unbind("media");
    match attach(&world, body(10, &[3])) {
        Err(AdminError::Unavailable { area }) => assert_eq!(area, "media"),
        other => panic!("{other:?}"),
    }
    assert!(world.bulk.screens.borrow().is_empty());
    assert!(world.hooks.calls.borrow().is_empty());
}
