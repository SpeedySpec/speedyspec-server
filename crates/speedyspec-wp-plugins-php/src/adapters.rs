//! The PHP side of the plugin domain's driven ports: each adapter calls the WordPress function the port names, so a
//! plugin's filter or a replaced function answers as it does in WordPress.
//!
//! - [`PhpPluginEnvironment`] over the constants, `is_multisite()`, `current_user_can()`, the versions, the translation
//!   functions, `esc_url()`, `wptexturize()`, the update and admin URLs and `wp_get_list_item_separator()`.
//! - [`PhpPluginTextDomains`] over `is_textdomain_loaded()` and `load_plugin_textdomain()`.
//! - [`PhpPausedPlugins`] over `wp_is_recovery_mode()`, `$GLOBALS['_paused_plugins']` and `wp_paused_plugins()`.
//! - [`PhpPluginDependencies`] over `WP_Plugin_Dependencies`.
//! - [`PhpKses`], [`PhpDiagnostics`], [`PhpBasenames`], [`PhpThrowables`], [`PhpWpErrors`] and [`PhpQueryArgs`] over
//!   `wp_kses()`, `_deprecated_argument()`, the native `plugin_basename()`, `instanceof Error`, `is_wp_error()` and
//!   `add_query_arg()`.
//! - The plugin code gateway is [`crate::code_adapter`]'s.
//!
//! **Throws from infallible ports (a deviation, ruling R19).** The environment's methods, the text domain load and
//! `plugin_basename()` answer plain values, so a throw inside them (a `gettext` callback, an `esc_url` filter)
//! cannot travel back through the domain. The adapter keeps the first such throw in a per-call cell ([`pending`]),
//! answers a stand-in (the untranslated text, the unescaped URL, an empty string), and the native rethrows the kept
//! throwable once the domain returns. The caller sees the same exception WordPress throws; the difference is that the
//! domain finishes the call first, so hooks that WordPress never reaches after the throw may still run. The ports
//! that can fail (`PausedPlugins::delete`, `PluginDependencies::unmet`) also keep the original throwable there, so
//! the native rethrows the object itself rather than the `WP_Error`-shaped report the domain carries.
//!
//! Patterns: Adapter (each port over its PHP functions), Memento (the pending throw, saved and restored around
//! nested natives).

use std::any::Any;
use std::path::PathBuf;
use std::rc::Rc;

use speedyspec_php::native::NativeError;
use speedyspec_php::{CallFailure, PhpError};
use speedyspec_php_ext::{Key, Value};
use speedyspec_php_serialize::{PhpValue, from_hook_value};
use speedyspec_wp_kses_contracts::{
    AllowedAttrs, AllowedSpec, AttrRules, Context, Kses, KsesError, Payload, Protocols,
};
use speedyspec_wp_plugins::{Basenames, QueryArgs, Throwables, WpErrors};
use speedyspec_wp_plugins_contracts::{
    Dependency, Dirs, PHP_ERROR_CODE, PHP_EXCEPTION_CODE, PausedPlugins, PluginDependencies,
    PluginEnvironment, PluginError, PluginFile, PluginTextDomains,
};
use speedyspec_wp_text_contracts::{Diagnostics, ErrorLevel, TextError};

use crate::codec::{php_string, rethrow, truthy};

/// The pending throw of the native that is running (ruling R19).
pub(crate) mod pending {
    use std::cell::{Cell, RefCell};

    use speedyspec_php::native::NativeError;

    thread_local! {
        static PENDING: RefCell<Option<NativeError>> = const { RefCell::new(None) };
        /// How many natives are running on this thread (a PHP callback can run another native).
        static DEPTH: Cell<usize> = const { Cell::new(0) };
    }

    /// Keeps `error` unless an earlier throw is already kept: WordPress stops at the first.
    ///
    /// Only a native ([`run`]) rethrows what is kept, so keeping outside one is a bug: a debug assertion.
    pub(crate) fn keep(error: NativeError) {
        debug_assert!(
            DEPTH.with(Cell::get) > 0,
            "a port kept a throw outside a native: nothing would rethrow it ({error:?})"
        );
        PENDING.with(|p| {
            let mut p = p.borrow_mut();
            if p.is_none() {
                *p = Some(error);
            }
        });
    }

