//! `_wp_admin_die_as_error( $run, $code, $status )`: a write run with every `wp_die()` handler made one that throws,
//! and its output buffered and discarded. A die inside answers `{code}` with the die's message made text and its
//! response when that is 400 or more, else `status`; anything else the write ends with passes through.
//!
//! A die the write's own PHP calls reach is caught by this capture's [`Interception`], which keeps the response the
//! die gave exactly as the reference reads it. A die in plugin code the write fires through admin-php's guarded calls
//! (the content helpers, the shell's hooks, a plugin's answer builder) is caught by that call and reported to this
//! capture's [`Watch`] with the response it gave, read the same way: both paths answer the same status.
//!
//! Patterns: Adapter ([`PhpDieCapture`] behind the `DieCapture` port, over phase 2's die interception); Template
//! Method (the fixed bracket around the write, put back in `Drop` whatever the write did).

use speedyspec_admin_contracts::{AdminError, DieCapture};
use speedyspec_admin_shell::ShellFailure;
use speedyspec_hooks::Value;
use speedyspec_operation_contracts::Value as Neutral;

use crate::classic::die::Interception;
use crate::wp::{call, text_of};
use crate::write_scope::{Buffered, Watch};

/// The message of WordPress's fatal error, which a capture that cannot start answers (nothing ran).
const CRITICAL_ERROR: &str = "There has been a critical error on this website.";

/// The die handlers in place, the watch and the buffer, put back in that order when dropped (fields drop in
/// declaration order).
struct Bracket {
    die: Interception,
    watch: Watch,
    _buffers: Buffered,
}

/// `_wp_admin_die_as_error()` over PHP's `wp_die()` handlers and output buffers.
#[derive(Clone, Copy, Debug, Default)]
pub struct PhpDieCapture;

/// `WP_Error( $code, wp_strip_all_tags( $message ), array( 'status' => $response >= 400 ? $response : $status ) )`.
fn died(code: &str, message: &str, response: i64, default_status: u16) -> AdminError {
    let text = call("wp_strip_all_tags", &[Value::Str(message.to_owned())])
        .map(|v| text_of(&v))
        .unwrap_or_else(|_| message.to_owned());
    let status = u16::try_from(response)
        .ok()
        .filter(|status| *status >= 400)
        .unwrap_or(default_status);
    AdminError::Handler {
        code: code.to_owned(),
        message: text,
        status,
    }
}

/// What a capture that could not start (or a script that is ending) answers: WordPress's fatal error.
fn critical() -> AdminError {
    let message = if crate::exit_answer::exiting() {
        CRITICAL_ERROR.to_owned()
    } else {
        crate::wp::translate(CRITICAL_ERROR).unwrap_or_else(|_| CRITICAL_ERROR.to_owned())
    };
    AdminError::Handler {
        code: "internal_server_error".to_owned(),
        message,
        status: 500,
    }
}

impl DieCapture for PhpDieCapture {
    fn run(
        &self,
        code: &str,
        default_status: u16,
        write: &mut dyn FnMut() -> Result<Neutral, AdminError>,
    ) -> Result<Neutral, AdminError> {
        if crate::exit_answer::exiting() {
            return Err(critical());
        }
        let _buffers = Buffered::open();
        let watch = Watch::begin();
        // Unintercepted, a die would end the request: the write does not start.
        let die = Interception::begin(false).map_err(|_| critical())?;
        let bracket = Bracket {
            die,
            watch,
            _buffers,
        };
        let result = write();
        let own = bracket.die.take_die();
        let reported = bracket.watch.take_with_response();
        drop(bracket);
        if crate::exit_answer::exiting() {
            return Err(critical());
        }
        match (own, reported) {
            (Some((message, response)), _) => Err(died(code, &message, response, default_status)),
            (None, Some((ShellFailure::Died { message, .. }, response))) => {
                Err(died(code, &message, response, default_status))
            }
            // An exception is not a die: what the write made of it passes through, as the reference rethrows it.
            (None, Some((ShellFailure::Thrown { .. }, _)) | None) => result,
        }
    }
}
