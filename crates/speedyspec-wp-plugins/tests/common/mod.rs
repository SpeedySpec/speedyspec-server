//! Fakes the plugin tests share and the contracts' `testing` module doesn't have: the object cache, the Hook API,
//! the diagnostics port, PHP throwables, kses, the site and network options, `is_wp_error()`, and a temporary
//! directory of fixture plugins.

// Each test binary uses its own subset.
#![allow(dead_code)]

use std::any::Any;
use std::cell::RefCell;
use std::fs;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::atomic::{AtomicUsize, Ordering as AtomicOrdering};

use speedyspec_php_serialize::{PhpValue, from_hook_value};
use speedyspec_wp_hooks_contracts::{
    Callback, CallbackId, Count, HasFilterResult, HookApi, HookError, HookName, HookValue, Key,
};
use speedyspec_wp_kses_contracts::{AllowedSpec, Kses, KsesError, Protocols};
use speedyspec_wp_object_cache_contracts::{ObjectCache, ObjectCacheError};
use speedyspec_wp_options_contracts::{NetworkOptions, Options, OptionsError};
use speedyspec_wp_plugins::{Throwables, WpErrors};
use speedyspec_wp_plugins_contracts::{Dirs, PluginError};
use speedyspec_wp_text_contracts::{Diagnostics, ErrorLevel, TextError};

pub fn text(value: &HookValue) -> String {
    match value {
        HookValue::Str(s) => s.clone(),
        HookValue::Bytes(b) => String::from_utf8_lossy(b).into_owned(),
        HookValue::Int(i) => i.to_string(),
        _ => String::new(),
    }
}

/// `wp_cache_*` over a list, recording each `set` and `delete` by `group/key`.
#[derive(Default)]
pub struct FakeCache {
    pub entries: RefCell<Vec<(String, HookValue)>>,
    pub sets: RefCell<Vec<String>>,
    pub deletes: RefCell<Vec<String>>,
}

impl FakeCache {
    fn slot(key: &HookValue, group: &HookValue) -> String {
        format!("{}/{}", text(group), text(key))
    }

    pub fn held(&self, key: &str, group: &str) -> Option<HookValue> {
        let slot = format!("{group}/{key}");
        self.entries
            .borrow()
            .iter()
            .find(|(k, _)| *k == slot)
            .map(|(_, v)| v.clone())
    }

    pub fn put(&self, key: &str, group: &str, value: HookValue) {
        let slot = format!("{group}/{key}");
        let mut entries = self.entries.borrow_mut();
        entries.retain(|(k, _)| *k != slot);
        entries.push((slot, value));
    }
}

impl ObjectCache for FakeCache {
    fn get(
        &self,
        key: &HookValue,
        group: &HookValue,
        _force: bool,
    ) -> Result<Option<HookValue>, ObjectCacheError> {
        Ok(self.held(&text(key), &text(group)))
    }
    fn read_with(
        &self,
        key: &HookValue,
        group: &HookValue,
        _force: bool,
        reader: &mut dyn FnMut(Option<&HookValue>),
    ) -> Result<(), ObjectCacheError> {
        reader(self.held(&text(key), &text(group)).as_ref());
        Ok(())
    }
    fn get_multiple(
        &self,
        _keys: &[HookValue],
        _group: &HookValue,
        _force: bool,
    ) -> Result<Vec<(Key, HookValue)>, ObjectCacheError> {
        unimplemented!("the catalog never reads several keys")
    }
    fn peek(&self, key: &HookValue, group: &HookValue) -> Option<HookValue> {
        self.held(&text(key), &text(group))
    }
    fn add(
        &self,
        _key: &HookValue,
        _data: HookValue,
        _group: &HookValue,
        _expire: i64,
    ) -> Result<bool, ObjectCacheError> {
        unimplemented!("the catalog never adds")
    }
    fn add_multiple(
        &self,
        _data: Vec<(Key, HookValue)>,
        _group: &HookValue,
        _expire: i64,
    ) -> Result<Vec<(Key, bool)>, ObjectCacheError> {
        unimplemented!("the catalog never adds")
    }
    fn set(
        &self,
        key: &HookValue,
        data: HookValue,
        group: &HookValue,
        _expire: i64,
    ) -> Result<bool, ObjectCacheError> {
        self.sets.borrow_mut().push(Self::slot(key, group));
        self.put(&text(key), &text(group), data);
        Ok(true)
    }
    fn set_multiple(
        &self,
        _data: Vec<(Key, HookValue)>,
        _group: &HookValue,
        _expire: i64,
    ) -> Result<Vec<(Key, bool)>, ObjectCacheError> {
        unimplemented!("the catalog never sets several keys")
    }
    fn delete(&self, key: &HookValue, group: &HookValue) -> Result<bool, ObjectCacheError> {
        let slot = Self::slot(key, group);
        self.deletes.borrow_mut().push(slot.clone());
        let mut entries = self.entries.borrow_mut();
        let before = entries.len();
        entries.retain(|(k, _)| *k != slot);
        Ok(entries.len() != before)
    }
    fn delete_multiple(
        &self,
        _keys: &[HookValue],
        _group: &HookValue,
    ) -> Result<Vec<(Key, bool)>, ObjectCacheError> {
        unimplemented!("the catalog never deletes several keys")
    }
    fn add_global_groups(&self, _groups: &[HookValue]) {}
    fn is_persistent(&self) -> bool {
        false
    }
}

