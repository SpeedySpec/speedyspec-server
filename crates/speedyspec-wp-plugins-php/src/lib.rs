//! WordPress's plugin functions in PHP, native over the Rust plugin rules (`speedyspec-wp-plugins`) and header scan
//! (`speedyspec-wp-file-header`), as WordPress 7.2-RC2 has them.
//!
//! [`PluginsArea`] declares, in every worker, `get_file_data()` and `_cleanup_header_comment()` (functions.php), and
//! `plugin_basename()`, `wp_register_plugin_realpath()`, `plugin_dir_path()`, `register_activation_hook()`,
//! `register_deactivation_hook()` and `register_uninstall_hook()` (plugin.php). Hooks go through the Hook API
//! (`extra_{$context}_headers`, `activate_{$plugin}`, `deactivate_{$plugin}`) and `uninstall_plugins` through the
//! options API, both passed in as contracts.
//!
//! It declares the admin's plugin reads ([`reads_native`]) and activation (`activate_plugin()`,
//! `activate_plugins()`, `deactivate_plugins()`, `validate_active_plugins()`, `resume_plugin()` and
//! `plugin_sandbox_scrape()`, [`activation_native`]), and binds the plugin ports for Rust callers
//! ([`plugins_impl`]), their PHP twins ([`port_twins`]) and the proxy the domain reaches its driven ports
//! through ([`container_port`]).
//!
//! `$wp_plugin_paths` is a Rust map PHP sees through `SpeedySpec\WpPlugins\PathsGlobal` (`paths_global.php`, the one
//! embedded PHP: each method is one native call), installed when each request starts, as the Hook API installs
//! `$wp_filter`.
//!
//! Patterns: Facade (the native functions), Adapter (PHP values to the domain's, [`codec`]), Proxy (`PathsGlobal`
//! over the Rust map).

mod activation_native;
mod adapters;
mod code_adapter;
mod codec;
mod container_port;
mod headers_native;
mod kept_gate;
mod paths_native;
mod plugins_impl;
pub mod port_twins;
mod reads_native;
mod release;
mod signatures;

use std::cell::RefCell;
use std::rc::Rc;

use speedyspec_container::Container;
use speedyspec_container_php::ContainerArea;
use speedyspec_php::NativeArea;
use speedyspec_php::ext_php_rs::builders::FunctionBuilder;
use speedyspec_php::native::{self, NativeError};
use speedyspec_php_ext::Value;
use speedyspec_wp_hooks_contracts::HookApi;
use speedyspec_wp_kses_contracts::Kses;
use speedyspec_wp_object_cache_contracts::ObjectCache;
use speedyspec_wp_options_contracts::{NetworkOptions, Options};
use speedyspec_wp_plugins::{
    Activation, ActivationDeps, Catalog, CatalogDeps, State, StateDeps, WpErrors,
};
use speedyspec_wp_plugins_contracts::{
    LEGACY_PLUGIN_DELETION, LegacyPluginDeletion, PAUSED_PLUGINS, PLUGIN_CATALOG, PLUGIN_CODE,
    PLUGIN_DEPENDENCIES, PLUGIN_ENVIRONMENT, PLUGIN_STATE, PLUGIN_TEXT_DOMAINS, PLUGINS,
    PausedPlugins, PluginCatalog, PluginCode, PluginDependencies, PluginEnvironment, PluginState,
    PluginTextDomains, Plugins,
};
use speedyspec_wp_text_contracts::Diagnostics;

use crate::adapters::{
    PhpBasenames, PhpDiagnostics, PhpKses, PhpPausedPlugins, PhpPluginDependencies,
    PhpPluginEnvironment, PhpPluginTextDomains, PhpQueryArgs, PhpThrowables, PhpWpErrors,
};
use crate::code_adapter::PhpPluginCode;
use crate::container_port::ContainerPort;
use crate::kept_gate::KeptGate;
use crate::plugins_impl::{NativePlugins, PhpLegacyPluginDeletion};

