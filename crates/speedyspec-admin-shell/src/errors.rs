//! WordPress's REST errors, as the shell's routes answer them.

use speedyspec_admin_contracts::{AdminError, AdminReply};
use speedyspec_operation_contracts::Value;

use crate::ShellPorts;

/// `{code, message, data: {status}}`.
pub(crate) fn error(code: &str, message: String, status: u16) -> AdminError {
    AdminError::Handler {
        code: code.to_owned(),
        message,
        status,
    }
}

/// `rest_not_logged_in`, 401.
pub(crate) fn not_logged_in(ports: &ShellPorts) -> AdminError {
    error(
        "rest_not_logged_in",
        ports.helpers.translate("You are not currently logged in."),
        401,
    )
}

/// `rest_forbidden`, 403, with `message` (translated).
pub(crate) fn forbidden(ports: &ShellPorts, message: &str) -> AdminError {
    error("rest_forbidden", ports.helpers.translate(message), 403)
}

/// A failure WordPress would not show: 500, in generic words.
pub(crate) fn internal(ports: &ShellPorts) -> AdminError {
    error(
        "ss_admin_error",
        ports
            .helpers
            .translate("The request could not be processed."),
        500,
    )
}

/// `rest_missing_callback_param`, 400: `Missing parameter(s): a, b`, with `data.params`.
pub(crate) fn missing_params(ports: &ShellPorts, params: &[&str]) -> AdminReply {
    let message = ports
        .helpers
        .translate("Missing parameter(s): %s")
        .replacen("%s", &params.join(", "), 1);
    reply(
        400,
        "rest_missing_callback_param",
        message,
        Value::map([
            ("status", Value::Int(400)),
            (
                "params",
                Value::List(params.iter().map(|p| Value::from(*p)).collect()),
            ),
        ]),
    )
}

/// `rest_invalid_param`, 400: `Invalid parameter(s): a`, with `data.params` and `data.details` for each refused one,
/// as `WP_REST_Request::has_valid_params()` answers.
pub(crate) fn invalid_params(ports: &ShellPorts, invalid: &[(&str, &str, String)]) -> AdminReply {
    let names: Vec<&str> = invalid.iter().map(|(name, _, _)| *name).collect();
    let message = ports
        .helpers
        .translate("Invalid parameter(s): %s")
        .replacen("%s", &names.join(", "), 1);
    let params = Value::map(
        invalid
            .iter()
            .map(|(name, _, why)| (*name, Value::from(why.as_str()))),
    );
    let details = Value::map(invalid.iter().map(|(name, code, why)| {
        (
            *name,
            Value::map([
                ("code", Value::from(*code)),
                ("message", Value::from(why.as_str())),
                ("data", Value::map([("param", Value::from(*name))])),
            ]),
        )
    }));
    reply(
        400,
        "rest_invalid_param",
        message,
        Value::map([
            ("status", Value::Int(400)),
            ("params", params),
            ("details", details),
        ]),
    )
}

fn reply(status: u16, code: &str, message: String, data: Value) -> AdminReply {
    AdminReply {
        status,
        body: Value::map([
            ("code", Value::from(code)),
            ("message", Value::from(message)),
            ("data", data),
        ]),
        headers: Vec::new(),
    }
}