pub type Filter = Rc<dyn Fn(HookValue, &[HookValue]) -> HookValue>;

/// The Hook API with one Rust filter per hook, recording every `apply_filters` call and its arguments, and every
/// filter and action (`action {hook}`) in `log`, in order. Other fakes may log into it too, so their calls show
/// among the hooks.
#[derive(Default)]
pub struct FakeHooks {
    pub filters: RefCell<Vec<(String, Filter)>>,
    pub applied: RefCell<Vec<(String, Vec<HookValue>)>>,
    pub log: RefCell<Vec<String>>,
    /// Every `do_action` call and its arguments, in order.
    pub fired: RefCell<Vec<(String, Vec<HookValue>)>>,
    /// Hooks whose callback throws, and what it throws.
    throws: RefCell<Vec<(String, HookError)>>,
}

impl FakeHooks {
    pub fn on(&self, hook: &str, filter: impl Fn(HookValue, &[HookValue]) -> HookValue + 'static) {
        self.filters
            .borrow_mut()
            .push((hook.to_owned(), Rc::new(filter)));
    }

    /// Makes the hook's callback throw `thrown` (a [`Thrown`] payload) until [`FakeHooks::stop_throwing`].
    pub fn throw_on(&self, hook: &str, thrown: Thrown, message: &str) {
        self.throws.borrow_mut().push((
            hook.to_owned(),
            HookError {
                message: message.to_owned(),
                payload: Some(Rc::new(thrown)),
            },
        ));
    }

    pub fn stop_throwing(&self) {
        self.throws.borrow_mut().clear();
    }

    pub fn applied(&self, hook: &str) -> usize {
        self.applied
            .borrow()
            .iter()
            .filter(|(h, _)| h == hook)
            .count()
    }

    /// The actions fired, in order.
    pub fn actions(&self) -> Vec<String> {
        self.log
            .borrow()
            .iter()
            .filter_map(|h| h.strip_prefix("action ").map(str::to_owned))
            .collect()
    }
}

