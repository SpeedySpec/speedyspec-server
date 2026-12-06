//! What the area crates' routes share (`speedyspec-admin-users`, `speedyspec-admin-privacy`): the REST server's
//! argument checks ([`RouteArgs`], a Notification of every refused argument), PHP's `(string)` cast of a request value
//! ([`php_strval`]), and the bracket around a write ([`run_write`]: `_wp_admin_rest_write()` then
//! `_wp_admin_rest_text_error()`). Each reads its words through [`ShellHelpers`], so it serves any area's ports.

use speedyspec_admin::text::{TextHelpers, rest_text_error};
use speedyspec_admin_contracts::{AdminCall, AdminError, AdminReply, WriteScope};
use speedyspec_operation_contracts::Value;

use crate::errors::{InvalidParam, error, invalid_parameters, missing_parameters};
use crate::value::rest_integer;
use crate::{ShellFailure, ShellHelpers};

/// A request parameter, from the body, else the query.
pub fn param<'a>(call: &'a AdminCall, name: &str) -> Option<&'a Value> {
    call.body.get(name).or_else(|| call.query.get(name))
}

/// The route's `id`, `(int) $request['id']`: the route's pattern lets only digits through; anything else is `0`.
pub fn route_id(call: &AdminCall) -> i64 {
    match call.path_params.get("id") {
        Some(Value::Int(id)) => *id,
        Some(Value::String(id)) => id.parse().unwrap_or(0),
        _ => 0,
    }
}

/// `rest_is_object( $value )`: an object (a map), any array (a list), or the empty string; null is not given.
pub fn is_object(value: &Value) -> bool {
    match value {
        Value::Null | Value::Map(_) | Value::List(_) => true,
        Value::String(s) => s.is_empty(),
        _ => false,
    }
}

/// `rest_is_boolean()` then `rest_sanitize_boolean()`: a boolean, `0`, `1`, or `"true"`, `"false"`, `"1"`, `"0"` in
/// any case; anything else is not a boolean.
pub fn rest_boolean(value: &Value) -> Option<bool> {
    match value {
        Value::Bool(b) => Some(*b),
        Value::Int(0) => Some(false),
        Value::Int(1) => Some(true),
        Value::String(text) => match text.to_ascii_lowercase().as_str() {
            "true" | "1" => Some(true),
            "false" | "0" => Some(false),
            _ => None,
        },
        _ => None,
    }
}

/// PHP's `(string)` of a scalar (`is_scalar()`): a boolean `'1'` or `''`; `None` for anything else.
pub fn php_strval(value: &Value) -> Option<String> {
    match value {
        Value::Bool(b) => Some(if *b { "1" } else { "" }.to_owned()),
        Value::Int(n) => Some(n.to_string()),
        Value::Float(f) if f.is_finite() && f.fract() == 0.0 && f.abs() < 1e15 => {
            Some(format!("{}", *f as i64))
        }
        Value::Float(f) => Some(f.to_string()),
        Value::String(s) => Some(s.clone()),
        _ => None,
    }
}

/// `_wp_admin_comments_scalar_query( $given )`: a list's query given in a body, each scalar argument with a name as a
/// string (a boolean `'1'` or `''`), in order. Anything but an object (or array) is no query.
pub fn scalar_query(given: Option<&Value>) -> Vec<(String, String)> {
    let entries: Vec<(String, &Value)> = match given {
        Some(Value::Map(entries)) => entries.iter().map(|(k, v)| (k.clone(), v)).collect(),
        Some(Value::List(items)) => items
            .iter()
            .enumerate()
            .map(|(i, v)| (i.to_string(), v))
            .collect(),
        _ => Vec::new(),
    };
    entries
        .into_iter()
        .filter(|(key, _)| !key.is_empty())
        .filter_map(|(key, value)| php_strval(value).map(|value| (key, value)))
        .collect()
}

/// What plugin code's failure answers: a `wp_die()` as WordPress's JSON die handler answers it (`wp_die`, its
/// message and status), an exception as WordPress's fatal error handler does (500 `internal_server_error`).
pub fn failure(helpers: &dyn ShellHelpers, failure: ShellFailure) -> AdminError {
    match failure {
        ShellFailure::Died { message, status } => error("wp_die", message, status),
        ShellFailure::Thrown { .. } => error(
            "internal_server_error",
            helpers.translate("There has been a critical error on this website."),
            500,
        ),
    }
}

/// `result`, unless a helper failed while it was computed. Only for work outside a write: a failure met inside
/// [`run_write`] belongs to the write scope, which answers it.
pub fn checked<T>(
    helpers: &dyn ShellHelpers,
    result: Result<T, AdminError>,
) -> Result<T, AdminError> {
    match helpers.take_failure() {
        Some(met) => Err(failure(helpers, met)),
        None => result,
    }
}

