//! WordPress's option functions in PHP, native over the Rust options API (Facade, Adapter).
//!
//! [`OptionsArea`] declares, at the start of every request (from `options.php`), `get_option()` and the other
//! functions of `option.php` this port covers, with WordPress's signatures; each is one line calling a native
//! function under `SpeedySpec\WpOptions\Native\`, which dispatches through the handler bound in the container
//! (resolved once), so PHP may override one. The options themselves are read and written through
//! `SqlOptionRepository` on the global `wpdb`, so the `query` filter fires and `$wpdb->num_queries` counts.
//!
//! An array or object given as `get_option`'s, `add_option`'s or `update_option`'s name throws the `TypeError`
//! WordPress's own `isset( $deprecated_keys[ $option ] )` throws.

mod adapters;
mod codec;
mod native;
mod network;
mod ports;
mod release;
mod settings;
mod settings_store;
mod transients;

use std::cell::RefCell;
use std::rc::Rc;

use speedyspec_container::Container;
use speedyspec_php::NativeArea;
use speedyspec_php::ext_php_rs::builders::FunctionBuilder;
use speedyspec_wp_db::NativeWpdb;
use speedyspec_wp_hooks::WpHookApi;
use speedyspec_wp_object_cache::CurrentObjectCache;
use speedyspec_wp_options::{
    NetworkOptionsApi, NetworkPorts, OptionsApi, OptionsDeps, SettingsRegistry, SitemetaRepository,
    SystemClock, TransientPorts, TransientsApi, WordPressAutoloadPolicy,
    register_network_option_handlers, register_options_handlers, register_settings_handlers,
    register_transient_handlers,
};
use speedyspec_wp_options_sql::{SqlExpiredTransients, SqlOptionRepository, SqlSitemetaRepository};

pub use adapters::{
    PhpDeprecations, PhpInstalling, PhpMultisite, PhpOptionGroups, PhpProtectedOptions,
    PhpSanitizing, Snapshot,
};
pub use codec::PhpCodec;
pub use ports::PhpExternalObjectCache;
pub use release::{PORTED_FUNCTIONS, prepare_release, strip_ported};
pub use settings::PhpArgsParsing;
pub use settings_store::PhpSettingsStore;

/// Runs the options scenarios through the native functions (the port side of `compat/options`), over `release`
/// prepared next to it with `prepare_release`. Each scenario's request is a multisite install while `multisite`
/// holds true (the scenarios of the `-multisite` fixture), as the recorder's is.
pub fn options_scenario_runner(
    php: speedyspec_php::Php,
    release: &std::path::Path,
    multisite: Rc<std::cell::Cell<bool>>,
) -> Result<speedyspec_compat::PhpRunner, String> {
    let out = release.with_file_name("wordpress-options-port");
    let root = prepare_release(release, &out)?;
    let code = |multisite: bool| {
        format!(
            "define('SPEEDYSPEC_COMPAT_WP_ROOT', {:?}); define('SPEEDYSPEC_COMPAT_PORT', true); \
             define('SPEEDYSPEC_COMPAT_MULTISITE', {multisite}); require {:?};",
            format!("{}/", root.display()),
            speedyspec_compat::compat_dir()
                .join("options/setup.php")
                .display()
                .to_string()
        )
    };
    let (single, network) = (code(false), code(true));
    Ok(speedyspec_compat::PhpRunner::new(php, move |php| {
        let code = if multisite.get() { &network } else { &single };
        php.eval("speedyspec://compat/options-setup", code)
            .map(|_| ())
            .map_err(|e| e.to_string())
    }))
}

const FACADE: &str = include_str!("options.php");

pub(crate) struct Shared {
    pub handlers: native::Handlers,
    pub snapshot: Rc<Snapshot>,
}

thread_local! {
    pub(crate) static SHARED: RefCell<Option<Rc<Shared>>> = const { RefCell::new(None) };
}

/// The native area of WordPress's option functions.
pub struct OptionsArea {
    api: Rc<OptionsApi>,
    network: Rc<NetworkOptionsApi>,
    sitemeta: Rc<dyn SitemetaRepository>,
    shared: Rc<Shared>,
}

