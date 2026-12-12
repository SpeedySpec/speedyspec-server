//! The errors the term routes answer, as the controller and `term-actions.php` answer them. A refusal is answered
//! with its own code, message and status; the route makes its message text once (`errors::text_error`), after its
//! write bracket, as the controller's one `_wp_admin_rest_text_error()` does.

use speedyspec_admin::text::{WRITE_FAILED_MESSAGE, write_failed};
use speedyspec_admin_content::ContentPorts;
use speedyspec_admin_content::errors::failed;
use speedyspec_admin_contracts::AdminError;
use speedyspec_admin_shell::ShellFailure;
use speedyspec_admin_shell::errors::error;
use speedyspec_php_serialize::PhpValue;
use speedyspec_php_serialize::semantics::get;
use speedyspec_wp_taxonomy_contracts::{TermRefusal, TermWriteError};

/// `term_forbidden`, 403 (`rest_authorization_required_code()` for a signed-in user), with `message` translated.
pub fn term_forbidden(p: &ContentPorts, message: &str) -> AdminError {
    error("term_forbidden", p.helpers.translate(message), 403)
}

/// A `WP_Error` a term function answered, as the route answers it: its code and message, and `data.status`, 400
/// when it has none. Its message is made text by the route's one `text_error` pass.
pub fn refusal_error(_p: &ContentPorts, r: &TermRefusal) -> AdminError {
    let status = match &r.data {
        PhpValue::Array(data) => match get(data, "status") {
            Some(PhpValue::Int(status)) => u16::try_from(*status).ok(),
            _ => None,
        },
        _ => None,
    };
    error(&r.code, r.message.clone(), status.unwrap_or(400))
}

/// A term write's failure: its `WP_Error` ([`refusal_error`]), or `term_write_failed` (500) for a failure it cannot
/// hide, as the controller's `catch ( Throwable )` answers it (R7B-1).
pub fn write_error(p: &ContentPorts, e: TermWriteError) -> AdminError {
    match e {
        TermWriteError::Refused(refusal) => refusal_error(p, &refusal),
        TermWriteError::Failed(_) => {
            write_failed("term", &p.helpers.translate(WRITE_FAILED_MESSAGE))
        }
    }
}

/// A hook that failed outside a write, as the shell answers plugin code's failure: a `wp_die()` with its message and
/// status, an exception 500.
pub fn hook_failed(p: &ContentPorts, f: ShellFailure) -> AdminError {
    failed(p, f)
}
