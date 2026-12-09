//! `wp_die()` and `wp_redirect()` while the detached admin runs plugin code: the one place both are caught in
//! admin-php.
//!
//! - While an [`Interception`] is in place (a classic screen's callbacks, a page's data callback), `wp_die()` and,
//!   for one that throws on redirects, `wp_redirect()` record what happened into the innermost interception's slot
//!   and throw a `RuntimeException` (`_wp_admin_throw_on_die()` and the `wp_redirect` guard of
//!   `wp_admin_bulk_in_screen()`), so the callback fails alone instead of ending the request.
//! - An interception that records redirects ([`Interception::recording`]: the extension routes' write runner, the
//!   package controller's recorder, and the extension guard, `_wp_admin_code_guard()`) keeps the first location and
//!   makes `wp_redirect()` return `false` instead: the code goes on, and nothing is sent. One that does not take dies
//!   (the extension guard) leaves a `wp_die()` to the interception around it (the write runner's
//!   `_wp_admin_die_as_error()`).
//! - While the classic menu's `admin_init` is guarded ([`crate::admin_init_guard`]), the same `wp_redirect` filter
//!   remembers the location instead (`_wp_admin_remember_admin_init_redirect()`), for the shared exit answer
//!   ([`crate::exit_answer`]).
//!
//! The filters are added when the first user starts and removed when the last one ends, so nesting needs no
//! closures: the inner interception records while both are in place, and ending it leaves the outer one.
//!
//! Patterns: Strategy (the native die handler WordPress's `wp_die_*_handler` filters select); guard objects that put
//! the filters back when the last one drops.

use std::cell::{Cell, RefCell};

use speedyspec_admin_contracts::Interrupted;
use speedyspec_hooks::{Key, Value};
use speedyspec_php::native::NativeError;

use crate::php_array::get;
use crate::wp::{call, is_string, php_bytes, php_int, text_of, truthy};

/// The filter callback on each `wp_die_*_handler` filter: the handler is [`THROW_DIE`] while an interception is on.
pub(crate) const DIE_HANDLER_FILTER: &str = "_wp_admin_die_handler";
/// The die handler that records the message and throws.
pub(crate) const THROW_DIE: &str = "_wp_admin_throw_die";
/// The one `wp_redirect` filter: throws inside an interception that takes redirects, remembers the location while
/// `admin_init` is guarded.
pub(crate) const REDIRECT_FILTER: &str = "_wp_admin_redirect_filter";

/// Every `wp_die()` handler filter, so that `wp_die()` throws whichever handler it picks.
const DIE_FILTERS: [&str; 6] = [
    "wp_die_handler",
    "wp_die_ajax_handler",
    "wp_die_json_handler",
    "wp_die_jsonp_handler",
    "wp_die_xmlrpc_handler",
    "wp_die_xml_handler",
];
const PHP_INT_MAX: i64 = i64::MAX;

/// What an interception does with a `wp_redirect()` made while it is the innermost one that takes redirects.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Redirects {
    /// Nothing: the interception around it decides (with none, the redirect goes on).
    Pass,
    /// Records the location and status as [`Interrupted::Redirect`] and throws.
    Throw,
    /// Records the first location and makes `wp_redirect()` return `false`.
    Record,
}

/// One interception in place.
struct Slot {
    id: u64,
    /// Whether a `wp_die()` is recorded here (and throws) while this is the innermost one that takes dies.
    dies: bool,
    redirects: Redirects,
    /// The first interruption seen while this one was innermost.
    seen: Option<Interrupted>,
    /// With a die in `seen`, its status as `_wp_admin_die_as_error()` reads it: an integer `$title`, else
    /// `$args['response']`, else 0.
    response: i64,
    /// The first location a [`Redirects::Record`] interception recorded.
    redirected: Option<String>,
}

thread_local! {
    static SLOTS: RefCell<Vec<Slot>> = const { RefCell::new(Vec::new()) };
    static NEXT_ID: Cell<u64> = const { Cell::new(0) };
    /// The users of the `wp_redirect` filter: interceptions that take redirects, and the `admin_init` guard.
    static REDIRECT_USERS: Cell<u32> = const { Cell::new(0) };
}

/// Forgets every interception and redirect user (the request ended; its hooks went with it).
pub(crate) fn request_end() {
    SLOTS.with(|s| s.borrow_mut().clear());
    REDIRECT_USERS.with(|u| u.set(0));
}

