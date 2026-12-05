//! The users routes' errors, as WordPress's REST server and the reference controller answer them. The shapes are the
//! shell's ([`speedyspec_admin_shell::errors`]); these read their words through [`UsersPorts`].

use speedyspec_admin::text::{
    TextHelpers, WRITE_FAILED_MESSAGE, inline_markup, list_table_text, rest_text_error,
    write_failed as failed_write,
};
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

/// `_wp_admin_rest_write( $write, 'user' )` as a user form runs it, for `form_error()`: a helper failure met before
/// the write stops the route here (the outer error, answered bare as [`failed`] answers it: PHP never reached the
/// write, nor `form_error()`); the write's own answer comes back as the scope gave it, its error's message still
/// markup, for [`form_outcome`] to make text once.
pub(crate) fn form_write(
    p: &UsersPorts,
    write: &mut dyn FnMut() -> Result<Value, AdminError>,
) -> Result<Result<Value, AdminError>, AdminError> {
    if let Some(failure) = p.helpers.take_failure() {
        return Err(failed(p, failure));
    }
    let answer = p.writes_scope.run(WRITE_PREFIX, write);
    let _inside_the_write = p.helpers.take_failure();
    Ok(answer)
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

/// One parameter `WP_REST_Request::has_valid_params()` refused: its name, and its error's code, message and data.
pub(crate) struct InvalidParam {
    pub name: &'static str,
    pub code: &'static str,
    pub message: String,
    pub data: Value,
}

/// `rest_invalid_type`: `name` is not of type `kind` (`data.param`).
pub(crate) fn not_of_type(p: &UsersPorts, name: &'static str, kind: &str) -> InvalidParam {
    InvalidParam {
        name,
        code: "rest_invalid_type",
        message: p
            .helpers
            .translate("%1$s is not of type %2$s.")
            .replacen("%1$s", name, 1)
            .replacen("%2$s", kind, 1),
        data: Value::map([("param", Value::from(name))]),
    }
}

/// `rest_not_in_enum`: `name` is not one of `allowed` (`wp_sprintf()`'s `%l`; no data).
pub(crate) fn not_in_enum(p: &UsersPorts, name: &'static str, allowed: &[&str]) -> InvalidParam {
    let list = match allowed {
        [one] => (*one).to_owned(),
        [rest @ .., last] => format!("{} and {last}", rest.join(", ")),
        [] => String::new(),
    };
    InvalidParam {
        name,
        code: "rest_not_in_enum",
        message: p
            .helpers
            .translate("%1$s is not one of %2$l.")
            .replacen("%1$s", name, 1)
            .replacen("%2$l", &list, 1),
        data: Value::Null,
    }
}

/// `rest_invalid_param`, 400, for the parameters `WP_REST_Request::has_valid_params()` refused, in the order the
/// route registers them: `data.params` each one's message, `data.details` each one's error.
pub(crate) fn invalid_params(p: &UsersPorts, invalid: &[InvalidParam]) -> AdminReply {
    let names: Vec<&str> = invalid.iter().map(|i| i.name).collect();
    let message =
        p.helpers
            .translate("Invalid parameter(s): %s")
            .replacen("%s", &names.join(", "), 1);
    let params = Value::map(
        invalid
            .iter()
            .map(|i| (i.name, Value::from(i.message.as_str()))),
    );
    let details = Value::map(invalid.iter().map(|i| {
        (
            i.name,
            Value::map([
                ("code", Value::from(i.code)),
                ("message", Value::from(i.message.as_str())),
                ("data", i.data.clone()),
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

/// `rest_invalid_param`, 400, for one parameter not of `kind` (`rest_invalid_type`).
pub(crate) fn invalid_type(p: &UsersPorts, name: &'static str, kind: &str) -> AdminReply {
    invalid_params(p, &[not_of_type(p, name, kind)])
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

/// One error of a user form: a `WP_Error` entry, with its `form-field`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FormError {
    pub code: String,
    /// The message, markup kept (`<strong>Error:</strong> …`).
    pub message: String,
    /// The form field it belongs to (its data's `form-field`), when it names one.
    pub field: Option<String>,
}

/// A user form's errors, every one of them (Notification): the `WP_Error` `wp_admin_save_user()` collects, in the
/// order they were added.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct FormErrors(pub Vec<FormError>);

impl FormErrors {
    /// `$errors->add( $code, $message, $field ? array( 'form-field' => $field ) : '' )`.
    pub fn add(&mut self, code: &str, message: String, field: Option<&str>) {
        self.0.push(FormError {
            code: code.to_owned(),
            message,
            field: field.map(str::to_owned),
        });
    }

    /// `$errors->has_errors()`.
    pub fn has_errors(&self) -> bool {
        !self.0.is_empty()
    }

    /// The errors as `WP_Error` keeps them: by code, the codes in the order first added, each code's messages in
    /// order, and each code's field the last one given for it (`add()` with data replaces the code's data).
    pub fn grouped(&self) -> Vec<FormError> {
        let mut codes: Vec<&str> = Vec::new();
        for error in &self.0 {
            if !codes.contains(&error.code.as_str()) {
                codes.push(&error.code);
            }
        }
        let mut out = Vec::with_capacity(self.0.len());
        for code in codes {
            let field = self
                .0
                .iter()
                .rev()
                .filter(|e| e.code == code)
                .find_map(|e| e.field.clone());
            out.extend(self.0.iter().filter(|e| e.code == code).map(|e| FormError {
                code: e.code.clone(),
                message: e.message.clone(),
                field: field.clone(),
            }));
        }
        out
    }

    /// `form_error( $error )`: the first error's `code` and `message` (made text), its status (`status`, else 400),
    /// and `data.field` (the first error's field, or null) and `data.errors`: every error, grouped as
    /// [`FormErrors::grouped`], each `code`, `message` (cut to the inline subset, `_wp_admin_inline_markup()`) and
    /// `field`.
    pub fn to_reply(&self, text: &dyn TextHelpers, status: Option<u16>) -> AdminReply {
        let errors = self.grouped();
        let status = status.unwrap_or(400);
        let (code, message) = errors
            .first()
            .map(|e| (e.code.clone(), list_table_text(text, &e.message)))
            .unwrap_or_default();
        let field = |f: &Option<String>| f.as_deref().map_or(Value::Null, Value::from);
        let list = errors
            .iter()
            .map(|e| {
                Value::map([
                    ("code", Value::from(e.code.as_str())),
                    (
                        "message",
                        Value::from(inline_markup(text, Some(&e.message))),
                    ),
                    ("field", field(&e.field)),
                ])
            })
            .collect();
        reply(
            status,
            &code,
            message,
            Value::map([
                ("status", Value::Int(i64::from(status))),
                (
                    "field",
                    errors.first().map_or(Value::Null, |e| field(&e.field)),
                ),
                ("errors", Value::List(list)),
            ]),
        )
    }
}

/// What a user form's write ended with (`_wp_admin_rest_write()`'s answer from [`form_write`], then `form_error()` on
/// an error): what it computed (`outcome`), or the reply its errors answer: the form's errors all at once; any other
/// error of the write (`role_forbidden`, `user_write_died`, a `WP_Error` of `wp_insert_user()`) as a form error of its
/// own, with its status, its raw message made text once for `message` and cut to the inline subset for
/// `data.errors`. An unavailable area passes through.
pub(crate) fn form_outcome<T>(
    p: &UsersPorts,
    written: Result<Value, AdminError>,
    outcome: Option<Result<T, FormErrors>>,
) -> Result<Result<T, AdminReply>, AdminError> {
    match written {
        Err(AdminError::Handler {
            code,
            message,
            status,
        }) => {
            let mut errors = FormErrors::default();
            errors.add(&code, message, None);
            Ok(Err(errors.to_reply(p.text.as_ref(), Some(status))))
        }
        Err(other) => Err(other),
        Ok(_) => match outcome {
            Some(Ok(value)) => Ok(Ok(value)),
            Some(Err(errors)) => Ok(Err(errors.to_reply(p.text.as_ref(), None))),
            None => Err(write_failed(p)),
        },
    }
}
