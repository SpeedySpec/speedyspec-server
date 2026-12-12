//! `plugin_basename()`, `wp_register_plugin_realpath()`, `plugin_dir_path()` and the three `register_*_hook()`
//! functions (wp-includes/plugin.php, RC2 L790-L970), native over `speedyspec-wp-plugins`'s [`PluginPaths`], and the
//! natives behind `$wp_plugin_paths` (`SpeedySpec\WpPlugins\PathsGlobal`).
//!
//! **Who owns `$wp_plugin_paths`.** The map lives in Rust ([`PATHS`], one per request) and PHP sees it through the
//! `PathsGlobal` object, so a plugin's read or write is what `plugin_basename()` sees. WordPress's `wp-settings.php`
//! (and WordPress's tests) assign a plain array to the global: the next native call takes that array in as the map
//! and puts the object back. The plugin and mu-plugin directories are the `WP_PLUGIN_DIR` and `WPMU_PLUGIN_DIR`
//! constants, read on every call as WordPress reads them (a site may define its own); a [`PluginPaths`] is built for
//! each call from them and the saved map, and its map is saved back.

use std::cell::RefCell;
use std::path::PathBuf;

use speedyspec_php::native::NativeError;
use speedyspec_php_ext::{Key, Value};
use speedyspec_wp_hooks_contracts::HookName;
use speedyspec_wp_hooks_php::php_callback;
use speedyspec_wp_plugins::{PluginPaths, dir_path};

use crate::codec::{
    arg, assign, hook_error, identical, key_string, lookup, options_error, php, php_string,
    string_key, to_array, type_given, value_key,
};
use crate::shared;

/// The class that stands in for `$wp_plugin_paths`.
pub(crate) const PATHS_GLOBAL_CLASS: &str = "SpeedySpec\\WpPlugins\\PathsGlobal";

/// The function that installs it.
pub(crate) const INSTALL_PATHS_GLOBAL: &str = "SpeedySpec\\WpPlugins\\install_paths_global";

thread_local! {
    /// `$wp_plugin_paths`: normalized plugin directory to its real path, in PHP's order.
    static PATHS: RefCell<Vec<(String, String)>> = const { RefCell::new(Vec::new()) };
    /// `wp_register_plugin_realpath()`'s static copies of the two directories, set by its first call in a request.
    static REALPATH_DIRS: RefCell<Option<(PathBuf, PathBuf)>> = const { RefCell::new(None) };
}

/// Forgets the map and the directories: a request starts with an empty `$wp_plugin_paths`.
pub(crate) fn reset() {
    PATHS.with(|p| p.borrow_mut().clear());
    REALPATH_DIRS.with(|d| *d.borrow_mut() = None);
}

fn saved() -> Vec<(String, String)> {
    PATHS.with(|p| p.borrow().clone())
}

fn save(entries: Vec<(String, String)>) {
    PATHS.with(|p| *p.borrow_mut() = entries);
}

/// A path argument as a string (lossy when it is not UTF-8).
fn text(value: &Value) -> Result<String, NativeError> {
    Ok(String::from_utf8_lossy(&php_string(value)?).into_owned())
}

/// What `$GLOBALS['wp_plugin_paths']` holds now.
enum Global {
    /// The `PathsGlobal` object: the map is [`PATHS`].
    Native,
    /// A plain array, as `wp-settings.php` or a test assigned it.
    Array(Vec<(Key, Value)>),
    /// Unset or `null`.
    Missing,
    /// Anything else.
    Other(Value),
}

fn global() -> Result<Global, NativeError> {
    Ok(
        match speedyspec_php::global("wp_plugin_paths").map(|v| v.read().into_owned()) {
            None | Some(Value::Null) => Global::Missing,
            Some(Value::Array(entries)) => Global::Array(entries),
            Some(object @ Value::Opaque(_)) => {
                let ours = php(
                    "is_a",
                    &[object.clone(), Value::Str(PATHS_GLOBAL_CLASS.into())],
                )?;
                if matches!(ours, Value::Bool(true)) {
                    Global::Native
                } else {
                    Global::Other(object)
                }
            }
            Some(other) => Global::Other(other),
        },
    )
}

/// Takes `entries` in as the map and puts the `PathsGlobal` object back in the global.
fn adopt(entries: Vec<(Key, Value)>) -> Result<(), NativeError> {
    let mut map = Vec::with_capacity(entries.len());
    for (key, value) in entries {
        map.push((key_string(&key), text(&value.read())?));
    }
    save(map);
    php(INSTALL_PATHS_GLOBAL, &[])?;
    Ok(())
}

/// The two directory constants, as WordPress reads them (an undefined one throws PHP's own `Error`).
fn directories() -> Result<(PathBuf, PathBuf), NativeError> {
    let constant = |name: &str| -> Result<PathBuf, NativeError> {
        Ok(PathBuf::from(text(&php(
            "constant",
            &[Value::Str(name.into())],
        )?)?))
    };
    Ok((constant("WP_PLUGIN_DIR")?, constant("WPMU_PLUGIN_DIR")?))
}