pub use release::{
    ADMIN_FILE_FILE, ADMIN_PLUGIN_FILE, FUNCTIONS_FILE, PLUGIN_FILE, PORTED_FUNCTIONS,
    prepare_release, strip_ported,
};

const PATHS_GLOBAL: &str = include_str!("paths_global.php");

/// Where the natives behind `PathsGlobal` live.
const NATIVE: &str = "SpeedySpec\\WpPlugins\\Native\\";

/// What the natives share for the life of the worker.
pub(crate) struct Shared {
    pub(crate) hooks: Rc<dyn HookApi>,
    pub(crate) options: Rc<dyn Options>,
    /// The plugin catalog the reads run (`get_plugins()`, `get_plugin_data()` and the rest).
    pub(crate) catalog: Rc<Catalog>,
    /// The plugins' state the reads run (`is_plugin_active()`, `validate_plugin()` and the rest).
    pub(crate) state: Rc<State>,
    /// Activation, deactivation and resuming (`activate_plugin()` and the rest).
    pub(crate) activation: Rc<Activation>,
    /// The plugin code gateway (`plugin_sandbox_scrape()`).
    pub(crate) code: Rc<dyn PluginCode>,
}

thread_local! {
    static SHARED: RefCell<Option<Rc<Shared>>> = const { RefCell::new(None) };
}

/// The area's shared state; PHP's `Error` when no area was built.
pub(crate) fn shared() -> Result<Rc<Shared>, NativeError> {
    SHARED
        .with(|s| s.borrow().clone())
        .ok_or_else(|| NativeError::throw("Error", "the native plugins area is not built"))
}

type Native = fn(&[Value]) -> Result<Value, NativeError>;

/// The global functions, by WordPress's names.
const FUNCTIONS: &[(&str, Native)] = &[
    ("get_file_data", headers_native::get_file_data),
    (
        "_cleanup_header_comment",
        headers_native::cleanup_header_comment,
    ),
    ("plugin_basename", paths_native::plugin_basename),
    (
        "wp_register_plugin_realpath",
        paths_native::wp_register_plugin_realpath,
    ),
    ("plugin_dir_path", paths_native::plugin_dir_path),
    (
        "register_activation_hook",
        paths_native::register_activation_hook,
    ),
    (
        "register_deactivation_hook",
        paths_native::register_deactivation_hook,
    ),
    (
        "register_uninstall_hook",
        paths_native::register_uninstall_hook,
    ),
    ("get_plugin_data", reads_native::get_plugin_data),
    (
        "_get_plugin_data_markup_translate",
        reads_native::get_plugin_data_markup_translate,
    ),
    ("get_plugin_files", reads_native::get_plugin_files),
    ("get_plugins", reads_native::get_plugins),
    ("get_mu_plugins", reads_native::get_mu_plugins),
    ("_sort_uname_callback", reads_native::sort_uname_callback),
    ("get_dropins", reads_native::get_dropins),
    ("_get_dropins", reads_native::get_dropins_table),
    ("is_plugin_active", reads_native::is_plugin_active),
    ("is_plugin_inactive", reads_native::is_plugin_inactive),
    (
        "is_plugin_active_for_network",
        reads_native::is_plugin_active_for_network,
    ),
    (
        "is_network_only_plugin",
        reads_native::is_network_only_plugin,
    ),
    ("validate_plugin", reads_native::validate_plugin),
    (
        "validate_plugin_requirements",
        reads_native::validate_plugin_requirements,
    ),
    ("is_plugin_paused", reads_native::is_plugin_paused),
    ("wp_get_plugin_error", reads_native::wp_get_plugin_error),
    (
        "wp_clean_plugins_cache",
        reads_native::wp_clean_plugins_cache,
    ),
    (
        "wp_get_plugin_file_editable_extensions",
        reads_native::wp_get_plugin_file_editable_extensions,
    ),
    ("activate_plugin", activation_native::activate_plugin),
    ("activate_plugins", activation_native::activate_plugins),
    ("deactivate_plugins", activation_native::deactivate_plugins),
    (
        "validate_active_plugins",
        activation_native::validate_active_plugins,
    ),
    ("resume_plugin", activation_native::resume_plugin),
    (
        "plugin_sandbox_scrape",
        activation_native::plugin_sandbox_scrape,
    ),
];

