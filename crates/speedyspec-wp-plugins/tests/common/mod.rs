//! Fakes the plugin tests share and the contracts' `testing` module doesn't have: the object cache, the Hook API,
//! the diagnostics port and PHP throwables.

// Each test binary uses its own subset.
#![allow(dead_code)]

use std::cell::RefCell;
use std::rc::Rc;

use speedyspec_wp_hooks_contracts::{
    Callback, CallbackId, Count, HasFilterResult, HookApi, HookError, HookName, HookValue, Key,
};
use speedyspec_wp_object_cache_contracts::{ObjectCache, ObjectCacheError};
use speedyspec_wp_plugins::Throwables;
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
    fn do_action(&self, hook: &HookName, _args: Vec<HookValue>) -> Result<(), HookError> {
        self.log
            .borrow_mut()
            .push(format!("action {}", text(hook.value())));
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
