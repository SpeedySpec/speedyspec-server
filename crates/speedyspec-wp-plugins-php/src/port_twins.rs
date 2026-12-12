//! The PHP twins of the plugin ports and [`PhpBound`], the adapter that makes a PHP implementation of any of them the
//! Rust port. The domain reaches each driven port through [`crate::container_port::ContainerPort`].
//!
//! `#[php_port]` declares each interface at the start of every request. A PHP object implementing one, bound in the
//! container at the port's key (the contracts' keys), replaces the default binding for the request.
//!
//! Values cross as PHP holds them:
//!
//! - A plugin file is its path string; a list of them an array of paths.
//! - [`PluginData`] is an array keyed by its field names (`file`, `name`, `plugin_uri`, …, `requires_plugins` a
//!   list of slugs); [`Dirs`] an array with `plugins`, `must_use` and `content`; a [`Dropin`] the list
//!   `[ file, description, constant|null ]`; an unmet dependency `[ slug, name, 'not_installed'|'inactive' ]`.
//! - An error is a `WP_Error` object (its first code, message and data). Credentials are `true` for the direct
//!   method or the array `request_filesystem_credentials()` returns; `delete()` answers `true`, `false`, `null` or a
//!   `WP_Error`.
//!
//! A throw from a driving port's object is the port's error, coded `ss_admin_php_error` or `ss_admin_php_exception`,
//! where the method returns one. The driving methods that return a plain value (`Plugins::all`, `in_folder`,
//! `data`, `is_active`, `is_active_for_network`, `is_network_only`, `deactivate`, `clean_cache`, `files`,
//! `editable_extensions`, `PluginCatalog::dropin_table` and `PluginState::error`) swallow it and answer their neutral
//! value, as `NativePlugins` does: the frozen contract gives them no error, and their Rust caller, outside any
//! native, has no pending cell to keep the throw in. A
//! throw from a driven port's object is kept for the native running it to rethrow as the same object (ruling R19),
//! and the port answers its error or its neutral value; a throw from the plugin code gateway is that code's
//! [`CodeFailure`].
//!
//! Patterns: Adapter ([`PhpBound`] for every port), Bridge (one adapter type, one twin per port).

#![allow(missing_docs)]

use std::path::PathBuf;
use std::rc::Rc;

use speedyspec_php::CallFailure;
use speedyspec_php_ext::{Key, PhpObject, PortError, Value, php_port};
use speedyspec_php_serialize::{PhpValue, from_hook_value, to_hook_value};
use speedyspec_wp_filesystem_contracts::Resolved as Credentials;
use speedyspec_wp_plugins_contracts::{
    CodeFailure, DeleteOutcome, Dependency, Dirs, Dropin, LegacyPluginDeletion, PausedPlugins,
    PluginCatalog, PluginCode, PluginData, PluginDependencies, PluginEnvironment, PluginError,
    PluginFile, PluginState, PluginTextDomains, Plugins,
};

use crate::adapters::{pending, port_failure, str_arg, text_of};
use crate::code_adapter::code_failure;
use crate::codec::{rethrow, truthy};
use crate::plugins_impl::{credentials_value, native_plugin_error, wp_error_object};

#[php_port(name = "SpeedySpec\\WpPlugins\\Plugins")]
pub trait PluginsTwin {
    fn all(&self) -> Result<Value, PortError>;
    fn in_folder(&self, folder: Value) -> Result<Value, PortError>;
    fn data(&self, file: Value) -> Result<Value, PortError>;
    fn validate(&self, file: Value) -> Result<Value, PortError>;
    fn is_active(&self, file: Value) -> Result<Value, PortError>;
    fn is_active_for_network(&self, file: Value) -> Result<Value, PortError>;
    fn is_network_only(&self, file: Value) -> Result<Value, PortError>;
    fn activate(&self, file: Value, network_wide: Value) -> Result<Value, PortError>;
    fn deactivate(&self, files: Value, network_wide: Value) -> Result<Value, PortError>;
    fn resume(&self, file: Value) -> Result<Value, PortError>;
    fn delete(&self, files: Value, credentials: Value) -> Result<Value, PortError>;
    fn clean_cache(&self, clear_update_cache: Value) -> Result<Value, PortError>;
    fn files(&self, plugin: Value) -> Result<Value, PortError>;
    fn editable_extensions(&self, plugin: Value) -> Result<Value, PortError>;
}

