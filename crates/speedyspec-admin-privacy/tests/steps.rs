//! The exporter and eraser steps: `privacy/requests/{id}/export` (`wp_admin_privacy_export_page()`) and
//! `privacy/requests/{id}/erase` (`wp_admin_privacy_erase_page()`), each run through the step bracket
//! (`_wp_admin_privacy_rest_step()`) inside the write scope, and answered by its rules.

mod support;

use std::rc::Rc;

use speedyspec_admin_contracts::{AdminReply, StepEnd};
use speedyspec_admin_privacy::{PhpAnswer, RegisteredCallback, Registration};
use speedyspec_admin_shell::ShellFailure;
use speedyspec_operation_contracts::Value;
use support::*;

const EMAIL: &str = "jane@example.test";

/// A world with export request 7 and erase request 8 for [`EMAIL`], both screens granted.
fn requests_world() -> Rc<World> {
    let world = Rc::new(World::new());
    world.export_screen();
    world.erase_screen();
    world.request(7, EXPORT, EMAIL);
    world.request(8, ERASE, EMAIL);
    world
}

fn export(world: &Rc<World>, id: i64, exporter: i64, page: i64, email: bool) -> AdminReply {
    world.call(
        EXPORT_STEP,
        ME,
        &[("id", Value::Int(id))],
        &[
            ("exporter", Value::Int(exporter)),
            ("page", Value::Int(page)),
            ("sendAsEmail", Value::Bool(email)),
        ],
    )
}

fn erase(world: &Rc<World>, id: i64, eraser: i64, page: i64) -> AdminReply {
    world.call(
        ERASE_STEP,
        ME,
        &[("id", Value::Int(id))],
        &[("eraser", Value::Int(eraser)), ("page", Value::Int(page))],
    )
}

fn page(data: Value, done: bool) -> Value {
    Value::map([("data", data), ("done", Value::Bool(done))])
}

/// One exporter, `acme`, answering `answer`.
fn one_exporter(world: &World, answer: Value) {
    *world.privacy_helpers.exporters.borrow_mut() = Some(vec![FakeRegistered::callable(
        "acme",
        "Acme <Data>",
        answer,
    )]);
}

/// One eraser, `acme`, answering `answer`.
fn one_eraser(world: &World, answer: Value) {
    *world.privacy_helpers.erasers.borrow_mut() = Some(vec![FakeRegistered::callable(
        "acme",
        "Acme <Data>",
        answer,
    )]);
}

/// A 400 `privacy_step_failed` with `text`, the step having run.
fn step_failed(reply: &AdminReply, text: &str) {
    assert_eq!(
        refusal(reply),
        (400, "privacy_step_failed".into(), text.into())
    );
}

// ---- Export -----------------------------------------------------------------------------------------------------

/// No exporter: core's empty page, through the page filter, answered as it is.
#[test]
fn export_no_exporters_answers_core_shape() {
    let world = requests_world();
    let reply = export(&world, 7, 1, 1, false);
    assert_eq!(reply.status, 200, "{:?}", reply.body);
    assert_eq!(reply.body, page(Value::List(Vec::new()), true));
    assert_eq!(
        *world.privacy_helpers.registered.borrow(),
        vec![(
            "wp_privacy_personal_data_exporters".to_owned(),
            "exporter_friendly_name".to_owned()
        )]
    );
    assert!(world.privacy_helpers.calls.borrow().is_empty());
    assert_eq!(world.step.runs.get(), 1);
    assert_eq!(*world.scope.runs.borrow(), vec!["privacy".to_owned()]);
}

/// Exporter 0 is refused with classic's text; nothing is called.
#[test]
fn export_index_zero_400_text() {
    let world = requests_world();
    one_exporter(&world, page(Value::List(Vec::new()), true));
    let reply = export(&world, 7, 0, 1, false);
    step_failed(&reply, "Exporter index cannot be negative.");
    assert!(world.privacy_helpers.calls.borrow().is_empty());
    assert!(world.privacy_helpers.filtered.borrow().is_empty());
}

