//! The permission checks more than one content area makes, in the order the reference makes them.

use speedyspec_admin_contracts::AdminError;

use crate::ContentPorts;
use crate::errors::{forbidden, not_logged_in};

/// `current_user_can( 'upload_files' )` for a route that lists or uploads media: 401 `rest_not_logged_in` when signed
/// out, 403 `rest_forbidden` "Sorry, you are not allowed to upload files." without the capability.
pub fn check_upload_files(ports: &ContentPorts, user: Option<u64>) -> Result<(), AdminError> {
    if user.is_none() {
        return Err(not_logged_in(ports));
    }
    if !ports.identity.can(user, "upload_files", &[]) {
        return Err(forbidden(
            ports,
            "Sorry, you are not allowed to upload files.",
        ));
    }
    Ok(())
}
