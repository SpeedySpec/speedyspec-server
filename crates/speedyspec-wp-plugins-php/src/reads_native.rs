//! The admin's plugin reads (wp-admin/includes/plugin.php and file.php, WordPress 7.2-RC2), native over
//! `speedyspec-wp-plugins`' [`Catalog`] and [`State`]: `get_plugin_data()`, `_get_plugin_data_markup_translate()`,
//! `get_plugin_files()`, `get_plugins()`, `get_mu_plugins()`, `_sort_uname_callback()`, `get_dropins()`,
//! `_get_dropins()`, `is_plugin_active()`, `is_plugin_inactive()`, `is_plugin_active_for_network()`,
//! `is_network_only_plugin()`, `validate_plugin()`, `validate_plugin_requirements()`, `is_plugin_paused()`,
//! `wp_get_plugin_error()`, `wp_clean_plugins_cache()` and `wp_get_plugin_file_editable_extensions()`.
//!
//! Each native runs inside [`pending::run`], so a throw an infallible port kept (see [`crate::adapters`]) is
//! rethrown once the domain returns. A domain failure is rethrown as PHP threw it ([`catalog_error`],
//! [`state_error`]); WordPress's own `WP_Error` answers are built by [`wp_error`].
//!
//! Patterns: Facade (one native per WordPress function over the domain), Adapter (PHP values to the domain's).

use std::ffi::OsStr;
use std::os::unix::ffi::OsStrExt;
use std::path::PathBuf;

use speedyspec_php::ext_php_rs::convert::IntoZval;
use speedyspec_php::ext_php_rs::types::{ZendObject, Zval};
use speedyspec_php::ext_php_rs::zend::ClassEntry;
use speedyspec_php::native::NativeError;
use speedyspec_php_ext::{Key, Value};
use speedyspec_php_serialize::{PhpValue, from_hook_value, to_hook_value};
use speedyspec_wp_kses_contracts::KsesError;
use speedyspec_wp_options_contracts::OptionsError;
use speedyspec_wp_plugins::{CatalogError, PluginHeaders, Requirements, StateError, strnatcasecmp};
use speedyspec_wp_plugins_contracts::{PHP_EXCEPTION_CODE, PluginCatalog, PluginError, PluginFile};
use speedyspec_wp_text_contracts::TextError;

use crate::adapters::pending;
use crate::codec::{arg, hook_error, php, php_string, truthy};
use crate::shared;

/// A string argument (lossily, when it is not UTF-8).
fn text(value: &Value) -> Result<String, NativeError> {
    Ok(String::from_utf8_lossy(&php_string(value)?).into_owned())
}

/// A boolean argument with its default when it was not passed.
fn flag(args: &[Value], i: usize, default: bool) -> bool {
    if args.len() > i {
        truthy(&arg(args, i))
    } else {
        default
    }
}

fn path(bytes: &[u8]) -> PathBuf {
    PathBuf::from(OsStr::from_bytes(bytes))
}

/// A payload that holds the thrown PHP value, rethrown; anything else means PHP is unwinding.
fn rethrow_payload(payload: &dyn std::any::Any) -> NativeError {
    match payload.downcast_ref::<Value>() {
        Some(thrown) => NativeError::Rethrow(thrown.clone()),
        None => NativeError::Silent,
    }
}

fn text_error(error: &TextError) -> NativeError {
    match &error.payload {
        Some(payload) => rethrow_payload(&**payload),
        None => NativeError::throw("Error", error.message.clone()),
    }
}

/// What PHP throws for a catalog failure.
pub(crate) fn catalog_error(error: CatalogError) -> NativeError {
    match error {
        CatalogError::Hook(hook) => hook_error(hook),
        CatalogError::Diagnostics(e) => text_error(&e),
        CatalogError::Kses(KsesError::Foreign { payload, .. }) => rethrow_payload(&*payload.0),
        CatalogError::Type(message) => NativeError::throw("TypeError", message),
        other => NativeError::throw("Error", other.to_string()),
    }
}

/// What PHP throws for a state failure.
pub(crate) fn state_error(error: StateError) -> NativeError {
    match error {
        StateError::Catalog(e) => catalog_error(e),
        StateError::Options(e) => match &*e {
            OptionsError::Hook(hook) => hook_error(hook.clone()),
            OptionsError::Php(thrown) => NativeError::Rethrow(thrown.clone()),
            other => NativeError::throw("Error", other.to_string()),
        },
        StateError::Hook(hook) => hook_error(hook),
        StateError::Type(message) => NativeError::throw("TypeError", message),
        StateError::ArgumentCount(message) => NativeError::throw("ArgumentCountError", message),
        // The adapter kept the original throwable, which [`pending::run`] rethrows first; this is the fallback.
        StateError::Port(e) => NativeError::throw(
            if e.code == PHP_EXCEPTION_CODE {
                "Exception"
            } else {
                "Error"
            },
            e.message,
        ),
        other => NativeError::throw("Error", other.to_string()),
    }
}

