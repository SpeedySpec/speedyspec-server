//! What a settings screen reads and saves through: the shell's ports, the WordPress helpers still in PHP
//! ([`SettingsHelpers`]) and the area ports (Service Locator, optional: an unbound area is `None`, and the screen shows
//! it as unavailable).

use std::cell::RefCell;
use std::rc::Rc;

use speedyspec_admin::Restore;
use speedyspec_admin_shell::{ShellFailure, ShellPorts};
use speedyspec_wp_hooks_contracts::HookValue;
use speedyspec_wp_i18n_contracts::AvailableTranslations;
use speedyspec_wp_media_contracts::SiteIcons;
use speedyspec_wp_posts_contracts::{PageChoices, PostFormats, PostWrites};
use speedyspec_wp_privacy_contracts::PrivacyPolicy;
use speedyspec_wp_settings_contracts::{
    AllowedOptions, OptionRows, SettingsErrors, SettingsSections,
};
use speedyspec_wp_taxonomy_contracts::TermChoices;
use speedyspec_wp_users_contracts::{Avatars, Locales, UserWrites};

/// Everything a settings screen reads through, resolved for one request.
///
/// The language packs (`LanguagePacks`, sites contracts) join when phase 8's platform release publishes them; until
/// then nothing is bound for them.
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
    /// `wp_get_available_translations()`, for the general screen's languages.
    pub translations: Option<Rc<dyn AvailableTranslations>>,
    /// The privacy screen's page insert.
    pub post_writes: Option<Rc<dyn PostWrites>>,
    /// The `privacy` area: the privacy policy's suggested text, for the privacy screen's page insert.
    pub privacy: Option<Rc<dyn PrivacyPolicy>>,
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
    /// The attributes of each `tag` start tag of `html`, in document order, as `WP_HTML_Tag_Processor`'s
    /// `next_tag( $tag )` finds them and `get_attribute()` reads them (see [`TagAttributes`]).
    fn html_tag_attributes(&self, html: &str, tag: &str) -> Vec<TagAttributes>;
    /// `timezone_identifiers_list( DateTimeZone::ALL_WITH_BC )`.
    fn timezone_identifiers_list(&self) -> Vec<String>;
    /// `esc_attr( $text )`.
    fn esc_attr(&self, text: &str) -> String;
    /// `sprintf( $format, ...$args )`.
    fn sprintf(&self, format: &str, args: &[&str]) -> String;
    /// `error_log( $message )`: a fault that is not plugin code's (plugin failures are logged where they are caught).
    fn error_log(&self, message: &str);
    /// `_x( $text, $context )`.
    fn translate_with_context(&self, text: &str, context: &str) -> String;
    /// `_n( $single, $plural, $number )`.
    fn translate_plural(&self, single: &str, plural: &str, number: i64) -> String;
    /// `$wp_locale->get_weekday( $day )`: the translated name of day `day` (0 for Sunday).
    fn weekday(&self, day: i64) -> String;
    /// `translate_user_role( $name )`.
    fn translate_user_role(&self, name: &str) -> String;
    /// `wp_get_timezone_choices( get_user_locale() )`: the timezone selector's groups, in display order.
    fn timezone_choices(&self) -> Vec<TimezoneChoice>;
    /// `timezone_identifiers_list()`: the canonical identifiers, without the deprecated ones.
    fn canonical_timezone_identifiers(&self) -> Vec<String>;
    /// `(bool) ( new DateTime( 'now', new DateTimeZone( $zone ) ) )->format( 'I' )`: whether `zone` is in daylight
    /// saving time now; `None` when PHP refuses the zone (it throws).
    fn timezone_in_dst(&self, zone: &str) -> Option<bool>;
    /// `timezone_transitions_get( timezone_open( $zone ), time() )[1]`: the next transition of `zone`, if any.
    fn next_timezone_transition(&self, zone: &str) -> Option<TimezoneTransition>;
    /// `sanitize_option( $name, $value )`. A plugin filter's failure is kept for
    /// [`ShellHelpers::take_failure`](speedyspec_admin_shell::ShellHelpers::take_failure).
    fn sanitize_option(&self, name: &str, value: HookValue) -> HookValue;
    /// The value of the constant `name`, or `None` when it is not defined.
    fn constant(&self, name: &str) -> Option<HookValue>;
    /// Adds callbacks at `PHP_INT_MAX` to `pre_option_timezone_string` (answering `timezone_string`) and
    /// `pre_option_gmt_offset` (answering `wp_timezone_override_offset()` for a non-empty `timezone_string`, else
    /// `gmt_offset`), as the preview does, until the guard drops: dropping it removes both, on every path (Memento).
    fn preview_timezone(&self, timezone_string: &str, gmt_offset: HookValue) -> Box<dyn Restore>;
    /// `wp_sprintf( $format, ...$args )`, its `wp_sprintf` and `wp_sprintf_l` filters included (`%l` lists an
    /// array). A plugin filter's failure is kept for
    /// [`ShellHelpers::take_failure`](speedyspec_admin_shell::ShellHelpers::take_failure).
    fn wp_sprintf(&self, format: &str, args: &[HookValue]) -> String;
    /// `wp_generate_password( $length, $special_chars )`, its `random_password` filter included. A plugin filter's
    /// failure is kept for [`ShellHelpers::take_failure`](speedyspec_admin_shell::ShellHelpers::take_failure).
    fn wp_generate_password(&self, length: u32, special_chars: bool) -> String;
    /// `_wp_connectors_mask_api_key( $key )`: all but the last four characters as bullets (at most 16), a key of four
    /// characters or fewer as it is.
    fn connectors_mask_api_key(&self, key: &str) -> String;
    /// The legacy bridge: `$_POST` = what `settings_fields()` posts (`option_page`, `action=update`, and
    /// `_wp_http_referer` when the request has a referer; never a nonce), then `values` (unslashed here; slashed as PHP
    /// holds them; those three keys are not taken from them), and `$_REQUEST` = `array_merge( $_GET, $_POST )`, until
    /// the guard drops (Memento: it restores both on every path).
    fn fill_post(&self, values: &[(String, HookValue)], option_page: &str) -> Box<dyn Restore>;
    /// `get_post( $id )->post_status`: the status column of the post `get_post()` finds, `None` when it finds none.
    fn post_row_status(&self, id: u64) -> Option<String>;
    /// `get_post_status( $id )`, its `get_post_status` filter included, `None` for `false`. A plugin filter's failure
    /// is kept for [`ShellHelpers::take_failure`](speedyspec_admin_shell::ShellHelpers::take_failure).
    fn get_post_status(&self, id: u64) -> Option<String>;
    /// `get_permalink( $id )`, its filters included, `None` for `false`. A plugin filter's failure is kept for
    /// [`ShellHelpers::take_failure`](speedyspec_admin_shell::ShellHelpers::take_failure).
    fn get_permalink(&self, id: u64) -> Option<String>;
    /// `current_theme_supports( $feature )`, its `current_theme_supports-{$feature}` filter included. A plugin
    /// filter's failure is kept for [`ShellHelpers::take_failure`](speedyspec_admin_shell::ShellHelpers::take_failure).
    fn current_theme_supports(&self, feature: &str) -> bool;
    /// `add_filter( 'pre_option_show_avatars', '__return_true', 100 )` until the guard drops, which removes it
    /// (`remove_filter()`, on every path: Memento): avatars forced on while the Discussion screen lists them.
    fn force_show_avatars(&self) -> Box<dyn Restore>;
    /// `add_action( $hook, $callback )` until the guard drops, which removes it (`remove_action()`, on every path:
    /// Memento). The callback is added under the name `callback` (the reference's function name), so a plugin's
    /// `has_action()` or `remove_action()` by that name finds it. It echoes what `print` answers; when `print` answers
    /// a failure, the callback fails as that failure did (a `wp_die()` dies, an exception is thrown), so whoever runs
    /// the action sees it fail.
    fn print_on_action(
        &self,
        hook: &str,
        callback: &'static str,
        print: ActionPrinter,
    ) -> Box<dyn Restore>;
}

/// What an action callback added by [`SettingsHelpers::print_on_action`] prints, computed when the action runs: the
/// markup, or the plugin failure that stopped it.
pub type ActionPrinter = Rc<dyn Fn() -> Result<String, ShellFailure>>;

/// One start tag's attributes as `WP_HTML_Tag_Processor` reads them (Value Object), in source order, the first of each
/// name: the comparable name (lowercased) and the decoded value, `None` for an attribute written without one
/// (`get_attribute()` answering `true`).
pub type TagAttributes = Vec<(String, Option<String>)>;

/// One group of the timezone selector (Value Object): its translated label (empty outside any group) and its options,
/// each a value (an identifier, `UTC`, or a manual offset such as `UTC+5.75`) and a plain-text label.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TimezoneChoice {
    pub group: String,
    pub options: Vec<(String, String)>,
}

/// A timezone transition (Value Object): when it happens and whether daylight saving time begins.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TimezoneTransition {
    pub timestamp: i64,
    pub is_dst: bool,
}
