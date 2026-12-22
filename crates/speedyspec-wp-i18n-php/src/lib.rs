//! WordPress's translation functions in PHP over the Rust translations port (Facade, Adapter, Proxy).
//!
//! [`I18nArea`] registers, once at module startup, native `translate()`, `translate_with_gettext_context()`,
//! `__()`, `_x()`, `_n()` and `_nx()` under WordPress's names. Each serves the common call itself: the domain's
//! entry in `$l10n` is a `WP_Translations` over the request's controller and nothing is hooked to the call's
//! filters. Every other call goes to WordPress 7.1.5's own PHP function, which the facade (`i18n.php`) keeps under
//! `SpeedySpec\WpI18n\Legacy\`, so the result is WordPress's in every case.
//!
//! The facade also declares `WP_Translation_Controller` and the `WP_Translation_File` classes as shells over the
//! Rust controller, and `WP_Translations` as WordPress has it. Translation files are read once per worker and kept
//! across requests (`MemoryTranslationFileCache`).
//!
//! Locale (phase 3): `WP_Locale` takes its translations from one native call when nothing could tell the
//! difference; `WP_Locale_Switcher` is WordPress's class over the domain's `LocaleSwitcher`, with switching effects
//! run through a PHP adapter; `_load_script_textdomain_from_src()` and `load_script_translations()` are native (JSON
//! files read once per worker); and `translate_settings_using_i18n_schema()` walks PHP's own values natively. The
//! functions that only forward to `$wp_locale`, `$wp_locale_switcher` or `wp_scripts()` stay WordPress's PHP.
//!
//! Text domain registry: `wordpress-l10n.php` declares WordPress's `WP_Textdomain_Registry` (its properties,
//! visibility and defaults) with every method one call to a native (`registry.rs`) over the rules in
//! `speedyspec_wp_i18n::registry`; the object's own arrays are the state. [`PhpTextDomainRegistry`] (bound under
//! `TEXT_DOMAIN_REGISTRY`) and [`PhpTextDomainDirectories`] (under `TEXT_DOMAIN_DIRECTORIES`; the admin's
//! translations route and the native script translations' look-up) call `$wp_textdomain_registry`'s methods by
//! dispatch, so a plugin's subclass answers.
//!
//! Loading (`loading.rs`): WordPress's fifteen text domain loading functions (`load_textdomain()` through
//! `wp_get_l10n_php_file_data()`) are natives under their own names over `speedyspec_wp_i18n::loading`. Their ports
//! ([`PhpThemeDirectories`], [`PhpLoadContext`], [`PhpNotices`] and the registry) are resolved from the container on
//! every call; `$l10n` and `$l10n_unloaded` stay PHP globals, changed in place, with one shared `NOOP_Translations`
//! reference per request as WordPress's `static $noop_translations`.
//!
//! pomo (phase 4): `Plural_Forms` is declared by the facade with native parsing and integer evaluation;
//! `WP_Translation_File` export is native; and the prepared release's `pomo/mo.php` and `pomo/po.php` are
//! WordPress's own with native fast paths at the start of `MO::import_from_file()`,
//! `MO::export_to_file_handle()`, `PO::import_from_file()` and `PO`'s string helpers, taken only when the methods
//! they stand for are not overridden. `Translations`, `Gettext_Translations`, `NOOP_Translations`,
//! `Translation_Entry` and the `POMO_*Reader` streams stay WordPress's PHP.

mod adapters;
mod effects;
mod export;
mod hot;
mod internal;
mod loading;
mod loading_fast;
mod reader;
mod registry;
mod release;
mod schema;
mod state;
mod zv;

use std::rc::Rc;

use speedyspec_container::Container;
use speedyspec_php::NativeArea;
use speedyspec_php::ext_php_rs::builders::FunctionBuilder;
use speedyspec_wp_hooks::{HookStore, WpHookApi};
use speedyspec_wp_hooks_php::HOOK_STORE;
use speedyspec_wp_i18n::I18nApi;
use speedyspec_wp_i18n_contracts::keys::{
    LOAD_CONTEXT, NOTICES, TEXT_DOMAIN_DIRECTORIES, TEXT_DOMAIN_REGISTRY, THEME_DIRECTORIES,
};
use speedyspec_wp_i18n_contracts::{
    LoadContext, Notices, TextDomainDirectories, TextDomainRegistry, ThemeDirectories,
};

