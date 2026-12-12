//! The controller's `write()`: a link write run as the routes run it.
//!
//! Pattern: Template Method (the fixed bracket is `WriteScope::run`, behind `ContentPorts.write_scope`).

use speedyspec_admin::text::{WRITE_FAILED_MESSAGE, write_failed};
use speedyspec_admin_content::ContentPorts;
use speedyspec_admin_content::errors::run_write;
use speedyspec_admin_contracts::AdminError;
use speedyspec_operation_contracts::Value;

/// `write( $run )`: `_wp_admin_without_posted_body()` around `_wp_admin_die_as_error( $run, 'link_write_died', 500 )`,
/// inside `try`/`catch ( Throwable )`. That is `WriteScope::run( "link", .. )`: a `wp_die()` answers
/// `link_write_died` (its message's tags stripped, its status when it is 400 or more, else 500), a throw
/// `link_write_failed` (500). Errors the write returns pass through; the route makes their text once, after this.
pub fn write(
    p: &ContentPorts,
    run: &mut dyn FnMut() -> Result<Value, AdminError>,
) -> Result<Value, AdminError> {
    run_write(p, "link", run)
}

/// `link_write_failed`, 500: a port's failure inside the write, as the controller's `catch ( Throwable )` answers
/// it.
pub fn link_write_failed(p: &ContentPorts) -> AdminError {
    write_failed("link", &p.helpers.translate(WRITE_FAILED_MESSAGE))
}
