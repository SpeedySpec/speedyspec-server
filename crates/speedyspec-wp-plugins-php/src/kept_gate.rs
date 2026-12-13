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
//! - the diagnostics (`_deprecated_function()` and the rest fire their `*_run` actions) report nothing;
//! - option reads (`get_option`, `get_network_option`) answer the caller's default, or `false` when none is given (as
//!   `get_option()` does), without calling the options API: its `pre_option_*`, `default_option_*` and `option_*`
//!   filters (and the `pre_site_option_*`, `default_site_option_*` and `site_option_*` network forms) run plugin
//!   callbacks, which RC2 never reaches after the throw. The native drops the domain's answer, and every write and
//!   action behind it is gated, so the value the domain sees has no effect. Reads before a throw are unchanged.
//!
//! Other reads pass through (`has_filter`, reading a `WP_Error`): they run no callbacks, and the domain needs their
//! answers to reach its own answer, which the native drops anyway. Hook registration (`add_filter`,
//! `remove_filter`) also passes: the domain registers nothing. The object cache is not gated: the built-in cache runs
//! no callbacks, so it is reached only if a PHP persistent object-cache drop-in is installed, whose
//! `wp_cache_get`/`wp_cache_set` inside `get_plugins()` would still run after a throw (parked).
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

/// `port`, refused every write, action, filter and option read while a throw is kept (see the module).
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

/// What an option read answers after a kept throw, without calling the options API (whose `pre_option_*`,
/// `default_option_*` and `option_*` filters would run plugin callbacks RC2 never reaches): the caller's default, or
/// `false`, `get_option()`'s and `get_network_option()`'s own default when none is given.
fn after_throw(default: Option<HookValue>) -> HookValue {
    default.unwrap_or(HookValue::Bool(false))
}

impl Options for KeptGate<dyn Options> {
    fn get_option(
        &self,
        name: &str,
        default: Option<HookValue>,
    ) -> Result<HookValue, OptionsError> {
        if pending::is_kept() {
            return Ok(after_throw(default));
        }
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
        if pending::is_kept() {
            return Ok(after_throw(default));
        }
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

#[cfg(test)]
mod tests {
    use std::cell::RefCell;

    use speedyspec_php::native::NativeError;

    use super::*;

    /// The options API behind the gate: logs every read it is asked for and answers a stored value.
    #[derive(Default)]
    struct LoggingOptions(RefCell<Vec<String>>);

    fn stored() -> HookValue {
        HookValue::Str("stored".into())
    }

    impl Options for LoggingOptions {
        fn get_option(
            &self,
            name: &str,
            _default: Option<HookValue>,
        ) -> Result<HookValue, OptionsError> {
            self.0.borrow_mut().push(format!("get_option {name}"));
            Ok(stored())
        }

        fn add_option(
            &self,
            _: &str,
            _: HookValue,
            _: HookValue,
            _: HookValue,
        ) -> Result<bool, OptionsError> {
            unreachable!("only reads are asked")
        }

        fn update_option(&self, _: &str, _: HookValue, _: HookValue) -> Result<bool, OptionsError> {
            unreachable!("only reads are asked")
        }

        fn delete_option(&self, _: &str) -> Result<bool, OptionsError> {
            unreachable!("only reads are asked")
        }
    }

    impl NetworkOptions for LoggingOptions {
        fn get_network_option(
            &self,
            _network_id: Option<u64>,
            name: &str,
            _default: Option<HookValue>,
        ) -> Result<HookValue, OptionsError> {
            self.0
                .borrow_mut()
                .push(format!("get_network_option {name}"));
            Ok(stored())
        }

        fn add_network_option(
            &self,
            _: Option<u64>,
            _: &str,
            _: HookValue,
        ) -> Result<bool, OptionsError> {
            unreachable!("only reads are asked")
        }

        fn update_network_option(
            &self,
            _: Option<u64>,
            _: &str,
            _: HookValue,
        ) -> Result<bool, OptionsError> {
            unreachable!("only reads are asked")
        }

        fn delete_network_option(&self, _: Option<u64>, _: &str) -> Result<bool, OptionsError> {
            unreachable!("only reads are asked")
        }
    }

    /// One logging options API behind both gates.
    struct Gates {
        inner: Rc<LoggingOptions>,
        options: Rc<KeptGate<dyn Options>>,
        network: Rc<KeptGate<dyn NetworkOptions>>,
    }

    fn gates() -> Gates {
        let inner = Rc::new(LoggingOptions::default());
        let options: Rc<dyn Options> = inner.clone();
        let network: Rc<dyn NetworkOptions> = inner.clone();
        Gates {
            inner,
            options: KeptGate::new(options),
            network: KeptGate::new(network),
        }
    }

    #[test]
    fn a_read_after_a_kept_throw_answers_the_default_and_asks_nothing() {
        pending::reset();
        let Gates {
            inner,
            options,
            network,
        } = gates();
        let answer = pending::run(|| {
            pending::keep(NativeError::throw("RuntimeException", "gettext refused"));
            // WordPress's get_option() default is false when none is given.
            assert_eq!(
                options.get_option("active_plugins", None).ok(),
                Some(HookValue::Bool(false))
            );
            assert_eq!(
                options
                    .get_option("active_plugins", Some(HookValue::Null))
                    .ok(),
                Some(HookValue::Null)
            );
            assert_eq!(
                network
                    .get_network_option(None, "active_sitewide_plugins", None)
                    .ok(),
                Some(HookValue::Bool(false))
            );
            assert_eq!(
                network
                    .get_network_option(
                        Some(1),
                        "active_sitewide_plugins",
                        Some(HookValue::Str("fallback".into()))
                    )
                    .ok(),
                Some(HookValue::Str("fallback".into()))
            );
            Ok::<_, NativeError>(())
        });
        assert!(answer.is_err(), "the kept throw wins");
        assert!(
            inner.0.borrow().is_empty(),
            "the options API ran its filters after the throw: {:?}",
            inner.0.borrow()
        );
    }

    #[test]
    fn a_read_before_any_throw_passes_through() {
        pending::reset();
        let Gates {
            inner,
            options,
            network,
        } = gates();
        let answer = pending::run(|| {
            assert_eq!(
                options.get_option("active_plugins", None).ok(),
                Some(stored())
            );
            assert_eq!(
                network
                    .get_network_option(None, "active_sitewide_plugins", None)
                    .ok(),
                Some(stored())
            );
            Ok::<_, NativeError>(())
        });
        assert_eq!(answer, Ok(()));
        assert_eq!(
            *inner.0.borrow(),
            [
                "get_option active_plugins",
                "get_network_option active_sitewide_plugins"
            ]
        );
    }
}