    /// Whether a throw is kept: WordPress would have stopped at it, so no plugin code may run after it
    /// ([`crate::code_adapter`]).
    pub(crate) fn is_kept() -> bool {
        PENDING.with(|p| p.borrow().is_some())
    }

    /// Forgets any kept throw, as each request starts and ends: nothing carries over between requests.
    pub(crate) fn reset() {
        PENDING.with(|p| *p.borrow_mut() = None);
        DEPTH.with(|d| d.set(0));
    }

    /// Runs one native with a fresh cell, then puts back the cell of the native that called it (a PHP callback can
    /// call another native). A kept throw wins over what the native answers: it happened first.
    pub(crate) fn run<T>(
        native: impl FnOnce() -> Result<T, NativeError>,
    ) -> Result<T, NativeError> {
        let outer = PENDING.with(|p| p.borrow_mut().take());
        DEPTH.with(|d| d.set(d.get() + 1));
        let answer = native();
        DEPTH.with(|d| d.set(d.get().saturating_sub(1)));
        let kept = PENDING.with(|p| std::mem::replace(&mut *p.borrow_mut(), outer));
        match kept {
            Some(error) => Err(error),
            None => answer,
        }
    }
}

/// Calls the PHP function `name`.
pub(crate) fn call(name: &str, args: &[Value]) -> Result<Value, CallFailure> {
    speedyspec_php::call_catching(&Value::Str(name.into()), args)
}

/// Calls `name` for an infallible port: a failure is kept ([`pending`]) and answers `None`.
pub(crate) fn call_or_keep(name: &str, args: &[Value]) -> Option<Value> {
    match call(name, args) {
        Ok(value) => Some(value),
        Err(failure) => {
            pending::keep(rethrow(failure));
            None
        }
    }
}

pub(crate) fn str_arg(text: &str) -> Value {
    Value::Str(text.to_owned())
}

/// A PHP value as text: a string by its bytes (lossily, when not UTF-8), anything else as `(string)` casts it; a
/// cast that throws is kept and reads as `""`.
pub(crate) fn text_of(value: &Value) -> String {
    match value {
        Value::Str(s) => s.clone(),
        Value::Bytes(b) => String::from_utf8_lossy(b).into_owned(),
        other => match php_string(other) {
            Ok(bytes) => String::from_utf8_lossy(&bytes).into_owned(),
            Err(error) => {
                pending::keep(error);
                String::new()
            }
        },
    }
}

/// Calls `name` and reads its answer as text; `fallback` when it threw (the throw is kept).
fn text_call(name: &str, args: &[Value], fallback: &str) -> String {
    call_or_keep(name, args).map_or_else(|| fallback.to_owned(), |v| text_of(&v))
}

/// The message of a failed call, as `getMessage()` gives it for a throw.
pub(crate) fn failure_message(failure: &CallFailure) -> String {
    match &failure.error {
        PhpError::Exception { message, .. } => message.clone(),
        other => other.to_string(),
    }
}

/// Whether `value` is a PHP `Error` (`$value instanceof Error`).
pub(crate) fn is_php_error(value: &Value) -> bool {
    matches!(
        call("is_a", &[value.clone(), str_arg("Error")]),
        Ok(Value::Bool(true))
    )
}

/// A failed call of a fallible port: the original throwable is kept for the native to rethrow ([`pending`]), and
/// the port reports it as the driving ports do.
pub(crate) fn port_failure(failure: CallFailure) -> PluginError {
    let message = failure_message(&failure);
    let is_error = failure.exception.as_ref().is_none_or(is_php_error);
    pending::keep(rethrow(failure));
    PluginError {
        code: if is_error {
            PHP_ERROR_CODE
        } else {
            PHP_EXCEPTION_CODE
        }
        .to_owned(),
        message,
        data: PhpValue::Null,
    }
}

