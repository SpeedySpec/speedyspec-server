//! A list's bulk action in its classic screen (`wp_admin_bulk_in_screen()`): the screen entered as its GET, then
//! `handle_bulk_actions-{screen}` applied with each callback isolated. While a callback runs, `REQUEST_URI` is the
//! classic screen's and `wp_die()` and `wp_redirect()` throw: one that fails passes the value on unchanged, what it
//! prints is discarded, and the first location one redirects to is kept. A `current_screen` callback that fails is
//! logged and the hook still runs, as in the reference. Everything is put back when the screen's scope drops.
//!
//! `BulkActions::in_screen` is the bracket itself: the caller's closure runs the core action in the screen and applies
//! the filter only through `BulkHandlers::apply` (a `WP_Error` the filter answers is its error); `BulkActions::run` is
//! that bracket applying the filter once.
//!
//! Patterns: Adapter ([`PhpBulkActions`] behind the `BulkActions` port, over the `ClassicEnvironment` port and the
//! `wp_redirect` guard of [`crate::classic::die`]); Decorator (each callback run inside the guard, as the reference's
//! `$around`); Template Method (`PhpBulkActions::in_screen_with`, the screen bracket both methods share).

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::rc::Rc;

use speedyspec_admin_contracts::{
    AdminError, BulkActions, BulkHandlers, BulkOutcome, BulkRun, ClassicEnvironment, Interrupted,
    ScreenEntry,
};
use speedyspec_hooks::{Key, Value};
use speedyspec_operation_contracts::Value as Neutral;

use crate::classic::capture::{IsolatedFilter, apply_isolated, buffered, method};
use crate::classic::die::is_wp_error;
use crate::classic::snapshot::set_server;
use crate::classic::{screen_globals, screen_request_uri};
use crate::convert::{from_php, to_php};
use crate::wp::{php_int, text_of};

/// `wp_admin_bulk_in_screen()` over the classic screen environment.
#[derive(Clone)]
pub struct PhpBulkActions {
    classic: Rc<dyn ClassicEnvironment>,
}

impl PhpBulkActions {
    /// Bulk actions entering their screens through `classic`.
    pub fn new(classic: Rc<dyn ClassicEnvironment>) -> Self {
        PhpBulkActions { classic }
    }
}

/// `$_SERVER['REQUEST_URI']` as it was; put back when dropped (`unset()` when it was not set).
struct RequestUri(Option<Value>);

impl RequestUri {
    fn set(uri: &str) -> Self {
        let kept = speedyspec_php::global("_SERVER").and_then(|server| match server {
            Value::Array(items) => {
                crate::php_array::get(&items, &speedyspec_hooks::Key::Str("REQUEST_URI".into()))
                    .cloned()
            }
            _ => None,
        });
        set_server(&[("REQUEST_URI", Some(Value::Str(uri.to_owned())))]);
        RequestUri(kept)
    }
}

impl Drop for RequestUri {
    fn drop(&mut self) {
        if crate::exit_answer::exiting() {
            return;
        }
        set_server(&[("REQUEST_URI", self.0.take())]);
    }
}

/// The bulk handlers of a screen entered by [`PhpBulkActions::in_screen_with`]: its filter, the classic request URI
/// they run under, and the first location one of them redirected to.
struct ScreenHandlers {
    hook: String,
    request_uri: String,
    redirect: RefCell<Option<String>>,
}

impl ScreenHandlers {
    /// The filter applied with each callback isolated, as the reference's `$around`: `REQUEST_URI` is the classic
    /// screen's and the `wp_redirect` guard is armed while it runs; one that fails passes the value on unchanged.
    fn filter(&self, args: &[Value]) -> IsolatedFilter {
        apply_isolated(&self.hook, args, &mut |callback, passed, label| {
            let _uri = RequestUri::set(&self.request_uri);
            let mut answer = None;
            // `buffered` arms the `wp_redirect` guard and the die handlers only while the callback runs.
            let ran = buffered(label, || {
                let result = speedyspec_php::call_catching(callback, passed);
                if let Ok(value) = &result {
                    answer = Some(value.clone());
                }
                result
            });
            match ran {
                Ok(_) => answer,
                Err(Interrupted::Redirect { location, .. }) => {
                    self.redirect.borrow_mut().get_or_insert(location);
                    None
                }
                Err(_) => None,
            }
        })
    }
}

