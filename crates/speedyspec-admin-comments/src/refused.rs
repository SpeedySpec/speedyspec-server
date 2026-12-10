//! A `WP_Error` a comment write returned, as the comment routes answer it once the reference has added its own
//! status with `WP_Error::add_data()`: `rest_convert_error_to_response()` writes the error's earlier data as
//! `additional_data`. An error without data answers as any handler error does.

use speedyspec_admin_content::from_php_value;
use speedyspec_admin_contracts::{AdminError, AdminReply};
use speedyspec_admin_shell::errors::error;
use speedyspec_operation_contracts::Value;
use speedyspec_php_serialize::{PhpKey, PhpValue};

/// How a comment write ended when it did not succeed: an error the router answers, or the refusal's own answer
/// (when the `WP_Error` kept data the router's error envelope cannot carry).
#[derive(Debug, PartialEq)]
pub enum Refusal {
    /// An error the route answers as usual.
    Error(AdminError),
    /// The `WP_Error`'s answer, `additional_data` or its whole data included.
    Answer(AdminReply),
}

impl From<AdminError> for Refusal {
    fn from(error: AdminError) -> Self {
        Refusal::Error(error)
    }
}

impl Refusal {
    /// The route's answer: the refusal's own, or the error.
    pub fn answer(self) -> Result<AdminReply, AdminError> {
        match self {
            Refusal::Error(error) => Err(error),
            Refusal::Answer(reply) => Ok(reply),
        }
    }
}

/// `$error->add_data( array( 'status' => $status ) ); return $error;`: `data` is `{status}`, and the error's data
/// before it (`null` is none: `isset()`) is `additional_data`.
pub fn add_status(code: &str, message: String, data: &PhpValue, status: u16) -> Refusal {
    if matches!(data, PhpValue::Null) {
        return Refusal::Error(error(code, message, status));
    }
    Refusal::Answer(AdminReply {
        status,
        body: Value::map([
            ("code", Value::from(code)),
            ("message", Value::from(message)),
            (
                "data",
                Value::map([("status", Value::Int(i64::from(status)))]),
            ),
            ("additional_data", Value::List(vec![from_php_value(data)])),
        ]),
        headers: Vec::new(),
    })
}

/// `if ( ! is_array( $data ) || ! isset( $data['status'] ) ) { $error->add_data( array( 'status' => $default ) ); }`:
/// data that has a `status` is answered whole, with that status (`status`, the write's reading of it; 500 when it is
/// not a number, as `rest_convert_error_to_response()` starts from 500).
pub fn status_or(
    code: &str,
    message: String,
    data: &PhpValue,
    status: Option<u16>,
    default: u16,
) -> Refusal {
    let has_status = matches!(data, PhpValue::Array(items)
        if items.iter().any(|(k, v)| *k == PhpKey::Str(b"status".to_vec()) && !matches!(v, PhpValue::Null)));
    if !has_status {
        return add_status(code, message, data, default);
    }
    let status = status.unwrap_or(500);
    let data = from_php_value(data);
    if data == Value::map([("status", Value::Int(i64::from(status)))]) {
        return Refusal::Error(error(code, message, status));
    }
    Refusal::Answer(AdminReply {
        status,
        body: Value::map([
            ("code", Value::from(code)),
            ("message", Value::from(message)),
            ("data", data),
        ]),
        headers: Vec::new(),
    })
}