/// An exporter past the last is refused; so is page 0.
#[test]
fn export_index_too_high_400() {
    let world = requests_world();
    one_exporter(&world, page(Value::List(Vec::new()), true));
    step_failed(
        &export(&world, 7, 2, 1, false),
        "Exporter index is out of range.",
    );
    step_failed(
        &export(&world, 7, 1, 0, false),
        "Page index cannot be less than one.",
    );
    assert!(world.privacy_helpers.calls.borrow().is_empty());
}

/// Each answer the reference refuses, with its text naming the exporter (its name escaped).
#[test]
fn export_bad_response_400() {
    let cases = [
        (
            Value::from("text"),
            "Expected response as an array from exporter: Acme &lt;Data&gt;.",
        ),
        (
            Value::map([("done", Value::Bool(true))]),
            "Expected data in response array from exporter: Acme &lt;Data&gt;.",
        ),
        (
            Value::map([("data", Value::from("x")), ("done", Value::Bool(true))]),
            "Expected data array in response array from exporter: Acme &lt;Data&gt;.",
        ),
        (
            Value::map([("data", Value::List(Vec::new()))]),
            "Expected done (boolean) in response array from exporter: Acme &lt;Data&gt;.",
        ),
    ];
    for (answer, text) in cases {
        let world = requests_world();
        one_exporter(&world, answer);
        step_failed(&export(&world, 7, 1, 1, false), text);
        assert!(world.privacy_helpers.filtered.borrow().is_empty());
    }
    // The exporter's own WP_Error: its messages.
    let world = requests_world();
    one_exporter(&world, Value::Null);
    world
        .privacy_helpers
        .exporters
        .borrow_mut()
        .as_mut()
        .unwrap()[0]
        .answer = PhpAnswer::WpError("No <em>data</em> here.".into());
    step_failed(&export(&world, 7, 1, 1, false), "No <em>data</em> here.");
}

/// A registration that is no usable exporter is refused before anything is called.
#[test]
fn export_bad_registration_400() {
    let entry = |name: Option<&str>, callback| Registration::Entry {
        key: Value::from("acme"),
        friendly_name: name.map(str::to_owned),
        callback,
    };
    let cases = [
        (
            Registration::NotArray {
                key: Value::from("acme"),
            },
            "Expected an array describing the exporter at index acme.",
        ),
        (
            entry(None, RegisteredCallback::Callable),
            "Exporter array at index acme does not include a friendly name.",
        ),
        (
            entry(Some("A&B"), RegisteredCallback::Missing),
            "Exporter does not include a callback: A&amp;B.",
        ),
        (
            entry(Some("A&B"), RegisteredCallback::NotCallable),
            "Exporter callback is not a valid callback: A&amp;B.",
        ),
    ];
    for (registration, text) in cases {
        let world = requests_world();
        one_exporter(&world, page(Value::List(Vec::new()), true));
        world
            .privacy_helpers
            .exporters
            .borrow_mut()
            .as_mut()
            .unwrap()[0]
            .registration = registration;
        step_failed(&export(&world, 7, 1, 1, false), text);
        assert!(world.privacy_helpers.calls.borrow().is_empty());
    }
    // A registration filter answering no array.
    let world = requests_world();
    *world.privacy_helpers.exporters.borrow_mut() = None;
    step_failed(
        &export(&world, 7, 1, 1, false),
        "An exporter has improperly used the registration filter.",
    );
}

/// The exporter is called with the request's email and the page; the page filter is given its seven arguments in
/// order.
#[test]
fn export_page_filter_args_in_order() {
    let world = requests_world();
    let answer = page(Value::List(vec![Value::from("item")]), false);
    *world.privacy_helpers.exporters.borrow_mut() = Some(vec![
        FakeRegistered::callable("core", "Core", page(Value::List(Vec::new()), true)),
        FakeRegistered::callable("acme", "Acme", answer.clone()),
    ]);
    let reply = export(&world, 7, 2, 3, true);
    assert_eq!(reply.status, 200, "{:?}", reply.body);
    assert_eq!(reply.body, answer);
    assert_eq!(
        *world.privacy_helpers.calls.borrow(),
        vec![(1, EMAIL.to_owned(), 3)]
    );
    assert_eq!(
        *world.privacy_helpers.filtered.borrow(),
        vec![(
            "wp_privacy_personal_data_export_page".to_owned(),
            vec![
                answer,
                Value::Int(2),
                Value::from(EMAIL),
                Value::Int(3),
                Value::Int(7),
                Value::Bool(true),
                Value::from("acme"),
            ]
        )]
    );
}