pub use adapters::{PhpLoadContext, PhpNotices, PhpThemeDirectories};
pub use effects::{PhpTextDomainDirectories, PhpTextDomainRegistry};
pub use reader::PhpFallbackReader;
pub use release::{PORTED_FUNCTIONS, prepare_release, strip_ported};

const FACADE: &str = include_str!("i18n.php");
/// WordPress's l10n classes over the natives (`WP_Textdomain_Registry`), evaluated after the facade.
const WORDPRESS_CLASSES: &str = include_str!("wordpress-l10n.php");

/// The native area of WordPress's translation functions.
pub struct I18nArea {
    shared: Rc<state::Shared>,
    container: Rc<Container>,
}

impl I18nArea {
    /// The area over `hooks` (whose store is bound in `container`, as `WpHooksArea` binds it), with a translation
    /// file cache that lives as long as the worker. Binds [`PhpTextDomainDirectories`] under
    /// [`TEXT_DOMAIN_DIRECTORIES`], [`PhpTextDomainRegistry`] under [`TEXT_DOMAIN_REGISTRY`], and the loading
    /// functions' [`PhpThemeDirectories`], [`PhpLoadContext`] and [`PhpNotices`] under their keys.
    pub fn new(container: Rc<Container>, hooks: Rc<WpHookApi>) -> I18nArea {
        let shared = Rc::new(state::Shared::new(container.clone(), hooks));
        state::install(shared.clone());
        container.bind_port::<dyn TextDomainDirectories>(TEXT_DOMAIN_DIRECTORIES, |_, _| {
            Ok(Rc::new(PhpTextDomainDirectories) as Rc<dyn TextDomainDirectories>)
        });
        container.bind_port::<dyn TextDomainRegistry>(TEXT_DOMAIN_REGISTRY, |_, _| {
            Ok(Rc::new(PhpTextDomainRegistry) as Rc<dyn TextDomainRegistry>)
        });
        container.bind_port::<dyn ThemeDirectories>(THEME_DIRECTORIES, |_, _| {
            Ok(Rc::new(PhpThemeDirectories) as Rc<dyn ThemeDirectories>)
        });
        container.bind_port::<dyn LoadContext>(LOAD_CONTEXT, |_, _| {
            Ok(Rc::new(PhpLoadContext) as Rc<dyn LoadContext>)
        });
        container
            .bind_port::<dyn Notices>(NOTICES, |_, _| Ok(Rc::new(PhpNotices) as Rc<dyn Notices>));
        I18nArea { shared, container }
    }

    /// The translation API for Rust callers.
    pub fn api(&self) -> Rc<I18nApi> {
        self.shared.api.clone()
    }
}

impl NativeArea for I18nArea {
    fn functions(&self) -> Vec<FunctionBuilder<'static>> {
        let mut f = hot::functions();
        f.extend(internal::functions());
        f.extend(internal::wordpress_functions());
        f.extend(schema::functions());
        f.extend(export::functions());
        f.extend(registry::functions());
        f.extend(loading::functions());
        f.extend(loading_fast::functions());
        f
    }

    fn request_start(&self) {
        self.shared.start_request();
        hot::start_request();
        // The Hook API resolves its store from the container on every access; the hot path resolves it once.
        self.shared
            .api
            .set_request_store(self.container.make_port::<dyn HookStore>(HOOK_STORE).ok());
        if let Err(err) = speedyspec_php::eval("speedyspec://wp-i18n", FACADE) {
            eprintln!("speedyspec_wordpress: installing the translation functions failed: {err}");
        }
        if let Err(err) = speedyspec_php::eval("speedyspec://wp-i18n/registry", WORDPRESS_CLASSES) {
            eprintln!("speedyspec_wordpress: installing the text domain registry failed: {err}");
        }
    }

    fn request_end(&self) {
        self.shared.api.set_request_store(None);
        self.shared.end_request();
    }
}
