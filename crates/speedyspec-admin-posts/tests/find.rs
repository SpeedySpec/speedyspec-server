//! `GET posts/find`: the Find Posts dialog's rows.

mod support;

use std::rc::Rc;

use speedyspec_admin::{MemoryPageRegistry, MemoryRouteRegistry};
use speedyspec_admin_contracts::{AdminError, AdminReply, RouteHandler, RouteRegistry};
use speedyspec_admin_posts::{POSTS_FIND, posts_registrar};
use speedyspec_operation_contracts::Value;
use speedyspec_php_serialize::PhpValue;
use support::fakes::{World, call, post_row, s};

/// A world where the editor may upload files, `post-query` is bound, and `post` (singular "Post") and `page` are
/// public.
fn world() -> Rc<World> {
    let world = World::with_types();
    world.identity.allow(&["upload_files"]);
    world.bind(&["post-query"]);
    {
        let mut types = world.helpers.types.borrow_mut();
        types[0].singular_name = "Post".to_owned();
        types[1].singular_name = "Page".to_owned();
        let mut hidden = types[0].clone();
        hidden.name = "secret".to_owned();
        hidden.public = false;
        types.push(hidden);
    }
    Rc::new(world)
}

fn run(
    world: &Rc<World>,
    query: &[(&str, Value)],
    user: Option<u64>,
) -> Result<AdminReply, AdminError> {
    let (pages, routes) = (MemoryPageRegistry::new(), MemoryRouteRegistry::new());
    posts_registrar(world.factory())(&pages, &routes);
    let route = routes
        .routes()
        .into_iter()
        .find(|r| r.name.as_str() == POSTS_FIND)
        .expect("the find route");
    let RouteHandler::Plain(handler) = route.handler else {
        panic!("the find route is a plain route");
    };
    let mut request = call(Value::Null, query, &[]);
    request.user = user;
    handler.handle(&request)
}

fn rows(reply: Result<AdminReply, AdminError>) -> Vec<Value> {
    let reply = reply.expect("an answer");
    assert_eq!(reply.status, 200, "{:?}", reply.body);
    match reply.body.get("rows") {
        Some(Value::List(rows)) => rows.clone(),
        other => panic!("rows: {other:?}"),
    }
}

fn field(row: &Value, name: &str) -> Value {
    row.get(name).cloned().unwrap_or(Value::Null)
}

#[test]
fn find_rows_shape() {
    let world = world();
    world.post_query.rows.borrow_mut().push(post_row(
        7,
        "post",
        "Hello",
        "publish",
        "2026-12-01 10:00:00",
    ));
    let reply = run(&world, &[], Some(1)).expect("an answer");
    assert_eq!(
        reply.body,
        Value::map([(
            "rows",
            Value::List(vec![Value::map([
                ("id", Value::Int(7)),
                ("title", s("Hello")),
                ("type", s("Post")),
                ("date", s("2026/12/01")),
                ("status", s("Published")),
            ])])
        )])
    );
}

#[test]
fn find_no_title() {
    let world = world();
    for (id, title) in [(1, ""), (2, "  \n"), (3, "0")] {
        world.post_query.rows.borrow_mut().push(post_row(
            id,
            "post",
            title,
            "publish",
            "2026-12-01 10:00:00",
        ));
    }
    for row in rows(run(&world, &[], Some(1))) {
        assert_eq!(field(&row, "title"), s("(no title)"));
    }
}

#[test]
fn find_zero_date_empty() {
    let world = world();
    world.post_query.rows.borrow_mut().push(post_row(
        7,
        "post",
        "Hello",
        "draft",
        "0000-00-00 00:00:00",
    ));
    let found = rows(run(&world, &[], Some(1)));
    assert_eq!(field(&found[0], "date"), s(""));
}