/// `_wp_admin_rest_write( $write, $prefix )` as a route runs it, then `_wp_admin_rest_text_error()` on its error.
///
/// A helper failure met before the write is the route's and stops it here (PHP would never have entered the write);
/// one met inside the write belongs to the scope, which answers it (`{prefix}_write_died`, `{prefix}_write_failed`),
/// so the helpers' own copy of it is discarded and a later [`checked`] sees only what happens after the write.
/// Errors that are not WordPress errors (an unavailable area) pass through.
pub fn run_write(
    helpers: &dyn ShellHelpers,
    text: &dyn TextHelpers,
    scope: &dyn WriteScope,
    prefix: &str,
    write: &mut dyn FnMut() -> Result<Value, AdminError>,
) -> Result<Value, AdminError> {
    if let Some(met) = helpers.take_failure() {
        return Err(failure(helpers, met));
    }
    let answer = scope.run(prefix, write);
    let _inside_the_write = helpers.take_failure();
    answer.map_err(|e| match e {
        AdminError::Handler {
            code,
            message,
            status,
        } => rest_text_error(text, &code, &message, Some(status)),
        other => other,
    })
}

/// Inside a write, before each port write: stop the write when a helper failed since it began, as PHP stops when a
/// `wp_die()` unwinds or an exception is thrown inside `_wp_admin_rest_write()`. A helper answers its fallback (`''`,
/// false) after a failure; nothing computed from that fallback may reach a port.
///
/// The helpers' copy of the failure is taken; the scope saw it too (its watch), so its answer is unchanged. The error
/// is the scope's own for it ([`write_failure`]), for a scope that answers the write's error.
pub fn halt(helpers: &dyn ShellHelpers, prefix: &str) -> Result<(), AdminError> {
    match helpers.take_failure() {
        Some(met) => Err(write_failure(helpers, prefix, met)),
        None => Ok(()),
    }
}

/// What `_wp_admin_rest_write( $write, $prefix )` answers for plugin code's failure inside it: a `wp_die()` as
/// `{prefix}_write_died` (its message, its status when 400 or more, else 500), anything else as
/// `{prefix}_write_failed` (500).
pub fn write_failure(
    helpers: &dyn ShellHelpers,
    prefix: &str,
    failure: ShellFailure,
) -> AdminError {
    match failure {
        ShellFailure::Died { message, status } => AdminError::Handler {
            code: format!("{prefix}_write_died"),
            message,
            status: if status >= 400 { status } else { 500 },
        },
        ShellFailure::Thrown { .. } => speedyspec_admin::text::write_failed(
            prefix,
            &helpers.translate(speedyspec_admin::text::WRITE_FAILED_MESSAGE),
        ),
    }
}

/// A route's arguments as `WP_REST_Request` checks them, before the permission (Notification: the missing required
/// ones answered together, else every refused one, in the order the route registers them).
pub struct RouteArgs<'a> {
    helpers: &'a dyn ShellHelpers,
    call: &'a AdminCall,
    missing: Vec<&'static str>,
    refused: Vec<InvalidParam>,
}

impl<'a> RouteArgs<'a> {
    pub fn new(helpers: &'a dyn ShellHelpers, call: &'a AdminCall) -> Self {
        RouteArgs {
            helpers,
            call,
            missing: Vec::new(),
            refused: Vec::new(),
        }
    }

    /// A `string` argument, `''` when not given (null is not given).
    pub fn text(&mut self, name: &'static str) -> String {
        match param(self.call, name) {
            None | Some(Value::Null) => String::new(),
            Some(Value::String(text)) => text.clone(),
            Some(_) => {
                self.refused.push(not_of_type(self.helpers, name, "string"));
                String::new()
            }
        }
    }

    /// A required `string` argument: missing when not given (null is not given).
    pub fn required_text(&mut self, name: &'static str) -> String {
        if matches!(param(self.call, name), None | Some(Value::Null)) {
            self.missing.push(name);
        }
        self.text(name)
    }

    /// A `string` argument with an `enum`: `None` when not given (or refused); `required` makes it missing then.
    pub fn one_of(
        &mut self,
        name: &'static str,
        allowed: &[&str],
        required: bool,
    ) -> Option<String> {
        if matches!(param(self.call, name), None | Some(Value::Null)) {
            if required {
                self.missing.push(name);
            }
            return None;
        }
        let before = self.refused.len();
        let text = self.text(name);
        if self.refused.len() > before {
            return None;
        }
        if !allowed.contains(&text.as_str()) {
            self.refused.push(not_in_enum(self.helpers, name, allowed));
            return None;
        }
        Some(text)
    }

    /// A `boolean` argument (`rest_is_boolean()`), `default` when not given.
    pub fn boolean(&mut self, name: &'static str, default: bool) -> bool {
        match param(self.call, name) {
            None | Some(Value::Null) => default,
            Some(value) => rest_boolean(value).unwrap_or_else(|| {
                self.refused
                    .push(not_of_type(self.helpers, name, "boolean"));
                default
            }),
        }
    }