#[php_port(name = "SpeedySpec\\WpPlugins\\PluginCatalog")]
pub trait PluginCatalogTwin {
    fn must_use(&self) -> Result<Value, PortError>;
    fn dropins(&self) -> Result<Value, PortError>;
    fn dropin_table(&self) -> Result<Value, PortError>;
}

#[php_port(name = "SpeedySpec\\WpPlugins\\PluginState")]
pub trait PluginStateTwin {
    fn validate_requirements(&self, file: Value) -> Result<Value, PortError>;
    fn validate_active(&self) -> Result<Value, PortError>;
    fn is_paused(&self, file: Value) -> Result<Value, PortError>;
    fn error(&self, file: Value) -> Result<Value, PortError>;
}

#[php_port(name = "SpeedySpec\\WpPlugins\\PluginCode")]
pub trait PluginCodeTwin {
    fn start_capture(&self) -> Result<Value, PortError>;
    fn finish_capture(&self) -> Result<Value, PortError>;
    fn discard_capture(&self) -> Result<Value, PortError>;
    fn scrape(&self, file: Value) -> Result<Value, PortError>;
    fn fire(&self, hook: Value, args: Value) -> Result<Value, PortError>;
}

#[php_port(name = "SpeedySpec\\WpPlugins\\PluginEnvironment")]
pub trait PluginEnvironmentTwin {
    fn dirs(&self) -> Result<Value, PortError>;
    fn is_multisite(&self) -> Result<Value, PortError>;
    fn can_manage_network_plugins(&self) -> Result<Value, PortError>;
    fn wp_version(&self) -> Result<Value, PortError>;
    fn bloginfo_version(&self) -> Result<Value, PortError>;
    fn php_version(&self) -> Result<Value, PortError>;
    fn redirect_on_error(&self, redirect: Value, nonce_action: Value) -> Result<Value, PortError>;
    fn mark_network_request(&self) -> Result<Value, PortError>;
    fn now(&self) -> Result<Value, PortError>;
    fn translate(&self, text: Value, domain: Value) -> Result<Value, PortError>;
    fn translate_with_context(
        &self,
        text: Value,
        context: Value,
        domain: Value,
    ) -> Result<Value, PortError>;
    fn translate_plural(
        &self,
        single: Value,
        plural: Value,
        n: Value,
        domain: Value,
    ) -> Result<Value, PortError>;
    fn esc_url(&self, url: Value) -> Result<Value, PortError>;
    fn texturize(&self, text: Value) -> Result<Value, PortError>;
    fn clear_update_cache(&self) -> Result<Value, PortError>;
    fn update_php_url(&self) -> Result<Value, PortError>;
    fn update_php_annotation(&self) -> Result<Value, PortError>;
    fn plugins_admin_url(&self) -> Result<Value, PortError>;
    fn network_plugins_admin_url(&self) -> Result<Value, PortError>;
    fn list_item_separator(&self) -> Result<Value, PortError>;
}

#[php_port(name = "SpeedySpec\\WpPlugins\\PausedPlugins")]
pub trait PausedPluginsTwin {
    fn is_recovery_mode(&self) -> Result<Value, PortError>;
    fn paused(&self) -> Result<Value, PortError>;
    fn delete(&self, extension: Value) -> Result<Value, PortError>;
}

#[php_port(name = "SpeedySpec\\WpPlugins\\PluginDependencies")]
pub trait PluginDependenciesTwin {
    fn unmet(&self, file: Value) -> Result<Value, PortError>;
}

