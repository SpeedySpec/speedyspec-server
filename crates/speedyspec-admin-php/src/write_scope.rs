//! A detached admin route's write, as the reference runs it (`_wp_admin_rest_write()`): without the request's posted
//! body (`$_POST` empty, `$_REQUEST` the query; `_wp_admin_without_posted_body()`), with a `wp_die()` answered as
//! `{prefix}_write_died` and a PHP exception as `{prefix}_write_failed`, and what it printed discarded.
//!
//! What plugin code does inside is seen two ways: a `wp_die()` the write's own PHP calls reach is caught by the
//! scope's [`Interception`]; a die or an exception in plugin code the route fires through admin-php's guarded calls
//! (the shell's hooks and helpers, which catch it themselves) is reported to the innermost [`Watch`].
//!
//! A PHP exception inside another crate's PHP-backed port is caught by that port and comes back as its own error,
//! which this scope passes through unchanged. So the rule for area handlers: inside `WriteScope::run`, map every port
//! infrastructure `Err` (any `UserError`, a privacy `PortError`, a `ContainerError`) through
//! `speedyspec_admin::text::write_failed`, as the reference's `catch ( Throwable )` answers them.
//!
//! `WriteScope::without_posted_body` is `_wp_admin_without_posted_body()` alone: the body withheld and put back, a die
//! or an exception left to the caller.
//!
//! Patterns: Adapter ([`PhpWriteScope`] behind the `WriteScope` port); Template Method (the fixed bracket around every
//! write); Memento ([`PostedBody`], restored in `Drop`).

use std::cell::RefCell;

use speedyspec_admin::text::{WRITE_FAILED_MESSAGE, write_failed};
use speedyspec_admin_contracts::{AdminError, Interrupted, WriteScope};
use speedyspec_admin_shell::ShellFailure;
use speedyspec_hooks::Value;
use speedyspec_operation_contracts::Value as Neutral;

use crate::classic::capture::{ob_level, php, unwind_to};
use crate::classic::die::Interception;
use crate::classic::snapshot::create_auto_globals;
use crate::wp::{call, text_of};

/// A failure a watch kept, with the response a die gave (0 for none, and for an exception).
type Reported = (ShellFailure, i64);

thread_local! {
    /// The watches in place, innermost last: the first failure reported while each was innermost.
    static WATCHES: RefCell<Vec<(u64, Option<Reported>)>> = const { RefCell::new(Vec::new()) };
    static NEXT_WATCH: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
}

/// Forgets every watch (the request ended).
pub(crate) fn request_end() {
    WATCHES.with(|w| w.borrow_mut().clear());
}

/// Plugin code a guarded call ran failed: kept by the innermost watch (its first failure wins), if one is in place.
/// `response` is the response a die gave as `_wp_admin_die_as_error()` reads it (0 for none).
pub(crate) fn report(failure: &ShellFailure, response: i64) {
    WATCHES.with(|w| {
        if let Some((_, seen)) = w.borrow_mut().last_mut()
            && seen.is_none()
        {
            *seen = Some((failure.clone(), response));
        }
    });
}

/// Watches for failures of plugin code that admin-php's guarded calls catch, until dropped.
pub(crate) struct Watch {
    id: u64,
}

impl Watch {
    pub(crate) fn begin() -> Self {
        let id = NEXT_WATCH.with(|n| {
            let id = n.get();
            n.set(id + 1);
            id
        });
        WATCHES.with(|w| w.borrow_mut().push((id, None)));
        Watch { id }
    }

    /// The first failure reported while this watch was innermost.
    pub(crate) fn take(&self) -> Option<ShellFailure> {
        self.take_with_response().map(|(failure, _)| failure)
    }

    /// [`Watch::take`], with the response a die gave (0 for none).
    pub(crate) fn take_with_response(&self) -> Option<Reported> {
        WATCHES.with(|w| {
            w.borrow_mut()
                .iter_mut()
                .find(|(id, _)| *id == self.id)
                .and_then(|(_, seen)| seen.take())
        })
    }
}

impl Drop for Watch {
    fn drop(&mut self) {
        WATCHES.with(|w| {
            let mut w = w.borrow_mut();
            // Inner ones end first; one an unwinding panic left behind ends with this one.
            if let Some(at) = w.iter().position(|(id, _)| *id == self.id) {
                w.truncate(at);
            }
        });
    }
}

/// `$_POST` and `$_REQUEST` as the request had them; put back when dropped.
pub(crate) struct PostedBody {
    post: Option<Value>,
    request: Option<Value>,
}