/// A path from a PHP string's bytes.
fn path_of(text: &str) -> PathBuf {
    PathBuf::from(text)
}

/// `WP_PLUGIN_DIR`, `WPMU_PLUGIN_DIR`, `WP_CONTENT_DIR` and the rest of WordPress the plugin API reads.
pub(crate) struct PhpPluginEnvironment;

impl PhpPluginEnvironment {
    fn constant(name: &str) -> String {
        text_call("constant", &[str_arg(name)], "")
    }

    /// `esc_url( $url )`.
    fn escaped(url: &str) -> String {
        text_call("esc_url", &[str_arg(url)], url)
    }
}

impl PluginEnvironment for PhpPluginEnvironment {
    fn dirs(&self) -> Dirs {
        Dirs {
            plugins: path_of(&Self::constant("WP_PLUGIN_DIR")),
            must_use: path_of(&Self::constant("WPMU_PLUGIN_DIR")),
            content: path_of(&Self::constant("WP_CONTENT_DIR")),
        }
    }

    fn is_multisite(&self) -> bool {
        call_or_keep("is_multisite", &[]).is_some_and(|v| truthy(&v))
    }

    fn can_manage_network_plugins(&self) -> bool {
        call_or_keep("current_user_can", &[str_arg("manage_network_plugins")])
            .is_some_and(|v| truthy(&v))
    }

    fn wp_version(&self) -> String {
        text_call("wp_get_wp_version", &[], "")
    }

    fn bloginfo_version(&self) -> String {
        text_call("get_bloginfo", &[str_arg("version")], "")
    }

    fn php_version(&self) -> String {
        Self::constant("PHP_VERSION")
    }

    fn redirect_on_error(&self, redirect: &str, nonce_action: &str) {
        let Some(nonce) = call_or_keep("wp_create_nonce", &[str_arg(nonce_action)]) else {
            return;
        };
        let Some(url) = call_or_keep(
            "add_query_arg",
            &[str_arg("_error_nonce"), nonce, str_arg(redirect)],
        ) else {
            return;
        };
        call_or_keep("wp_redirect", &[url]);
    }

    fn mark_network_request(&self) {
        // $_GET['networkwide'] = 1;
        if let Err(failure) = speedyspec_php::eval(
            "speedyspec://wp-plugins-networkwide",
            "$_GET['networkwide'] = 1;",
        ) {
            pending::keep(NativeError::throw("Error", failure.to_string()));
        }
    }

    fn now(&self) -> i64 {
        match call_or_keep("time", &[]) {
            Some(Value::Int(t)) => t,
            _ => 0,
        }
    }

    fn translate(&self, text: &str, domain: &str) -> String {
        text_call("translate", &[str_arg(text), str_arg(domain)], text)
    }

    fn translate_with_context(&self, text: &str, context: &str, domain: &str) -> String {
        text_call(
            "translate_with_gettext_context",
            &[str_arg(text), str_arg(context), str_arg(domain)],
            text,
        )
    }

    fn translate_plural(&self, single: &str, plural: &str, n: i64, domain: &str) -> String {
        let fallback = if n == 1 { single } else { plural };
        text_call(
            "_n",
            &[
                str_arg(single),
                str_arg(plural),
                Value::Int(n),
                str_arg(domain),
            ],
            fallback,
        )
    }

    fn esc_url(&self, url: &str) -> String {
        Self::escaped(url)
    }

    fn texturize(&self, text: &str) -> String {
        text_call("wptexturize", &[str_arg(text)], text)
    }

    fn clear_update_cache(&self) {
        call_or_keep("delete_site_transient", &[str_arg("update_plugins")]);
    }

    fn update_php_url(&self) -> String {
        let url = text_call("wp_get_update_php_url", &[], "");
        Self::escaped(&url)
    }

    fn update_php_annotation(&self) -> Option<String> {
        let annotation = text_call("wp_get_update_php_annotation", &[], "");
        (!annotation.is_empty()).then_some(annotation)
    }

