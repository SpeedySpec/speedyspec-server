//! `GET posts/locks`: who is editing which post of the list.

mod support;

use std::rc::Rc;

use speedyspec_admin::{MemoryPageRegistry, MemoryRouteRegistry};
use speedyspec_admin_contracts::{AdminError, AdminReply, RouteHandler, RouteRegistry};
use speedyspec_admin_posts::{POSTS_LOCKS, posts_registrar};
use speedyspec_operation_contracts::Value;
use speedyspec_wp_hooks_contracts::HookValue;
use support::fakes::{World, call, s};

/// A world where an editor may edit posts, and `post-editing`, `users` and `avatars` are bound; user 2 is Ann.
fn world() -> Rc<World> {
    let world = World::with_types();
    world.identity.allow(&["edit_posts", "edit_post"]);
    world.bind(&["post-editing", "users", "avatars"]);
    world.users.names.borrow_mut().insert(2, "Ann".to_owned());
    world
        .options
        .values
        .borrow_mut()
        .insert("show_avatars".to_owned(), HookValue::Int(1));
    Rc::new(world)
}

fn ids(ids: &[i64]) -> Value {
    Value::List(ids.iter().map(|id| Value::Int(*id)).collect())
}

fn run(
    world: &Rc<World>,
    ids: Value,
    post_type: &str,
    user: Option<u64>,
) -> Result<AdminReply, AdminError> {
    let (pages, routes) = (MemoryPageRegistry::new(), MemoryRouteRegistry::new());
    posts_registrar(world.factory())(&pages, &routes);
    let route = routes
        .routes()
        .into_iter()
        .find(|r| r.name.as_str() == POSTS_LOCKS)
        .expect("the locks route");
    let RouteHandler::Plain(handler) = route.handler else {
        panic!("the locks route is a plain route");
    };
    let mut request = call(
        Value::Null,
        &[("ids", ids), ("postType", s(post_type))],
        &[],
    );
    request.user = user;
    handler.handle(&request)
}

fn answer(reply: Result<AdminReply, AdminError>) -> indexmap::IndexMap<String, Value> {
    let reply = reply.expect("an answer");
    assert_eq!(reply.status, 200, "{:?}", reply.body);
    match reply.body {
        Value::Map(map) => map,
        other => panic!("an object was expected: {other:?}"),
    }
}

#[test]
fn locks_answer_shape() {
    let world = world();
    world.locks.held.borrow_mut().insert(5, 2);
    let map = answer(run(&world, ids(&[5]), "post", Some(1)));
    assert_eq!(map.len(), 1);
    assert_eq!(
        map.get("5"),
        Some(&Value::map([
            ("text", s("Ann is currently editing")),
            (
                "avatarSrc",
                s("https://avatars.test/user2@example.test?s=18")
            ),
            (
                "avatarSrc2x",
                s("https://avatars.test/user2@example.test?s=36")
            ),
        ]))
    );
    // `name` is not sent.
    let Some(Value::Map(lock)) = map.get("5") else {
        panic!("a lock")
    };
    assert_eq!(
        lock.keys().collect::<Vec<_>>(),
        ["text", "avatarSrc", "avatarSrc2x"]
    );
}

/// `__( '%s is currently editing' )` translated with a width: PHP's `sprintf()` pads it.
#[test]
fn locks_text_through_php_sprintf() {
    let world = world();
    world.helpers.translations.borrow_mut().insert(
        "%s is currently editing".to_owned(),
        "[%-5s] edits".to_owned(),
    );
    world.locks.held.borrow_mut().insert(5, 2);
    let map = answer(run(&world, ids(&[5]), "post", Some(1)));
    let Some(Value::Map(lock)) = map.get("5") else {
        panic!("a lock")
    };
    assert_eq!(lock.get("text"), Some(&s("[Ann  ] edits")));
}

/// A translation with more placeholders than arguments: PHP's `sprintf()` throws `ArgumentCountError`, a fatal.
#[test]
fn locks_text_sprintf_throw_500() {
    let world = world();
    world.helpers.translations.borrow_mut().insert(
        "%s is currently editing".to_owned(),
        "%s and %s are editing".to_owned(),
    );
    world.locks.held.borrow_mut().insert(5, 2);
    match run(&world, ids(&[5]), "post", Some(1)) {
        Err(AdminError::Handler { code, status, .. }) => {
            assert_eq!((code.as_str(), status), ("internal_server_error", 500));
        }
        other => panic!("{other:?}"),
    }
}

