//! A write that runs extension code (`WP_REST_Admin_Package_Controller::guarded_write()`, `guarded()` and
//! `guarded_error()`, with `_wp_admin_code_guarded()`'s fatal and settled answers): the code runs under the
//! [`crate::ExtensionGuard`] inside the [`crate::WriteRunner`], and from the moment it ends the route's answer stays
//! armed ([`crate::ExtensionGuard::arm_answer`]) until the REST server echoes it.
//!
//! Everything the guard answers if the code ends the request (the fatal error with its location and `_error_nonce`,
//! the list it returns to) is decided before the code runs, so that nothing calls into PHP after an `exit`: the
//! script is ending, and the shutdown function answers with the [`GuardExitAnswer`] given here.
//!
//! Pattern: Template Method ([`GuardedRun::code`] and [`GuardedRun::answer`] around the route's own write); the
//! [`GuardContext`] decides the settled answer (Strategy).

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use speedyspec_admin::redirect_target;
use speedyspec_admin_contracts::{AdminReply, UNAVAILABLE_CODE};
use speedyspec_operation_contracts::Value;

use crate::builders::list_table_text;
use crate::{ExtError, ExtensionPorts, GuardContext, GuardEnding, GuardExitAnswer, Guarded};

/// The header naming the areas an error answer could not use (R9).
pub(crate) const UNAVAILABLE_HEADER: &str = "X-SS-Admin-Unavailable";

/// The code [`GuardedRun::code`] stops the write with after an `exit`: the write runner answers it (the script is
/// ending), and [`GuardedRun::answer`] never shows it.
pub(crate) const EXITED: &str = "ss_admin_exited";

/// The fatal errors whose answer keeps the classic error location.
const FATAL_CODES: [&str; 2] = ["plugin_activation_fatal", "theme_resume_fatal"];

/// The fatal error for the location the code redirected to.
type FatalAt<'a> = Box<dyn Fn(&str) -> ExtError + 'a>;

/// One guarded write's answers, decided before the extension code runs.
pub(crate) struct GuardedRun<'a> {
    p: &'a ExtensionPorts,
    context: GuardContext,
    /// The fatal error as the shared function gives it (`_wp_admin_plugin_activation_fatal()`,
    /// `_wp_admin_theme_resume_fatal()`).
    fatal: RefCell<ExtError>,
    /// Whether the fatal error's location lacks its `_error_nonce` (`nonces` unbound).
    nonce_missing: Cell<bool>,
    /// The fatal error for the location the code redirected to (a theme's resume: `resume_theme()` redirects to its
    /// error location before it includes the theme).
    fatal_at: Option<FatalAt<'a>>,
    /// Where the write returns to once the code ran: the settled answer's target.
    settled_location: String,
    /// The target the guard answers for an `exit` without a redirect.
    unredirected: Value,
    /// The fallback of a redirect target the guard answers (`admin_url()`, or the Themes page).
    fallback: String,
    settled: Cell<bool>,
    exited: Cell<bool>,
}