/// Hands a fresh zval to PHP as a handle, through a `$GLOBALS` slot no PHP code can name; the slot is removed.
fn handoff(zv: Zval) -> Result<Value, NativeError> {
    const HANDOFF: &str = "\0speedyspec_wp_plugins_handoff";
    let mut zv = std::mem::ManuallyDrop::new(zv);
    // SAFETY: a request is open (a native function is running), so the symbol table is live; the table takes over
    // the zval's reference.
    unsafe {
        let table =
            &raw mut (*speedyspec_php::ext_php_rs::ffi::ext_php_rs_executor_globals()).symbol_table;
        speedyspec_php::ext_php_rs::ffi::zend_hash_str_update(
            table,
            HANDOFF.as_ptr().cast(),
            HANDOFF.len(),
            std::ptr::from_mut::<Zval>(&mut zv).cast(),
        );
    }
    let value = speedyspec_php::global(HANDOFF);
    // SAFETY: as above; the slot's reference is released, the handle read above keeps its own.
    unsafe {
        let table =
            &raw mut (*speedyspec_php::ext_php_rs::ffi::ext_php_rs_executor_globals()).symbol_table;
        speedyspec_php::ext_php_rs::ffi::zend_hash_str_del(
            table,
            HANDOFF.as_ptr().cast(),
            HANDOFF.len(),
        );
    }
    value.ok_or_else(|| NativeError::throw("Error", "the object could not be handed to PHP"))
}

/// `new WP_Error( $code, $message[, $data] )`. Its constructor runs as PHP code, through the dispatcher's guarded
/// calls; `null` data is left out, so PHP's default `''` applies, as WordPress's own two-argument calls do.
pub(crate) fn wp_error(err: &PluginError) -> Result<Value, NativeError> {
    let data = (!matches!(err.data, PhpValue::Null)).then(|| to_hook_value(&err.data));
    new_wp_error(&err.code, &err.message, data)?.map_err(crate::codec::rethrow)
}

/// `new WP_Error( $code, $message[, $data] )` with `data` as PHP values (it may hold other objects), left out when
/// `None`. The outer `Err` is a failure to create the object; the inner one the constructor's throw.
pub(crate) fn new_wp_error(
    code: &str,
    message: &str,
    data: Option<Value>,
) -> Result<Result<Value, speedyspec_php::CallFailure>, NativeError> {
    let ce = ClassEntry::try_find("WP_Error")
        .ok_or_else(|| NativeError::throw("Error", "Class \"WP_Error\" not found"))?;
    let object = ZendObject::new(ce)
        .into_zval(false)
        .map_err(|e| NativeError::throw("Error", e.to_string()))?;
    let error = handoff(object)?;
    let constructor = Value::Array(vec![
        (Key::Int(0), error.clone()),
        (Key::Int(1), Value::Str("__construct".into())),
    ]);
    // RC2 passes data only where it has some (`plugin_missing_dependencies`); its two-argument calls leave `$data` at
    // its default `''`, which `WP_Error::add()` hands to `wp_error_added`.
    let mut args = vec![Value::Str(code.to_owned()), Value::Str(message.to_owned())];
    args.extend(data);
    Ok(speedyspec_php::call_catching(&constructor, &args).map(|_| error))
}

/// A file => header array list as PHP's array.
fn header_list(list: Vec<(String, PluginHeaders)>) -> Value {
    Value::Array(
        list.into_iter()
            .map(|(file, headers)| {
                (
                    crate::codec::string_key(file.as_bytes()),
                    to_hook_value(&headers.to_value()),
                )
            })
            .collect(),
    )
}

/// `get_plugin_data( $plugin_file, $markup = true, $translate = true )`.
pub(crate) fn get_plugin_data(args: &[Value]) -> Result<Value, NativeError> {
    pending::run(|| {
        let file = php_string(&arg(args, 0))?;
        let headers = shared()?
            .catalog
            .data(&path(&file), flag(args, 1, true), flag(args, 2, true))
            .map_err(catalog_error)?;
        Ok(to_hook_value(&headers.to_value()))
    })
}

