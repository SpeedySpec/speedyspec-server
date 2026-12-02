//! `wp_die()` and `wp_redirect()` as exceptions while the detached admin runs a classic screen's callbacks
//! (`_wp_admin_throw_on_die()` and the `wp_redirect` guard of `wp_admin_bulk_in_screen()`), so that a callback that
//! dies or redirects (and would then exit) fails alone instead of ending the request.
//!
//! Each [`Interception`] in place has a slot, innermost last; the die handler and the redirect filter record the
//! first interruption into the innermost slot and throw a `RuntimeException`. The filters are added when the first
//! interception starts and removed when the last one ends, so nesting needs no closures: the inner one is the one
//! that records while both are in place, and ending it leaves the outer one in place.
//!
//! Patterns: Strategy (the native die handler WordPress's `wp_die_*_handler` filters select); Memento-like guard (the
//! filters are put back when the last [`Interception`] drops).

use std::cell::RefCell;

use speedyspec_admin_contracts::Interrupted;
use speedyspec_hooks::{Key, Value};
use speedyspec_php::native::NativeError;

use crate::php_array::get;
use crate::wp::{call, is_string, php_bytes, php_int, text_of, truthy};

/// The filter callback on each `wp_die_*_handler` filter: the handler is [`THROW_DIE`] while an interception is on.
pub(crate) const DIE_HANDLER_FILTER: &str = "_wp_admin_die_handler";
/// The die handler that records the message and throws.
pub(crate) const THROW_DIE: &str = "_wp_admin_throw_die";
/// The `wp_redirect` filter that records the location and status and throws.
pub(crate) const THROW_REDIRECT: &str = "_wp_admin_throw_redirect";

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
    /// Whether `wp_redirect()` throws while this one is innermost.
    redirects: bool,
    /// The first interruption seen while this one was innermost.
    seen: Option<Interrupted>,
}

thread_local! {
    static SLOTS: RefCell<Vec<Slot>> = const { RefCell::new(Vec::new()) };
}

/// Forgets every interception (the request ended; its hooks went with it).
pub(crate) fn request_end() {
    SLOTS.with(|s| s.borrow_mut().clear());
}

fn filter_args(hook: &str, callback: &str) -> [Value; 3] {
    [
        Value::Str(hook.to_owned()),
        Value::Str(callback.to_owned()),
        Value::Int(PHP_INT_MAX),
    ]
}

/// `wp_die()` (and, with `redirects`, `wp_redirect()`) throw until this is dropped.
pub(crate) struct Interception {
    index: usize,
}

impl Interception {
    /// Starts intercepting. Fails (nothing changed) when the filters could not be added.
    pub(crate) fn begin(redirects: bool) -> Result<Self, NativeError> {
        let (first, first_redirect) = SLOTS.with(|s| {
            let s = s.borrow();
            (
                s.is_empty(),
                redirects && !s.iter().any(|slot| slot.redirects),
            )
        });
        if first {
            for hook in DIE_FILTERS {
                call("add_filter", &filter_args(hook, DIE_HANDLER_FILTER))?;
            }
        }
        if first_redirect {
            let mut args = filter_args("wp_redirect", THROW_REDIRECT).to_vec();
            args.push(Value::Int(2));
            if let Err(err) = call("add_filter", &args) {
                if first {
                    remove_die_filters();
                }
                return Err(err);
            }
        }
        let index = SLOTS.with(|s| {
            let mut s = s.borrow_mut();
            s.push(Slot {
                redirects,
                seen: None,
            });
            s.len() - 1
        });
        Ok(Interception { index })
    }

    /// What interrupted the code run under this interception, if a die or redirect did.
    pub(crate) fn take(&self) -> Option<Interrupted> {
        SLOTS.with(|s| {
            s.borrow_mut()
                .get_mut(self.index)
                .and_then(|slot| slot.seen.take())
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
        let (redirects, last, last_redirect) = SLOTS.with(|s| {
            let mut s = s.borrow_mut();
            // Inner ones end first; one left behind by a panic ends with this one.
            let from = self.index.min(s.len());
            let ours = s.drain(from..).collect::<Vec<_>>();
            let redirects = ours.iter().any(|slot| slot.redirects);
            (
                redirects,
                s.is_empty(),
                !s.iter().any(|slot| slot.redirects),
            )
        });
        if redirects && last_redirect {
            let _ = call("remove_filter", &filter_args("wp_redirect", THROW_REDIRECT));
        }
        if last {
            remove_die_filters();
        }
    }
}

/// Records `interrupted` into the innermost slot (`redirect`: only one that intercepts redirects), unless it already
/// holds one. False when no slot takes it.
fn record(interrupted: Interrupted, redirect: bool) -> bool {
    SLOTS.with(|s| match s.borrow_mut().last_mut() {
        Some(slot) if !redirect || slot.redirects => {
            if slot.seen.is_none() {
                slot.seen = Some(interrupted);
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
    call(
        "call_user_func",
        &[Value::Array(vec![
            (Key::Int(0), object.clone()),
            (Key::Int(1), Value::Str(name.to_owned())),
        ])],
    )
}

fn is_wp_error(value: &Value) -> bool {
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

/// `_wp_admin_throw_die( $message, $title, $args )`: records the raw message (a `WP_Error`'s message, its markup
/// kept) and the status, then throws a `RuntimeException` whose message is the die message as text.
pub(crate) fn throw_die(args: &[Value]) -> Result<Value, NativeError> {
    let message = args.first().cloned().unwrap_or(Value::Null);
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

/// `_wp_admin_throw_redirect( $location, $status )`: while an interception that takes redirects is innermost,
/// records the location and status and throws; otherwise (or for an empty location, which `wp_redirect()` refuses
/// anyway) the location is returned unchanged.
pub(crate) fn throw_redirect(args: &[Value]) -> Result<Value, NativeError> {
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
        true,
    );
    if !taken {
        return Ok(location);
    }
    Err(NativeError::throw(
        "RuntimeException",
        "A plugin redirected while the admin rendered a classic screen.",
    ))
}
