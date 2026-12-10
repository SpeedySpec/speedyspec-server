//! `wp_admin_comment_answer()`: the builder per screen, with the arguments as the controller's `answer()` gives them.

mod support;

use speedyspec_admin_comments::answer::{AnswerArgs, answer, answer_args};
use speedyspec_admin_contracts::AdminError;
use speedyspec_operation_contracts::Value;
use support::fakes::{World, call, s};

fn args() -> AnswerArgs {
    AnswerArgs {
        id: 7,
        post_id: 3,
        changed: true,
        action: "spam".to_owned(),
        list: Value::List(Vec::new()),
        parent_id: 0,
        referer: String::new(),
    }
}

#[test]
fn answer_args_default_dashboard_and_cast() {
    let c = call(Value::Null, &[], &[("id", s("7"))]);
    assert_eq!(
        answer_args(&c),
        (
            "dashboard".to_owned(),
            Value::List(Vec::new()),
            String::new()
        )
    );
    let c = call(
        Value::map([
            ("screen", s("edit-comments")),
            ("list", Value::map([("paged", s("2"))])),
            ("referredby", s("edit-comments.php?p=3")),
        ]),
        &[],
        &[],
    );
    assert_eq!(
        answer_args(&c),
        (
            "edit-comments".to_owned(),
            Value::map([("paged", s("2"))]),
            "edit-comments.php?p=3".to_owned()
        )
    );
    // `is_string()` / `is_array()` or the default.
    let c = call(
        Value::map([
            ("screen", Value::Int(5)),
            ("list", s("x")),
            ("referredby", Value::Int(1)),
        ]),
        &[],
        &[],
    );
    assert_eq!(
        answer_args(&c),
        (
            "dashboard".to_owned(),
            Value::List(Vec::new()),
            String::new()
        )
    );
}

#[test]
fn plugin_builder_answers_its_value_with_the_reference_args() {
    let world = World::default();
    world
        .answers
        .plugins
        .borrow_mut()
        .push(("acme".to_owned(), Value::map([("acme", Value::Bool(true))])));
    let c = call(Value::map([("screen", s("acme"))]), &[], &[]);
    let got = answer(&world.ports(), &c, args()).unwrap();
    assert_eq!(got, Value::map([("acme", Value::Bool(true))]));
    let built = world.answers.built.borrow();
    let (screen, fallback, sent) = &built[0];
    assert_eq!(screen, "acme");
    assert_eq!(fallback, "_wp_admin_dashboard_comment_answer");
    assert_eq!(
        sent,
        &Value::map([
            ("id", Value::Int(7)),
            ("postId", Value::Int(3)),
            ("changed", Value::Bool(true)),
            ("action", s("spam")),
            ("list", Value::List(Vec::new())),
            ("parentId", Value::Int(0)),
            ("referer", s("")),
        ])
    );
}

#[test]
fn a_dying_plugin_builder_answers_its_failure() {
    let world = World::default();
    let died = AdminError::Handler {
        code: "wp_die".into(),
        message: "No".into(),
        status: 403,
    };
    *world.answers.fail.borrow_mut() = Some(died.clone());
    let c = call(Value::Null, &[], &[]);
    assert_eq!(answer(&world.ports(), &c, args()), Err(died));
}
