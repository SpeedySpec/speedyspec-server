//! The errors every content route answers, as WordPress's REST server and the reference controllers answer them. The
//! shapes are the shell's ([`speedyspec_admin_shell::errors`]); the words go through [`ContentHelpers::translate`].
//!
//! [`ContentHelpers::translate`]: crate::ContentHelpers::translate

use std::rc::Rc;

use speedyspec_admin::text::rest_text_error;
use speedyspec_admin_contracts::{AdminError, AdminReply};
use speedyspec_admin_shell::ShellFailure;
use speedyspec_admin_shell::errors::{InvalidParam, error};
use speedyspec_operation_contracts::Value;

use crate::ContentPorts;

/// `rest_not_logged_in`, 401.
pub fn not_logged_in(ports: &ContentPorts) -> AdminError {
    error(
        "rest_not_logged_in",
        ports.helpers.translate("You are not currently logged in."),
        401,
    )
}

/// `rest_forbidden`, 403, with `message` (translated).
pub fn forbidden(ports: &ContentPorts, message: &str) -> AdminError {
    error("rest_forbidden", ports.helpers.translate(message), 403)
}

/// An area not converted yet: 501 `ss_admin_unavailable` with `data.area`.
pub fn unavailable(area: &str) -> AdminError {
    AdminError::Unavailable {
        area: area.to_owned(),
    }
}

/// The port of `area`, or [`unavailable`] when nothing is bound for it.
pub fn require<P: ?Sized>(port: &Option<Rc<P>>, area: &str) -> Result<Rc<P>, AdminError> {
    port.clone().ok_or_else(|| unavailable(area))
}

/// A failure WordPress would not show: 500, in generic words.
pub fn internal(ports: &ContentPorts) -> AdminError {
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
pub fn failed(ports: &ContentPorts, failure: ShellFailure) -> AdminError {
    match failure {
        ShellFailure::Died { message, status } => error("wp_die", message, status),
        ShellFailure::Thrown { .. } => error(
            "internal_server_error",
            ports
                .helpers
                .translate("There has been a critical error on this website."),
            500,
        ),
    }
}

/// `result`, unless a helper failed while it was computed. Only for work outside a write: a failure met inside
/// [`run_write`] or [`run_without_posted_body`] belongs to the write scope, which answers it.
pub fn checked<T>(ports: &ContentPorts, result: Result<T, AdminError>) -> Result<T, AdminError> {
    match ports.helpers.take_failure() {
        Some(failure) => Err(failed(ports, failure)),
        None => result,
    }
}

/// A port's failure, as the Global Constraints answer it: a die or throw a helper recorded, else 500
/// `ss_admin_error`.
pub fn port_failed<T>(ports: &ContentPorts) -> Result<T, AdminError> {
    checked(ports, Err(internal(ports)))
}

/// `_wp_admin_rest_write( $write, $prefix )` (the terms and links writes): a helper failure met before the write
/// stops the route here (PHP would never have entered the write); one met inside belongs to the scope, which answers
/// it (`{prefix}_write_died`, `{prefix}_write_failed`), so the helpers' own copy of it is discarded.
pub fn run_write(
    ports: &ContentPorts,
    prefix: &str,
    write: &mut dyn FnMut() -> Result<Value, AdminError>,
) -> Result<Value, AdminError> {
    if let Some(failure) = ports.helpers.take_failure() {
        return Err(failed(ports, failure));
    }
    let answer = ports.write_scope.run(prefix, write);
    let _inside_the_write = ports.helpers.take_failure();
    answer
}

/// `_wp_admin_without_posted_body( $write )` (the posts and media writes), with [`run_write`]'s rule for helper
/// failures.
pub fn run_without_posted_body(
    ports: &ContentPorts,
    write: &mut dyn FnMut() -> Result<Value, AdminError>,
) -> Result<Value, AdminError> {
    if let Some(failure) = ports.helpers.take_failure() {
        return Err(failed(ports, failure));
    }
    let answer = ports.write_scope.without_posted_body(write);
    let _inside_the_write = ports.helpers.take_failure();
    answer
}

/// `_wp_admin_rest_text_error( $error )` over a route's refusal: its message made text (tags stripped, entities
/// decoded) once, its status kept. Anything that is not a `WP_Error` (an unbound area) passes as it is. A route applies
/// it once, to whatever its write brackets give back.
pub fn text_error(ports: &ContentPorts, refused: AdminError) -> AdminError {
    match refused {
        AdminError::Handler {
            code,
            message,
            status,
        } => rest_text_error(ports.helpers.as_ref(), &code, &message, Some(status)),
        other => other,
    }
}

/// `rest_missing_callback_param`, 400: `Missing parameter(s): a, b`, with `data.params`.
pub fn missing_params(ports: &ContentPorts, params: &[&str]) -> AdminReply {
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

/// `rest_invalid_param`, 400, as `WP_REST_Request::has_valid_params()` and `sanitize_params()` answer it:
/// `Invalid parameter(s): a, b`, each refused parameter's message in `data.params` and its own error (code, message,
/// data) in `data.details`.
pub fn invalid_params(ports: &ContentPorts, invalid: &[InvalidParam]) -> AdminReply {
    let entries: Vec<(&str, &str, Option<&InvalidParam>)> = invalid
        .iter()
        .map(|p| (p.name.as_str(), p.message.as_str(), Some(p)))
        .collect();
    refused_params(ports, &entries)
}

/// `rest_invalid_param`, 400, for parameters each refused with a message and, when a `WP_Error` refused it, that
/// error's details (a validate callback's `false` has none). With no details at all, `data.details` is `[]`, as PHP
/// encodes an empty array.
pub(crate) fn refused_params(
    ports: &ContentPorts,
    refused: &[(&str, &str, Option<&InvalidParam>)],
) -> AdminReply {
    let names: Vec<&str> = refused.iter().map(|(name, _, _)| *name).collect();
    let message = ports
        .helpers
        .translate("Invalid parameter(s): %s")
        .replacen("%s", &names.join(", "), 1);
    let params = Value::map(
        refused
            .iter()
            .map(|(name, message, _)| (*name, Value::from(*message))),
    );
    let details: Vec<(&str, Value)> = refused
        .iter()
        .filter_map(|(name, _, detail)| {
            detail.map(|p| {
                (
                    *name,
                    Value::map([
                        ("code", Value::from(p.code.as_str())),
                        ("message", Value::from(p.message.as_str())),
                        ("data", p.data.clone()),
                    ]),
                )
            })
        })
        .collect();
    let details = if details.is_empty() {
        Value::List(Vec::new())
    } else {
        Value::map(details)
    };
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
