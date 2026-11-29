//! The Hook API and the options API as the query rules see them (Decorator).
//!
//! [`PhpValueHooks`] makes each `PhpValue` the rules carry in a hook value (a live object marker, a clause holding
//! one) a PHP value on the way into a callback, and carries each PHP object in an answer on the way out. Both
//! decorators keep the exception a PHP callback threw ([`park`](crate::adapters::park)), because the query
//! contracts report a failed hook by its message alone: the native function rethrows the very exception. Once one
//! is kept, every hook refuses, so the rules stop at their next hook, as WordPress stops where it was thrown.

use std::any::Any;
use std::rc::Rc;

use speedyspec_php_ext::Value;
use speedyspec_wp_hooks_contracts::{
    Callback, CallbackId, Count, HasFilterResult, HookApi, HookError, HookName, HookValue,
};
use speedyspec_wp_options_contracts::{Options, OptionsError};

use crate::adapters::{is_parked, park};
use crate::codec::{Thrown, hook_in, hook_out};

/// A conversion PHP failed: its exception is the payload the native function rethrows.
fn failed(thrown: Thrown) -> HookError {
    if let Some(exception) = &thrown.0 {
        park(exception.clone());
    }
    HookError {
        message: "a query value could not cross into PHP".into(),
        payload: thrown.0.map(|exception| Rc::new(exception) as Rc<dyn Any>),
    }
}

/// Keeps the PHP exception a failed hook carries.
fn kept(error: HookError) -> HookError {
    if let Some(exception) = error
        .payload
        .as_ref()
        .and_then(|p| p.downcast_ref::<Value>())
    {
        park(exception.clone());
    }
    error
}

/// Fails while an exception is kept; the native function rethrows it.
fn not_parked() -> Result<(), HookError> {
    if is_parked() {
        return Err(HookError::message(
            "a query hook failed: the work stops before the next hook",
        ));
    }
    Ok(())
}

fn into_php(args: Vec<HookValue>) -> Result<Vec<HookValue>, HookError> {
    args.into_iter()
        .map(|v| hook_in(v).map_err(failed))
        .collect()
}

/// The Hook API with the query rules' values converted at the edge.
pub struct PhpValueHooks {
    inner: Rc<dyn HookApi>,
}

impl PhpValueHooks {
    pub fn new(inner: Rc<dyn HookApi>) -> PhpValueHooks {
        PhpValueHooks { inner }
    }
}

impl HookApi for PhpValueHooks {
    fn skip_if_empty(&self, hook: &HookName, count: Count) -> Result<bool, HookError> {
        not_parked()?;
        self.inner.skip_if_empty(hook, count).map_err(kept)
    }

    fn add_filter(
        &self,
        hook: &HookName,
        callback: Callback,
        priority: &HookValue,
        accepted_args: i64,
    ) -> Result<bool, HookError> {
        not_parked()?;
        self.inner
            .add_filter(hook, callback, priority, accepted_args)
            .map_err(kept)
    }

    fn has_filter(
        &self,
        hook: &HookName,
        callback: Option<&CallbackId>,
        priority: Option<i64>,
    ) -> Result<HasFilterResult, HookError> {
        not_parked()?;
        self.inner
            .has_filter(hook, callback, priority)
            .map_err(kept)
    }

    fn remove_filter(
        &self,
        hook: &HookName,
        callback: CallbackId,
        priority: &HookValue,
    ) -> Result<bool, HookError> {
        not_parked()?;
        self.inner
            .remove_filter(hook, callback, priority)
            .map_err(kept)
    }

    fn apply_filters(
        &self,
        hook: &HookName,
        value: HookValue,
        args: Vec<HookValue>,
    ) -> Result<HookValue, HookError> {
        not_parked()?;
        let value = hook_in(value).map_err(failed)?;
        let out = self
            .inner
            .apply_filters(hook, value, into_php(args)?)
            .map_err(kept)?;
        hook_out(out).map_err(failed)
    }

    fn do_action(&self, hook: &HookName, args: Vec<HookValue>) -> Result<(), HookError> {
        not_parked()?;
        self.inner.do_action(hook, into_php(args)?).map_err(kept)
    }

    fn do_action_ref_array(&self, hook: &HookName, args: Vec<HookValue>) -> Result<(), HookError> {
        not_parked()?;
        self.inner
            .do_action_ref_array(hook, into_php(args)?)
            .map_err(kept)
    }

    fn do_action_deprecated(
        &self,
        hook: &HookName,
        args: Vec<HookValue>,
        version: &HookValue,
        replacement: &HookValue,
        message: &HookValue,
    ) -> Result<(), HookError> {
        not_parked()?;
        self.inner
            .do_action_deprecated(hook, into_php(args)?, version, replacement, message)
            .map_err(kept)
    }
}

/// The options API with a failed hook's exception kept (`pre_option_*` and `option_*` callbacks run inside
/// `get_option()`), for the native function to rethrow.
pub struct ParkingOptions {
    inner: Rc<dyn Options>,
}

impl ParkingOptions {
    pub fn new(inner: Rc<dyn Options>) -> ParkingOptions {
        ParkingOptions { inner }
    }
}

fn option_kept(error: OptionsError) -> OptionsError {
    match error {
        OptionsError::Hook(hook) => OptionsError::Hook(kept(hook)),
        other => other,
    }
}

impl Options for ParkingOptions {
    fn get_option(
        &self,
        name: &str,
        default: Option<HookValue>,
    ) -> Result<HookValue, OptionsError> {
        if is_parked() {
            return Err(OptionsError::Hook(HookError::message(
                "a query hook failed: the work stops before the next option",
            )));
        }
        self.inner.get_option(name, default).map_err(option_kept)
    }

    fn add_option(
        &self,
        name: &str,
        value: HookValue,
        deprecated: HookValue,
        autoload: HookValue,
    ) -> Result<bool, OptionsError> {
        self.inner
            .add_option(name, value, deprecated, autoload)
            .map_err(option_kept)
    }

    fn update_option(
        &self,
        name: &str,
        value: HookValue,
        autoload: HookValue,
    ) -> Result<bool, OptionsError> {
        self.inner
            .update_option(name, value, autoload)
            .map_err(option_kept)
    }

    fn delete_option(&self, name: &str) -> Result<bool, OptionsError> {
        self.inner.delete_option(name).map_err(option_kept)
    }
}
