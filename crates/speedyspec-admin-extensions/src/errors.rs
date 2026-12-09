//! WordPress's REST errors, as the extension routes answer them: [`ExtError`] (a `WP_Error` with its data), the
//! authentication and capability checks every route makes first, and the unavailable areas.
//!
//! [`checked`], [`failed`], [`missing_params`] and [`invalid_params`] copy the shell's private helpers of the same
//! names (`speedyspec-admin-shell`'s `errors.rs`) over [`ExtensionHelpers`]; the Q3 follow-up moves both copies into
//! one shared place.

use std::fmt;
use std::rc::Rc;

use indexmap::IndexMap;
use speedyspec_admin_contracts::{AdminError, AdminReply, UNAVAILABLE_CODE, UNAVAILABLE_MESSAGE};
use speedyspec_admin_shell::ShellFailure;
use speedyspec_operation_contracts::Value;

use crate::{ExtensionHelpers, ExtensionPorts};

/// The code of [`ExtError::php_error`]: a PHP `Error` escaped the code a port ran.
pub const PHP_ERROR_CODE: &str = "ss_admin_php_error";

/// The code of [`ExtError::php_exception`]: a PHP `Exception` escaped the code a port ran.
pub const PHP_EXCEPTION_CODE: &str = "ss_admin_php_exception";

/// A `WP_Error` a route answers: its code, message, status (`data.status`; `None` when its data has none) and the
/// rest of its data, in order (Value Object). The data is boxed so a `Result` carrying the error stays small.
#[derive(Clone, Debug, PartialEq)]
pub struct ExtError {
    pub code: String,
    pub message: String,
    pub status: Option<u16>,
    pub data: Box<IndexMap<String, Value>>,
}

impl ExtError {
    /// `new WP_Error( $code, $message, array( 'status' => $status ) )`.
    pub fn new(code: &str, message: impl Into<String>, status: u16) -> ExtError {
        ExtError {
            code: code.to_owned(),
            message: message.into(),
            status: Some(status),
            data: Box::default(),
        }
    }

    /// A `WP_Error` whose data is `data`: its `status` (a number, or a numeric string) becomes [`ExtError::status`].
    pub fn from_data(
        code: &str,
        message: impl Into<String>,
        mut data: IndexMap<String, Value>,
    ) -> ExtError {
        let status = data.shift_remove("status").and_then(|s| match s {
            Value::Int(i) => u16::try_from(i).ok(),
            Value::Float(f) if f.is_finite() => u16::try_from(f as i64).ok(),
            Value::String(s) => s.trim().parse().ok(),
            _ => None,
        });
        ExtError {
            code: code.to_owned(),
            message: message.into(),
            status,
            data: Box::new(data),
        }
    }

    /// A PHP `Error` (an undefined function, a type error, a parse error in an included file) that escaped the PHP
    /// code a port ran: what a fatal error is on the classic screen. The port that ran the code reports it so
    /// (`speedyspec-admin-php`'s `thrown_error()` reads a failed call), and the [`crate::ExtensionGuard`] and the
    /// [`crate::WriteRunner`] answer it; its message never reaches a response.
    pub fn php_error(message: impl Into<String>) -> ExtError {
        ExtError::new(PHP_ERROR_CODE, message, 500)
    }

    /// A PHP `Exception` that escaped the PHP code a port ran (see [`ExtError::php_error`]).
    pub fn php_exception(message: impl Into<String>) -> ExtError {
        ExtError::new(PHP_EXCEPTION_CODE, message, 500)
    }

    /// Whether this is a PHP `Error` that escaped ([`ExtError::php_error`]).
    pub fn is_php_error(&self) -> bool {
        self.code == PHP_ERROR_CODE
    }

    /// Whether this is any PHP throwable that escaped ([`ExtError::php_error`], [`ExtError::php_exception`]).
    pub fn is_thrown(&self) -> bool {
        self.code == PHP_ERROR_CODE || self.code == PHP_EXCEPTION_CODE
    }