impl HookApi for FakeHooks {
    fn skip_if_empty(&self, _hook: &HookName, _count: Count) -> Result<bool, HookError> {
        Ok(false)
    }
    fn add_filter(
        &self,
        _hook: &HookName,
        _callback: Callback,
        _priority: &HookValue,
        _accepted_args: i64,
    ) -> Result<bool, HookError> {
        unimplemented!("the catalog adds no filter")
    }
    fn has_filter(
        &self,
        _hook: &HookName,
        _callback: Option<&CallbackId>,
        _priority: Option<i64>,
    ) -> Result<HasFilterResult, HookError> {
        Ok(HasFilterResult::No)
    }
    fn remove_filter(
        &self,
        _hook: &HookName,
        _callback: CallbackId,
        _priority: &HookValue,
    ) -> Result<bool, HookError> {
        unimplemented!("the catalog removes no filter")
    }
    fn apply_filters(
        &self,
        hook: &HookName,
        value: HookValue,
        args: Vec<HookValue>,
    ) -> Result<HookValue, HookError> {
        let name = text(hook.value());
        self.applied.borrow_mut().push((name.clone(), args.clone()));
        self.log.borrow_mut().push(name.clone());
        if let Some((_, thrown)) = self.throws.borrow().iter().find(|(h, _)| *h == name) {
            return Err(thrown.clone());
        }
        let filter = self
            .filters
            .borrow()
            .iter()
            .find(|(h, _)| *h == name)
            .map(|(_, f)| f.clone());
        Ok(match filter {
            Some(f) => f(value, &args),
            None => value,
        })
    }
    fn do_action(&self, hook: &HookName, args: Vec<HookValue>) -> Result<(), HookError> {
        let name = text(hook.value());
        self.log.borrow_mut().push(format!("action {name}"));
        self.fired.borrow_mut().push((name.clone(), args));
        if let Some((_, thrown)) = self.throws.borrow().iter().find(|(h, _)| *h == name) {
            return Err(thrown.clone());
        }
        Ok(())
    }
    fn do_action_ref_array(&self, hook: &HookName, args: Vec<HookValue>) -> Result<(), HookError> {
        self.do_action(hook, args)
    }
    fn do_action_deprecated(
        &self,
        hook: &HookName,
        args: Vec<HookValue>,
        _version: &HookValue,
        _replacement: &HookValue,
        _message: &HookValue,
    ) -> Result<(), HookError> {
        self.do_action(hook, args)
    }
}

/// A PHP throwable as the fakes carry it: whether it is an `Error` or any other throwable.
#[derive(Debug, Clone, Copy)]
pub struct Thrown {
    pub error: bool,
}

/// `$thrown instanceof Error`, over [`Thrown`] payloads: bare, or held whole in a `HookValue::Opaque` as a PHP
/// bridge's `OptionsError::Php` carries the thrown value.
pub struct FakeThrowables;

impl Throwables for FakeThrowables {
    fn is_error(&self, payload: &dyn std::any::Any) -> bool {
        let payload = match payload.downcast_ref::<HookValue>() {
            Some(HookValue::Opaque(inner)) => &**inner,
            _ => payload,
        };
        payload.downcast_ref::<Thrown>().is_some_and(|t| t.error)
    }
}

/// `_deprecated_argument()` and friends, recorded.
#[derive(Default)]
pub struct FakeDiagnostics {
    pub deprecated_arguments: RefCell<Vec<(String, String, String)>>,
}

impl Diagnostics for FakeDiagnostics {
    fn deprecated_function(&self, _: &str, _: &str, _: &str) -> Result<(), TextError> {
        Ok(())
    }
    fn deprecated_argument(
        &self,
        function: &str,
        version: &str,
        message: &str,
    ) -> Result<(), TextError> {
        self.deprecated_arguments.borrow_mut().push((
            function.to_owned(),
            version.to_owned(),
            message.to_owned(),
        ));
        Ok(())
    }
    fn trigger_error(&self, _: &str, _: &str, _: ErrorLevel) -> Result<(), TextError> {
        Ok(())
    }
}

/// `wp_kses()` that keeps its input.
pub struct KeepKses;

impl Kses for KeepKses {
    fn kses(
        &self,
        content: &[u8],
        _: &AllowedSpec,
        _: Option<&Protocols>,
    ) -> Result<Vec<u8>, KsesError> {
        Ok(content.to_vec())
    }
    fn one_attr(&self, _: &[u8], _: &[u8]) -> Result<Vec<u8>, KsesError> {
        unimplemented!()
    }
    fn post(&self, _: &[u8]) -> Result<Vec<u8>, KsesError> {
        unimplemented!()
    }
    fn data(&self, _: &[u8]) -> Result<Vec<u8>, KsesError> {
        unimplemented!()
    }
}

/// Site and network options over lists, logging each call (`get active_plugins`, `update active_plugins`,
/// `get_network active_sitewide_plugins`, …) in the hooks' log so their order shows.
pub struct FakeOptions {
    pub site: RefCell<Vec<(String, HookValue)>>,
    pub network: RefCell<Vec<(String, HookValue)>>,
    pub hooks: Rc<FakeHooks>,
}

