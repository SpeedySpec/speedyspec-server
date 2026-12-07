//! [`PhpWriteRunner`]: a write of an extension route run as `_wp_admin_rest_write()` runs it
//! (`wp-includes/admin/post-actions.php`), with the package controller's redirect recorder when asked.

use speedyspec_admin_extensions::{ExtError, WriteRunner};
use speedyspec_hooks::Value as Php;
use speedyspec_operation_contracts::Value;

use crate::classic::capture::{exit_pending, ob_level, php, unwind_to};
use crate::classic::die::Interception;
use crate::exit_answer::{exiting, note_exiting};

/// Runs a write as `_wp_admin_rest_write()` does:
///
/// - `$_POST` is empty and `$_REQUEST` holds only `$_GET` while it runs (`_wp_admin_without_posted_body()`);
/// - a `wp_die()` throws (phase 2's interception, which owns the six `wp_die_*_handler` filters), and the write
///   answers `{prefix}_write_died`: the message as text, the die's status when it is 400 or more, else 500
///   (`_wp_admin_die_as_error()`);
/// - a PHP throwable that escaped ([`ExtError::is_thrown`]) answers `{prefix}_write_failed`, 500;
/// - what it prints is discarded;
/// - with `record_redirects`, a `wp_redirect()` returns `false` and nothing is sent (the package controller's
///   recorder; an extension guard run inside takes the location itself);
///
/// and everything is put back afterwards. What the write stored before it stopped stays stored, as on the classic
/// screen. After an `exit` (the script is ending) nothing calls into PHP.
pub struct PhpWriteRunner;

/// `$_POST` and `$_REQUEST` as they were, put back when dropped (Memento).
struct PostedBody {
    post: Option<Php>,
    request: Option<Php>,
}

impl PostedBody {
    /// Keeps the posted body and empties it: `$_POST = array()`, `$_REQUEST = $_GET`.
    fn set_aside() -> Self {
        crate::classic::snapshot::create_auto_globals();
        let kept = PostedBody {
            post: speedyspec_php::global("_POST"),
            request: speedyspec_php::global("_REQUEST"),
        };
        let get = speedyspec_php::global("_GET").unwrap_or(Php::Array(Vec::new()));
        let _ = speedyspec_php::set_global("_POST", &Php::Array(Vec::new()));
        let _ = speedyspec_php::set_global("_REQUEST", &get);
        kept
    }
}

impl Drop for PostedBody {
    fn drop(&mut self) {
        if exiting() {
            return;
        }
        for (name, value) in [("_POST", &self.post), ("_REQUEST", &self.request)] {
            let _ =
                speedyspec_php::set_global(name, value.as_ref().unwrap_or(&Php::Array(Vec::new())));
        }
    }
}

fn write_failed(prefix: &str) -> ExtError {
    ExtError::new(
        &format!("{prefix}_write_failed"),
        super::translated("An error has occurred. Please reload the page and try again."),
        500,
    )
}

impl WriteRunner for PhpWriteRunner {
    fn run(
        &self,
        prefix: &str,
        record_redirects: bool,
        write: &mut dyn FnMut() -> Result<Value, ExtError>,
    ) -> Result<Value, ExtError> {
        // Unintercepted, a die or redirect would end the request: the write does not start.
        let Some(level) = ob_level().filter(|_| !exiting()) else {
            return Err(write_failed(prefix));
        };
        let posted = PostedBody::set_aside();
        let interception = if record_redirects {
            Interception::recording(true)
        } else {
            Interception::begin(false)
        };
        let Ok(interception) = interception else {
            return Err(write_failed(prefix));
        };
        if php("ob_start", &[]).is_err() {
            return Err(write_failed(prefix));
        }
        let result = write();
        if exit_pending() {
            // The script is ending: the exit path answers; nothing is put back (PHP refuses to run).
            note_exiting();
            return Err(write_failed(prefix));
        }
        unwind_to(level);
        let died = interception.take_die();
        drop(interception);
        drop(posted);
        match (died, result) {
            // The die's exception reached the write's caller (a port answers it as its error).
            (Some((message, response)), Err(_)) => {
                let status = u16::try_from(response)
                    .ok()
                    .filter(|status| *status >= 400)
                    .unwrap_or(500);
                Err(ExtError::new(
                    &format!("{prefix}_write_died"),
                    super::stripped(&message),
                    status,
                ))
            }
            (_, Err(error)) if error.is_thrown() => Err(write_failed(prefix)),
            (_, result) => result,
        }
    }
}
