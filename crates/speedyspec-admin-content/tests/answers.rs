//! `validate_screen()`, the route arguments as the REST server reads them before the permission check, and the
//! content errors (survey: terms "fields", posts "Route 1").

mod support;

use std::rc::Rc;

use speedyspec_admin_content::errors::{not_logged_in, require, run_write};
use speedyspec_admin_content::{ArgSpec, ArgType, parse_args, screen_validator, validate_screen};
use speedyspec_admin_contracts::{AdminError, AdminReply, AnswerFamily};
use speedyspec_admin_shell::ShellFailure;
use speedyspec_operation_contracts::Value;
use support::fakes::{FakeAnswers, TERM_SCREENS, World, call, s};

fn screen_arg() -> ArgSpec {
    ArgSpec::new("screen", ArgType::String)
        .default(s("edit-tags"))
        .validate(screen_validator(AnswerFamily::Term, TERM_SCREENS))
}

fn invalid_screen_reply() -> AdminReply {
    let message = "screen is not one of edit-tags, term.";
    AdminReply {
        status: 400,
        body: Value::map([
            ("code", s("rest_invalid_param")),
            ("message", s("Invalid parameter(s): screen")),
            (
                "data",
                Value::map([
                    ("status", Value::Int(400)),
                    ("params", Value::map([("screen", s(message))])),
                    (
                        "details",
                        Value::map([(
                            "screen",
                            Value::map([
                                ("code", s("rest_invalid_param")),
                                ("message", s(message)),
                                ("data", Value::map([("status", Value::Int(400))])),
                            ]),
                        )]),
                    ),
                ]),
            ),
        ]),
        headers: Vec::new(),
    }
}

#[test]
fn a_known_screen_passes() {
    let world = World::default();
    let ports = world.ports();
    assert_eq!(
        validate_screen(
            &ports,
            AnswerFamily::Term,
            TERM_SCREENS,
            "screen",
            &s("term")
        ),
        Ok("term".to_owned())
    );
    assert_eq!(*world.answers.fired.borrow(), vec![AnswerFamily::Term]);
}

#[test]
fn a_plugin_s_screen_passes_after_the_filter() {
    let world = World {
        answers: Rc::new(FakeAnswers {
            extra: vec!["edit-genre".to_owned()],
            ..FakeAnswers::default()
        }),
        ..World::default()
    };
    let ports = world.ports();
    assert!(
        validate_screen(
            &ports,
            AnswerFamily::Term,
            TERM_SCREENS,
            "screen",
            &s("edit-genre")
        )
        .is_ok()
    );
}

#[test]
fn an_unknown_screen_answers_the_rest_envelope() {
    let world = World::default();
    let ports = world.ports();
    assert_eq!(
        validate_screen(
            &ports,
            AnswerFamily::Term,
            TERM_SCREENS,
            "screen",
            &s("nope")
        ),
        Err(invalid_screen_reply())
    );
    // Not a string: refused the same way.
    assert_eq!(
        validate_screen(
            &ports,
            AnswerFamily::Term,
            TERM_SCREENS,
            "screen",
            &Value::Int(1)
        ),
        Err(invalid_screen_reply())
    );
}

#[test]
fn the_default_screen_is_validated_too() {
    let world = World::default();
    let ports = world.ports();
    let args = parse_args(
        &ports,
        &call(Value::map::<&str>([]), &[], &[]),
        &[screen_arg()],
    )
    .unwrap();
    assert_eq!(args.str("screen"), Some("edit-tags"));
    // The filter fired for the default.
    assert_eq!(*world.answers.fired.borrow(), vec![AnswerFamily::Term]);
}

#[test]
fn a_sent_unknown_screen_is_refused_before_anything_else() {
    let world = World::default();
    let ports = world.ports();
    let body = Value::map([("screen", s("nope")), ("paged", s("x"))]);
    let specs = [screen_arg(), ArgSpec::new("paged", ArgType::Integer)];
    assert_eq!(
        parse_args(&ports, &call(body, &[], &[]), &specs),
        Err(invalid_screen_reply())
    );
}

#[test]
fn missing_required_arguments_are_named_together() {
    let world = World::default();
    let ports = world.ports();
    let specs = [
        ArgSpec::new("taxonomy", ArgType::String).required(),
        ArgSpec::new("name", ArgType::String).default(s("")),
        ArgSpec::new("id", ArgType::Integer).required(),
    ];
    let reply = parse_args(&ports, &call(Value::Null, &[], &[]), &specs).unwrap_err();
    assert_eq!(reply.status, 400);
    assert_eq!(
        reply.body,
        Value::map([
            ("code", s("rest_missing_callback_param")),
            ("message", s("Missing parameter(s): taxonomy, id")),
            (
                "data",
                Value::map([
                    ("status", Value::Int(400)),
                    ("params", Value::List(vec![s("taxonomy"), s("id")])),
                ]),
            ),
        ])
    );
}

#[test]
fn the_body_wins_over_the_query_and_the_path() {
    let world = World::default();
    let ports = world.ports();
    let specs = [
        ArgSpec::new("id", ArgType::Integer),
        ArgSpec::new("taxonomy", ArgType::String),
        ArgSpec::new("paged", ArgType::Integer).default(Value::Int(1)),
    ];
    let body = Value::map([("taxonomy", s("category"))]);
    let args = parse_args(
        &ports,
        &call(
            body,
            &[("taxonomy", s("post_tag")), ("id", s("12"))],
            &[("id", s("9"))],
        ),
        &specs,
    )
    .unwrap();
    assert_eq!(args.str("taxonomy"), Some("category"));
    // The query's id, sanitized to an integer.
    assert_eq!(args.int("id"), Some(12));
    assert_eq!(args.int("paged"), Some(1));
}

