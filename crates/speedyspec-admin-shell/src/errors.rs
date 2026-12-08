//! WordPress's REST errors, as the shell's routes (and the area crates' routes) answer them.

use speedyspec_admin_contracts::{AdminError, AdminReply, unavailable_reply};
use speedyspec_operation_contracts::Value;

use crate::{ShellFailure, ShellHelpers, ShellPorts};

/// `{code, message, data: {status}}`.
pub fn error(code: &str, message: String, status: u16) -> AdminError {
    AdminError::Handler {
        code: code.to_owned(),
        message,
        status,
    }
}

/// `rest_not_logged_in`, 401.
pub fn not_logged_in(ports: &ShellPorts) -> AdminError {
    error(
        "rest_not_logged_in",
        ports.helpers.translate("You are not currently logged in."),
        401,
    )
}

/// `rest_forbidden`, 403, with `message` (translated).
pub fn forbidden(ports: &ShellPorts, message: &str) -> AdminError {
    error("rest_forbidden", ports.helpers.translate(message), 403)
}

/// A failure WordPress would not show: 500, in generic words.
pub fn internal(ports: &ShellPorts) -> AdminError {
    error(
        "ss_admin_error",
        ports
            .helpers
            .translate("The request could not be processed."),
        500,
    )
}

/// What plugin code's failure answers: a `wp_die()` as WordPress's JSON die handler answers it (`wp_die`, its
/// message and status), an exception as WordPress's fatal error handler does (500 `internal_server_error`).
pub fn failed(ports: &ShellPorts, failure: ShellFailure) -> AdminError {
    crate::area::failure(ports.helpers.as_ref(), failure)
}

/// `result`, unless a helper failed while it was computed.
pub fn checked<T>(ports: &ShellPorts, result: Result<T, AdminError>) -> Result<T, AdminError> {
    crate::area::checked(ports.helpers.as_ref(), result)
}

/// `rest_missing_callback_param`, 400: `Missing parameter(s): a, b`, with `data.params`.
pub fn missing_params(ports: &ShellPorts, params: &[&str]) -> AdminReply {
    missing_parameters(ports.helpers.as_ref(), params)
}

/// [`missing_params`], its words read through `helpers` (for the area crates' routes).
pub fn missing_parameters(helpers: &dyn ShellHelpers, params: &[&str]) -> AdminReply {
    let message =
        helpers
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
pub fn invalid_params(ports: &ShellPorts, invalid: &[(&str, &str, String)]) -> AdminReply {
    let invalid: Vec<InvalidParam> = invalid
        .iter()
        .map(|(name, code, why)| InvalidParam {
            name: (*name).to_owned(),
            code: (*code).to_owned(),
            message: why.clone(),
            data: Value::map([("param", Value::from(*name))]),
        })
        .collect();
    invalid_param_details(ports, &invalid)
}

/// `rest_invalid_param`, 400, for parameters whose validate callbacks answered `false`: each `Invalid parameter.`,
/// with no details (an empty PHP array).
pub fn invalid_params_refused(ports: &ShellPorts, names: &[&str]) -> AdminReply {
    let message = ports
        .helpers
        .translate("Invalid parameter(s): %s")
        .replacen("%s", &names.join(", "), 1);
    let invalid = ports.helpers.translate("Invalid parameter.");
    let params = Value::map(names.iter().map(|n| (*n, Value::from(invalid.as_str()))));
    reply(
        400,
        "rest_invalid_param",
        message,
        Value::map([
            ("status", Value::Int(400)),
            ("params", params),
            ("details", Value::List(Vec::new())),
        ]),
    )
}

/// One refused parameter: its name, and its error as `rest_convert_error_to_response()` gives it (`data` is the
/// error's own data, `null` when it has none).
pub struct InvalidParam {
    /// The parameter's name.
    pub name: String,
    /// Its error's code.
    pub code: String,
    /// Its error's message.
    pub message: String,
    /// Its error's data.
    pub data: Value,
}

/// `rest_invalid_param`, 400, for `invalid`, each with its own error's code, message and data in `data.details`.
pub fn invalid_param_details(ports: &ShellPorts, invalid: &[InvalidParam]) -> AdminReply {
    invalid_parameters(ports.helpers.as_ref(), invalid)
}

/// [`invalid_param_details`], its words read through `helpers` (for the area crates' routes).
pub fn invalid_parameters(helpers: &dyn ShellHelpers, invalid: &[InvalidParam]) -> AdminReply {
    let names: Vec<&str> = invalid.iter().map(|p| p.name.as_str()).collect();
    let message =
        helpers
            .translate("Invalid parameter(s): %s")
            .replacen("%s", &names.join(", "), 1);
    let params = Value::map(
        invalid
            .iter()
            .map(|p| (p.name.as_str(), Value::from(p.message.as_str()))),
    );
    let details = Value::map(invalid.iter().map(|p| {
        (
            p.name.as_str(),
            Value::map([
                ("code", Value::from(p.code.as_str())),
                ("message", Value::from(p.message.as_str())),
                ("data", p.data.clone()),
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

/// `error` as the reply WordPress's REST server would send for it.
pub fn error_reply(error: AdminError) -> AdminReply {
    match error {
        AdminError::Handler {
            code,
            message,
            status,
        } => reply(
            status,
            &code,
            message,
            Value::map([("status", Value::Int(i64::from(status)))]),
        ),
        AdminError::Unavailable { area } => unavailable_reply(&area),
        other => reply(
            500,
            "ss_admin_error",
            other.to_string(),
            Value::map([("status", Value::Int(500))]),
        ),
    }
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