/// No exporter: the page filter is given an empty key.
#[test]
fn export_no_exporters_filter_key_empty() {
    let world = requests_world();
    export(&world, 7, 5, 1, false);
    let filtered = world.privacy_helpers.filtered.borrow();
    assert_eq!(filtered[0].1[1], Value::Int(5));
    assert_eq!(filtered[0].1[6], Value::from(""));
}

/// The answer's `url` is kept only for an http(s) scheme.
#[test]
fn export_url_non_http_dropped() {
    for (url, kept) in [
        ("https://site.test/wp-content/uploads/export.zip", true),
        ("HTTP://site.test/export.zip", true),
        ("javascript:alert(1)", false),
        ("//site.test/export.zip", false),
        ("/export.zip", false),
    ] {
        let world = requests_world();
        *world.privacy_helpers.filter_answer.borrow_mut() = Some(PhpAnswer::Value(Value::map([
            ("data", Value::List(Vec::new())),
            ("done", Value::Bool(true)),
            ("url", Value::from(url)),
        ])));
        let reply = export(&world, 7, 1, 1, false);
        assert_eq!(reply.status, 200, "{:?}", reply.body);
        assert_eq!(reply.body.get("url").is_some(), kept, "{url}");
        assert_eq!(reply.body.get("done"), Some(&Value::Bool(true)));
    }
    // A url that is not text is dropped.
    let world = requests_world();
    *world.privacy_helpers.filter_answer.borrow_mut() = Some(PhpAnswer::Value(Value::map([
        ("done", Value::Bool(true)),
        ("url", Value::Int(3)),
    ])));
    assert_eq!(export(&world, 7, 1, 1, false).body.get("url"), None);
}

/// The page filter's WP_Error is the step's refusal.
#[test]
fn export_page_filter_error_400() {
    let world = requests_world();
    *world.privacy_helpers.filter_answer.borrow_mut() =
        Some(PhpAnswer::WpError("The file could not be written.".into()));
    step_failed(
        &export(&world, 7, 1, 1, false),
        "The file could not be written.",
    );
}

/// The request must be an export request with a valid email address.
#[test]
fn export_request_checked_in_step() {
    let world = requests_world();
    world
        .requests()
        .stored
        .borrow_mut()
        .get_mut(&7)
        .unwrap()
        .action_name = ERASE.into();
    step_failed(&export(&world, 7, 1, 1, false), "Invalid request type.");

    let world = requests_world();
    world
        .requests()
        .stored
        .borrow_mut()
        .get_mut(&7)
        .unwrap()
        .email = "not-an-email".into();
    step_failed(
        &export(&world, 7, 1, 1, false),
        "A valid email address must be given.",
    );
    assert!(world.privacy_helpers.registered.borrow().is_empty());
}

// ---- Erase ------------------------------------------------------------------------------------------------------

/// The eraser's answer, normalised: booleans by truthiness, messages as inline markup, `done`.
#[test]
fn erase_normalised_answer() {
    let world = requests_world();
    one_eraser(
        &world,
        Value::map([
            ("items_removed", Value::Int(1)),
            ("items_retained", Value::from("")),
            (
                "messages",
                Value::map([
                    ("a", Value::from("Kept <script>x</script><em>one</em>")),
                    ("b", Value::Int(2)),
                    ("c", Value::List(vec![Value::from("nested")])),
                ]),
            ),
            ("done", Value::from("yes")),
            ("extra", Value::from("dropped")),
        ]),
    );
    let reply = erase(&world, 8, 1, 1);
    assert_eq!(reply.status, 200, "{:?}", reply.body);
    assert_eq!(
        reply.body,
        Value::map([
            ("items_removed", Value::Bool(true)),
            ("items_retained", Value::Bool(false)),
            (
                "messages",
                Value::List(vec![
                    Value::from("Kept x<em>one</em>"),
                    Value::from("2"),
                    Value::from(""),
                ])
            ),
            ("done", Value::Bool(true)),
        ])
    );
    let filtered = world.privacy_helpers.filtered.borrow();
    assert_eq!(filtered[0].0, "wp_privacy_personal_data_erasure_page");
    assert_eq!(
        filtered[0].1[1..],
        [
            Value::Int(1),
            Value::from(EMAIL),
            Value::Int(1),
            Value::Int(8),
            Value::from("acme"),
        ]
    );
    assert_eq!(
        world.privacy_helpers.registered.borrow()[0],
        (
            "wp_privacy_personal_data_erasers".to_owned(),
            "eraser_friendly_name".to_owned()
        )
    );
}

