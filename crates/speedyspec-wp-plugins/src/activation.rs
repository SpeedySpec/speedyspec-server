//! Activation: `activate_plugin()`, `activate_plugins()`, `deactivate_plugins()`, `validate_active_plugins()` and
//! `resume_plugin()` (wp-admin/includes/plugin.php, WordPress 7.2-RC2, lines 647–873 and 2615–2650), in RC2's order.
//!
//! Patterns: [`Activation`] is a Service Layer over [`State`] (the option reads and writes, `validate_plugin()`,
//! `validate_plugin_requirements()`) and the [`PluginCode`] gateway (the capture, the scrape and the activation
//! hooks). `activate_plugin()` picks the [`ActiveList`] Strategy where RC2 branches on `$network_wide`: the
//! [`SiteList`] or the [`NetworkMap`] answers "already active?" and takes the new entry.
//!
//! Plugin code that fails (a fatal, a throwable, an `exit`) ends the request in WordPress, so the service returns
//! [`ActivationError::Code`] at once: no option is written after it and the capture is left open, as PHP leaves its
//! output buffer, for the caller's guard to unwind. A hook or option callback that throws, outside the plugin code,
//! comes back as [`ActivationError::Plugin`] coded by [`State::plugin_error`], also at once.
//!
//! `WP_Error` objects keep RC2's identity and order: the requirements filter's own object returns untouched
//! ([`ActivationError::WpError`]), and `activate_plugins()` builds each plugin's `WP_Error` through
//! [`WpErrors::build`](crate::WpErrors::build) in that plugin's turn, so `wp_error_added` fires where RC2 fires it.

use std::fmt;
use std::rc::Rc;

use speedyspec_php_serialize::semantics::{to_array, to_array_key, to_php_string};
use speedyspec_php_serialize::{PhpKey, PhpValue, to_hook_value};
use speedyspec_wp_hooks_contracts::{HookName, HookValue, Key};
use speedyspec_wp_plugins_contracts::{
    CodeFailure, PluginCode, PluginError, PluginFile, PluginState,
};

use crate::requirements::Requirements;
use crate::state::{
    ACTIVE_PLUGINS, ACTIVE_SITEWIDE_PLUGINS, ActiveList, NetworkMap, SiteList, State, StateError,
    slug,
};
use crate::version::php_trim;

/// How an activation or a resume failed.
#[derive(Debug, Clone)]
pub enum ActivationError {
    /// WordPress's `WP_Error` (`plugin_not_found`, `unexpected_output`, `plugins_invalid`,
    /// `could_not_resume_plugin`, …), or a hook or option throw coded as the driving ports report it.
    Plugin(PluginError),
    /// A `WP_Error` object as PHP holds it, opaque, to hand back whole: the one the `validate_plugin_requirements`
    /// filter returned (all its codes, and no new `wp_error_added`), or `plugins_invalid` built where RC2 builds it,
    /// its data the array of each plugin's `WP_Error`, each built in that plugin's turn.
    WpError(HookValue),
    /// The plugin's code failed: a fatal, a throwable or an `exit`, as the runtime reported it, for the caller to
    /// rethrow.
    Code(CodeFailure),
}

impl fmt::Display for ActivationError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ActivationError::Plugin(e) => f.write_str(&e.message),
            ActivationError::WpError(_) => f.write_str("a WP_Error object"),
            ActivationError::Code(e) => f.write_str(&e.message),
        }
    }
}

impl std::error::Error for ActivationError {}

/// `add_query_arg( $key, $value, $url )`, as `activate_plugins()` builds each plugin's redirect (a domain-local
/// port, as [`Basenames`](crate::Basenames) is: the plugins contracts have no URL helper). The PHP layer answers it
/// with WordPress's own function.
pub trait QueryArgs {
    /// The URL with the query argument set.
    ///
    /// Hooks inside: `wp_parse_str` (through `wp_parse_str()` on the URL's query). A throw from a callback comes
    /// back as `Err`, coded as the driving ports report it.
    fn add_query_arg(&self, key: &str, value: &str, url: &str) -> Result<String, PluginError>;
}