/// `_get_plugin_data_markup_translate( $plugin_file, $plugin_data, $markup = true, $translate = true )`.
pub(crate) fn get_plugin_data_markup_translate(args: &[Value]) -> Result<Value, NativeError> {
    pending::run(|| {
        let file = text(&arg(args, 0))?;
        let fields = match from_hook_value(&arg(args, 1)) {
            Ok(PhpValue::Array(fields)) => fields,
            Ok(_) => Vec::new(),
            Err(_) => {
                return Err(NativeError::throw(
                    "Error",
                    "the plugin data holds a value Rust can't read",
                ));
            }
        };
        let headers = shared()?
            .catalog
            .markup_translate(
                &file,
                PluginHeaders { fields },
                flag(args, 2, true),
                flag(args, 3, true),
            )
            .map_err(catalog_error)?;
        Ok(to_hook_value(&headers.to_value()))
    })
}

/// `get_plugin_files( $plugin )`.
pub(crate) fn get_plugin_files(args: &[Value]) -> Result<Value, NativeError> {
    pending::run(|| {
        let plugin = PluginFile::from_validated(text(&arg(args, 0))?);
        let files = shared()?.catalog.files(&plugin).map_err(catalog_error)?;
        Ok(Value::Array(
            files
                .into_iter()
                .enumerate()
                .map(|(i, f)| (Key::Int(i as i64), Value::Str(f)))
                .collect(),
        ))
    })
}

/// `get_plugins( $plugin_folder = '' )`.
pub(crate) fn get_plugins(args: &[Value]) -> Result<Value, NativeError> {
    pending::run(|| {
        let folder = text(&arg(args, 0))?;
        shared()?
            .catalog
            .get_plugins(&folder)
            .map_err(catalog_error)
    })
}

/// `get_mu_plugins()`.
pub(crate) fn get_mu_plugins(_args: &[Value]) -> Result<Value, NativeError> {
    pending::run(|| {
        let list = shared()?.catalog.get_mu_plugins().map_err(catalog_error)?;
        Ok(header_list(list))
    })
}

/// `_sort_uname_callback( $a, $b )`: `strnatcasecmp( $a['Name'], $b['Name'] )`. A missing name, or an argument
/// that is not an array, compares as `''` (PHP warns, and reads `null`).
pub(crate) fn sort_uname_callback(args: &[Value]) -> Result<Value, NativeError> {
    let name = |value: Value| -> Result<Vec<u8>, NativeError> {
        match value {
            Value::Array(entries) => {
                match entries.iter().find(|(k, _)| *k == Key::Str("Name".into())) {
                    Some((_, v)) => php_string(&v.read()),
                    None => Ok(Vec::new()),
                }
            }
            _ => Ok(Vec::new()),
        }
    };
    let a = name(arg(args, 0))?;
    let b = name(arg(args, 1))?;
    Ok(Value::Int(strnatcasecmp(a, b) as i64))
}

/// `_get_dropins()`'s array, its descriptions through `__()` in RC2's order.
fn translated_dropins() -> Result<Value, NativeError> {
    let table = shared()?.catalog.dropin_table();
    let mut rows = Vec::with_capacity(table.len());
    for dropin in table {
        let description = php("__", &[Value::Str(dropin.description)])?;
        let constant = match dropin.constant {
            Some(name) => Value::Str(name),
            None => Value::Bool(true),
        };
        rows.push((
            Key::Str(dropin.file),
            Value::Array(vec![(Key::Int(0), description), (Key::Int(1), constant)]),
        ));
    }
    Ok(Value::Array(rows))
}

/// `_get_dropins()`.
pub(crate) fn get_dropins_table(_args: &[Value]) -> Result<Value, NativeError> {
    pending::run(translated_dropins)
}

/// `get_dropins()`: `_get_dropins()` first (its `gettext` calls), then the content directory's drop-ins.
pub(crate) fn get_dropins(_args: &[Value]) -> Result<Value, NativeError> {
    pending::run(|| {
        translated_dropins()?;
        let list = shared()?.catalog.get_dropins().map_err(catalog_error)?;
        Ok(header_list(list))
    })
}

/// A state read of one plugin as a PHP bool.
fn state_bool(
    args: &[Value],
    read: impl FnOnce(&speedyspec_wp_plugins::State, &str) -> Result<bool, StateError>,
) -> Result<Value, NativeError> {
    pending::run(|| {
        let plugin = text(&arg(args, 0))?;
        let shared = shared()?;
        read(&shared.state, &plugin)
            .map(Value::Bool)
            .map_err(state_error)
    })
}

/// `is_plugin_active( $plugin )`.
pub(crate) fn is_plugin_active(args: &[Value]) -> Result<Value, NativeError> {
    state_bool(args, |s, p| s.is_active(p))
}

/// `is_plugin_inactive( $plugin )`.
pub(crate) fn is_plugin_inactive(args: &[Value]) -> Result<Value, NativeError> {
    state_bool(args, |s, p| s.is_inactive(p))
}