/// `PathsGlobal`'s natives and the deletion's credentials filter, under [`NATIVE`].
const PATHS_FUNCTIONS: &[(&str, Native)] = &[
    ("paths_has", paths_native::paths_has),
    ("paths_get", paths_native::paths_get),
    ("paths_set", paths_native::paths_set),
    ("paths_unset", paths_native::paths_unset),
    ("paths_all", paths_native::paths_all),
    ("credentials_answer", plugins_impl::credentials_answer),
];

/// The native area of WordPress's plugin functions.
pub struct PluginsArea;

impl PluginsArea {
    /// The area over the Hook API, the options and network options APIs and the object cache. It binds, in
    /// `container`, the driving ports ([`PLUGINS`], [`PLUGIN_CATALOG`] and [`PLUGIN_STATE`], one [`NativePlugins`])
    /// and the PHP adapters as the defaults of the driven ports the domain reaches through [`ContainerPort`]
    /// ([`PLUGIN_CODE`], [`PLUGIN_ENVIRONMENT`], [`PAUSED_PLUGINS`], [`PLUGIN_DEPENDENCIES`],
    /// [`PLUGIN_TEXT_DOMAINS`] and [`LEGACY_PLUGIN_DELETION`]), so a binding of the request replaces any of them.
    pub fn new(
        container: Rc<Container>,
        hooks: Rc<dyn HookApi>,
        options: Rc<dyn Options>,
        network: Rc<dyn NetworkOptions>,
        cache: Rc<dyn ObjectCache>,
    ) -> PluginsArea {
        let env: Rc<dyn PluginEnvironment> = ContainerPort::bind(
            &container,
            PLUGIN_ENVIRONMENT,
            Rc::new(PhpPluginEnvironment) as Rc<dyn PluginEnvironment>,
        );
        let code: Rc<dyn PluginCode> = ContainerPort::bind(
            &container,
            PLUGIN_CODE,
            Rc::new(PhpPluginCode) as Rc<dyn PluginCode>,
        );
        let paused: Rc<dyn PausedPlugins> = ContainerPort::bind(
            &container,
            PAUSED_PLUGINS,
            Rc::new(PhpPausedPlugins) as Rc<dyn PausedPlugins>,
        );
        let dependencies: Rc<dyn PluginDependencies> = ContainerPort::bind(
            &container,
            PLUGIN_DEPENDENCIES,
            Rc::new(PhpPluginDependencies) as Rc<dyn PluginDependencies>,
        );
        let text_domains: Rc<dyn PluginTextDomains> = ContainerPort::bind(
            &container,
            PLUGIN_TEXT_DOMAINS,
            Rc::new(PhpPluginTextDomains) as Rc<dyn PluginTextDomains>,
        );
        let deletion: Rc<dyn LegacyPluginDeletion> = ContainerPort::bind(
            &container,
            LEGACY_PLUGIN_DELETION,
            Rc::new(PhpLegacyPluginDeletion) as Rc<dyn LegacyPluginDeletion>,
        );
        let paths = Rc::new(PhpBasenames);
        let throwables = Rc::new(PhpThrowables);
        // The ports the domain writes and fires hooks through, behind the first-throw gate (see `kept_gate`).
        let gated_hooks: Rc<dyn HookApi> = KeptGate::new(hooks.clone());
        let gated_options: Rc<dyn Options> = KeptGate::new(options.clone());
        let gated_network: Rc<dyn NetworkOptions> = KeptGate::new(network);
        let catalog = Rc::new(Catalog::new(CatalogDeps {
            env: env.clone(),
            cache,
            hooks: gated_hooks.clone(),
            diagnostics: KeptGate::new(Rc::new(PhpDiagnostics) as Rc<dyn Diagnostics>),
            paths: paths.clone(),
            kses: KeptGate::new(Rc::new(PhpKses) as Rc<dyn Kses>),
            text_domains,
            throwables: throwables.clone(),
        }));
        let state = Rc::new(State::new(StateDeps {
            env: env.clone(),
            options: gated_options,
            network: gated_network,
            hooks: gated_hooks,
            paused,
            dependencies,
            paths,
            throwables,
            wp_errors: KeptGate::new(Rc::new(PhpWpErrors) as Rc<dyn WpErrors>),
            catalog: catalog.clone(),
        }));
        let activation = Rc::new(Activation::new(ActivationDeps {
            state: state.clone(),
            code: code.clone(),
            query_args: Rc::new(PhpQueryArgs),
        }));
        let plugins = Rc::new(NativePlugins {
            catalog: catalog.clone(),
            state: state.clone(),
            activation: activation.clone(),
            deletion,
            code: code.clone(),
            env,
        });
        let driving = plugins.clone();
        container
            .bind_port::<dyn Plugins>(PLUGINS, move |_, _| Ok(driving.clone() as Rc<dyn Plugins>));
        let driving = plugins.clone();
        container.bind_port::<dyn PluginCatalog>(PLUGIN_CATALOG, move |_, _| {
            Ok(driving.clone() as Rc<dyn PluginCatalog>)
        });
        container.bind_port::<dyn PluginState>(PLUGIN_STATE, move |_, _| {
            Ok(plugins.clone() as Rc<dyn PluginState>)
        });
        let shared = Rc::new(Shared {
            hooks,
            options,
            catalog,
            state,
            activation,
            code,
        });
        SHARED.with(|s| *s.borrow_mut() = Some(shared));
        PluginsArea
    }

