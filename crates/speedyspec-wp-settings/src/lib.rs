//! WordPress's settings API in Rust: the allowed options (`wp_get_allowed_options()` and the classic list
//! `wp-admin/options.php` computes), the settings errors (`$wp_settings_errors`) and the registered sections and
//! fields (`$wp_settings_sections`, `$wp_settings_fields`), implementing `speedyspec-wp-settings-contracts`, and the
//! options table's rows for All Settings ([`SqlOptionRows`], through the `wpdb` port).
//!
//! The state stays where WordPress keeps it, in PHP globals plugins read and edit directly: [`SettingsState`] is the
//! Repository over them, which `speedyspec-wp-settings-php` implements. This crate holds no PHP and does not depend on
//! `speedyspec-wp-options`: `register_setting()`'s groups are read from `$new_allowed_options` through the state.
//!
//! Patterns: Repository ([`SettingsState`] over the settings globals); Data Mapper ([`SqlOptionRows`]: the options
//! table's rows as [`OptionRow`](speedyspec_wp_settings_contracts::OptionRow)s); Ports and Adapters ([`AllowedOptionsSite`],
//! [`DeprecatedHook`] and [`SettingsCallbacks`] are the PHP-side helpers this domain asks for); Memento (the classic
//! list sets `$new_allowed_options` aside and puts it back); Observer (the registered groups join the list from a
//! callback on `allowed_options`, and the REST registrations are recorded from callbacks on `rest_api_init`, as
//! WordPress hooks them, so `remove_filter()` keeps working).

mod allowed;
mod errors;
mod rows;
mod sections;
mod store;

pub use allowed::{
    AllowedOptionsSite, DeprecatedHook, OPTION_UPDATE_FILTER, REST_ALLOWED_OPTIONS_END,
    REST_ALLOWED_OPTIONS_START, RestRegistrations, WHITELIST_MESSAGE, WpAllowedOptions,
    add_allowed_options, groups_of, identical, php_key, truthy,
};
pub use errors::WpSettingsErrors;
pub use rows::SqlOptionRows;
pub use sections::{SettingsCallbacks, WpSettingsSections};
pub use store::SettingsState;
