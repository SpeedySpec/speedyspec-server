//! The extension routes' PHP edge (`speedyspec-admin-extensions`' ports, adapted to PHP): [`PhpWriteRunner`]
//! (`_wp_admin_rest_write()`), [`PhpExtensionGuard`] (`_wp_admin_code_guarded()` and the answer guard),
//! [`PhpBulkActions`] (the plugins' bulk handlers, `wp_admin_bulk_in_screen()`),
//! [`PhpRequestFiles`] (`$_FILES`), [`PhpLoopbackCookies`] (the file editor's loopback credential, the caller's JWT),
//! [`PhpExtensionHelpers`] (the WordPress helpers with no Rust port yet) and
//! [`PhpAnswerBuilders`] (the answer builders filters, a plugin's callable adapted by [`PhpCallableBuilder`]), and
//! the guard around `after_switch_theme` (`after_switch`).
//!
//! `wp_die()` and `wp_redirect()` are caught by phase 2's one interception (`crate::classic::die`), and an `exit` is
//! answered on the one exit path (`crate::exit_answer`). The adapters keep no per-request thread-local of their own.
//!
//! Patterns: Adapter (each port over PHP, a plugin's builder callable as a `ScreenPartBuilder`); Memento (the write
//! runner's `$_POST`/`$_REQUEST` and buffer level, put back by a guard's `Drop`).

pub(crate) mod after_switch;
mod bulk;
mod callable_builder;
mod files;
mod guard;
mod helpers;
mod loopback;
mod write_runner;

pub use bulk::PhpBulkActions;
pub use callable_builder::{PhpAnswerBuilders, PhpCallableBuilder};
pub use files::PhpRequestFiles;
pub use guard::PhpExtensionGuard;
pub use helpers::PhpExtensionHelpers;
pub use loopback::PhpLoopbackCookies;
pub use write_runner::PhpWriteRunner;

use speedyspec_admin_extensions::ExtError;
use speedyspec_hooks::Value;
use speedyspec_php::{CallFailure, PhpError};

use crate::wp::{call, text_of, truthy};

/// A failed PHP call as the extension routes take it: a PHP `Error` that escaped is [`ExtError::php_error`], any
/// other throwable [`ExtError::php_exception`] (the guard and the write runner answer them); `None` when nothing was
/// thrown (an `exit`, a fatal error, PHP not running).
pub fn thrown_error(failure: &CallFailure) -> Option<ExtError> {
    let PhpError::Exception { message, .. } = &failure.error else {
        return None;
    };
    let is_error = failure.exception.as_ref().is_some_and(|exception| {
        call("is_a", &[exception.clone(), Value::Str("Error".into())]).is_ok_and(|v| truthy(&v))
    });
    Some(if is_error {
        ExtError::php_error(message.clone())
    } else {
        ExtError::php_exception(message.clone())
    })
}

/// `__( $text )`, the text itself when it cannot be translated.
fn translated(text: &str) -> String {
    crate::wp::translate(text).unwrap_or_else(|_| text.to_owned())
}

/// `wp_strip_all_tags( $text )`, the text itself when it cannot be called.
fn stripped(text: &str) -> String {
    call("wp_strip_all_tags", &[Value::Str(text.to_owned())])
        .map(|v| text_of(&v))
        .unwrap_or_else(|_| text.to_owned())
}