fn filter_args(hook: &str, callback: &str) -> [Value; 3] {
    [
        Value::Str(hook.to_owned()),
        Value::Str(callback.to_owned()),
        Value::Int(PHP_INT_MAX),
    ]
}

/// Adds the `wp_redirect` filter for one more user (the first one adds it).
pub(crate) fn hold_redirect_filter() -> Result<(), NativeError> {
    if REDIRECT_USERS.with(Cell::get) == 0 {
        let mut args = filter_args("wp_redirect", REDIRECT_FILTER).to_vec();
        args.push(Value::Int(2));
        call("add_filter", &args)?;
    }
    REDIRECT_USERS.with(|u| u.set(u.get() + 1));
    Ok(())
}

/// One user of the `wp_redirect` filter is done (the last one removes it).
pub(crate) fn release_redirect_filter() {
    let left = REDIRECT_USERS.with(|u| {
        let left = u.get().saturating_sub(1);
        u.set(left);
        left
    });
    if left == 0 {
        let _ = call(
            "remove_filter",
            &filter_args("wp_redirect", REDIRECT_FILTER),
        );
    }
}

/// `wp_die()` (and, with `redirects`, `wp_redirect()`) are intercepted until this is dropped.
pub(crate) struct Interception {
    id: u64,
    /// Whether this one holds the `wp_redirect` filter.
    redirects: bool,
}

impl Interception {
    /// Starts intercepting `wp_die()` (and, with `redirects`, throwing on `wp_redirect()`). Fails (nothing changed)
    /// when the filters could not be added; the caller must then not run the code it meant to guard.
    pub(crate) fn begin(redirects: bool) -> Result<Self, NativeError> {
        let mode = if redirects {
            Redirects::Throw
        } else {
            Redirects::Pass
        };
        Self::start(true, mode)
    }

    /// Starts recording redirects ([`Redirects::Record`]), and, with `dies`, intercepting `wp_die()`. Fails as
    /// [`Interception::begin`] does.
    pub(crate) fn recording(dies: bool) -> Result<Self, NativeError> {
        Self::start(dies, Redirects::Record)
    }

    fn start(dies: bool, mode: Redirects) -> Result<Self, NativeError> {
        let redirects = mode != Redirects::Pass;
        let first = SLOTS.with(|s| s.borrow().is_empty());
        if first {
            for (i, hook) in DIE_FILTERS.iter().enumerate() {
                if let Err(err) = call("add_filter", &filter_args(hook, DIE_HANDLER_FILTER)) {
                    for added in &DIE_FILTERS[..i] {
                        let _ = call("remove_filter", &filter_args(added, DIE_HANDLER_FILTER));
                    }
                    return Err(err);
                }
            }
        }
        if redirects && let Err(err) = hold_redirect_filter() {
            if first {
                remove_die_filters();
            }
            return Err(err);
        }
        let id = NEXT_ID.with(|n| {
            let id = n.get();
            n.set(id + 1);
            id
        });
        SLOTS.with(|s| {
            s.borrow_mut().push(Slot {
                id,
                dies,
                redirects: mode,
                seen: None,
                response: 0,
                redirected: None,
            })
        });
        Ok(Interception { id, redirects })
    }

    fn with_slot<R>(&self, read: impl FnOnce(&mut Slot) -> R) -> Option<R> {
        SLOTS.with(|s| {
            s.borrow_mut()
                .iter_mut()
                .find(|slot| slot.id == self.id)
                .map(read)
        })
    }

    /// What interrupted the code run under this interception, if a die or redirect did.
    pub(crate) fn take(&self) -> Option<Interrupted> {
        self.with_slot(|slot| slot.seen.take()).flatten()
    }

    /// The die seen under this interception, if one was: its raw message (a `WP_Error`'s message) and its status as
    /// `_wp_admin_die_as_error()` reads it (an integer `$title`, else `$args['response']`, else 0). A redirect seen
    /// is left.
    pub(crate) fn take_die(&self) -> Option<(String, i64)> {
        self.with_slot(|slot| match slot.seen.take() {
            Some(Interrupted::Died { message, .. }) => Some((message, slot.response)),
            other => {
                slot.seen = other;
                None
            }
        })
        .flatten()
    }

