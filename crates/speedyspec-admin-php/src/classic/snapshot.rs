//! What entering a classic screen changes, kept so that it can be put back (`_wp_admin_snapshot_globals()` and the
//! restore closure of `wp_admin_enter_screen()`): the screen globals, `$_GET`, `$_POST`, `$_REQUEST`, and the
//! request method, URI and `PHP_SELF` in `$_SERVER`.
//!
//! Pattern: Memento ([`Snapshot`] is taken before the screen is entered and restored when it is left).

use speedyspec_hooks::{Key, Value};
use speedyspec_php::ext_php_rs::ffi::zend_is_auto_global;
use speedyspec_php::ext_php_rs::types::ZendStr;

use crate::php_array::{items, remove, set};

/// The globals a screen sets (`wp_admin_enter_screen()`'s list, with `submenu_file` and `page_hook`, which the entry
/// may set).
pub(crate) const GLOBALS: [&str; 10] = [
    "title",
    "parent_file",
    "submenu_file",
    "current_screen",
    "typenow",
    "taxnow",
    "pagenow",
    "hook_suffix",
    "plugin_page",
    "page_hook",
];

/// The `$_SERVER` entries a screen sets.
pub(crate) const SERVER_KEYS: [&str; 3] = ["REQUEST_METHOD", "REQUEST_URI", "PHP_SELF"];

/// The request's own `$_SERVER` and `$_REQUEST`, created now if PHP has not created them yet (`auto_globals_jit`
/// creates them when a script first names them, which would then replace what is set here).
pub(crate) fn create_auto_globals() {
    // `$_GET` is set for every request (it is not created just in time): without it no request is open.
    if speedyspec_php::global("_GET").is_none() {
        return;
    }
    for name in ["_SERVER", "_REQUEST"] {
        let mut name = ZendStr::new(name, false);
        // SAFETY: a request is open on this thread (checked above), so the auto globals table and the symbol table
        // are live; `name` is bound to a local and outlives the call.
        unsafe {
            zend_is_auto_global(name.as_mut_ptr());
        }
    }
}

/// The globals and superglobals as they were before a screen was entered.
pub(crate) struct Snapshot {
    globals: Vec<(&'static str, Option<Value>)>,
    get: Option<Value>,
    post: Option<Value>,
    request: Option<Value>,
    server: Vec<(&'static str, Option<Value>)>,
}

impl Snapshot {
    /// Keeps everything a screen sets; changes nothing.
    pub(crate) fn take() -> Self {
        create_auto_globals();
        let server = items(speedyspec_php::global("_SERVER"));
        Snapshot {
            globals: GLOBALS
                .iter()
                .map(|name| (*name, speedyspec_php::global(name)))
                .collect(),
            get: speedyspec_php::global("_GET"),
            post: speedyspec_php::global("_POST"),
            request: speedyspec_php::global("_REQUEST"),
            server: SERVER_KEYS
                .iter()
                .map(|key| {
                    let found = server
                        .iter()
                        .find(|(k, _)| *k == Key::Str((*key).to_owned()))
                        .map(|(_, v)| v.clone());
                    (*key, found)
                })
                .collect(),
        }
    }

    /// Puts everything back. A global that was not set comes back as `null` (`isset()` false, as before).
    pub(crate) fn restore(&self) {
        // Writing a global only fails with no request open; the request then ends and takes them with it.
        for (name, value) in [
            ("_GET", &self.get),
            ("_POST", &self.post),
            ("_REQUEST", &self.request),
        ] {
            let _ = speedyspec_php::set_global(
                name,
                value.as_ref().unwrap_or(&Value::Array(Vec::new())),
            );
        }
        set_server(&self.server);
        for (name, value) in &self.globals {
            let _ = speedyspec_php::set_global(name, value.as_ref().unwrap_or(&Value::Null));
        }
    }
}

/// `$_SERVER[$key] = $value` for each entry (`unset()` for `None`), the other entries kept.
pub(crate) fn set_server(entries: &[(&str, Option<Value>)]) {
    let mut server = items(speedyspec_php::global("_SERVER"));
    for (key, value) in entries {
        let key = Key::Str((*key).to_owned());
        match value {
            Some(value) => set(&mut server, key, value.clone()),
            None => {
                remove(&mut server, &key);
            }
        }
    }
    let _ = speedyspec_php::set_global("_SERVER", &Value::Array(server));
}
