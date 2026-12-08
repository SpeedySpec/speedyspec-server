//! A list's bulk action in its classic screen (`wp_admin_bulk_in_screen()`): the screen entered as its GET, then
//! `handle_bulk_actions-{screen}` applied with each callback isolated. While a callback runs, `REQUEST_URI` is the
//! classic screen's and `wp_die()` and `wp_redirect()` throw: one that fails passes the value on unchanged, what it
//! prints is discarded, and the first location one redirects to is kept. A `current_screen` callback that fails is
//! logged and the hook still runs, as in the reference. Everything is put back when the screen's scope drops.
//!
//! Patterns: Adapter ([`PhpBulkActions`] behind the `BulkActions` port, over the `ClassicEnvironment` port and the
//! `wp_redirect` guard of [`crate::classic::die`]); Decorator (each callback run inside the guard, as the reference's
//! `$around`).

use std::collections::BTreeMap;
use std::rc::Rc;

use speedyspec_admin_contracts::{
    AdminError, BulkActions, BulkOutcome, ClassicEnvironment, Interrupted, ScreenEntry,
};
use speedyspec_hooks::Value;
use speedyspec_operation_contracts::Value as Neutral;

use crate::classic::capture::{apply_isolated, buffered};
use crate::classic::snapshot::set_server;
use crate::classic::{screen_globals, screen_request_uri};
use crate::convert::{from_php, to_php};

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

impl BulkActions for PhpBulkActions {
    fn run(
        &self,
        screen_id: &str,
        query: &BTreeMap<String, String>,
        args: &[Neutral],
    ) -> Result<BulkOutcome, AdminError> {
        let entry = ScreenEntry {
            screen_id: screen_id.to_owned(),
            query: query.clone(),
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
        let request_uri = screen_request_uri(screen_id, &screen_globals(screen_id).0, query);
        let hook = format!("handle_bulk_actions-{screen_id}");
        let args: Vec<Value> = args.iter().map(to_php).collect();
        let mut redirect: Option<String> = None;
        let filtered = apply_isolated(&hook, &args, &mut |callback, passed, label| {
            let _uri = RequestUri::set(&request_uri);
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
                    redirect.get_or_insert(location);
                    None
                }
                Err(_) => None,
            }
        });
        let result = if filtered.ending {
            Neutral::Null
        } else {
            from_php(&filtered.value)
        };
        drop(scope);
        Ok(BulkOutcome { result, redirect })
    }
}