/// No eraser: core's empty page; a page filter answering no array gives the empty answer.
#[test]
fn erase_no_erasers_and_non_array_answer() {
    let world = requests_world();
    let reply = erase(&world, 8, 1, 1);
    assert_eq!(
        reply.body,
        Value::map([
            ("items_removed", Value::Bool(false)),
            ("items_retained", Value::Bool(false)),
            ("messages", Value::List(Vec::new())),
            ("done", Value::Bool(true)),
        ])
    );
    let world = requests_world();
    *world.privacy_helpers.filter_answer.borrow_mut() = Some(PhpAnswer::Value(Value::from("x")));
    let reply = erase(&world, 8, 1, 1);
    assert_eq!(reply.body.get("done"), Some(&Value::Bool(false)));
    // A scalar `messages` is one message.
    let world = requests_world();
    *world.privacy_helpers.filter_answer.borrow_mut() = Some(PhpAnswer::Value(Value::map([(
        "messages",
        Value::from("one"),
    )])));
    assert_eq!(
        erase(&world, 8, 1, 1).body.get("messages"),
        Some(&Value::List(vec![Value::from("one")]))
    );
}

/// The eraser's refusals, with the reference's texts.
#[test]
fn erase_refusals_400() {
    let world = requests_world();
    one_eraser(&world, Value::Null);
    step_failed(
        &erase(&world, 8, 0, 1),
        "Eraser index cannot be less than one.",
    );
    step_failed(&erase(&world, 8, 2, 1), "Eraser index is out of range.");
    step_failed(
        &erase(&world, 8, 1, 0),
        "Page index cannot be less than one.",
    );
    step_failed(
        &erase(&world, 8, 1, 1),
        "Did not receive array from Acme &lt;Data&gt; eraser (index 1).",
    );
    let world = requests_world();
    one_eraser(
        &world,
        Value::map([
            ("items_removed", Value::Bool(true)),
            ("items_retained", Value::Bool(true)),
        ]),
    );
    step_failed(
        &erase(&world, 8, 1, 1),
        "Expected messages key in response array from Acme &lt;Data&gt; eraser (index 1).",
    );
    let world = requests_world();
    world
        .requests()
        .stored
        .borrow_mut()
        .get_mut(&8)
        .unwrap()
        .email = "nobody".into();
    step_failed(&erase(&world, 8, 1, 1), "Invalid email address in request.");
}

/// A registration filter answering no array is a PHP `TypeError` (`count()`): the write fails.
#[test]
fn erase_registration_not_array_write_failed() {
    let world = requests_world();
    *world.privacy_helpers.erasers.borrow_mut() = None;
    assert_eq!(
        refusal(&erase(&world, 8, 1, 1)),
        (
            500,
            "privacy_write_failed".into(),
            "An error has occurred. Please reload the page and try again.".into()
        )
    );
}

// ---- How a step ends --------------------------------------------------------------------------------------------

/// `wp_send_json_error()` with a list of errors: 400, their messages as text.
#[test]
fn sent_json_error_400_text() {
    let world = requests_world();
    *world.step.ending.borrow_mut() = Some(StepEnd::Sent {
        success: false,
        data: Value::List(vec![
            Value::map([
                ("code", Value::from("a")),
                ("message", Value::from("First.")),
            ]),
            Value::map([("code", Value::from("b"))]),
            Value::map([("message", Value::from("Second <b>x</b>."))]),
        ]),
    });
    step_failed(&export(&world, 7, 1, 1, false), "First. Second <b>x</b>.");
    // A text, as it is.
    *world.step.ending.borrow_mut() = Some(StepEnd::Sent {
        success: false,
        data: Value::from("Bad."),
    });
    step_failed(&export(&world, 7, 1, 1, false), "Bad.");
}

