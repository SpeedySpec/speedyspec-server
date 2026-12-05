//! What a settings screen reads and saves through: the shell's ports, the WordPress helpers still in PHP
//! ([`SettingsHelpers`]) and the area ports (Service Locator, optional: an unbound area is `None`, and the screen shows
//! it as unavailable).

use std::cell::RefCell;
use std::rc::Rc;

use speedyspec_admin::Restore;
use speedyspec_admin_shell::ShellPorts;
use speedyspec_wp_hooks_contracts::HookValue;
use speedyspec_wp_media_contracts::SiteIcons;
use speedyspec_wp_posts_contracts::{PageChoices, PostFormats, PostWrites};
use speedyspec_wp_settings_contracts::{
    AllowedOptions, OptionRows, SettingsErrors, SettingsSections,
};
use speedyspec_wp_taxonomy_contracts::TermChoices;
use speedyspec_wp_users_contracts::{Avatars, Locales, UserWrites};

/// Everything a settings screen reads through, resolved for one request.
///
/// The language packs (`LanguagePacks`, sites contracts) and the privacy policy (`PrivacyPolicy`, privacy contracts)
/// join when phase 8's platform release publishes them; until then nothing is bound for them.
#[derive(Clone)]
pub struct SettingsPorts {
    pub shell: ShellPorts,
    pub helpers: Rc<dyn SettingsHelpers>,
    /// The `settings` area: with either unbound, every save answers 501.
    ///
    /// In production this must be the shell's guarded port (`shell.settings_allowed`, `speedyspec-admin-php`'s
    /// `GuardedAllowedOptions`), never the container's bare one: the guard keeps a plugin filter's `wp_die()` for
    /// `take_failure()`, so the save answers it as the die it was (Task 12 wires the factory).
    pub allowed: Option<Rc<dyn AllowedOptions>>,
    pub errors: Option<Rc<dyn SettingsErrors>>,
    /// The sections and fields plugins add to a screen (`legacySections`).
    pub sections: Option<Rc<dyn SettingsSections>>,
    /// The options table, for `settings/all`.
    pub rows: Option<Rc<dyn OptionRows>>,
    pub terms: Option<Rc<dyn TermChoices>>,
    pub pages: Option<Rc<dyn PageChoices>>,
    pub formats: Option<Rc<dyn PostFormats>>,
    pub site_icons: Option<Rc<dyn SiteIcons>>,
    pub avatars: Option<Rc<dyn Avatars>>,
    /// `get_editable_roles()`, for the general screen's roles.
    pub user_writes: Option<Rc<dyn UserWrites>>,
    /// `get_available_languages()`, for the general screen's languages.
    pub locales: Option<Rc<dyn Locales>>,
    /// The privacy screen's page insert.
    pub post_writes: Option<Rc<dyn PostWrites>>,
    /// The areas a save skipped because they are unbound (a partial write: the rest was saved), which the answer
    /// lists as `unavailable` (Collecting Parameter, one per request).
    pub skipped: Rc<RefCell<Vec<&'static str>>>,
}

/// Builds the ports for one call (what is bound can change between requests).
pub type SettingsPortsFactory = Rc<dyn Fn() -> SettingsPorts>;

/// The WordPress helpers the settings screens call that have no Rust port yet, called in PHP
/// (`speedyspec-admin-php` implements them). Each task adds the ones it uses.
pub trait SettingsHelpers {
    /// `get_site_option( $name )`.
    fn get_site_option(&self, name: &str) -> HookValue;
    /// `is_utf8_charset()`.
    fn is_utf8_charset(&self) -> bool;
    /// `get_locale()`.
    fn get_locale(&self) -> String;
    /// `date_i18n( $format, false, $gmt )`.
    fn date_i18n(&self, format: &str, gmt: bool) -> String;
    /// `wp_date( $format, $timestamp )`.
    fn wp_date(&self, format: &str, timestamp: Option<i64>) -> String;
    /// The values of `attribute` on each `tag` of `html` that has it, as `WP_HTML_Tag_Processor` reads them.
    fn html_tag_values(&self, html: &str, tag: &str, attribute: &str) -> Vec<String>;
    /// `timezone_identifiers_list( DateTimeZone::ALL_WITH_BC )`.
    fn timezone_identifiers_list(&self) -> Vec<String>;
    /// `esc_attr( $text )`.
    fn esc_attr(&self, text: &str) -> String;
    /// `sprintf( $format, ...$args )`.
    fn sprintf(&self, format: &str, args: &[&str]) -> String;
    /// `error_log( $message )`: a fault that is not plugin code's (plugin failures are logged where they are caught).
    fn error_log(&self, message: &str);
    /// The legacy bridge: `$_POST` = `values` (unslashed here; slashed as PHP holds them) plus `option_page`, and
    /// `$_REQUEST` = `$_GET` + `$_POST`, until the guard drops (Memento: it restores both on every path).
    fn fill_post(&self, values: &[(String, HookValue)], option_page: &str) -> Box<dyn Restore>;
}
