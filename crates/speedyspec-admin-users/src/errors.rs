//! The users routes' errors, as WordPress's REST server and the reference controller answer them. The shapes are the
//! shell's ([`speedyspec_admin_shell::errors`]); these read their words through [`UsersPorts`].

use speedyspec_admin::text::{WRITE_FAILED_MESSAGE, rest_text_error, write_failed as failed_write};
use speedyspec_admin_contracts::{AdminError, AdminReply};
use speedyspec_admin_shell::ShellFailure;
use speedyspec_admin_shell::errors::error;
use speedyspec_operation_contracts::Value;
use speedyspec_php_serialize::{PhpKey, PhpValue};
use speedyspec_wp_users_contracts::UserWriteError;

use crate::UsersPorts;

/// The prefix of the users writes' errors (`user_write_died`, `user_write_failed`).
pub(crate) const WRITE_PREFIX: &str = "user";

/// `rest_not_logged_in`, 401.
pub(crate) fn not_logged_in(p: &UsersPorts) -> AdminError {
    error(
        "rest_not_logged_in",
        p.helpers.translate("You are not currently logged in."),
        401,
    )
}

/// A failure WordPress would not show: 500, in generic words.
pub(crate) fn internal(p: &UsersPorts) -> AdminError {
    error(
        "ss_admin_error",
        p.helpers.translate("The request could not be processed."),
        500,
    )
}

/// `user_write_failed`, 500: what a port's infrastructure error inside a write answers, as the reference's
/// `catch ( Throwable )` in `_wp_admin_rest_write()`.
pub(crate) fn write_failed(p: &UsersPorts) -> AdminError {
    failed_write(WRITE_PREFIX, &p.helpers.translate(WRITE_FAILED_MESSAGE))
}

/// `_wp_admin_rest_text_error( $error )`: a write's error as the route answers it, its message made text. Errors that
/// are not WordPress errors (an unavailable area) pass through.
fn text_error(p: &UsersPorts, error: AdminError) -> AdminError {
    match error {
        AdminError::Handler {
            code,
            message,
            status,
        } => rest_text_error(p.text.as_ref(), &code, &message, Some(status)),
        other => other,
    }
}

/// A `WP_Error` a port answered, as the route's error: its code and message, and its `data['status']`, 400 without
/// one (the scope's `_wp_admin_rest_text_error()` makes the message text).
pub(crate) fn wp_error(e: UserWriteError) -> AdminError {
    let status = match &e.data {
        PhpValue::Array(entries) => entries.iter().find_map(|(key, value)| match (key, value) {
            (PhpKey::Str(key), PhpValue::Int(status)) if key == b"status" => {
                u16::try_from(*status).ok()
            }
            (PhpKey::Str(key), PhpValue::Str(status)) if key == b"status" => {
                std::str::from_utf8(status).ok()?.parse().ok()
            }
            _ => None,
        }),
        _ => None,
    };
    AdminError::Handler {
        code: e.code,
        message: e.message,
        status: status.unwrap_or(400),
    }
}

/// An area not converted yet: 501 `ss_admin_unavailable` with `data.area`.
pub(crate) fn unavailable(area: &str) -> AdminError {
    AdminError::Unavailable {
        area: area.to_owned(),
    }
}

/// What plugin code's failure answers: a `wp_die()` as WordPress's JSON die handler answers it, an exception as
/// WordPress's fatal error handler does (500 `internal_server_error`).
pub(crate) fn failed(p: &UsersPorts, failure: ShellFailure) -> AdminError {
    match failure {
        ShellFailure::Died { message, status } => error("wp_die", message, status),
        ShellFailure::Thrown { .. } => error(
            "internal_server_error",
            p.helpers
                .translate("There has been a critical error on this website."),
            500,
        ),
    }
}

/// `result`, unless a helper failed while it was computed. Only for work outside a write: a failure met inside
/// [`run_write`] belongs to the write scope, which answers it.
pub(crate) fn checked<T>(p: &UsersPorts, result: Result<T, AdminError>) -> Result<T, AdminError> {
    match p.helpers.take_failure() {
        Some(failure) => Err(failed(p, failure)),
        None => result,
    }
}

/// `_wp_admin_rest_write( $write, 'user' )` as a route runs it, then `_wp_admin_rest_text_error()` on its error.
///
/// The rule every users route follows: a helper failure met before the write is the route's and stops it here
/// (PHP would never have entered the write); one met inside the write belongs to the scope, which answers it
/// (`user_write_died`, `user_write_failed`), so the helpers' own copy of it is discarded and a later [`checked`]
/// sees only what happens after the write.
pub(crate) fn run_write(
    p: &UsersPorts,
    write: &mut dyn FnMut() -> Result<Value, AdminError>,
) -> Result<Value, AdminError> {
    if let Some(failure) = p.helpers.take_failure() {
        return Err(failed(p, failure));
    }
    let answer = p.writes_scope.run(WRITE_PREFIX, write);
    let _inside_the_write = p.helpers.take_failure();
    answer.map_err(|e| text_error(p, e))
}

/// `rest_missing_callback_param`, 400: `Missing parameter(s): a, b`, with `data.params`.
pub(crate) fn missing_params(p: &UsersPorts, params: &[&str]) -> AdminReply {
    let message =
        p.helpers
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

/// `rest_invalid_param`, 400, for one parameter not of `kind` (`rest_invalid_type`), as
/// `WP_REST_Request::has_valid_params()` answers.
pub(crate) fn invalid_type(p: &UsersPorts, name: &str, kind: &str) -> AdminReply {
    let why = p
        .helpers
        .translate("%1$s is not of type %2$s.")
        .replacen("%1$s", name, 1)
        .replacen("%2$s", kind, 1);
    let message = p
        .helpers
        .translate("Invalid parameter(s): %s")
        .replacen("%s", name, 1);
    reply(
        400,
        "rest_invalid_param",
        message,
        Value::map([
            ("status", Value::Int(400)),
            ("params", Value::map([(name, Value::from(why.as_str()))])),
            (
                "details",
                Value::map([(
                    name,
                    Value::map([
                        ("code", Value::from("rest_invalid_type")),
                        ("message", Value::from(why)),
                        ("data", Value::map([("param", Value::from(name))])),
                    ]),
                )]),
            ),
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