#[test]
fn locks_empty_is_object() {
    let world = world();
    let reply = run(&world, ids(&[5, 6]), "post", Some(1)).expect("an answer");
    assert_eq!(reply.body, Value::Map(Default::default()));
}

#[test]
fn locks_no_avatars_nulls() {
    let world = world();
    world.locks.held.borrow_mut().insert(5, 2);
    world
        .options
        .values
        .borrow_mut()
        .insert("show_avatars".to_owned(), HookValue::Str("0".into()));
    let map = answer(run(&world, ids(&[5]), "post", Some(1)));
    assert_eq!(
        map.get("5"),
        Some(&Value::map([
            ("text", s("Ann is currently editing")),
            ("avatarSrc", Value::Null),
            ("avatarSrc2x", Value::Null),
        ]))
    );
    assert!(world.avatars.calls.borrow().is_empty());
}

#[test]
fn locks_skips_zero_and_uneditable() {
    let world = world();
    world.locks.held.borrow_mut().insert(5, 2);
    world.locks.held.borrow_mut().insert(6, 2);
    world.identity.refused_ids.borrow_mut().push(6);
    let map = answer(run(&world, ids(&[0, 5, 6, -7]), "post", Some(1)));
    assert_eq!(map.keys().collect::<Vec<_>>(), ["5"]);
    // Id 0 is skipped before the lock is read; `-7` is `absint()`ed to 7.
    assert_eq!(world.locks.checks.get(), 3);
}

#[test]
fn locks_user_gone_skipped() {
    let world = world();
    world.locks.held.borrow_mut().insert(5, 9);
    let map = answer(run(&world, ids(&[5]), "post", Some(1)));
    assert!(map.is_empty());
}

#[test]
fn locks_unbound_unavailable() {
    for (area, missing) in [("post-editing", "post-editing"), ("users", "users")] {
        let world = world();
        world.locks.held.borrow_mut().insert(5, 2);
        world.unbind(area);
        let reply = run(&world, ids(&[5]), "post", Some(1)).expect("an answer");
        assert_eq!(
            reply.body,
            Value::map([("unavailable", Value::List(vec![s(missing)]))])
        );
        assert_eq!(world.locks.checks.get(), 0, "nothing is called");
        assert_eq!(world.users.lookups.get(), 0);
    }
    // Avatars unbound with `show_avatars` on: the locks, with no sources.
    let world = world();
    world.locks.held.borrow_mut().insert(5, 2);
    world.unbind("avatars");
    let map = answer(run(&world, ids(&[5]), "post", Some(1)));
    assert_eq!(
        map.get("5"),
        Some(&Value::map([
            ("text", s("Ann is currently editing")),
            ("avatarSrc", Value::Null),
            ("avatarSrc2x", Value::Null),
        ]))
    );
    assert_eq!(
        map.get("unavailable"),
        Some(&Value::List(vec![s("avatars")]))
    );
}

#[test]
fn locks_attachment_type_400() {
    let world = world();
    let error = run(&world, ids(&[5]), "attachment", Some(1)).expect_err("refused");
    let AdminError::Handler { code, status, .. } = error else {
        panic!("a handler error")
    };
    assert_eq!((code.as_str(), status), ("rest_invalid_post_type", 400));
    assert_eq!(world.locks.checks.get(), 0);
}

#[test]
fn locks_signed_out_401() {
    let world = world();
    let error = run(&world, ids(&[5]), "post", None).expect_err("refused");
    let AdminError::Handler { code, status, .. } = error else {
        panic!("a handler error")
    };
    assert_eq!((code.as_str(), status), ("rest_not_logged_in", 401));
}

#[test]
fn locks_missing_ids_400() {
    let world = world();
    let (pages, routes) = (MemoryPageRegistry::new(), MemoryRouteRegistry::new());
    posts_registrar(world.factory())(&pages, &routes);
    let route = routes
        .routes()
        .into_iter()
        .find(|r| r.name.as_str() == POSTS_LOCKS)
        .expect("the locks route");
    let RouteHandler::Plain(handler) = route.handler else {
        panic!("plain")
    };
    let reply = handler
        .handle(&call(Value::Null, &[("postType", s("post"))], &[]))
        .expect("an answer");
    assert_eq!(reply.status, 400);
    assert_eq!(
        reply.body.get("code"),
        Some(&s("rest_missing_callback_param"))
    );
}
