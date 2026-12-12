//! [`KeptGate`], the proxy that holds the plugin domain to WordPress's first-throw rule for the ports it writes and
//! fires hooks through.
//!
//! WordPress stops at the first throw. A throw that an infallible port kept (ruling R19: a `gettext` callback inside
//! `validate_plugin()`'s message, the `wp_redirect` filter of `activate_plugin()`'s error redirect) lets the domain
//! run on to its answer, which the native then drops for the kept throw. So, while a throw is kept, nothing the
//! domain does after it may reach PHP in a way RC2 would not: no option is written, no action fires, no filter runs.
//! The domain is handed its Hook API, options, network options, `WP_Error`, diagnostics and kses ports through this
//! gate (and the plugin ports through [`crate::container_port::ContainerPort`], which applies the same rule), so the
//! rule holds in one place for every path that runs under `pending::run`, whichever adapter is bound.
//!
//! While a throw is kept:
//! - writes (`add_option`, `update_option`, `delete_option` and their network forms) answer `false` and write
//!   nothing;
//! - actions (`do_action`, `do_action_ref_array`, `do_action_deprecated`) fire nothing, and `skip_if_empty` answers
//!   `true` without counting the run;
//! - filters (`apply_filters`, the kses filters) answer their input unchanged;
//! - `new WP_Error()` builds nothing (its constructor fires `wp_error_added`): `build` answers `null`, and
//!   `is_wp_error` answers `false` without firing `is_wp_error_instance`;
//! - the diagnostics (`_deprecated_function()` and the rest fire their `*_run` actions) report nothing.
//!
//! Reads pass through (`get_option`, `get_network_option`, `has_filter`, reading a `WP_Error`): they write nothing,
//! and the domain needs their answers to reach its own answer, which the native drops anyway. The option reads'
//! own filters (`pre_option_*`, `option_*`) still run inside the options API; that is the one place a callback can
//! still be reached, and it changes no state. Hook registration (`add_filter`, `remove_filter`) also passes: the
//! domain registers nothing.
//!
//! Patterns: Proxy (a protection proxy over each port).

use std::any::Any;
use std::rc::Rc;

use speedyspec_wp_hooks_contracts::{
    Callback, CallbackId, Count, HasFilterResult, HookApi, HookError, HookName, HookValue,
};
use speedyspec_wp_kses_contracts::{AllowedSpec, Kses, KsesError, Protocols};
use speedyspec_wp_options_contracts::{NetworkOptions, Options, OptionsError};
use speedyspec_wp_plugins::WpErrors;
use speedyspec_wp_plugins_contracts::PluginError;
use speedyspec_wp_text_contracts::{Diagnostics, ErrorLevel, TextError};

use crate::adapters::pending;

/// `port`, refused every write, action and filter while a throw is kept (see the module).
pub(crate) struct KeptGate<P: ?Sized>(Rc<P>);

impl<P: ?Sized> KeptGate<P> {
    /// `port` behind the gate.
    pub(crate) fn new(port: Rc<P>) -> Rc<KeptGate<P>> {
        Rc::new(KeptGate(port))
    }
}

impl HookApi for KeptGate<dyn HookApi> {
    fn skip_if_empty(&self, hook: &HookName, count: Count) -> Result<bool, HookError> {
        if pending::is_kept() {
            return Ok(true);
        }
        self.0.skip_if_empty(hook, count)
    }

    fn add_filter(
        &self,
        hook: &HookName,
        callback: Callback,
        priority: &HookValue,
        accepted_args: i64,
    ) -> Result<bool, HookError> {
        self.0.add_filter(hook, callback, priority, accepted_args)
    }

    fn has_filter(
        &self,
        hook: &HookName,
        callback: Option<&CallbackId>,
        priority: Option<i64>,
    ) -> Result<HasFilterResult, HookError> {
        self.0.has_filter(hook, callback, priority)
    }

    fn remove_filter(
        &self,
        hook: &HookName,
        callback: CallbackId,
        priority: &HookValue,
    ) -> Result<bool, HookError> {
        self.0.remove_filter(hook, callback, priority)
    }

    fn apply_filters(
        &self,
        hook: &HookName,
        value: HookValue,
        args: Vec<HookValue>,
    ) -> Result<HookValue, HookError> {
        if pending::is_kept() {
            return Ok(value);
        }
        self.0.apply_filters(hook, value, args)
    }

    fn do_action(&self, hook: &HookName, args: Vec<HookValue>) -> Result<(), HookError> {
        if pending::is_kept() {
            return Ok(());
        }
        self.0.do_action(hook, args)
    }

    fn do_action_ref_array(&self, hook: &HookName, args: Vec<HookValue>) -> Result<(), HookError> {
        if pending::is_kept() {
            return Ok(());
        }
        self.0.do_action_ref_array(hook, args)
    }

