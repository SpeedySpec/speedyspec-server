//! WordPress's plugin functions in PHP, native over the Rust plugin rules (`speedyspec-wp-plugins`) and header scan
//! (`speedyspec-wp-file-header`), as WordPress 7.2-RC2 has them.
//!
//! [`PluginsArea`] declares, in every worker, `get_file_data()` and `_cleanup_header_comment()` (functions.php), and
//! `plugin_basename()`, `wp_register_plugin_realpath()`, `plugin_dir_path()`, `register_activation_hook()`,
//! `register_deactivation_hook()` and `register_uninstall_hook()` (plugin.php). Hooks go through the Hook API
//! (`extra_{$context}_headers`, `activate_{$plugin}`, `deactivate_{$plugin}`) and `uninstall_plugins` through the
//! options API, both passed in as contracts.
//!
//! `$wp_plugin_paths` is a Rust map PHP sees through `SpeedySpec\WpPlugins\PathsGlobal` (`paths_global.php`, the one
//! embedded PHP: each method is one native call), installed when each request starts, as the Hook API installs
//! `$wp_filter`.
//!
//! Patterns: Facade (the native functions), Adapter (PHP values to the domain's, [`codec`]), Proxy (`PathsGlobal`
//! over the Rust map).

mod adapters;
mod codec;
mod headers_native;
mod paths_native;
mod reads_native;
mod release;

use std::cell::RefCell;
use std::rc::Rc;

use speedyspec_container::Container;
use speedyspec_container_php::ContainerArea;
use speedyspec_php::NativeArea;
use speedyspec_php::ext_php_rs::builders::FunctionBuilder;
use speedyspec_php::native::{self, NativeError};
use speedyspec_php_ext::Value;
use speedyspec_wp_hooks_contracts::HookApi;
use speedyspec_wp_object_cache_contracts::ObjectCache;
use speedyspec_wp_options_contracts::{NetworkOptions, Options};
use speedyspec_wp_plugins::{Catalog, CatalogDeps, State, StateDeps};

use crate::adapters::{
    PhpBasenames, PhpDiagnostics, PhpKses, PhpPausedPlugins, PhpPluginDependencies,
    PhpPluginEnvironment, PhpPluginTextDomains, PhpThrowables, PhpWpErrors,
};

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
];

/// `PathsGlobal`'s natives, under [`NATIVE`].
const PATHS_FUNCTIONS: &[(&str, Native)] = &[
    ("paths_has", paths_native::paths_has),
    ("paths_get", paths_native::paths_get),
    ("paths_set", paths_native::paths_set),
    ("paths_unset", paths_native::paths_unset),
    ("paths_all", paths_native::paths_all),
];

/// The native area of WordPress's plugin functions.
pub struct PluginsArea;

impl PluginsArea {
    /// The area over the Hook API, the options and network options APIs and the object cache.
    pub fn new(
        _container: Rc<Container>,
        hooks: Rc<dyn HookApi>,
        options: Rc<dyn Options>,
        network: Rc<dyn NetworkOptions>,
        cache: Rc<dyn ObjectCache>,
    ) -> PluginsArea {
        let env = Rc::new(PhpPluginEnvironment);
        let paths = Rc::new(PhpBasenames);
        let throwables = Rc::new(PhpThrowables);
        let catalog = Rc::new(Catalog::new(CatalogDeps {
            env: env.clone(),
            cache,
            hooks: hooks.clone(),
            diagnostics: Rc::new(PhpDiagnostics),
            paths: paths.clone(),
            kses: Rc::new(PhpKses),
            text_domains: Rc::new(PhpPluginTextDomains),
            throwables: throwables.clone(),
        }));
        let state = Rc::new(State::new(StateDeps {
            env,
            options: options.clone(),
            network,
            hooks: hooks.clone(),
            paused: Rc::new(PhpPausedPlugins),
            dependencies: Rc::new(PhpPluginDependencies),
            paths,
            throwables,
            wp_errors: Rc::new(PhpWpErrors),
            catalog: catalog.clone(),
        }));
        let shared = Rc::new(Shared {
            hooks,
            options,
            catalog,
            state,
        });
        SHARED.with(|s| *s.borrow_mut() = Some(shared));
        PluginsArea
    }

    /// `area` with the plugin ports' PHP twins. The header and path functions reach no port; the reads and
    /// activation add theirs.
    pub fn ports(area: ContainerArea) -> ContainerArea {
        area
    }
}

impl NativeArea for PluginsArea {
    fn functions(&self) -> Vec<FunctionBuilder<'static>> {
        FUNCTIONS
            .iter()
            .map(|(name, f)| native::function(name, *f))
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
