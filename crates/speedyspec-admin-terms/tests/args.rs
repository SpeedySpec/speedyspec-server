//! The term routes' arguments, read and checked as `WP_REST_Server::dispatch` checks them, before any permission
//! check, and the controller's `fields()`.

mod support;

use indexmap::IndexMap;
use speedyspec_admin_contracts::AdminReply;
use speedyspec_admin_terms::args::{TERM_FIELDS, TermRoute, fields, parse_args, slashed};
use speedyspec_operation_contracts::Value;
use speedyspec_php_serialize::{PhpKey, PhpValue};
use support::fakes::{World, call, s};

fn reply_parts(reply: &AdminReply) -> (u16, Value, Value) {
    (
        reply.status,
        reply.body.get("code").cloned().unwrap_or(Value::Null),
        reply.body.get("message").cloned().unwrap_or(Value::Null),
    )
}

fn data(reply: &AdminReply, key: &str) -> Value {
    reply
        .body
        .get("data")
        .and_then(|d| d.get(key))
        .cloned()
        .unwrap_or(Value::Null)
}

fn taxonomy() -> Value {
    Value::map([("taxonomy", s("category"))])
}

#[test]
fn missing_taxonomy_400() {
    let world = World::default();
    for route in [
        TermRoute::Create,
        TermRoute::Inline,
        TermRoute::Update,
        TermRoute::Delete,
    ] {
        let reply = parse_args(
            &world.ports(),
            &call(Value::Map(IndexMap::new()), &[], &[]),
            route,
        )
        .unwrap_err();
        assert_eq!(
            reply_parts(&reply),
            (
                400,
                s("rest_missing_callback_param"),
                s("Missing parameter(s): taxonomy")
            ),
            "{route:?}"
        );
        assert_eq!(data(&reply, "params"), Value::List(vec![s("taxonomy")]));
    }
}

#[test]
fn bulk_missing_action_400() {
    let world = World::default();
    let reply =
        parse_args(&world.ports(), &call(taxonomy(), &[], &[]), TermRoute::Bulk).unwrap_err();
    assert_eq!(
        reply_parts(&reply),
        (
            400,
            s("rest_missing_callback_param"),
            s("Missing parameter(s): action")
        )
    );
    let reply = parse_args(
        &world.ports(),
        &call(Value::Map(IndexMap::new()), &[], &[]),
        TermRoute::Bulk,
    )
    .unwrap_err();
    assert_eq!(
        reply_parts(&reply).2,
        s("Missing parameter(s): taxonomy, action")
    );
}

#[test]
fn screen_unknown_400_fires_builders_filter() {
    let world = World::default();
    let body = Value::map([("taxonomy", s("category")), ("screen", s("nope"))]);
    let reply = parse_args(&world.ports(), &call(body, &[], &[]), TermRoute::Create).unwrap_err();
    assert_eq!(
        reply_parts(&reply),
        (
            400,
            s("rest_invalid_param"),
            s("Invalid parameter(s): screen")
        )
    );
    assert_eq!(
        data(&reply, "params").get("screen").cloned(),
        Some(s("screen is not one of edit-tags, term."))
    );
    assert_eq!(world.answers.fired.borrow().len(), 1);
    assert_eq!(world.fired(), ["wp_admin_term_answer_builders"]);
}

#[test]
fn screen_default_validated() {
    for route in [TermRoute::Create, TermRoute::Inline, TermRoute::Delete] {
        let world = World::default();
        let args = parse_args(
            &world.ports(),
            &call(taxonomy(), &[], &[("id", s("5"))]),
            route,
        )
        .unwrap();
        assert_eq!(args.screen, "edit-tags", "{route:?}");
        assert_eq!(world.answers.fired.borrow().len(), 1, "{route:?}");
    }
}

#[test]
fn update_and_bulk_never_validate_screen() {
    for route in [TermRoute::Update, TermRoute::Bulk] {
        let world = World::default();
        let body = Value::map([
            ("taxonomy", s("category")),
            ("action", s("delete")),
            ("screen", s("nope")),
        ]);
        let args = parse_args(&world.ports(), &call(body, &[], &[("id", s("5"))]), route).unwrap();
        // Neither route has a `screen` argument: the answer's screen is the controller's fallback.
        assert_eq!(args.screen, "edit-tags", "{route:?}");
        assert_eq!(world.answers.fired.borrow().len(), 0, "{route:?}");
    }
}