impl PostedBody {
    /// Keeps the request's posted body, then empties `$_POST` and makes `$_REQUEST` the query (`$_GET`).
    pub(crate) fn withhold() -> Self {
        create_auto_globals();
        let kept = PostedBody {
            post: speedyspec_php::global("_POST"),
            request: speedyspec_php::global("_REQUEST"),
        };
        let get = speedyspec_php::global("_GET").unwrap_or(Value::Array(Vec::new()));
        let _ = speedyspec_php::set_global("_POST", &Value::Array(Vec::new()));
        let _ = speedyspec_php::set_global("_REQUEST", &get);
        kept
    }
}

impl Drop for PostedBody {
    fn drop(&mut self) {
        if crate::exit_answer::exiting() {
            // The script is ending and takes its globals with it.
            return;
        }
        for (name, value) in [("_POST", &self.post), ("_REQUEST", &self.request)] {
            let _ = speedyspec_php::set_global(
                name,
                value.as_ref().unwrap_or(&Value::Array(Vec::new())),
            );
        }
    }
}

/// Output buffers opened above a level, closed (their content discarded) when dropped.
pub(crate) struct Buffered {
    level: Option<i64>,
}

impl Buffered {
    /// Opens a buffer above the current level.
    pub(crate) fn open() -> Self {
        let level = ob_level();
        if level.is_some() {
            let _ = php("ob_start", &[]);
        }
        Buffered { level }
    }

    /// The level below the buffer this opened.
    pub(crate) fn level(&self) -> Option<i64> {
        self.level
    }
}

impl Drop for Buffered {
    fn drop(&mut self) {
        if crate::exit_answer::exiting() {
            return;
        }
        if let Some(level) = self.level {
            unwind_to(level);
        }
    }
}

/// The die handlers, the buffers and the posted body, put back in that order when dropped (fields drop in
/// declaration order).
struct Bracket {
    die: Option<Interception>,
    watch: Watch,
    _buffers: Buffered,
    _body: PostedBody,
}

/// `_wp_admin_rest_write()` over PHP's superglobals and `wp_die()` handlers.
#[derive(Clone, Copy, Debug, Default)]
pub struct PhpWriteScope;

/// `{prefix}_write_died`: the die's message made text, its status when it gave one of 400 or more, else 500.
fn died(prefix: &str, message: &str, status: u16) -> AdminError {
    let text = call("wp_strip_all_tags", &[Value::Str(message.to_owned())])
        .map(|v| text_of(&v))
        .unwrap_or_else(|_| message.to_owned());
    AdminError::Handler {
        code: format!("{prefix}_write_died"),
        message: text,
        status: if status >= 400 { status } else { 500 },
    }
}

/// `{prefix}_write_failed`, 500.
fn failed(prefix: &str) -> AdminError {
    let message = if crate::exit_answer::exiting() {
        WRITE_FAILED_MESSAGE.to_owned()
    } else {
        crate::wp::translate(WRITE_FAILED_MESSAGE)
            .unwrap_or_else(|_| WRITE_FAILED_MESSAGE.to_owned())
    };
    write_failed(prefix, &message)
}

impl WriteScope for PhpWriteScope {
    fn run(
        &self,
        prefix: &str,
        write: &mut dyn FnMut() -> Result<Neutral, AdminError>,
    ) -> Result<Neutral, AdminError> {
        if crate::exit_answer::exiting() {
            return Err(failed(prefix));
        }
        let bracket = Bracket {
            _body: PostedBody::withhold(),
            _buffers: Buffered::open(),
            watch: Watch::begin(),
            // Unintercepted, a die would end the request: the write does not start.
            die: Some(Interception::begin(false).map_err(|_| failed(prefix))?),
        };
        let result = write();
        let own = bracket.die.as_ref().and_then(Interception::take);
        let reported = bracket.watch.take();
        drop(bracket);
        if crate::exit_answer::exiting() {
            return Err(failed(prefix));
        }
        match (own, reported) {
            (Some(Interrupted::Died { message, status }), _)
            | (_, Some(ShellFailure::Died { message, status })) => {
                Err(died(prefix, &message, status))
            }
            (_, Some(ShellFailure::Thrown { .. })) | (Some(_), None) => Err(failed(prefix)),
            (None, None) => result,
        }
    }

    fn without_posted_body(
        &self,
        write: &mut dyn FnMut() -> Result<Neutral, AdminError>,
    ) -> Result<Neutral, AdminError> {
        // The Memento alone: no die capture, no buffer; the body is put back however `write` ends.
        let _body = PostedBody::withhold();
        write()
    }
}

/// Test only: see `crate::auth::soil`.
#[cfg(test)]
pub(crate) fn soil(dirty: bool) -> bool {
    if dirty {
        WATCHES.with(|w| w.borrow_mut().push((u64::MAX, None)));
    }
    WATCHES.with(|w| w.borrow().is_empty())
}
