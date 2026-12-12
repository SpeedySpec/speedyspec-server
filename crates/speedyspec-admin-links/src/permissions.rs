//! The controller's `permissions_check()`, which every link route runs: signed in (401), then `manage_links` (403
//! `link_forbidden`). The capability goes through `Identity::can`, which is `current_user_can()` with
//! `map_meta_cap()`: with the Link Manager off, `manage_links` is `do_not_allow`, whoever asks.

use speedyspec_admin_content::ContentPorts;
use speedyspec_admin_content::errors::not_logged_in;
use speedyspec_admin_contracts::{AdminCall, AdminError};
use speedyspec_admin_shell::errors::error;

/// The message every `link_forbidden` answers.
const LINK_FORBIDDEN: &str = "Sorry, you are not allowed to edit the links for this site.";

/// `link_forbidden`, 403 (`rest_authorization_required_code()` for a signed-in user).
pub fn link_forbidden(p: &ContentPorts) -> AdminError {
    error("link_forbidden", p.helpers.translate(LINK_FORBIDDEN), 403)
}

/// Whether `user` has `manage_links`, as `current_user_can( 'manage_links' )` answers.
pub fn can_manage_links(p: &ContentPorts, user: Option<u64>) -> bool {
    p.identity.can(user, "manage_links", &[])
}

/// `permissions_check( $request )`: 401 `rest_not_logged_in` when signed out, then 403 `link_forbidden` without
/// `manage_links`.
pub fn check_links(p: &ContentPorts, call: &AdminCall) -> Result<(), AdminError> {
    if call.user.is_none() {
        return Err(not_logged_in(p));
    }
    if !can_manage_links(p, call.user) {
        return Err(link_forbidden(p));
    }
    Ok(())
}
