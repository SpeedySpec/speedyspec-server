//! WordPress's settings API functions in PHP, native over the Rust settings API in `speedyspec-wp-settings` (Facade,
//! Adapter).
//!
//! [`SettingsArea`] declares `add_settings_section()`, `add_settings_field()`, `add_settings_error()`,
//! `get_settings_errors()`, `settings_errors()`, `wp_get_allowed_options()`, `option_update_filter()`,
//! `add_allowed_options()`, `settings_fields()`, `do_settings_sections()` and `do_settings_fields()` with WordPress's
//! signatures, output and hooks. Their state stays in WordPress's globals ([`PhpSettingsState`]), so plugins that
//! read or edit `$wp_settings_sections`, `$wp_settings_fields` or `$wp_settings_errors` directly keep working.
//!
//! As each request starts, the area hooks its callbacks as WordPress's `admin-filters.php` and `settings-page.php`
//! hook theirs: `option_update_filter` on `allowed_options` at 10, and the REST recorders on `rest_api_init` at
//! `PHP_INT_MIN` and `PHP_INT_MAX`. [`SettingsArea::bind_defaults`] binds the settings contracts' ports for Rust
//! callers (the admin API's settings routes).
//!
//! The release's own declarations of these functions are stripped by `speedyspec-admin-php`'s release preparation.

mod functions;
mod globals;
mod php;
mod render;
mod signatures;
mod stubs;

use std::rc::Rc;

use speedyspec_container::Container;
use speedyspec_hooks::Value;
use speedyspec_php::NativeArea;
use speedyspec_php::ext_php_rs::builders::FunctionBuilder;
use speedyspec_php::native::NativeError;
use speedyspec_php_stubs::StubFunction;
use speedyspec_wp_hooks::WpHookApi;
use speedyspec_wp_settings::{
    RestRegistrations, WpAllowedOptions, WpSettingsErrors, WpSettingsSections,
};
use speedyspec_wp_settings_contracts::keys::{ALLOWED_OPTIONS, SETTINGS_ERRORS, SETTINGS_SECTIONS};
use speedyspec_wp_settings_contracts::{AllowedOptions, SettingsErrors, SettingsSections};

pub use functions::{PhpAllowedOptionsSite, PhpDeprecatedHook};
pub use globals::PhpSettingsState;
pub use render::PhpSettingsCallbacks;

/// The native area of the settings API (`settings`).
#[derive(Clone)]
pub struct SettingsArea {
    allowed: Rc<WpAllowedOptions>,
    errors: Rc<WpSettingsErrors>,
    sections: Rc<WpSettingsSections>,
    container: Rc<Container>,
}

type Body = fn(&WpAllowedOptions, &[Value]) -> Result<Value, NativeError>;

impl SettingsArea {
    /// The PHP functions this area declares.
    pub const FUNCTION_NAMES: &'static [&'static str] = &[
        "add_settings_section",
        "add_settings_field",
        "add_settings_error",
        "get_settings_errors",
        "settings_errors",
        "wp_get_allowed_options",
        "option_update_filter",
        "add_allowed_options",
        "settings_fields",
        "do_settings_sections",
        "do_settings_fields",
    ];

    /// The settings API over WordPress's globals, filtering through `hooks`; its ports bound in `container` by
    /// [`SettingsArea::bind_defaults`].
    pub fn new(hooks: Rc<WpHookApi>, container: Rc<Container>) -> SettingsArea {
        let state = Rc::new(PhpSettingsState);
        let allowed = Rc::new(WpAllowedOptions {
            state: state.clone(),
            hooks: hooks.clone(),
            site: Rc::new(PhpAllowedOptionsSite),
            deprecated_hook: Rc::new(PhpDeprecatedHook { hooks }),
            rest: Rc::new(RestRegistrations::default()),
        });
        SettingsArea {
            allowed,
            errors: Rc::new(WpSettingsErrors {
                state: state.clone(),
            }),
            sections: Rc::new(WpSettingsSections {
                state,
                callbacks: Rc::new(PhpSettingsCallbacks),
            }),
            container,
        }
    }

    /// Binds the allowed options, settings errors and sections under the settings contracts' keys, for the life of the
    /// worker.
    pub fn bind_defaults(&self) {
        let allowed: Rc<dyn AllowedOptions> = self.allowed.clone();
        self.container
            .bind_port::<dyn AllowedOptions>(ALLOWED_OPTIONS, move |_, _| Ok(allowed.clone()));
        let errors: Rc<dyn SettingsErrors> = self.errors.clone();
        self.container
            .bind_port::<dyn SettingsErrors>(SETTINGS_ERRORS, move |_, _| Ok(errors.clone()));
        let sections: Rc<dyn SettingsSections> = self.sections.clone();
        self.container
            .bind_port::<dyn SettingsSections>(SETTINGS_SECTIONS, move |_, _| Ok(sections.clone()));
    }

    /// The allowed options, for Rust callers.
    pub fn allowed(&self) -> Rc<WpAllowedOptions> {
        self.allowed.clone()
    }

    /// The PHP functions' declarations, for PHPStorm stubs.
    pub fn stubs() -> Vec<StubFunction> {
        stubs::stubs()
    }

    fn bodies() -> Vec<(&'static str, Body)> {
        vec![
            ("add_settings_section", |_, a| {
                functions::add_settings_section(a)
            }),
            ("add_settings_field", |_, a| {
                functions::add_settings_field(a)
            }),
            ("add_settings_error", |_, a| {
                functions::add_settings_error(a)
            }),
            ("get_settings_errors", |_, a| {
                functions::get_settings_errors(a)
            }),
            ("settings_errors", |_, a| functions::settings_errors(a)),
            ("wp_get_allowed_options", |allowed, _| {
                functions::wp_get_allowed_options(allowed)
            }),
            ("option_update_filter", functions::option_update_filter),
            ("add_allowed_options", functions::add_allowed_options),
            ("settings_fields", |_, a| functions::settings_fields(a)),
            ("do_settings_sections", |_, a| {
                functions::do_settings_sections(a)
            }),
            ("do_settings_fields", |_, a| {
                functions::do_settings_fields(a)
            }),
        ]
    }
}

impl NativeArea for SettingsArea {
    fn functions(&self) -> Vec<FunctionBuilder<'static>> {
        Self::bodies()
            .into_iter()
            .map(|(name, body)| {
                let allowed = self.allowed.clone();
                signatures::declare(name, move |args| body(&allowed, args))
            })
            .collect()
    }

    /// Forgets the previous request's REST registrations and hooks the area's callbacks, before any PHP code runs.
    fn request_start(&self) {
        self.allowed.rest.clear();
        if let Err(err) = self.allowed.register_hooks() {
            eprintln!("speedyspec_wordpress: hooking the settings API failed: {err}");
        }
    }

    fn request_end(&self) {
        self.allowed.rest.clear();
    }
}