#[test]
fn every_type_refusal_is_answered_at_once() {
    let world = World::default();
    let ports = world.ports();
    let specs = [
        ArgSpec::new("id", ArgType::Integer).minimum(0),
        ArgSpec::new("name", ArgType::String),
        ArgSpec::new("ids", ArgType::Array(Some(Box::new(ArgType::Integer)))),
        ArgSpec::new("action", ArgType::String).one_of(&["trash", "untrash", "delete"]),
        ArgSpec::new("parent", ArgType::Integer).minimum(0),
        ArgSpec::new("list", ArgType::Object),
    ];
    let body = Value::map([
        ("name", Value::Int(5)),
        ("ids", Value::List(vec![Value::Int(1), s("two")])),
        ("action", s("spam")),
        ("parent", Value::Int(-1)),
        ("list", s("x")),
        ("id", s("1.5")),
    ]);
    let reply = parse_args(&ports, &call(body, &[], &[]), &specs).unwrap_err();
    let data = reply.body.get("data").unwrap();
    assert_eq!(
        reply.body.get("message"),
        Some(&s(
            "Invalid parameter(s): name, ids, action, parent, list, id"
        ))
    );
    let params = data.get("params").unwrap();
    assert_eq!(params.get("name"), Some(&s("name is not of type string.")));
    assert_eq!(
        params.get("ids"),
        Some(&s("ids[1] is not of type integer."))
    );
    assert_eq!(
        params.get("action"),
        Some(&s("action is not one of trash, untrash, and delete."))
    );
    assert_eq!(
        params.get("parent"),
        Some(&s("parent must be greater than or equal to 0"))
    );
    assert_eq!(params.get("list"), Some(&s("list is not of type object.")));
    assert_eq!(params.get("id"), Some(&s("id is not of type integer.")));
    let details = data.get("details").unwrap();
    assert_eq!(
        details.get("ids"),
        Some(&Value::map([
            ("code", s("rest_invalid_type")),
            ("message", s("ids[1] is not of type integer.")),
            ("data", Value::map([("param", s("ids[1]"))])),
        ]))
    );
    assert_eq!(
        details.get("action"),
        Some(&Value::map([
            ("code", s("rest_not_in_enum")),
            (
                "message",
                s("action is not one of trash, untrash, and delete.")
            ),
            ("data", Value::Null),
        ]))
    );
    assert_eq!(
        details.get("parent").and_then(|d| d.get("code")),
        Some(&s("rest_out_of_bounds"))
    );
    assert!(
        world
            .hooks
            .filters
            .borrow()
            .contains(&"wp_sprintf_l".to_owned())
    );
}

#[test]
fn values_are_sanitized_to_their_type() {
    let world = World::default();
    let ports = world.ports();
    let specs = [
        ArgSpec::new("ids", ArgType::Array(Some(Box::new(ArgType::Integer)))),
        ArgSpec::new("sticky", ArgType::Boolean),
        ArgSpec::new("list", ArgType::Object).default(Value::List(Vec::new())),
        ArgSpec::new(
            "id",
            ArgType::Types(vec![ArgType::String, ArgType::Integer]),
        ),
    ];
    let body = Value::map([
        ("ids", s("3, 4,5")),
        ("sticky", s("false")),
        ("list", s("")),
        ("id", Value::Int(7)),
    ]);
    let args = parse_args(&ports, &call(body, &[], &[]), &specs).unwrap();
    assert_eq!(
        args.get("ids"),
        Some(&Value::List(vec![
            Value::Int(3),
            Value::Int(4),
            Value::Int(5)
        ]))
    );
    assert_eq!(args.bool("sticky"), Some(false));
    assert_eq!(args.get("list"), Some(&Value::map::<&str>([])));
    assert_eq!(args.int("id"), Some(7));
}

#[test]
fn a_refused_type_list_names_every_type() {
    let world = World::default();
    let ports = world.ports();
    let specs = [ArgSpec::new(
        "id",
        ArgType::Types(vec![ArgType::String, ArgType::Integer]),
    )];
    let reply = parse_args(
        &ports,
        &call(Value::map([("id", Value::Bool(true))]), &[], &[]),
        &specs,
    )
    .unwrap_err();
    assert_eq!(
        reply
            .body
            .get("data")
            .and_then(|d| d.get("params"))
            .and_then(|p| p.get("id")),
        Some(&s("id is not of type string,integer."))
    );
}

#[test]
fn an_unbound_area_is_unavailable() {
    let world = World {
        posts_unbound: true,
        ..World::default()
    };
    let ports = world.ports();
    assert_eq!(
        require(&ports.posts, "posts").err(),
        Some(AdminError::Unavailable {
            area: "posts".to_owned()
        })
    );
    assert_eq!(
        not_logged_in(&ports),
        AdminError::Handler {
            code: "rest_not_logged_in".to_owned(),
            message: "You are not currently logged in.".to_owned(),
            status: 401,
        }
    );
}

#[test]
fn a_helper_failure_before_the_write_stops_the_route() {
    let world = World::default();
    *world.helpers.failure.borrow_mut() = Some(ShellFailure::Died {
        message: "No.".to_owned(),
        status: 403,
    });
    let ports = world.ports();
    let answer = run_write(&ports, "term", &mut || unreachable!("the write never runs"));
    assert_eq!(
        answer,
        Err(AdminError::Handler {
            code: "wp_die".to_owned(),
            message: "No.".to_owned(),
            status: 403,
        })
    );
}