impl FakeOptions {
    pub fn site(&self, name: &str) -> Option<PhpValue> {
        self.site
            .borrow()
            .iter()
            .find(|(n, _)| n == name)
            .map(|(_, v)| from_hook_value(v).unwrap())
    }

    pub fn network(&self, name: &str) -> Option<PhpValue> {
        self.network
            .borrow()
            .iter()
            .find(|(n, _)| n == name)
            .map(|(_, v)| from_hook_value(v).unwrap())
    }

    fn log(&self, entry: String) {
        self.hooks.log.borrow_mut().push(entry);
    }

    pub fn put(list: &RefCell<Vec<(String, HookValue)>>, name: &str, value: HookValue) {
        let mut list = list.borrow_mut();
        list.retain(|(n, _)| n != name);
        list.push((name.to_owned(), value));
    }
}

impl Options for FakeOptions {
    fn get_option(
        &self,
        name: &str,
        default: Option<HookValue>,
    ) -> Result<HookValue, OptionsError> {
        self.log(format!("get {name}"));
        self.hooks
            .apply_filters(
                &HookName::from(format!("option_{name}").as_str()),
                HookValue::Null,
                vec![],
            )
            .map_err(OptionsError::Hook)?;
        self.hooks.log.borrow_mut().pop();
        Ok(self
            .site
            .borrow()
            .iter()
            .find(|(n, _)| n == name)
            .map(|(_, v)| v.clone())
            .or(default)
            .unwrap_or(HookValue::Bool(false)))
    }
    fn add_option(
        &self,
        _: &str,
        _: HookValue,
        _: HookValue,
        _: HookValue,
    ) -> Result<bool, OptionsError> {
        unimplemented!()
    }
    fn update_option(
        &self,
        name: &str,
        value: HookValue,
        _: HookValue,
    ) -> Result<bool, OptionsError> {
        self.log(format!("update {name}"));
        Self::put(&self.site, name, value);
        Ok(true)
    }
    fn delete_option(&self, _: &str) -> Result<bool, OptionsError> {
        unimplemented!()
    }
}

impl NetworkOptions for FakeOptions {
    fn get_network_option(
        &self,
        network_id: Option<u64>,
        name: &str,
        default: Option<HookValue>,
    ) -> Result<HookValue, OptionsError> {
        assert_eq!(
            network_id, None,
            "get_site_option() reads the current network"
        );
        let with_default = if default.is_some() { " (default)" } else { "" };
        self.log(format!("get_network {name}{with_default}"));
        Ok(self
            .network
            .borrow()
            .iter()
            .find(|(n, _)| n == name)
            .map(|(_, v)| v.clone())
            .or(default)
            .unwrap_or(HookValue::Bool(false)))
    }
    fn add_network_option(
        &self,
        _: Option<u64>,
        _: &str,
        _: HookValue,
    ) -> Result<bool, OptionsError> {
        unimplemented!()
    }
    fn update_network_option(
        &self,
        network_id: Option<u64>,
        name: &str,
        value: HookValue,
    ) -> Result<bool, OptionsError> {
        assert_eq!(network_id, None);
        self.log(format!("update_network {name}"));
        Self::put(&self.network, name, value);
        Ok(true)
    }
    fn delete_network_option(&self, _: Option<u64>, _: &str) -> Result<bool, OptionsError> {
        unimplemented!()
    }
}

/// A `WP_Error` object as the fakes carry it through a hook.
#[derive(Debug, Clone)]
pub struct FakeWpError(pub PluginError);

/// A `WP_Error` the fakes built with [`WpErrors::build`]: its constructor's arguments, data kept whole (it may hold
/// other built errors).
#[derive(Debug, Clone)]
pub struct FakeBuiltWpError {
    pub code: String,
    pub message: String,
    pub data: Option<HookValue>,
}