/// `wp_send_json_success()` with an array: 200 with its data (the export's `url` rule applied).
#[test]
fn sent_json_success_200_data() {
    let world = requests_world();
    *world.step.ending.borrow_mut() = Some(StepEnd::Sent {
        success: true,
        data: Value::map([
            ("done", Value::Bool(true)),
            ("url", Value::from("file:///etc/passwd")),
        ]),
    });
    let reply = export(&world, 7, 1, 1, false);
    assert_eq!(reply.status, 200);
    assert_eq!(reply.body, Value::map([("done", Value::Bool(true))]));
}

/// Any other `wp_die()`: 500, its message, or classic's generic text.
#[test]
fn died_500_generic() {
    let world = requests_world();
    *world.step.ending.borrow_mut() = Some(StepEnd::Died {
        message: String::new(),
    });
    assert_eq!(
        refusal(&export(&world, 7, 1, 1, false)),
        (
            500,
            "privacy_step_died".into(),
            "An error has occurred. Please reload the page and try again.".into()
        )
    );
    *world.step.ending.borrow_mut() = Some(StepEnd::Died {
        message: "Gone <script>x</script>away".into(),
    });
    assert_eq!(
        refusal(&erase(&world, 8, 1, 1)),
        (500, "privacy_step_died".into(), "Gone xaway".into())
    );
}

/// A PHP exception the step did not throw itself: the write fails, as `_wp_admin_rest_write()` catches it.
#[test]
fn foreign_exception_write_failed() {
    let world = requests_world();
    world.step.rethrow.set(true);
    assert_eq!(
        refusal(&export(&world, 7, 1, 1, false)),
        (
            500,
            "privacy_write_failed".into(),
            "An error has occurred. Please reload the page and try again.".into()
        )
    );
    // A callback that throws inside the step is the same.
    let world = requests_world();
    one_exporter(&world, page(Value::List(Vec::new()), true));
    *world.privacy_helpers.callback_fails.borrow_mut() = Some(ShellFailure::Thrown {
        detail: "boom".into(),
    });
    assert_eq!(
        refusal(&export(&world, 7, 1, 1, false)).1,
        "privacy_write_failed"
    );
}

/// A request that cannot be read in the step is the write's failure.
#[test]
fn request_read_failure_write_failed() {
    let world = requests_world();
    world.requests().fail.set(true);
    assert_eq!(
        refusal(&export(&world, 7, 1, 1, false)).1,
        "privacy_write_failed"
    );
}

// ---- Before the step --------------------------------------------------------------------------------------------

/// An id that is not a request of the route's type is refused before the step runs.
#[test]
fn wrong_type_request_refused_before_step() {
    let world = requests_world();
    assert_eq!(
        refusal(&export(&world, 8, 1, 1, false)),
        (
            400,
            "privacy_request_invalid".into(),
            "Invalid personal data request.".into()
        )
    );
    assert_eq!(
        refusal(&erase(&world, 7, 1, 1)).1,
        "privacy_request_invalid"
    );
    assert_eq!(world.step.runs.get(), 0);
    assert!(world.scope.runs.borrow().is_empty());
}

/// The capability of the route's type, with the Ajax handlers' text, before any id is read.
#[test]
fn step_permission_before_ids() {
    let world = Rc::new(World::new());
    world.request(7, EXPORT, EMAIL);
    world.erase_screen();
    assert_eq!(
        refusal(&export(&world, 7, 1, 1, false)),
        (
            403,
            "privacy_requests_forbidden".into(),
            "Sorry, you are not allowed to perform this action.".into()
        )
    );
    assert!(world.posts.reads.borrow().is_empty());
    let reply = world.call(
        EXPORT_STEP,
        None,
        &[("id", Value::Int(7))],
        &[("exporter", Value::Int(1)), ("page", Value::Int(1))],
    );
    assert_eq!(refusal(&reply).1, "rest_not_logged_in");
    // Erasing needs both capabilities.
    let world = Rc::new(World::new());
    world.grant(&["erase_others_personal_data"]);
    assert_eq!(refusal(&erase(&world, 8, 1, 1)).0, 403);
}