    /// [`Interception::take`], with the response a die gave as [`Interception::take_die`] reads it (0 for anything
    /// that is not a die).
    pub(crate) fn take_with_response(&self) -> Option<(Interrupted, i64)> {
        self.with_slot(|slot| {
            let seen = slot.seen.take()?;
            let response = match seen {
                Interrupted::Died { .. } => slot.response,
                _ => 0,
            };
            Some((seen, response))
        })
        .flatten()
    }

    /// The first location recorded under this interception ([`Interception::recording`]).
    pub(crate) fn redirected(&self) -> Option<String> {
        self.with_slot(|slot| slot.redirected.clone()).flatten()
    }
}

fn remove_die_filters() {
    for hook in DIE_FILTERS {
        let _ = call("remove_filter", &filter_args(hook, DIE_HANDLER_FILTER));
    }
}

impl Drop for Interception {
    fn drop(&mut self) {
        let last = SLOTS.with(|s| {
            let mut s = s.borrow_mut();
            // Inner ones end first; one an unwinding panic left behind ends with this one.
            if let Some(at) = s.iter().position(|slot| slot.id == self.id) {
                s.truncate(at);
            }
            s.is_empty()
        });
        if self.redirects {
            release_redirect_filter();
        }
        if last {
            remove_die_filters();
        }
    }
}

/// Records a die into the innermost slot that takes dies, unless it already holds an interruption. False when no
/// slot takes it.
fn record_die(interrupted: Interrupted, response: i64) -> bool {
    SLOTS.with(
        |s| match s.borrow_mut().iter_mut().rev().find(|slot| slot.dies) {
            Some(slot) => {
                if slot.seen.is_none() {
                    slot.seen = Some(interrupted);
                    slot.response = response;
                }
                true
            }
            None => false,
        },
    )
}

/// What the innermost slot that takes redirects did with one at `location`.
enum Taken {
    /// No slot takes redirects.
    No,
    Thrown,
    Recorded,
}

/// Records a redirect into the innermost slot that takes redirects (see [`Redirects`]).
fn record_redirect(location: String, status: u16) -> Taken {
    SLOTS.with(|s| {
        let mut slots = s.borrow_mut();
        let Some(slot) = slots
            .iter_mut()
            .rev()
            .find(|slot| slot.redirects != Redirects::Pass)
        else {
            return Taken::No;
        };
        match slot.redirects {
            Redirects::Record => {
                slot.redirected.get_or_insert(location);
                Taken::Recorded
            }
            _ => {
                if slot.seen.is_none() {
                    slot.seen = Some(Interrupted::Redirect { location, status });
                }
                Taken::Thrown
            }
        }
    })
}

/// `_wp_admin_die_handler( $handler )`: [`THROW_DIE`] while an interception that takes dies is on, else the handler
/// unchanged.
pub(crate) fn die_handler_filter(args: &[Value]) -> Result<Value, NativeError> {
    let on = SLOTS.with(|s| s.borrow().iter().any(|slot| slot.dies));
    Ok(if on {
        Value::Str(THROW_DIE.into())
    } else {
        args.first().cloned().unwrap_or(Value::Null)
    })
}

/// `$value->$method()`.
fn method(object: &Value, name: &str) -> Result<Value, NativeError> {
    super::capture::method(object, name, &[]).map_err(|_| NativeError::Silent)
}

pub(crate) fn is_wp_error(value: &Value) -> bool {
    matches!(&*value.read(), Value::Opaque(_))
        && call("is_a", &[value.clone(), Value::Str("WP_Error".into())]).is_ok_and(|v| truthy(&v))
}

/// The status `wp_die()` answers with: `$args` as an integer or its `response`, else a `WP_Error`'s `status` data,
/// else 500.
fn die_status(message: &Value, die_args: &Value) -> u16 {
    let given = match &*die_args.read() {
        Value::Int(i) => Some(*i),
        Value::Array(items) => get(items, &Key::Str("response".into())).map(php_int),
        _ => None,
    };
    let from_error = || {
        if !is_wp_error(message) {
            return None;
        }
        match method(message, "get_error_data").ok()?.read().into_owned() {
            Value::Array(items) => get(&items, &Key::Str("status".into())).map(php_int),
            _ => None,
        }
    };
    given
        .or_else(from_error)
        .and_then(|status| u16::try_from(status).ok())
        .filter(|status| (100..600).contains(status))
        .unwrap_or(500)
}