    /// An `object` argument (`rest_is_object()`), as given; null when not given.
    pub fn object(&mut self, name: &'static str) -> Value {
        match param(self.call, name) {
            None => Value::Null,
            Some(value) if is_object(value) => value.clone(),
            Some(_) => {
                self.refused.push(not_of_type(self.helpers, name, "object"));
                Value::Null
            }
        }
    }

    /// A required `integer` argument (`rest_is_integer()`), sanitized to `(int)`: missing when not given (null is
    /// not given), `0` when missing or refused.
    pub fn required_integer(&mut self, name: &'static str) -> i64 {
        match param(self.call, name) {
            None | Some(Value::Null) => {
                self.missing.push(name);
                0
            }
            Some(value) => rest_integer(value).unwrap_or_else(|| {
                self.refused
                    .push(not_of_type(self.helpers, name, "integer"));
                0
            }),
        }
    }

    /// An array of integers (`[]` by default), sanitized as the schema does: a list given as text split by
    /// `wp_parse_list()`, each entry `(int)`. One entry that is not an integer refuses the argument.
    pub fn integers(&mut self, name: &'static str) -> Vec<i64> {
        let entries: Vec<(String, Value)> = match param(self.call, name) {
            None | Some(Value::Null) => return Vec::new(),
            Some(Value::List(items)) => items
                .iter()
                .enumerate()
                .map(|(i, v)| (i.to_string(), v.clone()))
                .collect(),
            Some(Value::Map(entries)) if entries.keys().all(|k| k.parse::<i64>().is_ok()) => {
                entries
                    .iter()
                    .map(|(k, v)| (k.clone(), v.clone()))
                    .collect()
            }
            Some(
                scalar @ (Value::String(_) | Value::Int(_) | Value::Float(_) | Value::Bool(_)),
            ) => wp_parse_list(&php_strval(scalar).unwrap_or_default())
                .into_iter()
                .enumerate()
                .map(|(i, piece)| (i.to_string(), Value::from(piece)))
                .collect(),
            Some(_) => {
                self.refused.push(not_of_type(self.helpers, name, "array"));
                return Vec::new();
            }
        };
        let mut ints = Vec::with_capacity(entries.len());
        for (index, value) in entries {
            match rest_integer(&value) {
                Some(id) => ints.push(id),
                None => {
                    // As `rest_validate_value_from_schema()` refuses an array's entry.
                    let entry = format!("{name}[{index}]");
                    let mut refused = not_of_type(self.helpers, name, "integer");
                    refused.message = self
                        .helpers
                        .translate("%1$s is not of type %2$s.")
                        .replacen("%1$s", &entry, 1)
                        .replacen("%2$s", "integer", 1);
                    refused.data = Value::map([("param", Value::from(entry))]);
                    self.refused.push(refused);
                    return Vec::new();
                }
            }
        }
        ints
    }

    /// Every argument read: `Err` the `rest_missing_callback_param` reply when a required one is missing, else the
    /// `rest_invalid_param` reply when one was refused.
    pub fn finish(self) -> Result<(), AdminReply> {
        if !self.missing.is_empty() {
            return Err(missing_parameters(self.helpers, &self.missing));
        }
        if self.refused.is_empty() {
            Ok(())
        } else {
            Err(invalid_parameters(self.helpers, &self.refused))
        }
    }
}

/// `rest_invalid_type`: `name` is not of type `kind` (`data.param`).
pub fn not_of_type(helpers: &dyn ShellHelpers, name: &str, kind: &str) -> InvalidParam {
    InvalidParam {
        name: name.to_owned(),
        code: "rest_invalid_type".to_owned(),
        message: helpers
            .translate("%1$s is not of type %2$s.")
            .replacen("%1$s", name, 1)
            .replacen("%2$s", kind, 1),
        data: Value::map([("param", Value::from(name))]),
    }
}

/// `rest_not_in_enum`: `name` is not one of `allowed` (`wp_sprintf()`'s `%l`; no data).
pub fn not_in_enum(helpers: &dyn ShellHelpers, name: &str, allowed: &[&str]) -> InvalidParam {
    let list = match allowed {
        [one] => (*one).to_owned(),
        [rest @ .., last] => format!("{} and {last}", rest.join(", ")),
        [] => String::new(),
    };
    InvalidParam {
        name: name.to_owned(),
        code: "rest_not_in_enum".to_owned(),
        message: helpers
            .translate("%1$s is not one of %2$l.")
            .replacen("%1$s", name, 1)
            .replacen("%2$l", &list, 1),
        data: Value::Null,
    }
}

/// `wp_parse_list( $text )`: split at commas and whitespace, empty pieces dropped.
fn wp_parse_list(text: &str) -> Vec<String> {
    text.split(|c: char| c == ',' || c.is_ascii_whitespace())
        .filter(|piece| !piece.is_empty())
        .map(str::to_owned)
        .collect()
}