/// What activation runs through.
pub struct ActivationDeps {
    /// The options, the environment, the paused plugins, `validate_plugin()` and the requirements.
    pub state: Rc<State>,
    /// The capture, the scrape and the activation hooks.
    pub code: Rc<dyn PluginCode>,
    /// `add_query_arg()`.
    pub query_args: Rc<dyn QueryArgs>,
}

/// Activating, deactivating and resuming plugins.
pub struct Activation {
    state: Rc<State>,
    code: Rc<dyn PluginCode>,
    query_args: Rc<dyn QueryArgs>,
}

/// Why a step stopped before RC2's function returned: a throw (outside the plugin code) or the plugin code's
/// failure. Either propagates at once.
enum Stop {
    Thrown(StateError),
    Code(CodeFailure),
}

impl From<StateError> for Stop {
    fn from(e: StateError) -> Self {
        Stop::Thrown(e)
    }
}

/// PHP's `empty()` on a string.
fn empty(text: &str) -> bool {
    text.is_empty() || text == "0"
}

/// What `activate_plugin()` returned instead of `null`: a `WP_Error` the domain describes (built by the caller, or
/// by [`WpErrors::build`](crate::WpErrors::build) in `activate_plugins()`), or the requirements filter's own object.
enum Refusal {
    Error(PluginError),
    Object(HookValue),
}

impl From<Refusal> for ActivationError {
    fn from(refusal: Refusal) -> Self {
        match refusal {
            Refusal::Error(e) => ActivationError::Plugin(e),
            Refusal::Object(o) => ActivationError::WpError(o),
        }
    }
}

/// An array key as the hooks carry it.
fn hook_key(text: &str) -> Key {
    match to_array_key(&PhpValue::Str(text.as_bytes().to_vec())) {
        Some(PhpKey::Int(i)) => Key::Int(i),
        _ => Key::Str(text.to_owned()),
    }
}

impl Activation {
    /// Activation over its ports.
    #[must_use]
    pub fn new(deps: ActivationDeps) -> Self {
        Self {
            state: deps.state,
            code: deps.code,
            query_args: deps.query_args,
        }
    }

    /// A stop as the driving ports report it.
    fn report(&self, stop: Stop) -> ActivationError {
        match stop {
            Stop::Thrown(e) => ActivationError::Plugin(self.state.plugin_error(&e)),
            Stop::Code(e) => ActivationError::Code(e),
        }
    }

    /// `activate_plugin( $plugin, $redirect, $network_wide, $silent )`.
    ///
    /// Hooks inside, in RC2's order: the option read of `active_sitewide_plugins` (a multisite activation that is
    /// network-wide, or network-only by its header, which `get_plugin_data()`'s hooks decide) or `active_plugins`;
    /// `get_plugins()`'s and `validate_plugin_requirements()`'s; then, for a plugin not yet active, the redirect,
    /// the plugin's own load-time code, `activate_plugin` and `activate_{$plugin}` (unless silent), the option
    /// read and write, and `activated_plugin` (unless silent).
    pub fn activate(
        &self,
        plugin: &str,
        redirect: &str,
        network_wide: bool,
        silent: bool,
    ) -> Result<(), ActivationError> {
        match self.activate_plugin(plugin, redirect, network_wide, silent) {
            Ok(Ok(())) => Ok(()),
            Ok(Err(refusal)) => Err(refusal.into()),
            Err(stop) => Err(self.report(stop)),
        }
    }

