//! [`PhpExtensionGuard`]: extension code run under the guard of `wp-includes/admin/extension-guard.php`
//! (`_wp_admin_code_guarded()`, `_wp_admin_code_guard()` and the answer guard).

use std::cell::RefCell;

use speedyspec_admin_extensions::{
    ExtError, ExtensionGuard, GuardContext, GuardExitAnswer, Guarded,
};
use speedyspec_hooks::Value as Php;
use speedyspec_operation_contracts::Value;

use crate::classic::capture::{exit_pending, ob_level, unwind_to};
use crate::classic::die::Interception;
use crate::exit_answer::{
    ExtensionExit, arm_fatal_answer, ensure_handler, exiting, note_exiting, set_extension_answer,
    set_extension_redirect,
};

/// `E_ERROR`: the type an uncaught `Error` ends a request with.
const E_ERROR: i32 = 1;

/// Runs extension code as `_wp_admin_code_guarded()` does:
///
/// - a `wp_redirect()` it makes returns `false`; the first location is recorded ([`ExtensionGuard::redirected`]);
/// - a PHP `Error` it throws ([`ExtError::is_php_error`]) discards the buffers opened since the run started and is
///   [`Guarded::Fatal`], except while deactivating, where it passes on; an `Exception` passes on;
/// - an `exit` (or a fatal error, which PHP ends the same way) is [`Guarded::Exited`]: the request is answered at
///   shutdown, on the one exit path, by the [`GuardExitAnswer`] the run was given (with the recorded redirect);
/// - a `wp_die()` is left to the write runner around it.
///
/// [`ExtensionGuard::arm_answer`] is the answer guard (`_wp_admin_plugin_answer_guard_shutdown()`): a request that
/// ends before the REST server echoes its answer (a fatal error, or an uncaught `Error` in a later filter, which this
/// runtime does not record in `error_get_last()`) answers the armed JSON, and `display_errors` is off for the rest of
/// the request, so no error text follows it. The guard closes at `rest_pre_serve_request` (the native REST server
/// fires no `rest_pre_echo_response`) or at `rest_pre_echo_response`, where the reference's closes; an `exit` before
/// then is answered too (the reference leaves it alone; see `crate::exit_answer`).
#[derive(Default)]
pub struct PhpExtensionGuard {
    /// The first redirect the last run recorded.
    redirected: RefCell<Option<String>>,
}

impl PhpExtensionGuard {
    pub fn new() -> Self {
        Self::default()
    }
}

/// The run that could not be guarded: it does not start, and answers as a throwable would.
fn unguarded() -> Guarded<Result<Value, ExtError>> {
    Guarded::Done(Err(ExtError::php_exception(
        "The extension guard could not be armed.",
    )))
}

impl ExtensionGuard for PhpExtensionGuard {
    fn run(
        &self,
        context: GuardContext,
        exit_answer: GuardExitAnswer,
        run: &mut dyn FnMut() -> Result<Value, ExtError>,
    ) -> Guarded<Result<Value, ExtError>> {
        self.redirected.borrow_mut().take();
        // Unguarded, an exit would answer the code's output and a redirect would be sent: the code does not run.
        let Some(level) = ob_level().filter(|_| !exiting()) else {
            return unguarded();
        };
        if ensure_handler().is_err() {
            return unguarded();
        }
        let Ok(interception) = Interception::recording(false) else {
            return unguarded();
        };
        let outer = set_extension_answer(Some(ExtensionExit {
            answer: exit_answer,
            redirected: None,
        }));
        let result = run();
        let redirected = interception.redirected();
        *self.redirected.borrow_mut() = redirected.clone();
        if exit_pending() {
            // The script is ending: the answer stays armed for the shutdown function, with the recorded redirect.
            note_exiting();
            set_extension_redirect(redirected.clone());
            return Guarded::Exited { redirected };
        }
        set_extension_answer(outer);
        drop(interception);
        match result {
            Err(error) if error.is_php_error() && context != GuardContext::Deactivate => {
                unwind_to(level);
                Guarded::Fatal {
                    message: error.message,
                    kind: E_ERROR,
                }
            }
            result => Guarded::Done(result),
        }
    }

    fn redirected(&self) -> Option<String> {
        self.redirected.borrow().clone()
    }

    fn arm_answer(&self, status: u16, body: &Value) {
        if exiting() {
            return;
        }
        arm_fatal_answer(status, body.clone());
        // The answer is sent by the shutdown function; nothing may follow its JSON.
        let _ = ensure_handler();
        let _ = crate::wp::call(
            "ini_set",
            &[Php::Str("display_errors".into()), Php::Str("0".into())],
        );
    }
}