#[php_port(name = "SpeedySpec\\WpPlugins\\PluginTextDomains")]
pub trait PluginTextDomainsTwin {
    fn ensure_loaded(
        &self,
        domain: Value,
        file: Value,
        domain_path: Value,
    ) -> Result<Value, PortError>;
}

#[php_port(name = "SpeedySpec\\WpPlugins\\LegacyPluginDeletion")]
pub trait LegacyPluginDeletionTwin {
    fn delete(&self, files: Value, credentials: Value) -> Result<Value, PortError>;
}

/// A PHP object bound at a plugin port's key, as that port.
pub struct PhpBound(PhpObject);

impl PhpBound {
    pub fn new(object: PhpObject) -> PhpBound {
        PhpBound(object)
    }

    fn raw(&self, method: &str, args: Vec<Value>) -> Result<Value, CallFailure> {
        let callable = Value::Array(vec![
            (Key::Int(0), self.0.value().clone()),
            (Key::Int(1), str_arg(method)),
        ]);
        speedyspec_php::call_catching(&callable, &args).map(|v| v.read().into_owned())
    }

    /// A driving port's call: a throw is the port's error.
    fn driving(&self, method: &str, args: Vec<Value>) -> Result<Value, PluginError> {
        self.raw(method, args)
            .map_err(|failure| native_plugin_error(rethrow(failure)))
    }

    /// A driving port's call with no error to return: a throw is swallowed and answers `fallback` (see the module:
    /// the contract gives the method no error, and its caller has no pending cell to keep the throw in).
    fn driving_or<T>(
        &self,
        method: &str,
        args: Vec<Value>,
        fallback: T,
        read: impl FnOnce(Value) -> T,
    ) -> T {
        self.driving(method, args).map_or(fallback, read)
    }

    /// A driven port's fallible call: a throw is kept for the native to rethrow, and answers the port's error.
    fn driven(&self, method: &str, args: Vec<Value>) -> Result<Value, PluginError> {
        self.raw(method, args).map_err(port_failure)
    }

    /// A driven port's infallible call: a throw is kept for the native to rethrow, and answers `None`.
    fn kept(&self, method: &str, args: Vec<Value>) -> Option<Value> {
        match self.raw(method, args) {
            Ok(value) => Some(value),
            Err(failure) => {
                pending::keep(rethrow(failure));
                None
            }
        }
    }

    fn kept_text(&self, method: &str, args: Vec<Value>) -> String {
        self.kept(method, args)
            .map(|v| text_of(&v))
            .unwrap_or_default()
    }

    fn kept_bool(&self, method: &str, args: Vec<Value>) -> bool {
        self.kept(method, args).is_some_and(|v| truthy(&v))
    }
}

fn file_arg(file: &PluginFile) -> Value {
    str_arg(file.as_str())
}

fn file_list(files: &[PluginFile]) -> Value {
    Value::Array(
        (0i64..)
            .zip(files)
            .map(|(i, f)| (Key::Int(i), file_arg(f)))
            .collect(),
    )
}

fn network_arg(network_wide: Option<bool>) -> Value {
    network_wide.map_or(Value::Null, Value::Bool)
}

/// Whether `value` is a `WP_Error` object (tested with `is_a()`, which fires no hook).
fn is_wp_error_object(value: &Value) -> bool {
    matches!(
        crate::adapters::call("is_a", &[value.clone(), str_arg("WP_Error")]),
        Ok(Value::Bool(true))
    )
}

/// `Err` for a `WP_Error` answer, `Ok` for anything else.
fn checked(value: Value) -> Result<Value, PluginError> {
    if is_wp_error_object(&value) {
        Err(wp_error_object(&value))
    } else {
        Ok(value)
    }
}