    fn plugins_admin_url(&self) -> String {
        let url = text_call("admin_url", &[str_arg("plugins.php")], "");
        Self::escaped(&url)
    }

    fn network_plugins_admin_url(&self) -> String {
        let url = text_call("network_admin_url", &[str_arg("plugins.php")], "");
        Self::escaped(&url)
    }

    fn list_item_separator(&self) -> String {
        text_call("wp_get_list_item_separator", &[], ", ")
    }
}

/// The plugin's own translations.
pub(crate) struct PhpPluginTextDomains;

impl PluginTextDomains for PhpPluginTextDomains {
    fn ensure_loaded(&self, domain: &str, file: &PluginFile, domain_path: &str) {
        let Some(loaded) = call_or_keep("is_textdomain_loaded", &[str_arg(domain)]) else {
            return;
        };
        if truthy(&loaded) {
            return;
        }
        let Some(dir) = call_or_keep("dirname", &[str_arg(file.as_str())]) else {
            return;
        };
        let mut path = text_of(&dir);
        if truthy(&str_arg(domain_path)) {
            path.push_str(domain_path);
        }
        call_or_keep(
            "load_plugin_textdomain",
            &[str_arg(domain), Value::Bool(false), str_arg(&path)],
        );
    }
}

/// Recovery mode's paused plugins.
pub(crate) struct PhpPausedPlugins;

impl PausedPlugins for PhpPausedPlugins {
    fn is_recovery_mode(&self) -> bool {
        call_or_keep("wp_is_recovery_mode", &[]).is_some_and(|v| truthy(&v))
    }

    /// The global's entries, each key as PHP prints it. An entry Rust can't hold (a live object) reads as `null`.
    fn paused(&self) -> Option<Vec<(String, PhpValue)>> {
        let global = speedyspec_php::global("_paused_plugins")?;
        // isset(): null is not set.
        match global.read().into_owned() {
            Value::Null => None,
            Value::Array(entries) => Some(
                entries
                    .into_iter()
                    .map(|(key, value)| {
                        let key = match key {
                            Key::Int(i) => i.to_string(),
                            Key::Str(s) => s,
                        };
                        let value = from_hook_value(&value.read()).unwrap_or(PhpValue::Null);
                        (key, value)
                    })
                    .collect(),
            ),
            // array_key_exists() on anything else throws PHP's TypeError (its own, from PHP): kept, and nothing
            // reads as paused. The natives check this case first, in RC2's order (see reads_native).
            other => {
                if let Err(failure) = call("array_key_exists", &[str_arg(""), other]) {
                    pending::keep(rethrow(failure));
                }
                Some(Vec::new())
            }
        }
    }

    fn delete(&self, extension: &str) -> Result<bool, PluginError> {
        let paused = call("wp_paused_plugins", &[]).map_err(port_failure)?;
        let method = Value::Array(vec![
            (Key::Int(0), paused),
            (Key::Int(1), str_arg("delete")),
        ]);
        speedyspec_php::call_catching(&method, &[str_arg(extension)])
            .map(|v| truthy(&v))
            .map_err(port_failure)
    }
}

/// `WP_Plugin_Dependencies`, as `validate_plugin_requirements()` asks it.
pub(crate) struct PhpPluginDependencies;

impl PhpPluginDependencies {
    fn method(name: &str, args: &[Value]) -> Result<Value, PluginError> {
        call(&format!("WP_Plugin_Dependencies::{name}"), args).map_err(port_failure)
    }
}