#[test]
fn find_status_labels() {
    let world = world();
    for (id, status) in [
        (1, "publish"),
        (2, "private"),
        (3, "future"),
        (4, "pending"),
        (5, "draft"),
    ] {
        world.post_query.rows.borrow_mut().push(post_row(
            id,
            "post",
            "T",
            status,
            "2026-12-01 10:00:00",
        ));
    }
    let labels: Vec<Value> = rows(run(&world, &[], Some(1)))
        .iter()
        .map(|r| field(r, "status"))
        .collect();
    assert_eq!(
        labels,
        [
            s("Published"),
            s("Published"),
            s("Scheduled"),
            s("Pending Review"),
            s("Draft")
        ]
    );
}

#[test]
fn find_status_carries_over() {
    let world = world();
    for (id, status) in [(1, "draft"), (2, "acme_status")] {
        world.post_query.rows.borrow_mut().push(post_row(
            id,
            "post",
            "T",
            status,
            "2026-12-01 10:00:00",
        ));
    }
    let found = rows(run(&world, &[], Some(1)));
    assert_eq!(field(&found[0], "status"), s("Draft"));
    assert_eq!(field(&found[1], "status"), s("Draft"));

    let world = self::world();
    world.post_query.rows.borrow_mut().push(post_row(
        1,
        "post",
        "T",
        "acme_status",
        "2026-12-01 10:00:00",
    ));
    let found = rows(run(&world, &[], Some(1)));
    assert_eq!(field(&found[0], "status"), s(""));
}

#[test]
fn find_excludes_attachment() {
    let world = world();
    run(&world, &[], Some(1)).expect("an answer");
    let Some(PhpValue::Array(types)) = world.post_query.arg(0, "post_type") else {
        panic!("post_type is a list")
    };
    let names: Vec<String> = types
        .iter()
        .map(|(_, v)| match v {
            PhpValue::Str(name) => String::from_utf8_lossy(name).into_owned(),
            other => panic!("{other:?}"),
        })
        .collect();
    // Public types, in registered order, without `attachment` (and without the type that is not public).
    assert_eq!(names, ["post", "page"]);
    assert_eq!(
        world.post_query.arg(0, "post_status"),
        Some(PhpValue::Str(b"any".to_vec()))
    );
    assert_eq!(
        world.post_query.arg(0, "posts_per_page"),
        Some(PhpValue::Int(50))
    );
}

#[test]
fn find_search_passed_only_when_non_empty() {
    let world = world();
    run(&world, &[], Some(1)).expect("an answer");
    run(&world, &[("ps", s(""))], Some(1)).expect("an answer");
    run(&world, &[("ps", s("hello"))], Some(1)).expect("an answer");
    assert_eq!(world.post_query.arg(0, "s"), None);
    assert_eq!(world.post_query.arg(1, "s"), None);
    assert_eq!(
        world.post_query.arg(2, "s"),
        Some(PhpValue::Str(b"hello".to_vec()))
    );
}

#[test]
fn find_forbidden_403() {
    let world = world();
    world.identity.allow(&[]);
    let AdminError::Handler {
        code,
        status,
        message,
    } = run(&world, &[], Some(1)).expect_err("refused")
    else {
        panic!("a handler error")
    };
    assert_eq!((code.as_str(), status), ("rest_forbidden", 403));
    assert_eq!(message, "Sorry, you are not allowed to upload files.");
    assert!(world.post_query.calls.borrow().is_empty());
}

#[test]
fn find_signed_out_401() {
    let world = world();
    let AdminError::Handler { code, status, .. } = run(&world, &[], None).expect_err("refused")
    else {
        panic!("a handler error")
    };
    assert_eq!((code.as_str(), status), ("rest_not_logged_in", 401));
}

#[test]
fn find_unbound_unavailable() {
    let world = world();
    world.unbind("post-query");
    let reply = run(&world, &[], Some(1)).expect("an answer");
    assert_eq!(
        reply.body,
        Value::map([
            ("rows", Value::List(Vec::new())),
            ("unavailable", Value::List(vec![s("posts")])),
        ])
    );
    assert!(world.post_query.calls.borrow().is_empty());
}