    fn do_action_deprecated(
        &self,
        hook: &HookName,
        args: Vec<HookValue>,
        version: &HookValue,
        replacement: &HookValue,
        message: &HookValue,
    ) -> Result<(), HookError> {
        if pending::is_kept() {
            return Ok(());
        }
        self.0
            .do_action_deprecated(hook, args, version, replacement, message)
    }
}

impl Options for KeptGate<dyn Options> {
    fn get_option(
        &self,
        name: &str,
        default: Option<HookValue>,
    ) -> Result<HookValue, OptionsError> {
        self.0.get_option(name, default)
    }

    fn add_option(
        &self,
        name: &str,
        value: HookValue,
        deprecated: HookValue,
        autoload: HookValue,
    ) -> Result<bool, OptionsError> {
        if pending::is_kept() {
            return Ok(false);
        }
        self.0.add_option(name, value, deprecated, autoload)
    }

    fn update_option(
        &self,
        name: &str,
        value: HookValue,
        autoload: HookValue,
    ) -> Result<bool, OptionsError> {
        if pending::is_kept() {
            return Ok(false);
        }
        self.0.update_option(name, value, autoload)
    }

    fn delete_option(&self, name: &str) -> Result<bool, OptionsError> {
        if pending::is_kept() {
            return Ok(false);
        }
        self.0.delete_option(name)
    }
}

impl NetworkOptions for KeptGate<dyn NetworkOptions> {
    fn get_network_option(
        &self,
        network_id: Option<u64>,
        name: &str,
        default: Option<HookValue>,
    ) -> Result<HookValue, OptionsError> {
        self.0.get_network_option(network_id, name, default)
    }

    fn add_network_option(
        &self,
        network_id: Option<u64>,
        name: &str,
        value: HookValue,
    ) -> Result<bool, OptionsError> {
        if pending::is_kept() {
            return Ok(false);
        }
        self.0.add_network_option(network_id, name, value)
    }

    fn update_network_option(
        &self,
        network_id: Option<u64>,
        name: &str,
        value: HookValue,
    ) -> Result<bool, OptionsError> {
        if pending::is_kept() {
            return Ok(false);
        }
        self.0.update_network_option(network_id, name, value)
    }

    fn delete_network_option(
        &self,
        network_id: Option<u64>,
        name: &str,
    ) -> Result<bool, OptionsError> {
        if pending::is_kept() {
            return Ok(false);
        }
        self.0.delete_network_option(network_id, name)
    }
}

impl WpErrors for KeptGate<dyn WpErrors> {
    fn wp_error(&self, value: &dyn Any) -> Option<PluginError> {
        self.0.wp_error(value)
    }

    fn build(
        &self,
        code: &str,
        message: &str,
        data: Option<HookValue>,
    ) -> Result<HookValue, PluginError> {
        if pending::is_kept() {
            return Ok(HookValue::Null);
        }
        self.0.build(code, message, data)
    }

    fn is_wp_error(&self, value: &HookValue) -> Result<bool, PluginError> {
        if pending::is_kept() {
            return Ok(false);
        }
        self.0.is_wp_error(value)
    }
}

impl Diagnostics for KeptGate<dyn Diagnostics> {
    fn deprecated_function(
        &self,
        function: &str,
        version: &str,
        replacement: &str,
    ) -> Result<(), TextError> {
        if pending::is_kept() {
            return Ok(());
        }
        self.0.deprecated_function(function, version, replacement)
    }

    fn deprecated_argument(
        &self,
        function: &str,
        version: &str,
        message: &str,
    ) -> Result<(), TextError> {
        if pending::is_kept() {
            return Ok(());
        }
        self.0.deprecated_argument(function, version, message)
    }

    fn trigger_error(
        &self,
        function: &str,
        message: &str,
        level: ErrorLevel,
    ) -> Result<(), TextError> {
        if pending::is_kept() {
            return Ok(());
        }
        self.0.trigger_error(function, message, level)
    }
}

impl Kses for KeptGate<dyn Kses> {
    fn kses(
        &self,
        content: &[u8],
        allowed: &AllowedSpec,
        protocols: Option<&Protocols>,
    ) -> Result<Vec<u8>, KsesError> {
        if pending::is_kept() {
            return Ok(content.to_vec());
        }
        self.0.kses(content, allowed, protocols)
    }

    fn one_attr(&self, attr: &[u8], element: &[u8]) -> Result<Vec<u8>, KsesError> {
        if pending::is_kept() {
            return Ok(attr.to_vec());
        }
        self.0.one_attr(attr, element)
    }

    fn post(&self, data: &[u8]) -> Result<Vec<u8>, KsesError> {
        if pending::is_kept() {
            return Ok(data.to_vec());
        }
        self.0.post(data)
    }

    fn data(&self, data: &[u8]) -> Result<Vec<u8>, KsesError> {
        if pending::is_kept() {
            return Ok(data.to_vec());
        }
        self.0.data(data)
    }
}
