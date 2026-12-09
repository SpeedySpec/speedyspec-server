//! The filesystem credentials (`wp-includes/admin/filesystem-credentials.php`): what a request submitted
//! ([`Submitted`]), their resolution as `request_filesystem_credentials()` decides it ([`resolve`]), the Connection
//! Information form ([`form`], [`CredentialsForm`]), the `fs_credentials_required` answer ([`credentials_required`])
//! and the removal of secrets from a text ([`redact`]).
//!
//! A password or a key given with a request is used for that request only: [`Submitted`] never prints it, the form
//! never holds it (its `privateKey` is always empty), the stored `ftp_credentials` option never keeps it, and
//! [`redact`] takes it out of any text an answer carries.

mod form;
mod redact;
mod resolve;

use std::collections::BTreeMap;
use std::fmt;

use speedyspec_operation_contracts::Value;

pub use form::{CredentialsForm, FormError, FormLabels, credentials_required, form};
pub(crate) use form::{FormValues, form_data, route_form};
pub use redact::redact;
pub use resolve::{Answer, resolve};
pub(crate) use resolve::{filter_answer, hook_of, merge, method_name, value_of};

/// The credential fields of the filesystem credentials form (`_wp_admin_filesystem_credential_fields()`).
pub const CREDENTIAL_FIELDS: [&str; 6] = [
    "hostname",
    "username",
    "password",
    "public_key",
    "private_key",
    "connection_type",
];

/// The fields a request submitted (its body's `credentials`): the [`CREDENTIAL_FIELDS`] given as strings, others
/// ignored, as `array_filter( array_intersect_key( … ), 'is_string' )` keeps them (Value Object). `Debug` prints the
/// names only: the values may be secrets.
#[derive(Clone, Default, PartialEq, Eq)]
pub struct Submitted(BTreeMap<String, String>);

impl Submitted {
    /// The fields of `body` (the request's `credentials`); none when it is missing or not an object.
    pub fn from_body(body: Option<&Value>) -> Submitted {
        let Some(Value::Map(fields)) = body else {
            return Submitted::default();
        };
        Submitted(
            CREDENTIAL_FIELDS
                .iter()
                .filter_map(|name| match fields.get(*name) {
                    Some(Value::String(value)) => Some(((*name).to_owned(), value.clone())),
                    _ => None,
                })
                .collect(),
        )
    }

    /// The submitted value of `field`, when it was a string. Call it only where the value is used: a secret must
    /// never be logged or answered.
    pub fn get(&self, field: &str) -> Option<&str> {
        self.0.get(field).map(String::as_str)
    }
}

impl fmt::Debug for Submitted {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_tuple("Submitted")
            .field(&self.0.keys().collect::<Vec<_>>())
            .finish()
    }
}

/// PHP's `empty()` for a string: `""` and `"0"`.
pub(crate) fn php_empty(text: &str) -> bool {
    text.is_empty() || text == "0"
}