    /// This error with `key` set in its data, after what is there.
    pub fn with(mut self, key: &str, value: Value) -> ExtError {
        self.data.insert(key.to_owned(), value);
        self
    }

    /// `_wp_admin_rest_text_error()`: the message made text (`_wp_admin_list_table_text()`: tags stripped, character
    /// references decoded), the data only its status, 400 when it has none.
    pub fn text(self, helpers: &dyn ExtensionHelpers) -> ExtError {
        let message = helpers.html_entity_decode(&helpers.strip_all_tags(&self.message));
        ExtError::new(&self.code, message, self.status.unwrap_or(400))
    }

    /// The reply WordPress's REST server sends for this error (`rest_convert_error_to_response()`): `{code, message,
    /// data}`, `data` being `{status, …}`; with no status, 500 and the data as it is (`null` when empty).
    pub fn into_reply(self) -> AdminReply {
        let (status, data) = match self.status {
            Some(status) => {
                let mut data = IndexMap::with_capacity(self.data.len() + 1);
                data.insert("status".to_owned(), Value::Int(i64::from(status)));
                data.extend(*self.data);
                (status, Value::Map(data))
            }
            None if self.data.is_empty() => (500, Value::Null),
            None => (500, Value::Map(*self.data)),
        };
        AdminReply {
            status,
            body: Value::map([
                ("code", Value::from(self.code)),
                ("message", Value::from(self.message)),
                ("data", data),
            ]),
            headers: Vec::new(),
        }
    }
}

impl fmt::Display for ExtError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self.status {
            Some(status) => write!(f, "{} ({status}): {}", self.code, self.message),
            None => write!(f, "{}: {}", self.code, self.message),
        }
    }
}

impl std::error::Error for ExtError {}

/// An admin failure as a route answers it: `Unavailable` as `unavailable_reply()` (501 `ss_admin_unavailable`,
/// `data.area`), a handler's error as itself, anything else as a 500 `ss_admin_error`.
impl From<AdminError> for ExtError {
    fn from(error: AdminError) -> ExtError {
        match error {
            AdminError::Unavailable { area } => {
                ExtError::new(UNAVAILABLE_CODE, UNAVAILABLE_MESSAGE, 501)
                    .with("area", Value::from(area))
            }
            AdminError::Handler {
                code,
                message,
                status,
            } => ExtError::new(&code, message, status),
            other => ExtError::new("ss_admin_error", other.to_string(), 500),
        }
    }
}

/// `rest_not_logged_in`, 401.
pub fn not_logged_in(h: &dyn ExtensionHelpers) -> ExtError {
    ExtError::new(
        "rest_not_logged_in",
        h.translate("You are not currently logged in.", None),
        401,
    )
}

/// `WP_REST_Admin_Controller::check_capability()`: [`not_logged_in`] for no user, else `code` with `message` (the
/// reference's English, translated here) and 403 when `user` lacks `cap` (with `args`, as `current_user_can()` takes
/// them).
pub fn check_capability(
    p: &ExtensionPorts,
    user: Option<u64>,
    cap: &str,
    args: &[Value],
    message: &str,
    code: &str,
) -> Result<(), ExtError> {
    if user.is_none() {
        return Err(not_logged_in(p.helpers.as_ref()));
    }
    if !p.identity.can(user, cap, args) {
        return Err(ExtError::new(code, p.helpers.translate(message, None), 403));
    }
    Ok(())
}

/// The port of `area`, or `AdminError::Unavailable { area }` when nothing is bound for it.
pub fn require<'a, T: ?Sized>(
    port: &'a Option<Rc<T>>,
    area: &'static str,
) -> Result<&'a Rc<T>, AdminError> {
    port.as_ref()
        .ok_or_else(|| AdminError::Unavailable { area: area.into() })
}

/// What plugin code's failure answers: a `wp_die()` as WordPress's JSON die handler answers it (`wp_die`, its message
/// and status), an exception as WordPress's fatal error handler does (500 `internal_server_error`).
pub fn failed(p: &ExtensionPorts, failure: ShellFailure) -> ExtError {
    match failure {
        ShellFailure::Died { message, status } => ExtError::new("wp_die", message, status),
        ShellFailure::Thrown { .. } => ExtError::new(
            "internal_server_error",
            p.helpers
                .translate("There has been a critical error on this website.", None),
            500,
        ),
    }
}