/// The response `_wp_admin_die_as_error()`'s handler reads: `$title` when it is an integer, else `$args['response']`
/// (an integer `$args` too, which `wp_die()` makes `array( 'response' => $args )` before any handler sees it), else 0.
fn reference_response(title: &Value, die_args: &Value) -> i64 {
    if let Value::Int(title) = &*title.read() {
        return *title;
    }
    match &*die_args.read() {
        Value::Int(i) => *i,
        Value::Array(items) => get(items, &Key::Str("response".into())).map_or(0, php_int),
        _ => 0,
    }
}

/// `_wp_admin_throw_die( $message, $title, $args )`: records the raw message (a `WP_Error`'s message, its markup
/// kept) and the status, then throws a `RuntimeException` whose message is the die message as text.
pub(crate) fn throw_die(args: &[Value]) -> Result<Value, NativeError> {
    let message = args.first().cloned().unwrap_or(Value::Null);
    let title = args.get(1).cloned().unwrap_or(Value::Null);
    let die_args = args.get(2).cloned().unwrap_or(Value::Null);
    let wp_error = is_wp_error(&message);
    let raw = if wp_error {
        method(&message, "get_error_message").unwrap_or(Value::Str(String::new()))
    } else {
        message.clone()
    };
    let raw_text = String::from_utf8_lossy(&php_bytes(&raw)).into_owned();
    // `_wp_admin_die_as_error()`'s status: an integer title, else the `response` argument, else none.
    let response = reference_response(&title, &die_args);
    record_die(
        Interrupted::Died {
            message: raw_text.clone(),
            status: die_status(&message, &die_args),
        },
        response,
    );
    let thrown = if wp_error {
        raw_text
    } else {
        call("wp_strip_all_tags", &[raw])
            .map(|v| text_of(&v))
            .unwrap_or(raw_text)
    };
    Err(NativeError::throw("RuntimeException", thrown))
}

/// A location as text: its bytes when they are UTF-8, else with every non-ASCII byte percent-encoded.
fn location_text(bytes: Vec<u8>) -> String {
    match String::from_utf8(bytes) {
        Ok(text) => text,
        Err(err) => err
            .into_bytes()
            .iter()
            .map(|b| {
                if b.is_ascii() {
                    (*b as char).to_string()
                } else {
                    format!("%{b:02X}")
                }
            })
            .collect(),
    }
}

/// `_wp_admin_redirect_filter( $location, $status )`: the innermost interception that takes redirects records the
/// location and status and throws ([`Redirects::Throw`]), or records the first location and gives `false`
/// ([`Redirects::Record`]); with none, while `admin_init` is guarded, the location is remembered; otherwise (or for
/// an empty location, which `wp_redirect()` refuses anyway) the location is returned unchanged.
pub(crate) fn redirect_filter(args: &[Value]) -> Result<Value, NativeError> {
    let location = args.first().cloned().unwrap_or(Value::Null);
    if !is_string(&location) || php_bytes(&location).is_empty() {
        return Ok(location);
    }
    let status = args
        .get(1)
        .map(php_int)
        .and_then(|s| u16::try_from(s).ok())
        .filter(|s| (300..400).contains(s))
        .unwrap_or(302);
    match record_redirect(location_text(php_bytes(&location)), status) {
        Taken::No => return crate::admin_init_guard::remember_redirect(args),
        Taken::Recorded => return Ok(Value::Bool(false)),
        Taken::Thrown => {}
    }
    Err(NativeError::throw(
        "RuntimeException",
        "A plugin redirected while the admin rendered a classic screen.",
    ))
}

/// Test only: see `crate::auth::soil`.
#[cfg(test)]
pub(crate) fn soil(dirty: bool) -> bool {
    if dirty {
        SLOTS.with(|s| {
            s.borrow_mut().push(Slot {
                id: 0,
                dies: true,
                redirects: Redirects::Throw,
                seen: None,
                response: 0,
                redirected: None,
            })
        });
        REDIRECT_USERS.with(|u| u.set(1));
    }
    SLOTS.with(|s| s.borrow().is_empty()) && REDIRECT_USERS.with(Cell::get) == 0
}