impl PluginDependencies for PhpPluginDependencies {
    fn unmet(&self, file: &PluginFile) -> Result<Vec<(String, String, Dependency)>, PluginError> {
        let plugin = str_arg(file.as_str());
        Self::method("initialize", &[])?;
        if !truthy(&Self::method(
            "has_unmet_dependencies",
            std::slice::from_ref(&plugin),
        )?) {
            return Ok(Vec::new());
        }
        let names = match Self::method("get_dependency_names", &[plugin])? {
            Value::Array(entries) => entries,
            _ => Vec::new(),
        };
        let mut unmet = Vec::new();
        for (slug, name) in names {
            let slug = match slug {
                Key::Int(i) => i.to_string(),
                Key::Str(s) => s,
            };
            let name = text_of(&name.read());
            let path = Self::method("get_dependency_filepath", &[str_arg(&slug)])?;
            if matches!(path, Value::Bool(false)) {
                unmet.push((slug, name, Dependency::NotInstalled));
            } else {
                let inactive = call("is_plugin_inactive", &[path]).map_err(port_failure)?;
                if truthy(&inactive) {
                    unmet.push((slug, name, Dependency::Inactive));
                }
            }
        }
        Ok(unmet)
    }
}

/// `wp_kses()` and its named variants, as PHP has them.
pub(crate) struct PhpKses;

/// A failed kses call, its throwable kept for the native to rethrow.
fn kses_failure(failure: CallFailure) -> KsesError {
    let message = failure_message(&failure);
    let payload: Rc<dyn Any> = match failure.exception {
        Some(exception) => Rc::new(exception),
        // PHP is unwinding (exit or a fatal): nothing to rethrow.
        None => Rc::new(()),
    };
    KsesError::Foreign {
        message,
        payload: Payload(payload),
    }
}

fn bytes_arg(bytes: &[u8]) -> Value {
    crate::codec::bytes_value(bytes.to_vec())
}

fn answer_bytes(value: &Value) -> Vec<u8> {
    match value {
        Value::Str(s) => s.clone().into_bytes(),
        Value::Bytes(b) => b.clone(),
        other => text_of(other).into_bytes(),
    }
}

/// An allowlist as the PHP array `wp_kses()` takes.
fn allowed_value(allowed: &AllowedSpec) -> Result<Value, KsesError> {
    let html = match allowed {
        AllowedSpec::Explicit(html) => html,
        AllowedSpec::Context(context) => {
            let name = match context {
                Context::Post => "post",
                Context::Data => "data",
                Context::Strip => "strip",
                Context::Entities => "entities",
                Context::UserDescription => "user_description",
                Context::PreTermDescription => "pre_term_description",
                Context::PreUserDescription => "pre_user_description",
                Context::Named(name) => return Ok(bytes_arg(name)),
            };
            return Ok(str_arg(name));
        }
        AllowedSpec::Foreign { .. } => {
            return Err(KsesError::Hook(
                "an allowlist from another language cannot be passed to PHP".to_owned(),
            ));
        }
    };
    let mut tags = Vec::with_capacity(html.tags.len());
    for (tag, attrs) in &html.tags {
        let value = match attrs {
            AllowedAttrs::Empty => Value::Bool(true),
            AllowedAttrs::Attrs(rules) => {
                let mut entries = Vec::with_capacity(rules.len());
                for (attr, rule) in rules {
                    let rule = match rule {
                        AttrRules::Allowed => Value::Bool(true),
                        AttrRules::Denied | AttrRules::AllowedFalsy => Value::Bool(false),
                        AttrRules::Rules(_) => {
                            return Err(KsesError::Hook(
                                "attribute value rules cannot be passed to PHP".to_owned(),
                            ));
                        }
                    };
                    entries.push((Key::Str(String::from_utf8_lossy(attr).into_owned()), rule));
                }
                Value::Array(entries)
            }
        };
        tags.push((Key::Str(String::from_utf8_lossy(tag).into_owned()), value));
    }
    Ok(Value::Array(tags))
}

impl Kses for PhpKses {
    fn kses(
        &self,
        content: &[u8],
        allowed: &AllowedSpec,
        protocols: Option<&Protocols>,
    ) -> Result<Vec<u8>, KsesError> {
        let mut args = vec![bytes_arg(content), allowed_value(allowed)?];
        if let Some(Protocols(list)) = protocols {
            args.push(Value::Array(
                list.iter()
                    .enumerate()
                    .map(|(i, p)| (Key::Int(i as i64), bytes_arg(p)))
                    .collect(),
            ));
        }
        call("wp_kses", &args)
            .map(|v| answer_bytes(&v))
            .map_err(kses_failure)
    }

