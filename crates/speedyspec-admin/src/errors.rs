//! WordPress's REST errors, as admin routes answer them.

use speedyspec_admin_contracts::{AdminError, AdminReply, unavailable_reply};
use speedyspec_operation_contracts::Value;

/// `error` as the reply WordPress's REST server would send for it.
pub fn error_reply(error: AdminError) -> AdminReply {
    match error {
        AdminError::Handler {
            code,
            message,
            status,
        } => error_body_reply(
            status,
            &code,
            message,
            Value::map([("status", Value::Int(i64::from(status)))]),
        ),
        AdminError::Unavailable { area } => unavailable_reply(&area),
        other => error_body_reply(
            500,
            "ss_admin_error",
            other.to_string(),
            Value::map([("status", Value::Int(500))]),
        ),
    }
}

/// `{code, message, data}` answered with `status`.
pub fn error_body_reply(status: u16, code: &str, message: String, data: Value) -> AdminReply {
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