/// `exporter` and `page` are required integers; `type` only the route's own.
#[test]
fn step_arguments_checked() {
    let world = requests_world();
    let reply = world.call(EXPORT_STEP, ME, &[("id", Value::Int(7))], &[]);
    assert_eq!(refusal(&reply).1, "rest_missing_callback_param");
    let reply = world.call(
        EXPORT_STEP,
        ME,
        &[("id", Value::Int(7))],
        &[("exporter", Value::from("one")), ("page", Value::Int(1))],
    );
    assert_eq!(refusal(&reply).1, "rest_invalid_param");
    let reply = world.call(
        EXPORT_STEP,
        ME,
        &[("id", Value::Int(7))],
        &[
            ("type", Value::from(ERASE)),
            ("exporter", Value::Int(1)),
            ("page", Value::Int(1)),
        ],
    );
    assert_eq!(refusal(&reply).1, "rest_invalid_param");
    // Digits as text are integers.
    let reply = world.call(
        ERASE_STEP,
        ME,
        &[("id", Value::Int(8))],
        &[("eraser", Value::from("1")), ("page", Value::from("1"))],
    );
    assert_eq!(reply.status, 200, "{:?}", reply.body);
    assert_eq!(world.step.runs.get(), 1);
}

/// Without core's step filters (or the requests), the step is not run: 501 `privacy`, after the permission check.
#[test]
fn unbound_pages_501() {
    let world = requests_world();
    world.pages_bound.set(false);
    assert_eq!(area(&export(&world, 7, 1, 1, false)), "privacy");
    assert_eq!(area(&erase(&world, 8, 1, 1)), "privacy");
    assert_eq!(world.step.runs.get(), 0);
    // Refused first.
    let world = Rc::new(World::new());
    world.pages_bound.set(false);
    assert_eq!(refusal(&export(&world, 7, 1, 1, false)).0, 403);
}

/// The two routes are operations declaring the hooks they fire.
#[test]
fn step_routes_are_operations_with_hooks() {
    let world = requests_world();
    let routes = world.routes();
    let hooks = |name: &str| {
        let route = routes
            .iter()
            .find(|r| r.name.as_str() == name)
            .unwrap_or_else(|| panic!("no {name}"));
        assert!(matches!(
            route.handler,
            speedyspec_admin_contracts::RouteHandler::Operation(_)
        ));
        route.hooks.clone()
    };
    assert_eq!(
        hooks(EXPORT_STEP),
        vec![
            "wp_privacy_personal_data_exporters".to_owned(),
            "wp_privacy_personal_data_export_page".to_owned()
        ]
    );
    assert_eq!(
        hooks(ERASE_STEP),
        vec![
            "wp_privacy_personal_data_erasers".to_owned(),
            "wp_privacy_personal_data_erasure_page".to_owned()
        ]
    );
    let operations = speedyspec_admin_privacy::privacy_operations(Rc::new(|| unreachable!()));
    let names: Vec<_> = operations
        .iter()
        .map(|o| o.spec.name.as_str().to_owned())
        .collect();
    assert_eq!(names, vec![EXPORT_STEP.to_owned(), ERASE_STEP.to_owned()]);
}

/// Without the posts area the request the step names cannot be read: 501 `posts`, after the permission check, and
/// nothing runs.
#[test]
fn unbound_posts_501() {
    let world = requests_world();
    world.posts_bound.set(false);
    assert_eq!(area(&export(&world, 7, 1, 1, false)), "posts");
    assert_eq!(area(&erase(&world, 8, 1, 1)), "posts");
    assert_eq!(world.step.runs.get(), 0);
    // Refused first.
    let world = Rc::new(World::new());
    world.posts_bound.set(false);
    assert_eq!(refusal(&export(&world, 7, 1, 1, false)).0, 403);
}