/// The entries of an array answer; anything else has none.
fn entries(value: Value) -> Vec<(Key, Value)> {
    match value {
        Value::Array(items) => items,
        _ => Vec::new(),
    }
}

fn texts(value: Value) -> Vec<String> {
    entries(value).iter().map(|(_, v)| text_of(v)).collect()
}

fn key_text(key: &Key) -> String {
    match key {
        Key::Int(i) => i.to_string(),
        Key::Str(s) => s.clone(),
    }
}

fn field<'a>(items: &'a [(Key, Value)], name: &str) -> Option<&'a Value> {
    items
        .iter()
        .find(|(k, _)| matches!(k, Key::Str(s) if s == name))
        .map(|(_, v)| v)
}

fn field_text(items: &[(Key, Value)], name: &str) -> String {
    field(items, name).map(text_of).unwrap_or_default()
}

fn plugin_data(value: Value) -> PluginData {
    let items = entries(value);
    PluginData {
        file: field_text(&items, "file"),
        name: field_text(&items, "name"),
        plugin_uri: field_text(&items, "plugin_uri"),
        version: field_text(&items, "version"),
        description: field_text(&items, "description"),
        author: field_text(&items, "author"),
        author_uri: field_text(&items, "author_uri"),
        text_domain: field_text(&items, "text_domain"),
        domain_path: field_text(&items, "domain_path"),
        network: field(&items, "network").is_some_and(truthy),
        requires_wp: field_text(&items, "requires_wp"),
        requires_php: field_text(&items, "requires_php"),
        update_uri: field_text(&items, "update_uri"),
        requires_plugins: field(&items, "requires_plugins")
            .map(|v| texts(v.clone()))
            .unwrap_or_default(),
        title: field_text(&items, "title"),
        author_name: field_text(&items, "author_name"),
    }
}

fn plugin_list(value: Value) -> Vec<PluginData> {
    entries(value)
        .into_iter()
        .map(|(_, v)| plugin_data(v))
        .collect()
}

fn delete_outcome(value: Value) -> DeleteOutcome {
    match value {
        Value::Bool(true) => DeleteOutcome::Deleted,
        Value::Bool(false) => DeleteOutcome::Failed,
        Value::Null => DeleteOutcome::CredentialsNeeded,
        other => match checked(other) {
            Err(error) => DeleteOutcome::Error(error),
            Ok(_) => DeleteOutcome::Failed,
        },
    }
}

impl Plugins for PhpBound {
    fn all(&self) -> Vec<PluginData> {
        self.driving_or("all", Vec::new(), Vec::new(), plugin_list)
    }

    fn in_folder(&self, folder: &str) -> Vec<PluginData> {
        self.driving_or("in_folder", vec![str_arg(folder)], Vec::new(), plugin_list)
    }

    fn data(&self, file: &PluginFile) -> PluginData {
        let empty = PluginData {
            file: file.as_str().to_owned(),
            ..PluginData::default()
        };
        self.driving_or("data", vec![file_arg(file)], empty, plugin_data)
    }

    fn validate(&self, file: &str) -> Result<PluginFile, PluginError> {
        let answer = checked(self.driving("validate", vec![str_arg(file)])?)?;
        Ok(PluginFile::from_validated(match answer {
            Value::Str(s) => s,
            _ => file.to_owned(),
        }))
    }

    fn is_active(&self, file: &PluginFile) -> bool {
        self.driving_or("is_active", vec![file_arg(file)], false, |v| truthy(&v))
    }

    fn is_active_for_network(&self, file: &PluginFile) -> bool {
        self.driving_or("is_active_for_network", vec![file_arg(file)], false, |v| {
            truthy(&v)
        })
    }

    fn is_network_only(&self, file: &PluginFile) -> bool {
        self.driving_or("is_network_only", vec![file_arg(file)], false, |v| {
            truthy(&v)
        })
    }

    fn activate(&self, file: &PluginFile, network_wide: bool) -> Result<(), PluginError> {
        checked(self.driving("activate", vec![file_arg(file), Value::Bool(network_wide)])?)
            .map(drop)
    }