/// A [`PluginPaths`] over `dirs` holding the saved map.
fn paths_over((plugin_dir, mu_plugin_dir): (PathBuf, PathBuf)) -> PluginPaths {
    let mut paths = PluginPaths::new(plugin_dir, mu_plugin_dir);
    for (dir, real) in saved() {
        paths.set(&dir, &real);
    }
    paths
}

/// `plugin_basename( $file )`, for the natives that call it.
pub(crate) fn basename_of(file: &Value) -> Result<String, NativeError> {
    let file = text(file)?;
    // arsort( $wp_plugin_paths ): the global must be an array.
    match global()? {
        Global::Native => {}
        Global::Array(entries) => adopt(entries)?,
        Global::Missing => {
            return Err(NativeError::throw(
                "TypeError",
                "arsort(): Argument #1 ($array) must be of type array, null given",
            ));
        }
        Global::Other(value) => {
            return Err(NativeError::throw(
                "TypeError",
                format!(
                    "arsort(): Argument #1 ($array) must be of type array, {} given",
                    type_given(&value)
                ),
            ));
        }
    }
    // The sort is WordPress's, in place, before the constants are read.
    let mut sorted = saved();
    sorted.sort_by(|a, b| b.1.cmp(&a.1));
    save(sorted);
    let mut paths = paths_over(directories()?);
    let basename = paths.basename(&file);
    save(paths.entries());
    Ok(basename)
}

/// `plugin_basename( $file )`.
pub(crate) fn plugin_basename(args: &[Value]) -> Result<Value, NativeError> {
    Ok(Value::Str(basename_of(&arg(args, 0))?))
}

/// PHP's `realpath()`: the canonical absolute path, `None` when it fails (`''` is the working directory).
fn realpath(file: &str) -> Option<String> {
    let path = if file.is_empty() {
        std::env::current_dir().ok()?
    } else {
        PathBuf::from(file)
    };
    std::fs::canonicalize(path)
        .ok()
        .map(|p| p.to_string_lossy().into_owned())
}

/// `wp_register_plugin_realpath( $file )`.
pub(crate) fn wp_register_plugin_realpath(args: &[Value]) -> Result<Value, NativeError> {
    let file = text(&arg(args, 0))?;
    let dirs = match REALPATH_DIRS.with(|d| d.borrow().clone()) {
        Some(dirs) => dirs,
        None => {
            let dirs = directories()?;
            REALPATH_DIRS.with(|d| *d.borrow_mut() = Some(dirs.clone()));
            dirs
        }
    };
    // $wp_plugin_paths[ $plugin_path ] = …: an array or the native map; unset, null or false becomes an array.
    match global()? {
        Global::Native => {}
        Global::Array(entries) => adopt(entries)?,
        Global::Missing | Global::Other(Value::Bool(false)) => adopt(Vec::new())?,
        Global::Other(object @ Value::Opaque(_)) => {
            // Another ArrayAccess object a plugin put there: written through its own offsetSet().
            let mut paths = PluginPaths::new(dirs.0, dirs.1);
            let registered = paths.register_realpath(&file, realpath(&file).as_deref());
            for (dir, real) in paths.entries() {
                let set = Value::Array(vec![
                    (Key::Int(0), object.clone()),
                    (Key::Int(1), Value::Str("offsetSet".into())),
                ]);
                speedyspec_php::call_catching(&set, &[Value::Str(dir), Value::Str(real)])
                    .map_err(crate::codec::rethrow)?;
            }
            return Ok(Value::Bool(registered));
        }
        Global::Other(_) => {
            return Err(NativeError::throw(
                "Error",
                "Cannot use a scalar value as an array",
            ));
        }
    }
    let mut paths = paths_over(dirs);
    let registered = paths.register_realpath(&file, realpath(&file).as_deref());
    save(paths.entries());
    Ok(Value::Bool(registered))
}

/// `plugin_dir_path( $file )`: `trailingslashit( dirname( $file ) )`.
pub(crate) fn plugin_dir_path(args: &[Value]) -> Result<Value, NativeError> {
    let file = arg(args, 0);
    if let Value::Array(_) = file {
        return Err(NativeError::throw(
            "TypeError",
            "dirname(): Argument #1 ($path) must be of type string, array given",
        ));
    }
    Ok(Value::Str(dir_path(&text(&file)?)))
}

/// `add_action( $prefix . plugin_basename( $file ), $callback )`, through the Hook API.
fn hook_plugin(prefix: &str, args: &[Value]) -> Result<Value, NativeError> {
    let file = basename_of(&arg(args, 0))?;
    let callback = arg(args, 1);
    shared()?
        .hooks
        .add_filter(
            &HookName::from(format!("{prefix}{file}").as_str()),
            php_callback(callback),
            &Value::Int(10),
            1,
        )
        .map_err(hook_error)?;
    Ok(Value::Null)
}

