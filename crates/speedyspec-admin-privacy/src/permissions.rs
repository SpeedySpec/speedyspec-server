//! The reference controller's permission checks (`permissions_check()`, `check_type()`) and the screens' own
//! (`_wp_admin_privacy_requests_allowed()`, `_wp_admin_privacy_requests_refusal()`).
//!
//! They run before any id is read or acted on, so a signed-out caller gets 401 and one refused 403 whatever is bound;
//! an unbound area answers after them.

use speedyspec_admin_contracts::AdminError;
use speedyspec_wp_privacy_contracts::RequestType;

use crate::PrivacyPorts;
use crate::errors::{forbidden, not_logged_in};

/// `_wp_admin_privacy_requests_allowed( $type )`: `export_others_personal_data` for exports, both
/// `erase_others_personal_data` and `delete_users` for erasures, as the classic screens check them.
pub(crate) fn allowed(p: &PrivacyPorts, user: Option<u64>, kind: RequestType) -> bool {
    match kind {
        RequestType::Export => p.identity.can(user, "export_others_personal_data", &[]),
        RequestType::Erase => {
            p.identity.can(user, "erase_others_personal_data", &[])
                && p.identity.can(user, "delete_users", &[])
        }
    }
}

/// `_wp_admin_privacy_requests_refusal( $type )`: the text a request screen dies with for a user it refuses.
pub(crate) fn refusal(p: &PrivacyPorts, kind: RequestType) -> String {
    p.helpers.translate(match kind {
        RequestType::Erase => "Sorry, you are not allowed to erase personal data on this site.",
        RequestType::Export => "Sorry, you are not allowed to export personal data on this site.",
    })
}

/// `check_logged_in()`: 401 `rest_not_logged_in` without a user.
pub(crate) fn check_logged_in(p: &PrivacyPorts, user: Option<u64>) -> Result<(), AdminError> {
    match user {
        Some(user) if user > 0 => Ok(()),
        _ => Err(not_logged_in(p)),
    }
}

/// `permissions_check()`: signed in, then the screen of `kind` with its text (`check_type()`). Without a type (a
/// Retry of an id that is no request), a user of either screen passes, to be told so by the route; anyone else is
/// refused with the generic text.
pub(crate) fn permissions_check(
    p: &PrivacyPorts,
    user: Option<u64>,
    kind: Option<RequestType>,
) -> Result<(), AdminError> {
    check_logged_in(p, user)?;
    match kind {
        Some(kind) if allowed(p, user, kind) => Ok(()),
        Some(kind) => Err(forbidden(refusal(p, kind))),
        None if allowed(p, user, RequestType::Export) || allowed(p, user, RequestType::Erase) => {
            Ok(())
        }
        None => Err(forbidden(
            p.helpers
                .translate("Sorry, you are not allowed to perform this action."),
        )),
    }
}