    /// `activate_plugin()`: the inner `Err` is its `WP_Error` return.
    fn activate_plugin(
        &self,
        plugin: &str,
        redirect: &str,
        mut network_wide: bool,
        silent: bool,
    ) -> Result<Result<(), Refusal>, Stop> {
        let state = &*self.state;
        let deps = &state.deps;
        let plugin = deps.paths.basename(php_trim(plugin));

        let current =
            if deps.env.is_multisite() && (network_wide || state.is_network_only(&plugin)?) {
                network_wide = true;
                let current = state.network_map(true)?.value().clone();
                deps.env.mark_network_request();
                current
            } else {
                state.site_list()?.value().clone()
            };

        let file = match state.validate(&plugin)? {
            Ok(file) => file,
            Err(error) => return Ok(Err(Refusal::Error(error))),
        };
        // is_wp_error( $requirements ): an unmet check is RC2's WP_Error; a filter's WP_Error returns as it is.
        match state.validate_requirements(&plugin)? {
            Requirements::Unmet(error) => return Ok(Err(Refusal::Error(error))),
            Requirements::Filtered(object @ HookValue::Opaque(_))
                if deps.wp_errors.wp_error(&object).is_some() =>
            {
                return Ok(Err(Refusal::Object(object)));
            }
            Requirements::Filtered(_) => {}
        }

        // The Strategy RC2 picks by $network_wide, over whichever option it read: isset() or in_array().
        let current: Box<dyn ActiveList> = if network_wide {
            Box::new(NetworkMap::new(current))
        } else {
            Box::new(SiteList::new(current))
        };
        if current.contains(plugin.as_bytes())? {
            return Ok(Ok(()));
        }

        if !empty(redirect) {
            // We'll override this later if the plugin can be included without fatal error.
            deps.env
                .redirect_on_error(redirect, &format!("plugin-activation-error_{plugin}"));
        }

        self.code.start_capture();
        self.code.scrape(&file).map_err(Stop::Code)?;

        let path = PhpValue::Str(plugin.as_bytes().to_vec());
        if !silent {
            self.fire(
                "activate_plugin",
                vec![path.clone(), PhpValue::Bool(network_wide)],
            )?;
            self.fire(
                &format!("activate_{plugin}"),
                vec![PhpValue::Bool(network_wide)],
            )?;
        }

        let mut current: Box<dyn ActiveList> = if network_wide {
            Box::new(state.network_map(true)?)
        } else {
            Box::new(state.site_list()?)
        };
        current.add(plugin.as_bytes(), deps.env.now())?;
        self.store(network_wide, &*current)?;

        if !silent {
            self.fire("activated_plugin", vec![path, PhpValue::Bool(network_wide)])?;
        }

        // ob_get_length() > 0: ob_get_clean() and report it; otherwise ob_end_clean().
        let output = self.code.finish_capture();
        if !output.is_empty() {
            return Ok(Err(Refusal::Error(PluginError {
                code: "unexpected_output".to_owned(),
                message: state.translate("The plugin generated unexpected output."),
                data: PhpValue::Str(output),
            })));
        }
        Ok(Ok(()))
    }

    /// `do_action()` through the plugin code gateway.
    fn fire(&self, hook: &str, args: Vec<PhpValue>) -> Result<(), Stop> {
        self.code.fire(hook, args).map_err(Stop::Code)
    }

    /// `update_site_option( 'active_sitewide_plugins', … )` or `update_option( 'active_plugins', … )`.
    fn store(&self, network_wide: bool, list: &dyn ActiveList) -> Result<(), StateError> {
        let deps = &self.state.deps;
        let value = to_hook_value(list.value());
        if network_wide {
            deps.network
                .update_network_option(None, ACTIVE_SITEWIDE_PLUGINS, value)?;
        } else {
            deps.options
                .update_option(ACTIVE_PLUGINS, value, HookValue::Null)?;
        }
        Ok(())
    }

