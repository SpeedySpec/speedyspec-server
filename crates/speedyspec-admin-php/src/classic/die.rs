//! `wp_die()` and `wp_redirect()` while the detached admin runs plugin code: the one place both are caught in
//! admin-php.
//!
//! - While an [`Interception`] is in place (a classic screen's callbacks, a page's data callback), `wp_die()` and,
//!   for one that takes redirects, `wp_redirect()` record what happened into the innermost interception's slot and
//!   throw a `RuntimeException` (`_wp_admin_throw_on_die()` and the `wp_redirect` guard of
//!   `wp_admin_bulk_in_screen()`), so the callback fails alone instead of ending the request.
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

/// One interception in place.
struct Slot {
    id: u64,
    /// Whether `wp_redirect()` throws while this one is innermost.
    redirects: bool,
    /// The first interruption seen while this one was innermost.
    seen: Option<Interrupted>,
    /// For a die in `seen`, the response the die gave (`_wp_admin_die_as_error()`'s `$response`; 0 for none).
    response: i64,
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

/// `wp_die()` (and, with `redirects`, `wp_redirect()`) throw until this is dropped.
pub(crate) struct Interception {
    id: u64,
    redirects: bool,
}

impl Interception {
    /// Starts intercepting. Fails (nothing changed) when the filters could not be added; the caller must then not run
    /// the code it meant to guard.
    pub(crate) fn begin(redirects: bool) -> Result<Self, NativeError> {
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
                redirects,
                seen: None,
                response: 0,
            })
        });
        Ok(Interception { id, redirects })
    }

    /// What interrupted the code run under this interception, if a die or redirect did.
    pub(crate) fn take(&self) -> Option<Interrupted> {
        SLOTS.with(|s| {
            s.borrow_mut()
                .iter_mut()
                .find(|slot| slot.id == self.id)
                .and_then(|slot| slot.seen.take())
        })
    }

    /// The die that interrupted the code run under this interception, if one did: its raw message (a `WP_Error`'s
    /// message, markup kept) and the response it gave, as `_wp_admin_die_as_error()` reads it (`$title` when it is
    /// an integer, else `$args['response']`; 0 for none).
    pub(crate) fn take_die(&self) -> Option<(String, i64)> {
        SLOTS.with(|s| {
            let mut s = s.borrow_mut();
            let slot = s.iter_mut().find(|slot| slot.id == self.id)?;
            match slot.seen.take()? {
                Interrupted::Died { message, .. } => Some((message, slot.response)),
                other => {
                    slot.seen = Some(other);
                    None
                }
            }
        })
    }

    /// [`Interception::take`], with the response a die gave as [`Interception::take_die`] reads it (0 for anything
    /// that is not a die).
    pub(crate) fn take_with_response(&self) -> Option<(Interrupted, i64)> {
        SLOTS.with(|s| {
            let mut s = s.borrow_mut();
            let slot = s.iter_mut().find(|slot| slot.id == self.id)?;
            let seen = slot.seen.take()?;
            let response = match seen {
                Interrupted::Died { .. } => slot.response,
                _ => 0,
            };
            Some((seen, response))
        })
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

/// Records `interrupted` (and, for a die, the `response` it gave) into the innermost slot (`redirect`: only one that
/// intercepts redirects), unless it already holds one. False when no slot takes it.
fn record(interrupted: Interrupted, response: i64, redirect: bool) -> bool {
    SLOTS.with(|s| match s.borrow_mut().last_mut() {
        Some(slot) if !redirect || slot.redirects => {
            if slot.seen.is_none() {
                slot.seen = Some(interrupted);
                slot.response = response;
            }
            true
        }
        _ => false,
    })
}

/// `_wp_admin_die_handler( $handler )`: [`THROW_DIE`] while an interception is on, else the handler unchanged.
pub(crate) fn die_handler_filter(args: &[Value]) -> Result<Value, NativeError> {
    let on = SLOTS.with(|s| !s.borrow().is_empty());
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
    record(
        Interrupted::Died {
            message: raw_text.clone(),
            status: die_status(&message, &die_args),
        },
        reference_response(&title, &die_args),
        false,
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

/// `_wp_admin_redirect_filter( $location, $status )`: while an interception that takes redirects is innermost,
/// records the location and status and throws; while `admin_init` is guarded, remembers the location; otherwise (or
/// for an empty location, which `wp_redirect()` refuses anyway) the location is returned unchanged.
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
    let taken = record(
        Interrupted::Redirect {
            location: location_text(php_bytes(&location)),
            status,
        },
        0,
        true,
    );
    if !taken {
        return crate::admin_init_guard::remember_redirect(args);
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
                redirects: true,
                seen: None,
                response: 0,
            })
        });
        REDIRECT_USERS.with(|u| u.set(1));
    }
    SLOTS.with(|s| s.borrow().is_empty()) && REDIRECT_USERS.with(Cell::get) == 0
}