    /// A throw is swallowed (see the module).
    fn deactivate(&self, files: &[PluginFile], network_wide: Option<bool>) {
        let _ = self.driving(
            "deactivate",
            vec![file_list(files), network_arg(network_wide)],
        );
    }

    fn resume(&self, file: &PluginFile) -> Result<(), PluginError> {
        checked(self.driving("resume", vec![file_arg(file)])?).map(drop)
    }

    fn delete(&self, files: &[PluginFile], credentials: &Credentials) -> DeleteOutcome {
        match self.driving(
            "delete",
            vec![file_list(files), credentials_value(credentials)],
        ) {
            Ok(value) => delete_outcome(value),
            Err(error) => DeleteOutcome::Error(error),
        }
    }

    /// A throw is swallowed (see the module).
    fn clean_cache(&self, clear_update_cache: bool) {
        let _ = self.driving("clean_cache", vec![Value::Bool(clear_update_cache)]);
    }

    fn files(&self, plugin: &PluginFile) -> Vec<String> {
        self.driving_or("files", vec![file_arg(plugin)], Vec::new(), texts)
    }

    fn editable_extensions(&self, plugin: &PluginFile) -> Vec<String> {
        self.driving_or(
            "editable_extensions",
            vec![file_arg(plugin)],
            Vec::new(),
            texts,
        )
    }
}

impl PluginCatalog for PhpBound {
    fn must_use(&self) -> Result<Vec<PluginData>, PluginError> {
        checked(self.driving("must_use", Vec::new())?).map(plugin_list)
    }

    fn dropins(&self) -> Result<Vec<PluginData>, PluginError> {
        checked(self.driving("dropins", Vec::new())?).map(plugin_list)
    }

    fn dropin_table(&self) -> Vec<Dropin> {
        self.driving_or("dropin_table", Vec::new(), Vec::new(), |table| {
            entries(table)
                .into_iter()
                .map(|(_, row)| {
                    let row = entries(row);
                    let at = |i: usize| row.get(i).map(|(_, v)| v.clone()).unwrap_or(Value::Null);
                    Dropin {
                        file: text_of(&at(0)),
                        description: text_of(&at(1)),
                        constant: match at(2) {
                            Value::Null | Value::Bool(_) => None,
                            other => Some(text_of(&other)),
                        },
                    }
                })
                .collect()
        })
    }
}

impl PluginState for PhpBound {
    fn validate_requirements(&self, file: &PluginFile) -> Result<(), PluginError> {
        checked(self.driving("validate_requirements", vec![file_arg(file)])?).map(drop)
    }

    fn validate_active(&self) -> Result<Vec<(String, PluginError)>, PluginError> {
        let answer = checked(self.driving("validate_active", Vec::new())?)?;
        Ok(entries(answer)
            .into_iter()
            .map(|(key, error)| (key_text(&key), wp_error_object(&error)))
            .collect())
    }

    fn is_paused(&self, file: &str) -> Result<bool, PluginError> {
        checked(self.driving("is_paused", vec![str_arg(file)])?).map(|v| truthy(&v))
    }

    fn error(&self, file: &str) -> Option<PhpValue> {
        self.driving_or("error", vec![str_arg(file)], None, |v| match v {
            Value::Bool(false) | Value::Null => None,
            other => from_hook_value(&other).ok(),
        })
    }
}

impl PluginCode for PhpBound {
    fn start_capture(&self) {
        self.kept("start_capture", Vec::new());
    }

    fn finish_capture(&self) -> Vec<u8> {
        match self.kept("finish_capture", Vec::new()) {
            Some(Value::Str(s)) => s.into_bytes(),
            Some(Value::Bytes(b)) => b,
            Some(other) => text_of(&other).into_bytes(),
            None => Vec::new(),
        }
    }