    /// `activate_plugins( $plugins, $redirect, $network_wide, $silent )`: each plugin through
    /// [`Activation::activate`], its redirect given `plugin=` by `add_query_arg()` (cumulatively, as RC2 reassigns
    /// `$redirect`). Each refusal becomes a `WP_Error` object in that plugin's turn ([`WpErrors::build`](crate::WpErrors::build), or the
    /// requirements filter's own object), kept under its plugin path; any make `plugins_invalid` ("One of the
    /// plugins is invalid."), built last with that array as its data and returned as [`ActivationError::WpError`].
    /// A throw or a code failure stops at once.
    ///
    /// Hooks inside: [`Activation::activate`]'s for each plugin, `add_query_arg()`'s when redirecting, and
    /// `wp_error_added` for each `WP_Error` built.
    pub fn activate_many(
        &self,
        plugins: &[String],
        redirect: &str,
        network_wide: bool,
        silent: bool,
    ) -> Result<(), ActivationError> {
        let mut redirect = redirect.to_owned();
        let wp_errors = &self.state.deps.wp_errors;
        let mut errors: Vec<(Key, HookValue)> = Vec::new();
        for plugin in plugins {
            if !empty(&redirect) {
                redirect = self
                    .query_args
                    .add_query_arg("plugin", plugin, &redirect)
                    .map_err(ActivationError::Plugin)?;
            }
            match self.activate_plugin(plugin, &redirect, network_wide, silent) {
                Ok(Ok(())) => {}
                Ok(Err(refusal)) => {
                    // RC2's activate_plugin() constructs the WP_Error as it returns, before the next plugin.
                    let object = match refusal {
                        Refusal::Object(object) => object,
                        Refusal::Error(e) => {
                            let data =
                                (!matches!(e.data, PhpValue::Null)).then(|| to_hook_value(&e.data));
                            wp_errors
                                .build(&e.code, &e.message, data)
                                .map_err(ActivationError::Plugin)?
                        }
                    };
                    let key = hook_key(plugin);
                    match errors.iter_mut().find(|(k, _)| *k == key) {
                        Some(slot) => slot.1 = object,
                        None => errors.push((key, object)),
                    }
                }
                Err(stop) => return Err(self.report(stop)),
            }
        }
        if errors.is_empty() {
            return Ok(());
        }
        let message = self.state.translate("One of the plugins is invalid.");
        let object = wp_errors
            .build("plugins_invalid", &message, Some(HookValue::Array(errors)))
            .map_err(ActivationError::Plugin)?;
        Err(ActivationError::WpError(object))
    }

    /// `deactivate_plugins( $plugins, $silent, $network_wide )`.
    ///
    /// Hooks inside: for each active plugin, the option reads of `is_plugin_active()` and
    /// `is_plugin_active_for_network()`, then (unless silent) `deactivate_plugin`, `deactivate_{$plugin}` and
    /// `deactivated_plugin` with `( $plugin, $network_deactivating )`; in recovery mode the paused-extension
    /// storage's; then one write of `active_plugins` and one of `active_sitewide_plugins`, each when it changed.
    /// A throw comes back as `Err`, coded by [`State::plugin_error`].
    pub fn deactivate(
        &self,
        plugins: &[String],
        silent: bool,
        network_wide: Option<bool>,
    ) -> Result<(), PluginError> {
        let plugins = PhpValue::Array(
            (0i64..)
                .zip(plugins)
                .map(|(i, p)| (PhpKey::Int(i), PhpValue::Str(p.as_bytes().to_vec())))
                .collect(),
        );
        self.state
            .deactivate(&plugins, silent, network_wide)
            .map_err(|thrown| self.state.plugin_error(&thrown))
    }

    /// `validate_active_plugins()`, which deactivates each invalid plugin through `deactivate_plugins( $plugin,
    /// true )`: [`PluginState::validate_active`].
    pub fn validate_active(&self) -> Result<Vec<(String, PluginError)>, PluginError> {
        PluginState::validate_active(&*self.state)
    }