    /// `area` with the plugin ports' PHP twins: a PHP object implementing one, bound at its key, is that port for
    /// the request.
    pub fn ports(area: ContainerArea) -> ContainerArea {
        area.port::<dyn Plugins>(PLUGINS, port_twins::plugins)
            .port::<dyn PluginCatalog>(PLUGIN_CATALOG, port_twins::plugin_catalog)
            .port::<dyn PluginState>(PLUGIN_STATE, port_twins::plugin_state)
            .port::<dyn PluginCode>(PLUGIN_CODE, port_twins::plugin_code)
            .port::<dyn PluginEnvironment>(PLUGIN_ENVIRONMENT, port_twins::plugin_environment)
            .port::<dyn PausedPlugins>(PAUSED_PLUGINS, port_twins::paused_plugins)
            .port::<dyn PluginDependencies>(PLUGIN_DEPENDENCIES, port_twins::plugin_dependencies)
            .port::<dyn PluginTextDomains>(PLUGIN_TEXT_DOMAINS, port_twins::plugin_text_domains)
            .port::<dyn LegacyPluginDeletion>(
                LEGACY_PLUGIN_DELETION,
                port_twins::legacy_plugin_deletion,
            )
    }
}

impl NativeArea for PluginsArea {
    fn functions(&self) -> Vec<FunctionBuilder<'static>> {
        FUNCTIONS
            .iter()
            .map(|(name, f)| signatures::declare(name, *f))
            .chain(
                PATHS_FUNCTIONS
                    .iter()
                    .map(|(name, f)| native::function(&format!("{NATIVE}{name}"), *f)),
            )
            .collect()
    }

    fn request_start(&self) {
        paths_native::reset();
        adapters::pending::reset();
        let installed = speedyspec_php::eval("speedyspec://wp-plugins-paths", PATHS_GLOBAL)
            .and_then(|_| {
                speedyspec_php::call(&Value::Str(paths_native::INSTALL_PATHS_GLOBAL.into()), &[])
            });
        if let Err(err) = installed {
            eprintln!("speedyspec_wordpress: installing $wp_plugin_paths failed: {err}");
        }
    }

    fn request_end(&self) {
        paths_native::reset();
        adapters::pending::reset();
    }
}
