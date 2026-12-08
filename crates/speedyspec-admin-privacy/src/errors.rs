//! The privacy routes' errors, as WordPress's REST server and the reference controller answer them. The shapes are
//! the shell's ([`speedyspec_admin_shell::errors`], [`speedyspec_admin_shell::area`]); these read their words through
//! [`PrivacyPorts`].

use speedyspec_admin::text::{WRITE_FAILED_MESSAGE, write_failed as failed_write};
use speedyspec_admin_contracts::AdminError;
use speedyspec_admin_shell::area;
use speedyspec_admin_shell::errors::error;
use speedyspec_operation_contracts::Value;

use crate::PrivacyPorts;

/// The prefix of the privacy writes' errors (`privacy_write_died`, `privacy_write_failed`).
pub(crate) const WRITE_PREFIX: &str = "privacy";

/// The privacy area's name, as an unbound area answers it.
pub(crate) const AREA: &str = "privacy";

/// `rest_not_logged_in`, 401.
pub(crate) fn not_logged_in(p: &PrivacyPorts) -> AdminError {
    error(
        "rest_not_logged_in",
        p.helpers.translate("You are not currently logged in."),
        401,
    )
}

/// `privacy_requests_forbidden`, 403 (`rest_authorization_required_code()` for a signed-in user), with `message`.
pub(crate) fn forbidden(message: String) -> AdminError {
    error("privacy_requests_forbidden", message, 403)
}

/// `privacy_request_invalid`, 400: an id that is not a request of the screen's type
/// (`wp_admin_privacy_request_ids()`).
pub(crate) fn invalid_request(p: &PrivacyPorts) -> AdminError {
    error(
        "privacy_request_invalid",
        p.helpers.translate("Invalid personal data request."),
        400,
    )
}

/// A failure WordPress would not show (a post that cannot be read before the write): 500, in generic words.
pub(crate) fn internal(p: &PrivacyPorts) -> AdminError {
    error(
        "ss_admin_error",
        p.helpers.translate("The request could not be processed."),
        500,
    )
}

/// An area not converted yet: 501 `ss_admin_unavailable` with `data.area`.
pub(crate) fn unavailable(area: &str) -> AdminError {
    AdminError::Unavailable {
        area: area.to_owned(),
    }
}

/// `privacy_write_failed`, 500: what a port's infrastructure error inside a write answers (a privacy `PortError`, a
/// posts or users error), as the reference's `catch ( Throwable )` in `_wp_admin_rest_write()`.
pub(crate) fn write_failed(p: &PrivacyPorts) -> AdminError {
    failed_write(WRITE_PREFIX, &p.helpers.translate(WRITE_FAILED_MESSAGE))
}

/// `result`, unless a helper failed while it was computed (outside a write).
pub(crate) fn checked<T>(p: &PrivacyPorts, result: Result<T, AdminError>) -> Result<T, AdminError> {
    area::checked(p.helpers.as_ref(), result)
}

/// `_wp_admin_rest_write( $write, 'privacy' )` as a route runs it, then `_wp_admin_rest_text_error()` on its error
/// ([`area::run_write`]: a helper failure before the write stops the route, one inside belongs to the scope).
pub(crate) fn run_write(
    p: &PrivacyPorts,
    write: &mut dyn FnMut() -> Result<Value, AdminError>,
) -> Result<Value, AdminError> {
    area::run_write(
        p.helpers.as_ref(),
        p.text.as_ref(),
        p.writes_scope.as_ref(),
        WRITE_PREFIX,
        write,
    )
}

/// Inside a privacy write, before each port write: a helper that failed since the write began stops it
/// (`privacy_write_died` / `privacy_write_failed`, as the scope answers it), as PHP stops when the failure unwinds
/// ([`area::halt`]).
pub(crate) fn halt(p: &PrivacyPorts) -> Result<(), AdminError> {
    area::halt(p.helpers.as_ref(), WRITE_PREFIX)
}