    /// `resume_plugin( $plugin, $redirect )`: with a redirect, points it at the error screen and loads the plugin
    /// once (its output dropped); then removes the plugin's paused entry, `could_not_resume_plugin` ("Could not
    /// resume the plugin.") when the storage answers `false`. The path is used as given, as RC2 does.
    ///
    /// Hooks inside: with a redirect, the plugin's own load-time code; then the paused-extension storage's.
    pub fn resume(&self, plugin: &str, redirect: &str) -> Result<(), ActivationError> {
        let deps = &self.state.deps;
        if !empty(redirect) {
            deps.env
                .redirect_on_error(redirect, &format!("plugin-resume-error_{plugin}"));
            self.code.start_capture();
            self.code
                .scrape(&PluginFile::from_validated(plugin.to_owned()))
                .map_err(ActivationError::Code)?;
            // ob_clean(): the output is dropped and the capture stays open, as RC2 leaves its buffer.
            self.code.discard_capture();
        }
        match deps.paused.delete(slug(plugin)) {
            Err(thrown) => Err(ActivationError::Plugin(thrown)),
            Ok(false) => Err(ActivationError::Plugin(
                self.state
                    .wp_error("could_not_resume_plugin", "Could not resume the plugin."),
            )),
            Ok(true) => Ok(()),
        }
    }
}

impl State {
    /// `deactivate_plugins( $plugins, $silent, $network_wide )` for any value PHP passes it (`(array) $plugins`),
    /// as [`Activation::deactivate`] and `validate_active_plugins()` call it.
    pub(crate) fn deactivate(
        &self,
        plugins: &PhpValue,
        silent: bool,
        network_wide: Option<bool>,
    ) -> Result<(), StateError> {
        let deps = &self.deps;
        let mut network_current = if deps.env.is_multisite() {
            Some(self.network_map(true)?)
        } else {
            None
        };
        let mut current = self.site_list()?;
        let (mut do_blog, mut do_network) = (false, false);

        for (_, plugin) in to_array(plugins.clone()) {
            let plugin = deps
                .paths
                .basename(php_trim(&String::from_utf8_lossy(&to_php_string(&plugin))));
            if !self.is_active(&plugin)? {
                continue;
            }

            let network_deactivating =
                network_wide != Some(false) && self.is_active_for_network(&plugin)?;
            let path = HookValue::Str(plugin.clone());
            if !silent {
                self.action(
                    "deactivate_plugin",
                    vec![path.clone(), HookValue::Bool(network_deactivating)],
                )?;
            }

            if network_wide != Some(false) {
                if self.is_active_for_network(&plugin)? {
                    do_network = true;
                    if let Some(map) = network_current.as_mut() {
                        map.remove(plugin.as_bytes())?;
                    }
                } else if network_wide == Some(true) {
                    continue;
                }
            }

            if network_wide != Some(true) && current.remove(plugin.as_bytes())? {
                do_blog = true;
            }

            if do_blog && deps.paused.is_recovery_mode() {
                deps.paused
                    .delete(slug(&plugin))
                    .map_err(StateError::Port)?;
            }

            if !silent {
                self.action(
                    &format!("deactivate_{plugin}"),
                    vec![HookValue::Bool(network_deactivating)],
                )?;
                self.action(
                    "deactivated_plugin",
                    vec![path, HookValue::Bool(network_deactivating)],
                )?;
            }
        }

        if do_blog {
            deps.options.update_option(
                ACTIVE_PLUGINS,
                to_hook_value(current.value()),
                HookValue::Null,
            )?;
        }
        if do_network && let Some(map) = network_current {
            deps.network.update_network_option(
                None,
                ACTIVE_SITEWIDE_PLUGINS,
                to_hook_value(map.value()),
            )?;
        }
        Ok(())
    }

    /// `do_action( $hook, ...$args )`.
    fn action(&self, hook: &str, args: Vec<HookValue>) -> Result<(), StateError> {
        Ok(self.deps.hooks.do_action(&HookName::from(hook), args)?)
    }
}
