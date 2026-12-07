//! Unbound areas, and the errors every extension route answers with.

mod support;

use std::rc::Rc;

use indexmap::IndexMap;
use speedyspec_admin_contracts::{AdminError, unavailable_reply};
use speedyspec_admin_extensions::{
    ExtError, ParamRefusal, check_capability, checked, failed, invalid_params, missing_params,
    not_logged_in, require,
};
use speedyspec_admin_shell::ShellFailure;
use speedyspec_operation_contracts::Value;
use speedyspec_wp_plugins_contracts::Plugins;

use support::{World, s};

#[test]
fn require_reports_the_area() {
    let unbound: Option<Rc<dyn Plugins>> = None;
    let error = require(&unbound, "plugins").err().expect("unbound");
    assert_eq!(
        error,
        AdminError::Unavailable {
            area: "plugins".into()
        }
    );

    let reply = unavailable_reply("plugins");
    assert_eq!(reply.status, 501);
    assert_eq!(reply.body.get("code"), Some(&s("ss_admin_unavailable")));
    assert_eq!(
        reply.body.get("data"),
        Some(&Value::map([
            ("status", Value::Int(501)),
            ("area", s("plugins"))
        ]))
    );

    // Through `?` into an `ExtError`, the reply is the same.
    let converted: ExtError = error.into();
    assert_eq!(converted.into_reply(), reply);
}

#[test]
fn text_error_keeps_status_only() {
    let world = World::new();
    let ports = world.ports();
    let data = IndexMap::from([
        ("status".to_owned(), Value::Int(400)),
        (
            "form".to_owned(),
            Value::map([("hostname", s("example.org"))]),
        ),
        ("errorCode".to_owned(), s("x")),
    ]);
    let error = ExtError::from_data("plugin_invalid", "<a href=\"x\">A</a> &amp; B", data);
    assert_eq!(error.status, Some(400));
    let text = error.text(ports.helpers.as_ref());
    assert_eq!(text.message, "A & B");
    assert_eq!(text.status, Some(400));
    assert!(text.data.is_empty());
    let reply = text.into_reply();
    assert_eq!(reply.status, 400);
    assert_eq!(
        reply.body,
        Value::map([
            ("code", s("plugin_invalid")),
            ("message", s("A & B")),
            ("data", Value::map([("status", Value::Int(400))])),
        ])
    );

    // No status: 400.
    let bare = ExtError::from_data("upload_error", "Bad <b>file</b>", IndexMap::new());
    assert_eq!(bare.status, None);
    let text = bare.text(ports.helpers.as_ref());
    assert_eq!(text.status, Some(400));
    assert_eq!(text.message, "Bad file");
}

#[test]
fn reply_keeps_the_data_after_its_status() {
    let error = ExtError::new("fs_credentials_required", "Unable to connect.", 400)
        .with("form", Value::map([("hostname", s(""))]));
    let reply = error.into_reply();
    assert_eq!(reply.status, 400);
    assert_eq!(
        reply.body.get("data"),
        Some(&Value::map([
            ("status", Value::Int(400)),
            ("form", Value::map([("hostname", s(""))])),
        ]))
    );

    // A WordPress error with no status answers 500, its data as it is (`rest_convert_error_to_response()`).
    let bare = ExtError::from_data("x", "X", IndexMap::from([("a".to_owned(), Value::Int(1))]));
    let reply = bare.into_reply();
    assert_eq!(reply.status, 500);
    assert_eq!(
        reply.body.get("data"),
        Some(&Value::map([("a", Value::Int(1))]))
    );
    let reply = ExtError::from_data("x", "X", IndexMap::new()).into_reply();
    assert_eq!(reply.body.get("data"), Some(&Value::Null));
}

#[test]
fn handler_errors_convert() {
    let error: ExtError = AdminError::Handler {
        code: "rest_forbidden".into(),
        message: "No.".into(),
        status: 403,
    }
    .into();
    assert_eq!(error, ExtError::new("rest_forbidden", "No.", 403));
}

#[test]
fn capability_checks_answer_401_then_403() {
    let world = World::new();
    world.identity.grant(1, "activate_plugins");
    let ports = world.ports();
    let message = "Sorry, you are not allowed to manage plugins for this site.";

    let signed_out = check_capability(
        &ports,
        None,
        "activate_plugins",
        &[],
        message,
        "plugin_forbidden",
    )
    .expect_err("signed out");
    assert_eq!(signed_out, not_logged_in(ports.helpers.as_ref()));
    assert_eq!(
        signed_out,
        ExtError::new(
            "rest_not_logged_in",
            "You are not currently logged in.",
            401
        )
    );

    let refused = check_capability(
        &ports,
        Some(2),
        "activate_plugins",
        &[],
        message,
        "plugin_forbidden",
    )
    .expect_err("refused");
    assert_eq!(refused, ExtError::new("plugin_forbidden", message, 403));

    assert!(
        check_capability(
            &ports,
            Some(1),
            "activate_plugins",
            &[],
            message,
            "plugin_forbidden"
        )
        .is_ok()
    );
    // The signed-out check asked nothing.
    assert_eq!(
        world.identity.asked.borrow().as_slice(),
        &[
            (Some(2), "activate_plugins".to_owned()),
            (Some(1), "activate_plugins".to_owned())
        ]
    );
}

#[test]
fn helper_failures_replace_the_result() {
    let world = World::new();
    let ports = world.ports();

    assert_eq!(checked(&ports, Ok::<_, ExtError>(7)), Ok(7));

    *world.helpers.failure.borrow_mut() = Some(ShellFailure::Died {
        message: "<p>Stop.</p>".into(),
        status: 403,
    });
    assert_eq!(
        checked(&ports, Ok::<_, ExtError>(7)),
        Err(ExtError::new("wp_die", "<p>Stop.</p>", 403))
    );
    assert_eq!(checked(&ports, Ok::<_, ExtError>(7)), Ok(7), "taken once");

    assert_eq!(
        failed(
            &ports,
            ShellFailure::Thrown {
                detail: "secret detail".into()
            }
        ),
        ExtError::new(
            "internal_server_error",
            "There has been a critical error on this website.",
            500
        )
    );
}

#[test]
fn parameter_errors_match_wordpress() {
    let world = World::new();
    let ports = world.ports();

    let missing = missing_params(&ports, &["plugin", "list"]).into_reply();
    assert_eq!(missing.status, 400);
    assert_eq!(
        missing.body,
        Value::map([
            ("code", s("rest_missing_callback_param")),
            ("message", s("Missing parameter(s): plugin, list")),
            (
                "data",
                Value::map([
                    ("status", Value::Int(400)),
                    ("params", Value::List(vec![s("plugin"), s("list")])),
                ])
            ),
        ])
    );

    let invalid = invalid_params(
        &ports,
        &[(
            "plugin",
            ParamRefusal::with_param(
                "rest_invalid_type",
                "plugin is not of type string.".into(),
                "plugin",
            ),
        )],
    )
    .into_reply();
    assert_eq!(
        invalid.body,
        Value::map([
            ("code", s("rest_invalid_param")),
            ("message", s("Invalid parameter(s): plugin")),
            (
                "data",
                Value::map([
                    ("status", Value::Int(400)),
                    (
                        "params",
                        Value::map([("plugin", s("plugin is not of type string."))])
                    ),
                    (
                        "details",
                        Value::map([(
                            "plugin",
                            Value::map([
                                ("code", s("rest_invalid_type")),
                                ("message", s("plugin is not of type string.")),
                                ("data", Value::map([("param", s("plugin"))])),
                            ])
                        )])
                    ),
                ])
            ),
        ])
    );
}