    fn discard_capture(&self) {
        self.kept("discard_capture", Vec::new());
    }

    fn scrape(&self, file: &PluginFile) -> Result<(), CodeFailure> {
        self.raw("scrape", vec![file_arg(file)])
            .map(drop)
            .map_err(code_failure)
    }

    fn fire(&self, hook: &str, args: Vec<PhpValue>) -> Result<(), CodeFailure> {
        let args = Value::Array(
            (0i64..)
                .zip(args.iter())
                .map(|(i, v)| (Key::Int(i), to_hook_value(v)))
                .collect(),
        );
        self.raw("fire", vec![str_arg(hook), args])
            .map(drop)
            .map_err(code_failure)
    }
}

impl PluginEnvironment for PhpBound {
    fn dirs(&self) -> Dirs {
        let items = self
            .kept("dirs", Vec::new())
            .map(entries)
            .unwrap_or_default();
        Dirs {
            plugins: PathBuf::from(field_text(&items, "plugins")),
            must_use: PathBuf::from(field_text(&items, "must_use")),
            content: PathBuf::from(field_text(&items, "content")),
        }
    }

    fn is_multisite(&self) -> bool {
        self.kept_bool("is_multisite", Vec::new())
    }

    fn can_manage_network_plugins(&self) -> bool {
        self.kept_bool("can_manage_network_plugins", Vec::new())
    }

    fn wp_version(&self) -> String {
        self.kept_text("wp_version", Vec::new())
    }

    fn bloginfo_version(&self) -> String {
        self.kept_text("bloginfo_version", Vec::new())
    }

    fn php_version(&self) -> String {
        self.kept_text("php_version", Vec::new())
    }

    fn redirect_on_error(&self, redirect: &str, nonce_action: &str) {
        self.kept(
            "redirect_on_error",
            vec![str_arg(redirect), str_arg(nonce_action)],
        );
    }

    fn mark_network_request(&self) {
        self.kept("mark_network_request", Vec::new());
    }

    fn now(&self) -> i64 {
        match self.kept("now", Vec::new()) {
            Some(Value::Int(t)) => t,
            Some(other) => text_of(&other).parse().unwrap_or(0),
            None => 0,
        }
    }

    fn translate(&self, text: &str, domain: &str) -> String {
        self.kept("translate", vec![str_arg(text), str_arg(domain)])
            .map_or_else(|| text.to_owned(), |v| text_of(&v))
    }

    fn translate_with_context(&self, text: &str, context: &str, domain: &str) -> String {
        self.kept(
            "translate_with_context",
            vec![str_arg(text), str_arg(context), str_arg(domain)],
        )
        .map_or_else(|| text.to_owned(), |v| text_of(&v))
    }

    fn translate_plural(&self, single: &str, plural: &str, n: i64, domain: &str) -> String {
        self.kept(
            "translate_plural",
            vec![
                str_arg(single),
                str_arg(plural),
                Value::Int(n),
                str_arg(domain),
            ],
        )
        .map_or_else(
            || if n == 1 { single } else { plural }.to_owned(),
            |v| text_of(&v),
        )
    }

    /// The URL unescaped after a throw, as the default adapter answers.
    fn esc_url(&self, url: &str) -> String {
        self.kept("esc_url", vec![str_arg(url)])
            .map_or_else(|| url.to_owned(), |v| text_of(&v))
    }

    fn texturize(&self, text: &str) -> String {
        self.kept("texturize", vec![str_arg(text)])
            .map_or_else(|| text.to_owned(), |v| text_of(&v))
    }

    fn clear_update_cache(&self) {
        self.kept("clear_update_cache", Vec::new());
    }

    fn update_php_url(&self) -> String {
        self.kept_text("update_php_url", Vec::new())
    }

    fn update_php_annotation(&self) -> Option<String> {
        match self.kept("update_php_annotation", Vec::new())? {
            Value::Null | Value::Bool(false) => None,
            other => Some(text_of(&other)),
        }
    }