/// `is_wp_error()` over [`FakeWpError`] and [`FakeBuiltWpError`] payloads (firing `is_wp_error_instance` on `hooks`
/// when set, for a `WP_Error`), and `new WP_Error()`, which fires `wp_error_added` with `( $code, $message, $data )`
/// on `hooks` when set (the `''` default when there is no data).
#[derive(Default)]
pub struct FakeWpErrors {
    pub hooks: Option<Rc<FakeHooks>>,
}

impl WpErrors for FakeWpErrors {
    fn wp_error(&self, value: &dyn Any) -> Option<PluginError> {
        match value.downcast_ref::<HookValue>() {
            Some(HookValue::Opaque(object)) => {
                if let Some(e) = object.downcast_ref::<FakeWpError>() {
                    return Some(e.0.clone());
                }
                object
                    .downcast_ref::<FakeBuiltWpError>()
                    .map(|e| PluginError {
                        code: e.code.clone(),
                        message: e.message.clone(),
                        data: e
                            .data
                            .as_ref()
                            .and_then(|d| from_hook_value(d).ok())
                            .unwrap_or(PhpValue::Null),
                    })
            }
            _ => None,
        }
    }

    fn build(
        &self,
        code: &str,
        message: &str,
        data: Option<HookValue>,
    ) -> Result<HookValue, PluginError> {
        if let Some(hooks) = &self.hooks {
            hooks
                .do_action(
                    &HookName::from("wp_error_added"),
                    vec![
                        HookValue::Str(code.to_owned()),
                        HookValue::Str(message.to_owned()),
                        data.clone().unwrap_or(HookValue::Str(String::new())),
                    ],
                )
                .map_err(|e| PluginError {
                    code: speedyspec_wp_plugins_contracts::PHP_EXCEPTION_CODE.to_owned(),
                    message: e.message,
                    data: PhpValue::Null,
                })?;
        }
        Ok(HookValue::Opaque(Rc::new(FakeBuiltWpError {
            code: code.to_owned(),
            message: message.to_owned(),
            data,
        })))
    }

    fn is_wp_error(&self, value: &HookValue) -> Result<bool, PluginError> {
        let is = match value {
            HookValue::Opaque(o) => o.is::<FakeWpError>() || o.is::<FakeBuiltWpError>(),
            _ => false,
        };
        if is && let Some(hooks) = &self.hooks {
            hooks
                .do_action(&HookName::from("is_wp_error_instance"), vec![value.clone()])
                .map_err(|e| PluginError {
                    code: speedyspec_wp_plugins_contracts::PHP_EXCEPTION_CODE.to_owned(),
                    message: e.message,
                    data: PhpValue::Null,
                })?;
        }
        Ok(is)
    }
}

// ---------------------------------------------------------------------------------------------------------------
// Fixtures.
// ---------------------------------------------------------------------------------------------------------------

pub struct Site {
    pub root: PathBuf,
}

impl Site {
    pub fn new() -> Self {
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        let root = std::env::temp_dir().join(format!(
            "speedyspec-wp-plugins-state-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, AtomicOrdering::Relaxed)
        ));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(root.join("plugins")).unwrap();
        fs::create_dir_all(root.join("mu-plugins")).unwrap();
        Self { root }
    }

    pub fn write(&self, relative: &str, contents: &str) {
        let path = self.root.join("plugins").join(relative);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, contents).unwrap();
    }

    pub fn dirs(&self) -> Dirs {
        Dirs {
            plugins: self.root.join("plugins"),
            must_use: self.root.join("mu-plugins"),
            content: self.root.clone(),
        }
    }
}

impl Drop for Site {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.root);
    }
}

pub fn plugin(name: &str, extra: &str) -> String {
    format!("<?php\n/**\n * Plugin Name: {name}\n * Version: 1.0\n{extra} */\n")
}

pub fn list(items: &[&str]) -> HookValue {
    HookValue::Array(
        items
            .iter()
            .enumerate()
            .map(|(i, s)| (Key::Int(i as i64), HookValue::Str((*s).to_owned())))
            .collect(),
    )
}

pub fn map(items: &[(&str, i64)]) -> HookValue {
    HookValue::Array(
        items
            .iter()
            .map(|(k, v)| (Key::Str((*k).to_owned()), HookValue::Int(*v)))
            .collect(),
    )
}
