//! The privacy routes' names, and their operations for the runtime to bind. Add, the bulk actions and Retry are
//! plain routes: they fire no hook themselves (the hooks fire inside the privacy and posts contracts). The exporter
//! and eraser steps, which fire the registration filters and the plugins' callables, are the operations
//! (`ss-admin-api/privacy-export`, `ss-admin-api/privacy-erase`).

use speedyspec_admin_shell::ShellOperation;

use crate::PrivacyPortsFactory;

/// Add, as the screen's form (`POST privacy/requests`).
pub const PRIVACY_REQUESTS_CREATE: &str = "ss-admin-api/privacy-requests-create";
/// The request lists' bulk actions (`POST privacy/requests/bulk`).
pub const PRIVACY_REQUESTS_BULK: &str = "ss-admin-api/privacy-requests-bulk";
/// A failed request's Retry (`POST privacy/requests/{id}/retry`).
pub const PRIVACY_REQUESTS_RETRY: &str = "ss-admin-api/privacy-requests-retry";

/// The privacy routes' operations, answering through the ports `ports` builds. None yet: the exporter and eraser
/// steps are the area's operations.
pub fn privacy_operations(ports: PrivacyPortsFactory) -> Vec<ShellOperation> {
    let _ = ports;
    Vec::new()
}
