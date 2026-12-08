//! The admin's settings screens over `ss-admin-api/v1`
//! (`settings/{general,media,writing,reading,discussion,all,privacy}`), as WordPress's `wp-admin/v1` settings
//! controllers answer them.
//!
//! - [`SettingsPage`] is one screen (Strategy): its fields, its body and its save.
//! - [`SettingsController`] is the reference's base controller (Template Method): the permission checks, `get_item`,
//!   and `update_item` run in `speedyspec_admin::WritePipeline` (authorize, the legacy bridge, the menu and
//!   `admin_init`, the save, its answer).
//! - [`save_settings_page`] is the screens' save (`wp_admin_save_settings_page()`), through the shell's
//!   `update_options_page()`.
//! - [`prepare_notice`], [`shown_choice`], [`unshown_checkboxes`], [`parse_legacy_values`] and [`parse_legacy_names`]
//!   are the helpers the screens share.
//! - [`capture_settings_sections`] is `legacySections` (`wp_admin_capture_settings_sections()`): what plugins add to a
//!   settings screen, captured on the classic screen.
//! - [`GeneralSettings`] is `settings/general`, with its plain routes [`GeneralPreview`] and
//!   [`DismissPendingAdminEmail`]; [`MediaSettings`] is `settings/media`; [`WritingSettings`] is `settings/writing`;
//!   [`ReadingSettings`] is `settings/reading`; [`DiscussionSettings`] is `settings/discussion`; [`AllSettings`] is
//!   `settings/all` (the option group `options`), which answers its save itself.
//! - [`PrivacySettings`], [`SetPrivacyPage`] and [`CreatePrivacyPage`] are `settings/privacy` and
//!   `settings/privacy/page`: their own handlers, not a [`SettingsPage`], as the reference's privacy controller does
//!   not extend the settings base.
//! - [`settings_registrar`] and [`settings_operations`] give the routes and operations for the runtime to register
//!   and bind.
//!
//! Patterns: Ports and Adapters (every dependency is a port: [`SettingsPorts`], [`SettingsHelpers`], implemented over
//! PHP by `speedyspec-admin-php`); Strategy ([`SettingsPage`]); Template Method ([`SettingsController`] in the write
//! pipeline); Service Locator, optional (an unbound area port is `None`); Memento (the bridge's guard restores
//! `$_POST`); Value Objects ([`LegacySections`], [`ShownChoice`], [`SettingsNotice`], [`SubmittedValues`],
//! [`ArgSchema`], [`TimezoneChoice`], [`TimezoneTransition`]).

mod capture;
mod controller;
mod kept;
mod legacy_args;
mod notices;
mod operations;
mod page;
mod pages;
mod ports;
mod save;
mod shown;

pub use capture::{LegacySections, capture_settings_sections};
pub use controller::SettingsController;
pub use legacy_args::{ArgKind, ArgPattern, ArgSchema, parse_legacy_names, parse_legacy_values};
pub use notices::{SettingsNotice, notice, prepare_notice};
pub use operations::{SETTINGS_ROUTES, SettingsRoute, settings_operations, settings_registrar};
pub use page::{SettingsPage, SubmittedValues};
pub use pages::{
    AllSettings, CreatePrivacyPage, DiscussionSettings, DismissPendingAdminEmail, GeneralPreview,
    GeneralSettings, MediaSettings, PrivacySettings, ReadingSettings, SetPrivacyPage,
    WritingSettings,
};
pub use ports::{
    ActionPrinter, SettingsHelpers, SettingsPorts, SettingsPortsFactory, TagAttributes,
    TimezoneChoice, TimezoneTransition,
};
pub use save::save_settings_page;
pub use shown::{ShownChoice, shown_choice, unshown_checkboxes};
