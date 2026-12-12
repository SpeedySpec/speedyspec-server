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

mod codec;
mod headers_native;
mod paths_native;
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

pub use release::{FUNCTIONS_FILE, PLUGIN_FILE, PORTED_FUNCTIONS, prepare_release, strip_ported};

const PATHS_GLOBAL: &str = include_str!("paths_global.php");

/// Where the natives behind `PathsGlobal` live.
const NATIVE: &str = "SpeedySpec\\WpPlugins\\Native\\";

/// What the natives share for the life of the worker.
pub(crate) struct Shared {
    pub(crate) hooks: Rc<dyn HookApi>,
    pub(crate) options: Rc<dyn Options>,
    /// For the reads and activation (network-wide active plugins); unused by the header and path functions.
    #[allow(dead_code)]
    pub(crate) network: Rc<dyn NetworkOptions>,
    /// For the reads (the `plugins` cache); unused by the header and path functions.
    #[allow(dead_code)]
    pub(crate) cache: Rc<dyn ObjectCache>,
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
        let shared = Rc::new(Shared {
            hooks,
            options,
            network,
            cache,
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
    }
}