    fn plugins_admin_url(&self) -> String {
        self.kept_text("plugins_admin_url", Vec::new())
    }

    fn network_plugins_admin_url(&self) -> String {
        self.kept_text("network_plugins_admin_url", Vec::new())
    }

    fn list_item_separator(&self) -> String {
        self.kept_text("list_item_separator", Vec::new())
    }
}

impl PausedPlugins for PhpBound {
    fn is_recovery_mode(&self) -> bool {
        self.kept_bool("is_recovery_mode", Vec::new())
    }

    fn paused(&self) -> Option<Vec<(String, PhpValue)>> {
        match self.kept("paused", Vec::new())? {
            Value::Array(items) => Some(
                items
                    .into_iter()
                    .map(|(k, v)| (key_text(&k), from_hook_value(&v).unwrap_or(PhpValue::Null)))
                    .collect(),
            ),
            _ => None,
        }
    }

    fn delete(&self, extension: &str) -> Result<bool, PluginError> {
        checked(self.driven("delete", vec![str_arg(extension)])?).map(|v| truthy(&v))
    }
}

impl PluginDependencies for PhpBound {
    fn unmet(&self, file: &PluginFile) -> Result<Vec<(String, String, Dependency)>, PluginError> {
        let answer = checked(self.driven("unmet", vec![file_arg(file)])?)?;
        Ok(entries(answer)
            .into_iter()
            .map(|(_, row)| {
                let row = entries(row);
                let at = |i: usize| row.get(i).map(|(_, v)| text_of(v)).unwrap_or_default();
                let why = if at(2) == "inactive" {
                    Dependency::Inactive
                } else {
                    Dependency::NotInstalled
                };
                (at(0), at(1), why)
            })
            .collect())
    }
}

impl PluginTextDomains for PhpBound {
    fn ensure_loaded(&self, domain: &str, file: &PluginFile, domain_path: &str) {
        self.kept(
            "ensure_loaded",
            vec![str_arg(domain), file_arg(file), str_arg(domain_path)],
        );
    }
}

impl LegacyPluginDeletion for PhpBound {
    fn delete(&self, files: &[PluginFile], credentials: &Credentials) -> DeleteOutcome {
        match self.driven(
            "delete",
            vec![file_list(files), credentials_value(credentials)],
        ) {
            Ok(value) => delete_outcome(value),
            Err(error) => DeleteOutcome::Error(error),
        }
    }
}

/// The twins' adapters for the container ports.
pub(crate) fn plugins(object: PhpObject) -> Rc<dyn Plugins> {
    Rc::new(PhpBound::new(object))
}

pub(crate) fn plugin_catalog(object: PhpObject) -> Rc<dyn PluginCatalog> {
    Rc::new(PhpBound::new(object))
}

pub(crate) fn plugin_state(object: PhpObject) -> Rc<dyn PluginState> {
    Rc::new(PhpBound::new(object))
}

pub(crate) fn plugin_code(object: PhpObject) -> Rc<dyn PluginCode> {
    Rc::new(PhpBound::new(object))
}

pub(crate) fn plugin_environment(object: PhpObject) -> Rc<dyn PluginEnvironment> {
    Rc::new(PhpBound::new(object))
}

pub(crate) fn paused_plugins(object: PhpObject) -> Rc<dyn PausedPlugins> {
    Rc::new(PhpBound::new(object))
}

pub(crate) fn plugin_dependencies(object: PhpObject) -> Rc<dyn PluginDependencies> {
    Rc::new(PhpBound::new(object))
}

pub(crate) fn plugin_text_domains(object: PhpObject) -> Rc<dyn PluginTextDomains> {
    Rc::new(PhpBound::new(object))
}

pub(crate) fn legacy_plugin_deletion(object: PhpObject) -> Rc<dyn LegacyPluginDeletion> {
    Rc::new(PhpBound::new(object))
}