/// `result`, unless a helper failed while it was computed.
pub fn checked<T>(p: &ExtensionPorts, result: Result<T, ExtError>) -> Result<T, ExtError> {
    match p.helpers.take_failure() {
        Some(failure) => Err(failed(p, failure)),
        None => result,
    }
}

/// `rest_missing_callback_param`, 400: `Missing parameter(s): a, b`, with `data.params`.
pub fn missing_params(p: &ExtensionPorts, params: &[&str]) -> ExtError {
    let message = p
        .helpers
        .translate("Missing parameter(s): %s", None)
        .replacen("%s", &params.join(", "), 1);
    ExtError::new("rest_missing_callback_param", message, 400).with(
        "params",
        Value::List(params.iter().map(|p| Value::from(*p)).collect()),
    )
}

/// Why `rest_validate_value_from_schema()` refused one argument: the error's code and message, and the `param` its
/// data names, if it has data. `rest_invalid_type` carries `{param}`, the nested name for an item or a property
/// (`plugins[0]`, `credentials[password]`); `rest_not_in_enum`, `rest_additional_properties_forbidden` and
/// `rest_out_of_bounds` carry none.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ParamRefusal {
    /// The error code, such as `rest_not_in_enum`.
    pub code: &'static str,
    /// The translated message.
    pub message: String,
    /// The `param` the error's data names; `None` when the error has no data.
    pub param: Option<String>,
}

impl ParamRefusal {
    /// A refusal whose data is `{param: param}`.
    pub fn with_param(code: &'static str, message: String, param: impl Into<String>) -> Self {
        Self {
            code,
            message,
            param: Some(param.into()),
        }
    }

    /// A refusal with no data.
    pub fn without_data(code: &'static str, message: String) -> Self {
        Self {
            code,
            message,
            param: None,
        }
    }
}

/// `rest_invalid_param`, 400: `Invalid parameter(s): a`, with `data.params` and `data.details` for each refused
/// argument, as `WP_REST_Request::has_valid_params()` answers. A detail's `data` is `{param}` when the refusal names
/// one and `null` otherwise.
pub fn invalid_params(p: &ExtensionPorts, invalid: &[(&str, ParamRefusal)]) -> ExtError {
    let names: Vec<&str> = invalid.iter().map(|(name, _)| *name).collect();
    let message = p
        .helpers
        .translate("Invalid parameter(s): %s", None)
        .replacen("%s", &names.join(", "), 1);
    let params = Value::map(
        invalid
            .iter()
            .map(|(name, why)| (*name, Value::from(why.message.as_str()))),
    );
    let details = Value::map(invalid.iter().map(|(name, why)| {
        (
            *name,
            Value::map([
                ("code", Value::from(why.code)),
                ("message", Value::from(why.message.as_str())),
                (
                    "data",
                    why.param.as_deref().map_or(Value::Null, |param| {
                        Value::map([("param", Value::from(param))])
                    }),
                ),
            ]),
        )
    }));
    ExtError::new("rest_invalid_param", message, 400)
        .with("params", params)
        .with("details", details)
}

#[cfg(test)]
mod tests {
    use speedyspec_admin_contracts::unavailable_reply;

    use super::*;

    #[test]
    fn unavailable_converts_to_the_shared_reply() {
        let error = ExtError::from(AdminError::Unavailable {
            area: "upgrader".into(),
        });
        assert_eq!(error.into_reply(), unavailable_reply("upgrader"));
    }

    #[test]
    fn a_numeric_string_status_is_read() {
        let error = ExtError::from_data(
            "x",
            "X",
            IndexMap::from([("status".to_owned(), Value::from("404"))]),
        );
        assert_eq!(error.status, Some(404));
        assert!(error.data.is_empty());
    }
}