/// `is_plugin_active_for_network( $plugin )`.
pub(crate) fn is_plugin_active_for_network(args: &[Value]) -> Result<Value, NativeError> {
    state_bool(args, |s, p| s.is_active_for_network(p))
}

/// `is_network_only_plugin( $plugin )`.
pub(crate) fn is_network_only_plugin(args: &[Value]) -> Result<Value, NativeError> {
    state_bool(args, |s, p| s.is_network_only(p))
}

/// `$GLOBALS['_paused_plugins']` when it is set to something other than an array, which RC2's `array_key_exists()`
/// refuses with PHP's `TypeError`.
fn paused_not_array() -> Option<Value> {
    match speedyspec_php::global("_paused_plugins")?
        .read()
        .into_owned()
    {
        Value::Null | Value::Array(_) => None,
        other => Some(other),
    }
}

/// RC2's `array_key_exists( $slug, $GLOBALS['_paused_plugins'] )` on a value that is not an array: PHP's own
/// `TypeError`, thrown again.
fn paused_type_error(plugin: &str, paused: Value) -> NativeError {
    let slug = plugin.split('/').next().unwrap_or_default();
    match php("array_key_exists", &[Value::Str(slug.to_owned()), paused]) {
        Err(thrown) => thrown,
        Ok(_) => NativeError::throw(
            "Error",
            "array_key_exists() accepted a value that is not an array",
        ),
    }
}

/// `is_plugin_paused( $plugin )`. A set global that is not an array throws once the plugin is active, as RC2's
/// `array_key_exists()` does after its `is_plugin_active()` check.
pub(crate) fn is_plugin_paused(args: &[Value]) -> Result<Value, NativeError> {
    pending::run(|| {
        let plugin = text(&arg(args, 0))?;
        let shared = shared()?;
        if let Some(paused) = paused_not_array() {
            if !shared.state.is_active(&plugin).map_err(state_error)? {
                return Ok(Value::Bool(false));
            }
            return Err(paused_type_error(&plugin, paused));
        }
        shared
            .state
            .is_paused(&plugin)
            .map(Value::Bool)
            .map_err(state_error)
    })
}

/// `validate_plugin( $plugin )`: `0`, or WordPress's `WP_Error`.
pub(crate) fn validate_plugin(args: &[Value]) -> Result<Value, NativeError> {
    pending::run(|| {
        let plugin = text(&arg(args, 0))?;
        match shared()?.state.validate(&plugin).map_err(state_error)? {
            Ok(_) => Ok(Value::Int(0)),
            Err(error) => wp_error(&error),
        }
    })
}

/// `validate_plugin_requirements( $plugin )`: RC2's `WP_Error` for an unmet check, else what the
/// `validate_plugin_requirements` filter answered.
pub(crate) fn validate_plugin_requirements(args: &[Value]) -> Result<Value, NativeError> {
    pending::run(|| {
        let plugin = text(&arg(args, 0))?;
        match shared()?
            .state
            .validate_requirements(&plugin)
            .map_err(state_error)?
        {
            Requirements::Unmet(error) => wp_error(&error),
            Requirements::Filtered(answer) => Ok(answer),
        }
    })
}

/// `wp_get_plugin_error( $plugin )`: the stored error, or `false`.
pub(crate) fn wp_get_plugin_error(args: &[Value]) -> Result<Value, NativeError> {
    pending::run(|| {
        let plugin = text(&arg(args, 0))?;
        if let Some(paused) = paused_not_array() {
            return Err(paused_type_error(&plugin, paused));
        }
        Ok(match shared()?.state.error(&plugin) {
            Some(error) => to_hook_value(&error),
            None => Value::Bool(false),
        })
    })
}

/// `wp_clean_plugins_cache( $clear_update_cache = true )`.
pub(crate) fn wp_clean_plugins_cache(args: &[Value]) -> Result<Value, NativeError> {
    pending::run(|| {
        shared()?
            .catalog
            .clean_cache(flag(args, 0, true))
            .map_err(catalog_error)?;
        Ok(Value::Null)
    })
}

/// `wp_get_plugin_file_editable_extensions( $plugin )`.
pub(crate) fn wp_get_plugin_file_editable_extensions(args: &[Value]) -> Result<Value, NativeError> {
    pending::run(|| {
        let plugin = PluginFile::from_validated(text(&arg(args, 0))?);
        let types = shared()?
            .catalog
            .editable_extensions(&plugin)
            .map_err(catalog_error)?;
        Ok(to_hook_value(&PhpValue::Array(types)))
    })
}