    fn one_attr(&self, attr: &[u8], element: &[u8]) -> Result<Vec<u8>, KsesError> {
        call("wp_kses_one_attr", &[bytes_arg(attr), bytes_arg(element)])
            .map(|v| answer_bytes(&v))
            .map_err(kses_failure)
    }

    fn post(&self, data: &[u8]) -> Result<Vec<u8>, KsesError> {
        call("wp_kses_post", &[bytes_arg(data)])
            .map(|v| answer_bytes(&v))
            .map_err(kses_failure)
    }

    fn data(&self, data: &[u8]) -> Result<Vec<u8>, KsesError> {
        call("wp_kses_data", &[bytes_arg(data)])
            .map(|v| answer_bytes(&v))
            .map_err(kses_failure)
    }
}

/// `_deprecated_function()`, `_deprecated_argument()` and `wp_trigger_error()`.
pub(crate) struct PhpDiagnostics;

fn text_failure(failure: CallFailure) -> TextError {
    let message = failure_message(&failure);
    TextError {
        message,
        payload: failure
            .exception
            .map(|exception| Rc::new(exception) as Rc<dyn Any>),
    }
}

impl Diagnostics for PhpDiagnostics {
    fn deprecated_function(
        &self,
        function: &str,
        version: &str,
        replacement: &str,
    ) -> Result<(), TextError> {
        call(
            "_deprecated_function",
            &[str_arg(function), str_arg(version), str_arg(replacement)],
        )
        .map(drop)
        .map_err(text_failure)
    }

    fn deprecated_argument(
        &self,
        function: &str,
        version: &str,
        message: &str,
    ) -> Result<(), TextError> {
        call(
            "_deprecated_argument",
            &[str_arg(function), str_arg(version), str_arg(message)],
        )
        .map(drop)
        .map_err(text_failure)
    }

    fn trigger_error(
        &self,
        function: &str,
        message: &str,
        level: ErrorLevel,
    ) -> Result<(), TextError> {
        let level = match level {
            ErrorLevel::Notice => 1024,
            ErrorLevel::Warning => 512,
            ErrorLevel::Deprecated => 16384,
            ErrorLevel::Error => 256,
        };
        call(
            "wp_trigger_error",
            &[str_arg(function), str_arg(message), Value::Int(level)],
        )
        .map(drop)
        .map_err(text_failure)
    }
}

/// The native `plugin_basename()`, over the `$wp_plugin_paths` PHP code sees.
pub(crate) struct PhpBasenames;

impl Basenames for PhpBasenames {
    fn basename(&self, file: &str) -> String {
        match crate::paths_native::basename_of(&str_arg(file)) {
            Ok(base) => base,
            Err(error) => {
                pending::keep(error);
                file.to_owned()
            }
        }
    }
}

/// `add_query_arg( $key, $value, $url )`, as `activate_plugins()` builds each plugin's redirect.
pub(crate) struct PhpQueryArgs;

impl QueryArgs for PhpQueryArgs {
    fn add_query_arg(&self, key: &str, value: &str, url: &str) -> Result<String, PluginError> {
        call(
            "add_query_arg",
            &[str_arg(key), str_arg(value), str_arg(url)],
        )
        .map(|v| text_of(&v))
        .map_err(port_failure)
    }
}

/// `$thrown instanceof Error`, for a payload that holds the thrown PHP value.
pub(crate) struct PhpThrowables;

impl Throwables for PhpThrowables {
    fn is_error(&self, payload: &dyn Any) -> bool {
        payload.downcast_ref::<Value>().is_none_or(is_php_error)
    }
}

/// `is_wp_error()` on what a filter answered, read into the driving ports' shape.
pub(crate) struct PhpWpErrors;