impl<'a> GuardedRun<'a> {
    /// The answers of a write that runs code in `context`: `fatal` if it throws an `Error`, the target of
    /// `settled_location` once it ran, and for an `exit` the target of the location it redirected to (else
    /// `exit_location`), each against `fallback`.
    pub(crate) fn new(
        p: &'a ExtensionPorts,
        context: GuardContext,
        fatal: ExtError,
        settled_location: String,
        exit_location: &str,
        fallback: String,
    ) -> GuardedRun<'a> {
        let unredirected = redirect_target(exit_location, &fallback, p.helpers.as_ref()).to_value();
        GuardedRun {
            p,
            context,
            fatal: RefCell::new(fatal),
            nonce_missing: Cell::new(p.nonces.is_none()),
            fatal_at: None,
            settled_location,
            unredirected,
            fallback,
            settled: Cell::new(false),
            exited: Cell::new(false),
        }
    }

    /// With the fatal error for a location the code redirected to before it failed.
    pub(crate) fn with_fatal_at(mut self, fatal_at: impl Fn(&str) -> ExtError + 'a) -> Self {
        self.fatal_at = Some(Box::new(fatal_at));
        self
    }

    /// What the shutdown function answers if the code ends the request (`_wp_admin_plugin_activation_answer()`,
    /// `_wp_admin_theme_resume_answer()`): the fatal error on a fatal error; on an `exit`, the target of the first
    /// redirect it made, else of the list (only that target is computed then, when PHP runs again).
    fn exit_answer(&self) -> GuardExitAnswer {
        let fatal = reply_of(route_error(self.p, self.fatal.borrow().clone()));
        let unredirected = self.unredirected.clone();
        let fallback = self.fallback.clone();
        let helpers = self.p.helpers.clone();
        Rc::new(move |ending| {
            Some(match ending {
                GuardEnding::Fatal => fatal.clone(),
                GuardEnding::Exited { redirected: None } => (200, unredirected.clone()),
                GuardEnding::Exited {
                    redirected: Some(location),
                } => (
                    200,
                    redirect_target(location, &fallback, helpers.as_ref()).to_value(),
                ),
            })
        })
    }

    /// Runs the extension code under the guard, inside the route's write, and settles: the answer is armed with the
    /// fatal error after an `Error` (or for a card's activation, whose builder runs next), else with the settled
    /// target. After an `exit` the write stops at once, calling nothing.
    pub(crate) fn code(
        &self,
        code: &mut dyn FnMut() -> Result<Value, ExtError>,
    ) -> Result<Value, ExtError> {
        match self.p.guard.run(self.context, self.exit_answer(), code) {
            Guarded::Exited { .. } => {
                self.exited.set(true);
                Err(ExtError::new(EXITED, "", 500))
            }
            Guarded::Fatal { .. } => {
                if let (Some(fatal_at), Some(location)) =
                    (&self.fatal_at, self.p.guard.redirected())
                {
                    *self.fatal.borrow_mut() = fatal_at(&location);
                    self.nonce_missing.set(false);
                }
                let fatal = self.fatal.borrow().clone();
                self.settle(Some(&fatal));
                Err(fatal)
            }
            Guarded::Done(result) => {
                if self.context == GuardContext::ActivateCard {
                    let fatal = self.fatal.borrow().clone();
                    self.settle(Some(&fatal));
                } else {
                    self.settle(None);
                }
                result
            }
        }
    }

    /// Arms the answer guard with `fatal`'s answer, or the settled target.
    fn settle(&self, fatal: Option<&ExtError>) {
        let (status, body) = match fatal {
            Some(fatal) => reply_of(route_error(self.p, fatal.clone())),
            None => (
                200,
                redirect_target(
                    &self.settled_location,
                    &self.fallback,
                    self.p.helpers.as_ref(),
                )
                .to_value(),
            ),
        };
        self.p.guard.arm_answer(status, &body);
        self.settled.set(true);
    }

    /// Whether the code called `exit`: the route then calls nothing more and answers [`GuardedRun::answer`].
    pub(crate) fn exited(&self) -> bool {
        self.exited.get()
    }

    /// The fatal error (a card's builder that throws ends the request with its answer).
    pub(crate) fn fatal(&self) -> ExtError {
        self.fatal.borrow().clone()
    }

    /// The route's answer for what the write gave (`guarded()`, `guarded_error()`): a body, or the error as a route
    /// answers it, armed when the code ran. After an `exit`, the target the guard answers for it, with nothing called.
    pub(crate) fn answer(&self, result: Result<Value, ExtError>) -> AdminReply {
        if self.exited() {
            return AdminReply::ok(self.unredirected.clone());
        }
        let reply = match result {
            Ok(body) => AdminReply::ok(body),
            Err(error) => self.reply_for_error(error),
        };
        if self.settled.get() {
            self.p.guard.arm_answer(reply.status, &reply.body);
        }
        reply
    }

    fn reply_for_error(&self, error: ExtError) -> AdminReply {
        let fatal = FATAL_CODES.contains(&error.code.as_str());
        let mut reply = route_error(self.p, error).into_reply();
        if fatal && self.nonce_missing.get() {
            reply
                .headers
                .push((UNAVAILABLE_HEADER.to_owned(), "nonces".to_owned()));
        }
        reply
    }
}

/// What the shutdown function answers when code run outside an activation's fatal capture ends the request (the
/// deactivation hooks, `_wp_admin_plugin_activation_answer()` for `deactivate`; a plugin's bulk handler): on an `exit`,
/// the target of the first redirect it made, else of `location`, against `admin_url()`; on a fatal error nothing, so
/// WordPress's fatal error handler answers, as on the classic screen. Only the redirect's target is computed at
/// shutdown.
pub(crate) fn exit_answer_without_fatal(p: &ExtensionPorts, location: &str) -> GuardExitAnswer {
    let fallback = p.helpers.admin_url();
    let unredirected = redirect_target(location, &fallback, p.helpers.as_ref()).to_value();
    let helpers = p.helpers.clone();
    Rc::new(move |ending| match ending {
        GuardEnding::Fatal => None,
        GuardEnding::Exited { redirected: None } => Some((200, unredirected.clone())),
        GuardEnding::Exited {
            redirected: Some(location),
        } => Some((
            200,
            redirect_target(location, &fallback, helpers.as_ref()).to_value(),
        )),
    })
}

/// `WP_REST_Admin_Package_Controller::error()`: a fatal error keeps its location (`redirect`, `location`), its
/// message made text; an unavailable area stays as it is; any other error is a text error (status 400 by default).
pub(crate) fn route_error(p: &ExtensionPorts, error: ExtError) -> ExtError {
    if error.code == UNAVAILABLE_CODE {
        return error;
    }
    if FATAL_CODES.contains(&error.code.as_str()) {
        let kept = |key: &str| error.data.get(key).cloned().unwrap_or(Value::Null);
        let (redirect, location) = (kept("redirect"), kept("location"));
        return ExtError::new(
            &error.code,
            list_table_text(p.helpers.as_ref(), &error.message),
            error.status.unwrap_or(500),
        )
        .with("redirect", redirect)
        .with("location", location);
    }
    error.text(p.helpers.as_ref())
}

/// An error's status and JSON body, as the REST server sends it.
fn reply_of(error: ExtError) -> (u16, Value) {
    let reply = error.into_reply();
    (reply.status, reply.body)
}