impl OptionsArea {
    /// The options API over `wp_options` on `wpdb`'s `default` engine, with the PHP adapters, and its handlers
    /// registered in `container`.
    pub fn new(
        container: Rc<Container>,
        hooks: Rc<WpHookApi>,
        cache: Rc<CurrentObjectCache>,
        wpdb: Rc<NativeWpdb>,
    ) -> OptionsArea {
        let snapshot = Rc::new(Snapshot::default());
        let repository = Rc::new(SqlOptionRepository::new(wpdb.clone(), "default".into()));
        let deps = OptionsDeps {
            autoload: Rc::new(WordPressAutoloadPolicy::new(hooks.clone())),
            codec: Rc::new(PhpCodec),
            installing: Rc::new(PhpInstalling(snapshot.clone())),
            multisite: Rc::new(PhpMultisite(snapshot.clone())),
            sanitizing: Rc::new(PhpSanitizing::new(hooks.clone())),
            deprecations: Rc::new(PhpDeprecations),
            protected: Rc::new(PhpProtectedOptions),
            groups: Rc::new(PhpOptionGroups),
            hooks: hooks.clone(),
            cache: cache.clone(),
            repository,
        };
        let api = Rc::new(OptionsApi::new(deps));
        register_options_handlers(&container, api.clone());
        let multisite = Rc::new(PhpMultisite(snapshot.clone()));
        let installing = Rc::new(PhpInstalling(snapshot.clone()));
        let sitemeta: Rc<dyn SitemetaRepository> =
            Rc::new(SqlSitemetaRepository::new(wpdb.clone()));
        let network = Rc::new(NetworkOptionsApi::new(
            api.clone(),
            sitemeta.clone(),
            cache.clone(),
            hooks.clone(),
            NetworkPorts {
                multisite: multisite.clone(),
                installing: installing.clone(),
                sanitizing: Rc::new(PhpSanitizing::new(hooks.clone())),
                protected: Rc::new(PhpProtectedOptions),
            },
        ));
        register_network_option_handlers(&container, network.clone());
        let transients = Rc::new(TransientsApi::new(
            api.clone(),
            network.clone(),
            cache,
            hooks.clone(),
            TransientPorts {
                external: Rc::new(PhpExternalObjectCache),
                installing,
                multisite,
                clock: Rc::new(SystemClock),
                expired: Rc::new(SqlExpiredTransients::new(wpdb)),
            },
        ));
        register_transient_handlers(&container, transients);
        let settings = Rc::new(
            SettingsRegistry::new(Rc::new(PhpSettingsStore), hooks, Rc::new(PhpDeprecations))
                .with_args_parsing(Rc::new(settings::PhpArgsParsing)),
        );
        register_settings_handlers(&container, settings);
        let shared = Rc::new(Shared {
            handlers: native::Handlers::new(&container),
            snapshot,
        });
        SHARED.with(|s| *s.borrow_mut() = Some(shared.clone()));
        OptionsArea {
            api,
            network,
            sitemeta,
            shared,
        }
    }

    /// The options API for Rust callers.
    pub fn api(&self) -> Rc<OptionsApi> {
        self.api.clone()
    }

    /// The site and network options API for Rust callers.
    pub fn network_api(&self) -> Rc<NetworkOptionsApi> {
        self.network.clone()
    }

    /// The `wp_sitemeta` repository the network options API reads, for listings it has no function for (the
    /// Secrets API's network names).
    pub fn sitemeta(&self) -> Rc<dyn SitemetaRepository> {
        self.sitemeta.clone()
    }
}

impl NativeArea for OptionsArea {
    fn functions(&self) -> Vec<FunctionBuilder<'static>> {
        native::functions()
    }

    fn request_start(&self) {
        self.shared.snapshot.clear();
        if let Err(err) = speedyspec_php::eval("speedyspec://wp-options", FACADE) {
            eprintln!("speedyspec_wordpress: installing the option functions failed: {err}");
        }
    }

    fn request_end(&self) {
        self.shared.snapshot.clear();
    }
}