/// `register_activation_hook( $file, $callback )`.
pub(crate) fn register_activation_hook(args: &[Value]) -> Result<Value, NativeError> {
    hook_plugin("activate_", args)
}

/// `register_deactivation_hook( $file, $callback )`.
pub(crate) fn register_deactivation_hook(args: &[Value]) -> Result<Value, NativeError> {
    hook_plugin("deactivate_", args)
}

/// `_doing_it_wrong( $function, __( $message ), $version )`, when those functions are declared.
fn doing_it_wrong(function: &str, message: &str, version: &str) -> Result<(), NativeError> {
    let exists = |name: &str| {
        matches!(
            php("function_exists", &[Value::Str(name.into())]),
            Ok(Value::Bool(true))
        )
    };
    if !exists("_doing_it_wrong") {
        return Ok(());
    }
    let message = if exists("__") {
        php("__", &[Value::Str(message.into())])?
    } else {
        Value::Str(message.into())
    };
    php(
        "_doing_it_wrong",
        &[
            Value::Str(function.into()),
            message,
            Value::Str(version.into()),
        ],
    )?;
    Ok(())
}

/// `register_uninstall_hook( $file, $callback )`, as RC2 has it: an object's method is refused with
/// `_doing_it_wrong()`; anything else (a closure too) is stored under the plugin's basename in `uninstall_plugins`,
/// which is written only when the stored callback is not identical.
pub(crate) fn register_uninstall_hook(args: &[Value]) -> Result<Value, NativeError> {
    let callback = arg(args, 1);
    if let Value::Array(entries) = &callback
        && matches!(
            lookup(entries, &Key::Int(0)).map(|v| v.read().into_owned()),
            Some(Value::Opaque(_))
        )
    {
        doing_it_wrong(
            "register_uninstall_hook",
            "Only a static class method or function can be used in an uninstall hook.",
            "3.1.0",
        )?;
        return Ok(Value::Null);
    }
    let shared = shared()?;
    let stored = shared
        .options
        .get_option("uninstall_plugins", None)
        .map_err(options_error)?
        .read()
        .into_owned();
    let mut uninstallable = to_array(stored);
    let key = string_key(basename_of(&arg(args, 0))?.as_bytes());
    let unchanged = lookup(&uninstallable, &key)
        .map(|v| v.read().into_owned())
        .is_some_and(|v| !matches!(v, Value::Null) && identical(&v, &callback));
    if !unchanged {
        assign(&mut uninstallable, key, callback);
        shared
            .options
            .update_option(
                "uninstall_plugins",
                Value::Array(uninstallable),
                Value::Null,
            )
            .map_err(options_error)?;
    }
    Ok(Value::Null)
}

// ----- the natives behind PathsGlobal

/// A key of `$wp_plugin_paths` as the map stores it; `None` for `$wp_plugin_paths[] = …`.
fn offset(args: &[Value]) -> Option<String> {
    match arg(args, 0) {
        Value::Null => None,
        other => Some(key_string(&value_key(&other))),
    }
}

pub(crate) fn paths_has(args: &[Value]) -> Result<Value, NativeError> {
    let key = offset(args).unwrap_or_default();
    Ok(Value::Bool(saved().iter().any(|(k, _)| *k == key)))
}

pub(crate) fn paths_get(args: &[Value]) -> Result<Value, NativeError> {
    let key = offset(args).unwrap_or_default();
    Ok(saved()
        .into_iter()
        .find(|(k, _)| *k == key)
        .map(|(_, v)| Value::Str(v))
        .unwrap_or(Value::Null))
}

pub(crate) fn paths_set(args: &[Value]) -> Result<Value, NativeError> {
    let value = text(&arg(args, 1))?;
    let mut map = saved();
    let key = match offset(args) {
        Some(key) => key,
        None => {
            let next = map
                .iter()
                .filter_map(|(k, _)| match string_key(k.as_bytes()) {
                    Key::Int(i) => Some(i + 1),
                    Key::Str(_) => None,
                })
                .max()
                .unwrap_or(0)
                .max(0);
            next.to_string()
        }
    };
    match map.iter_mut().find(|(k, _)| *k == key) {
        Some(entry) => entry.1 = value,
        None => map.push((key, value)),
    }
    save(map);
    Ok(Value::Null)
}

pub(crate) fn paths_unset(args: &[Value]) -> Result<Value, NativeError> {
    let key = offset(args).unwrap_or_default();
    let mut map = saved();
    map.retain(|(k, _)| *k != key);
    save(map);
    Ok(Value::Null)
}

pub(crate) fn paths_all(_args: &[Value]) -> Result<Value, NativeError> {
    Ok(Value::Array(
        saved()
            .into_iter()
            .map(|(k, v)| (string_key(k.as_bytes()), Value::Str(v)))
            .collect(),
    ))
}
