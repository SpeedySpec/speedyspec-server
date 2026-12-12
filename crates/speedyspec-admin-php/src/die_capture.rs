//! `_wp_admin_die_as_error( $run, $code, $status )`: a write run with every `wp_die()` handler made one that throws,
//! and its output buffered and discarded. A die inside answers `{code}` with the die's message made text and its
//! response when that is 400 or more, else `status`; anything else the write ends with passes through.
//!
//! A die the write's own PHP calls reach is caught by this capture's [`Interception`], which keeps the response the
//! die gave exactly as the reference reads it. A die in plugin code the write fires through admin-php's guarded calls
//! (the content helpers, the shell's hooks, a plugin's answer builder) is caught by that call and reported to this
//! capture's [`Watch`] with the response it gave, read the same way: both paths answer the same status.
//!
//! The upload's bracket ([`DieCapture::run_until_prefilters`], `WP_REST_Admin_Media_Controller::upload_item()`)
//! catches only the dies met before the last `wp_handle_upload_prefilter` callback ran: its own callback at
//! `PHP_INT_MAX` ([`PREFILTERS_RAN`]) puts the die handlers back, so a later die is WordPress's own. It leaves
//! `$_POST` and `$_FILES` alone and answers the die's raw message without its Back link.
//!
//! Patterns: Adapter ([`PhpDieCapture`] behind the `DieCapture` port, over phase 2's die interception); Template
//! Method (the fixed bracket around the write, put back in `Drop` whatever the write did).

use std::cell::RefCell;
use std::sync::LazyLock;

use regex::Regex;
use speedyspec_admin_contracts::{AdminError, DieCapture};
use speedyspec_admin_shell::ShellFailure;
use speedyspec_hooks::Value;
use speedyspec_operation_contracts::Value as Neutral;
use speedyspec_php::native::NativeError;

use crate::classic::die::Interception;
use crate::wp::{call, text_of};
use crate::write_scope::{Buffered, Watch};

/// The message of WordPress's fatal error, which a capture that cannot start answers (nothing ran).
const CRITICAL_ERROR: &str = "There has been a critical error on this website.";

/// The `wp_handle_upload_prefilter` callback, at `PHP_INT_MAX`, that puts the upload's die handlers back.
pub(crate) const PREFILTERS_RAN: &str = "_wp_admin_upload_prefilters_ran";
const PREFILTER_HOOK: &str = "wp_handle_upload_prefilter";

/// The Back link `check_upload_size()` ends its message with.
static BACK_LINK: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#"(?s)\s*<a href="javascript:history\.go\(-1\)">.*?</a>\s*$"#)
        .expect("the Back link pattern compiles")
});

thread_local! {
    /// The die interceptions of the uploads in progress, innermost last; `None` once their prefilters ran.
    static PENDING: RefCell<Vec<Option<Interception>>> = const { RefCell::new(Vec::new()) };
}

fn prefilter_args() -> [Value; 3] {
    [
        Value::Str(PREFILTER_HOOK.to_owned()),
        Value::Str(PREFILTERS_RAN.to_owned()),
        Value::Int(i64::MAX),
    ]
}

/// One upload's interception until its prefilters ran: the [`PREFILTERS_RAN`] filter is in place while any is
/// pending, and dropping this drops the interception (if the prefilters have not) and, for the last one, the filter.
struct UntilPrefilters;

impl UntilPrefilters {
    fn begin(die: Interception) -> Result<Self, NativeError> {
        if PENDING.with(|p| p.borrow().is_empty()) {
            call("add_filter", &prefilter_args())?;
        }
        PENDING.with(|p| p.borrow_mut().push(Some(die)));
        Ok(UntilPrefilters)
    }

    /// The die met while the handlers were in place (before the prefilters ran), if any.
    fn take_die(&self) -> Option<(String, i64)> {
        PENDING.with(|p| {
            p.borrow()
                .last()
                .and_then(Option::as_ref)
                .and_then(Interception::take_die)
        })
    }
}

impl Drop for UntilPrefilters {
    fn drop(&mut self) {
        let (entry, last) = PENDING.with(|p| {
            let mut p = p.borrow_mut();
            let entry = p.pop();
            (entry, p.is_empty())
        });
        drop(entry);
        if last {
            let _ = call("remove_filter", &prefilter_args());
        }
    }
}

/// `$after_prefilters( $file )`: every pending upload's die handlers are put back; the file passes unchanged.
pub(crate) fn prefilters_ran(args: &[Value]) -> Result<Value, NativeError> {
    let released: Vec<Interception> =
        PENDING.with(|p| p.borrow_mut().iter_mut().filter_map(Option::take).collect());
    // Innermost first, as the interceptions end.
    drop(released.into_iter().rev().collect::<Vec<_>>());
    Ok(args.first().cloned().unwrap_or(Value::Null))
}

/// The upload's failure reason: the raw die message, without `check_upload_size()`'s trailing Back link.
fn without_back_link(message: &str) -> String {
    BACK_LINK.replace(message, "").into_owned()
}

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

    fn run_until_prefilters(
        &self,
        code: &str,
        default_status: u16,
        write: &mut dyn FnMut() -> Result<Neutral, AdminError>,
    ) -> Result<Neutral, AdminError> {
        if crate::exit_answer::exiting() {
            return Err(critical());
        }
        let buffers = Buffered::open();
        // Unintercepted, a die would end the request: the write does not start.
        let die = Interception::begin(false).map_err(|_| critical())?;
        let pending = UntilPrefilters::begin(die).map_err(|_| critical())?;
        let result = write();
        let died = pending.take_die();
        drop(pending);
        drop(buffers);
        if crate::exit_answer::exiting() {
            return Err(critical());
        }
        match died {
            Some((message, response)) => {
                let status = u16::try_from(response)
                    .ok()
                    .filter(|status| *status >= 400)
                    .unwrap_or(default_status);
                Err(AdminError::Handler {
                    code: code.to_owned(),
                    message: without_back_link(&message),
                    status,
                })
            }
            None => result,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::without_back_link;

    #[test]
    fn the_back_link_is_dropped() {
        assert_eq!(
            without_back_link(
                "Not enough space to upload. 9 KB needed. <a href=\"javascript:history.go(-1)\">Back</a>\n"
            ),
            "Not enough space to upload. 9 KB needed."
        );
        assert_eq!(
            without_back_link("<a href=\"javascript:history.go(-1)\">Back</a> then more"),
            "<a href=\"javascript:history.go(-1)\">Back</a> then more"
        );
        assert_eq!(without_back_link("<b>Plain</b>"), "<b>Plain</b>");
    }
}