impl WpErrors for PhpWpErrors {
    fn wp_error(&self, value: &dyn Any) -> Option<PluginError> {
        let object = value.downcast_ref::<Value>()?;
        match call("is_wp_error", std::slice::from_ref(object)) {
            Ok(Value::Bool(true)) => {}
            Ok(_) => return None,
            Err(failure) => {
                pending::keep(rethrow(failure));
                return None;
            }
        }
        // A getter's throw is kept for the native to rethrow, as the other adapters do.
        let method = |name: &str| {
            let callable = Value::Array(vec![
                (Key::Int(0), object.clone()),
                (Key::Int(1), str_arg(name)),
            ]);
            match speedyspec_php::call_catching(&callable, &[]) {
                Ok(value) => Some(value),
                Err(failure) => {
                    pending::keep(rethrow(failure));
                    None
                }
            }
        };
        let code = method("get_error_code")
            .map(|v| text_of(&v))
            .unwrap_or_default();
        let message = method("get_error_message")
            .map(|v| text_of(&v))
            .unwrap_or_default();
        let data = method("get_error_data")
            .and_then(|v| from_hook_value(&v).ok())
            .unwrap_or(PhpValue::Null);
        Some(PluginError {
            code,
            message,
            data,
        })
    }
    fn build(&self, code: &str, message: &str, data: Option<Value>) -> Result<Value, PluginError> {
        match crate::reads_native::new_wp_error(code, message, data) {
            Ok(built) => built.map_err(port_failure),
            Err(error) => {
                pending::keep(error);
                Err(PluginError {
                    code: PHP_ERROR_CODE.to_owned(),
                    message: "the WP_Error object could not be created".to_owned(),
                    data: PhpValue::Null,
                })
            }
        }
    }
    fn is_wp_error(&self, value: &Value) -> Result<bool, PluginError> {
        call("is_wp_error", std::slice::from_ref(value))
            .map(|v| truthy(&v))
            .map_err(port_failure)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn thrown(message: &str) -> NativeError {
        NativeError::throw("RuntimeException", message)
    }

    #[test]
    fn a_nested_native_starts_clean_and_puts_the_callers_throw_back() {
        pending::reset();
        let outer = pending::run(|| {
            pending::keep(thrown("outer"));
            // A PHP callback runs another native: it must not see, rethrow or lose the caller's throw.
            let inner = pending::run(|| Ok::<_, NativeError>(1));
            assert_eq!(inner, Ok(1));
            let failing = pending::run(|| {
                pending::keep(thrown("inner"));
                Ok::<_, NativeError>(2)
            });
            assert_eq!(failing, Err(thrown("inner")));
            Ok::<_, NativeError>(3)
        });
        assert_eq!(outer, Err(thrown("outer")));
    }

    #[test]
    fn the_first_throw_wins() {
        pending::reset();
        let answer = pending::run(|| {
            pending::keep(thrown("first"));
            pending::keep(thrown("second"));
            Err::<(), _>(thrown("mapped"))
        });
        assert_eq!(answer, Err(thrown("first")));
    }

    #[test]
    fn a_fallible_port_keeps_the_original_throwable() {
        pending::reset();
        let original = Value::Str("the RuntimeException object".into());
        let answer = pending::run(|| {
            let error = port_failure(CallFailure {
                error: PhpError::Exception {
                    class: "RuntimeException".into(),
                    message: "no slug".into(),
                    file: String::new(),
                    line: 0,
                },
                exception: Some(original.clone()),
            });
            assert_eq!(error.message, "no slug");
            // The domain carries the report; the native answers what the domain mapped it to.
            Err::<(), _>(NativeError::throw("Exception", error.message))
        });
        assert_eq!(answer, Err(NativeError::Rethrow(original)));
    }

    #[test]
    fn a_new_request_forgets_a_kept_throw() {
        pending::reset();
        let _ = pending::run(|| {
            pending::keep(thrown("left over"));
            Ok::<_, NativeError>(())
        });
        pending::reset();
        assert_eq!(pending::run(|| Ok::<_, NativeError>(7)), Ok(7));
    }

    #[test]
    #[cfg(debug_assertions)]
    #[should_panic(expected = "outside a native")]
    fn keeping_outside_a_native_is_a_bug() {
        pending::reset();
        pending::keep(thrown("stray"));
    }
}