#[test]
fn parent_not_integer_400() {
    let world = World::default();
    let body = Value::map([("taxonomy", s("category")), ("parent", s("x"))]);
    let reply = parse_args(&world.ports(), &call(body, &[], &[]), TermRoute::Create).unwrap_err();
    assert_eq!(
        reply_parts(&reply),
        (
            400,
            s("rest_invalid_param"),
            s("Invalid parameter(s): parent")
        )
    );
    assert_eq!(
        data(&reply, "params").get("parent").cloned(),
        Some(s("parent is not of type integer."))
    );
    let detail = data(&reply, "details").get("parent").cloned().unwrap();
    assert_eq!(detail.get("code").cloned(), Some(s("rest_invalid_type")));
}

#[test]
fn args_read_as_the_request_gives_them() {
    let world = World::default();
    let body = Value::map([
        ("taxonomy", s("category")),
        ("parent", s("05")),
        ("referer", s("edit-tags.php?taxonomy=category")),
        ("list", Value::map([("paged", s("2"))])),
    ]);
    let args = parse_args(
        &world.ports(),
        &call(body, &[], &[("id", s("12"))]),
        TermRoute::Update,
    )
    .unwrap();
    assert_eq!(args.id, Some(12));
    assert_eq!(args.taxonomy, s("category"));
    assert_eq!(args.referer, "edit-tags.php?taxonomy=category");
    // `$request['parent']` is the sanitized integer, so the field is its string.
    assert_eq!(
        fields(&args.fields, &TERM_FIELDS)
            .get("parent")
            .map(String::as_str),
        Some("5")
    );
    // `list` is not an argument of terms/{id} POST.
    assert_eq!(args.list, Value::List(Vec::new()));

    let args = parse_args(
        &world.ports(),
        &call(taxonomy(), &[], &[]),
        TermRoute::Create,
    )
    .unwrap();
    assert_eq!(args.id, None);
    // `name` defaults to '', as the add form posts it.
    assert_eq!(
        fields(&args.fields, &TERM_FIELDS),
        IndexMap::from([("name".to_owned(), String::new())])
    );
    assert_eq!(args.list, Value::List(Vec::new()));
}

#[test]
fn bulk_args_read_action_and_ids() {
    let world = World::default();
    let body = Value::map([
        ("taxonomy", s("post_tag")),
        ("action", s("delete")),
        ("ids", Value::List(vec![Value::Int(3), s("4")])),
    ]);
    let args = parse_args(&world.ports(), &call(body, &[], &[]), TermRoute::Bulk).unwrap();
    assert_eq!(args.action, "delete");
    assert_eq!(args.ids, Value::List(vec![Value::Int(3), Value::Int(4)]));
    let args = parse_args(
        &world.ports(),
        &call(
            Value::map([("taxonomy", s("post_tag")), ("action", s("x"))]),
            &[],
            &[],
        ),
        TermRoute::Bulk,
    )
    .unwrap();
    assert_eq!(args.ids, Value::List(Vec::new()));
}

#[test]
fn fields_casts_scalars() {
    let given = Value::map([
        ("parent", Value::Int(-1)),
        ("name", Value::Bool(true)),
        ("slug", Value::Bool(false)),
        ("description", Value::Null),
        ("alias_of", s("other")),
    ]);
    let got: Vec<(String, String)> = fields(&given, &TERM_FIELDS).into_iter().collect();
    assert_eq!(
        got,
        [
            ("name".to_owned(), "1".to_owned()),
            ("slug".to_owned(), String::new()),
            ("parent".to_owned(), "-1".to_owned()),
        ]
    );
    let arrays = Value::map([
        ("name", Value::List(vec![s("a")])),
        ("slug", Value::map([("a", s("b"))])),
        ("description", Value::Float(1.5)),
    ]);
    let got: Vec<(String, String)> = fields(&arrays, &TERM_FIELDS).into_iter().collect();
    assert_eq!(got, [("description".to_owned(), "1.5".to_owned())]);
    // Only the names asked for.
    assert!(fields(&given, &["name", "slug"]).get("parent").is_none());
}

#[test]
fn slashed_adds_backslashes() {
    let fields = IndexMap::from([
        ("name".to_owned(), "O'x".to_owned()),
        ("description".to_owned(), "a\\b \"q\"".to_owned()),
    ]);
    let key = |k: &str| PhpKey::Str(k.as_bytes().to_vec());
    let text = |v: &str| PhpValue::Str(v.as_bytes().to_vec());
    assert_eq!(
        slashed(&fields),
        PhpValue::Array(vec![
            (key("name"), text("O\\'x")),
            (key("description"), text("a\\\\b \\\"q\\\"")),
        ])
    );
}