impl BulkHandlers for ScreenHandlers {
    fn apply(&self, args: &[Neutral]) -> Result<Neutral, AdminError> {
        let args: Vec<Value> = args.iter().map(to_php).collect();
        let filtered = self.filter(&args);
        if filtered.ending {
            return Ok(Neutral::Null);
        }
        match wp_error(&filtered.value) {
            Some(error) => Err(error),
            None => Ok(from_php(&filtered.value)),
        }
    }
}

/// A `WP_Error` as the handler error it answers: its code, its message and its data's `status`, else 400, as
/// `_wp_admin_rest_text_error()` gives it (the terms controller answers it so; posts, media, comments and links cast the
/// filter's value with `(string)`, which throws, so they never read the status).
fn wp_error(value: &Value) -> Option<AdminError> {
    if !is_wp_error(value) {
        return None;
    }
    let text = |name: &str| {
        method(value, name, &[])
            .map(|v| text_of(&v))
            .unwrap_or_default()
    };
    let status = match method(value, "get_error_data", &[]).map(|v| v.read().into_owned()) {
        Ok(Value::Array(items)) => crate::php_array::get(&items, &Key::Str("status".into()))
            .map(php_int)
            .and_then(|status| u16::try_from(status).ok())
            .filter(|status| (100..600).contains(status)),
        _ => None,
    };
    Some(AdminError::Handler {
        code: text("get_error_code"),
        message: text("get_error_message"),
        status: status.unwrap_or(400),
    })
}

impl PhpBulkActions {
    /// `wp_admin_bulk_in_screen()`'s bracket: enters the classic screen with `query`, runs `body` with the screen's
    /// handlers of `hook`, restores the screen. `body`'s value, and the first location a handler redirected to.
    fn in_screen_with<R>(
        &self,
        screen_id: &str,
        query: &[(String, String)],
        hook: String,
        body: impl FnOnce(&ScreenHandlers) -> R,
    ) -> Result<(R, Option<String>), AdminError> {
        let entry = ScreenEntry {
            screen_id: screen_id.to_owned(),
            query: query.iter().cloned().collect(),
            pagenow: None,
            hook_suffix: None,
            plugin_page: None,
            title: None,
            parent_file: None,
            submenu_file: None,
            typenow: None,
            page_hook: None,
        };
        let scope = self.classic.enter(&entry, None)?;
        // As `_wp_admin_capture_value()` sets it in the reference: a `current_screen` callback that fails is logged
        // (`set_screen` logs it, with `WP_DEBUG`) and its output discarded, and the hook still runs. Only a missing
        // screen area, or an `exit` that is ending the script, stops the action.
        match scope.set_screen() {
            Ok(()) => {}
            Err(unavailable @ AdminError::Unavailable { .. }) => return Err(unavailable),
            Err(failed) if scope.exited() => return Err(failed),
            Err(_) => {}
        }
        // As the classic screen's request: handlers that build their location on it land on the list.
        let handlers = ScreenHandlers {
            hook,
            request_uri: screen_request_uri(
                screen_id,
                &screen_globals(screen_id).0,
                query.iter().map(|(k, v)| (k, v)),
            ),
            redirect: RefCell::new(None),
        };
        let value = body(&handlers);
        drop(scope);
        Ok((value, handlers.redirect.into_inner()))
    }
}

impl BulkActions for PhpBulkActions {
    fn run(
        &self,
        screen_id: &str,
        query: &BTreeMap<String, String>,
        args: &[Neutral],
    ) -> Result<BulkOutcome, AdminError> {
        let query: Vec<(String, String)> =
            query.iter().map(|(k, v)| (k.clone(), v.clone())).collect();
        let hook = format!("handle_bulk_actions-{screen_id}");
        let args: Vec<Value> = args.iter().map(to_php).collect();
        let (result, redirect) = self.in_screen_with(screen_id, &query, hook, |handlers| {
            let filtered = handlers.filter(&args);
            if filtered.ending {
                Neutral::Null
            } else {
                from_php(&filtered.value)
            }
        })?;
        Ok(BulkOutcome { result, redirect })
    }

    fn in_screen(
        &self,
        screen_id: &str,
        query: &[(String, String)],
        hook_name: Option<&str>,
        run: &mut dyn FnMut(&dyn BulkHandlers) -> Result<Neutral, AdminError>,
    ) -> Result<BulkRun, AdminError> {
        let hook =
            hook_name.map_or_else(|| format!("handle_bulk_actions-{screen_id}"), str::to_owned);
        let (result, redirect) =
            self.in_screen_with(screen_id, query, hook, |handlers| run(handlers))?;
        Ok(BulkRun { result, redirect })
    }
}
