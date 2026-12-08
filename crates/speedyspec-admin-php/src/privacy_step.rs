//! An exporter's or eraser's page, run as `admin-ajax.php` runs it (`_wp_admin_privacy_rest_step()`): `wp_doing_ajax()`
//! true, a `wp_die()` handler that throws, and the output buffered. A step that ends with `wp_send_json*()` (which
//! prints the answer, then dies) is found in what it printed (`_wp_admin_privacy_sent_json()`). Everything is removed
//! after, however the step ended.
//!
//! Patterns: Adapter ([`PhpPrivacyStep`] behind the `PrivacyStep` port); Template Method (the Ajax bracket around a
//! step).

use speedyspec_admin_contracts::{AdminError, Interrupted, PrivacyStep, StepEnd};
use speedyspec_admin_shell::ShellFailure;
use speedyspec_hooks::{Key, Value};
use speedyspec_operation_contracts::Value as Neutral;

use crate::classic::capture::{ob_level, php};
use crate::classic::die::Interception;
use crate::convert::from_php;
use crate::php_array::get;
use crate::wp::{call, php_bytes, php_string};
use crate::write_scope::{Buffered, Watch};

const PHP_INT_MAX: i64 = i64::MAX;

/// `_wp_admin_privacy_rest_step()`'s bracket over PHP.
#[derive(Clone, Copy, Debug, Default)]
pub struct PhpPrivacyStep;

/// `wp_doing_ajax` answers true until dropped.
struct DoingAjax;

fn doing_ajax_args() -> [Value; 3] {
    [
        Value::Str("wp_doing_ajax".into()),
        Value::Str("__return_true".into()),
        Value::Int(PHP_INT_MAX),
    ]
}

impl DoingAjax {
    fn begin() -> Option<Self> {
        call("add_filter", &doing_ajax_args())
            .ok()
            .map(|_| DoingAjax)
    }
}

impl Drop for DoingAjax {
    fn drop(&mut self) {
        if crate::exit_answer::exiting() {
            return;
        }
        let _ = call("remove_filter", &doing_ajax_args());
    }
}

/// The buffers opened above `level`, all closed and their content given, outermost first (`$printed =
/// ob_get_clean() . $printed`).
fn printed_above(level: i64) -> Vec<u8> {
    let mut printed = Vec::new();
    while ob_level().is_some_and(|now| now > level) {
        match php("ob_get_clean", &[]) {
            Ok(held) => {
                let mut held = php_bytes(&held);
                held.extend_from_slice(&printed);
                printed = held;
            }
            Err(_) => break,
        }
    }
    printed
}

/// The generic failure of a step whose bracket could not be put in place (nothing ran).
fn bracket_failed() -> AdminError {
    AdminError::Handler {
        code: "privacy_step_died".into(),
        message: "An error has occurred. Please reload the page and try again.".into(),
        status: 500,
    }
}

/// A PHP exception the step did not throw itself, re-thrown: what WordPress's fatal error handler answers.
fn rethrown() -> AdminError {
    let text = "There has been a critical error on this website.";
    AdminError::Handler {
        code: "internal_server_error".into(),
        message: if crate::exit_answer::exiting() {
            text.to_owned()
        } else {
            crate::wp::translate(text).unwrap_or_else(|_| text.to_owned())
        },
        status: 500,
    }
}

/// `_wp_admin_privacy_sent_json( $printed )`: the `{"success":…,"data":…}` the output ends with, decoded; each
/// `{"success":` is tried first to last, and the first from which the rest decodes as one object with both keys is
/// the answer.
fn sent_json(printed: &[u8]) -> Option<(Value, Value)> {
    const START: &[u8] = b"{\"success\":";
    let end = printed
        .iter()
        .rposition(|b| !matches!(b, b' ' | b'\t' | b'\n' | b'\r' | 0 | 0x0b))
        .map_or(0, |at| at + 1);
    let printed = &printed[..end];
    let mut offset = 0;
    while let Some(found) = printed[offset..]
        .windows(START.len())
        .position(|w| w == START)
    {
        let start = offset + found;
        let tail = php_string(printed[start..].to_vec());
        if let Ok(decoded) = call("json_decode", &[tail, Value::Bool(true)])
            && let Value::Array(items) = decoded.read().into_owned()
        {
            let success = get(&items, &Key::Str("success".into()));
            let data = get(&items, &Key::Str("data".into()));
            if let (Some(success), Some(data)) = (success, data) {
                return Some((success.clone(), data.clone()));
            }
        }
        offset = start + 1;
    }
    None
}

impl PrivacyStep for PhpPrivacyStep {
    fn run(
        &self,
        step: &mut dyn FnMut() -> Result<Neutral, StepEnd>,
    ) -> Result<StepEnd, AdminError> {
        if crate::exit_answer::exiting() {
            return Err(rethrown());
        }
        let ajax = DoingAjax::begin().ok_or_else(bracket_failed)?;
        let watch = Watch::begin();
        let die = Interception::begin(false).map_err(|_| bracket_failed())?;
        // Closes whatever the step leaves open, on every way out.
        let buffers = Buffered::open();
        let level = buffers.level().ok_or_else(bracket_failed)?;

        let answer = step();

        let own = die.take();
        let reported = watch.take();
        if crate::exit_answer::exiting() {
            // An `exit` is ending the script: PHP is not called into again.
            return Err(rethrown());
        }
        let printed = printed_above(level);
        drop(buffers);
        drop(die);
        drop(watch);
        drop(ajax);
        // The registration array the step kept (its plugin callables) goes, however the step ended.
        crate::privacy::forget_registered();

        let message = match (own, reported) {
            (Some(Interrupted::Died { message, .. }), _)
            | (None, Some(ShellFailure::Died { message, .. })) => message,
            (Some(_), _) | (None, Some(ShellFailure::Thrown { .. })) => return Err(rethrown()),
            (None, None) => {
                return Ok(match answer {
                    Ok(value) => StepEnd::Answered(value),
                    Err(end) => end,
                });
            }
        };
        if let Some((success, data)) = sent_json(&printed) {
            let is_array = matches!(&*data.read(), Value::Array(_));
            match &*success.read() {
                Value::Bool(true) if is_array => {
                    return Ok(StepEnd::Sent {
                        success: true,
                        data: from_php(&data),
                    });
                }
                Value::Bool(false) => {
                    return Ok(StepEnd::Sent {
                        success: false,
                        data: from_php(&data),
                    });
                }
                _ => {}
            }
        }
        Ok(StepEnd::Died { message })
    }
}
