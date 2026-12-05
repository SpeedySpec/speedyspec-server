//! `_wp_update_options_page()` (`wp-includes/admin/options.php`): an options group's options saved from a settings
//! form's values, the `general` group's branch (custom date and time formats, the timezone, the language pack)
//! included. `options.php`'s update branch (`OptionsTarget`) and the native settings pages' routes both save through
//! it, so the settings save has one home.

use std::cell::RefCell;

use speedyspec_wp_hooks_contracts::HookValue;
use speedyspec_wp_options_contracts::{OptionsError, php_string};
use speedyspec_wp_settings_contracts::SettingsErrors;
use speedyspec_wp_users_contracts::UserId;

use super::esc_html;
use super::form_values::{SettingsError, value_of};
use crate::ShellPorts;
use crate::notices::php_trim;

/// What `_wp_update_options_page()` reads beyond the shell's ports: the `settings` area's errors, the timezone
/// identifiers (`timezone_identifiers_list( DateTimeZone::ALL_WITH_BC )`) and `current_user_can( 'install_languages' )`
/// (both asked only by the `general` branch), and
/// where a step skipped for an unbound area is listed (Collecting Parameter: the caller answers it as
/// `unavailable`).
///
/// The language packs (`LanguagePacks`, phase 8's sites contracts) join when their platform release publishes them;
/// until then they are unbound.
pub struct OptionsPageSettings<'a> {
    pub errors: &'a dyn SettingsErrors,
    pub timezone_ids: &'a dyn Fn() -> Vec<String>,
    pub can_install_languages: &'a dyn Fn() -> bool,
    pub skipped: &'a RefCell<Vec<&'static str>>,
}

/// `_wp_update_options_page()`'s `$args`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct OptionsPageArgs {
    /// `_deprecated_argument()` for each option first (`options.php` saving `page_options`).
    pub unregistered: bool,
    /// An option absent from `values` keeps its value (the settings routes); `options.php` saves it as null.
    pub absent_unchanged: bool,
}

/// `\c\u\s\t\o\m`: the value of the custom date or time format's radio.
const CUSTOM_FORMAT: &str = r"\c\u\s\t\o\m";

/// `_wp_update_options_page( $option_page, $options, $values, $args )`: the `general` group's branch, then each of
/// `options` (trimmed; `_deprecated_argument()` first when `unregistered`; skipped when absent from `values` and
/// `absent_unchanged`) saved with `update_option()` from `values` (`null` when absent, a scalar trimmed; `values` are
/// already unslashed), the default text domain reloaded when the user's locale changed (read through the users area;
/// not when it is unbound), "Settings save failed." for no options and "Settings saved." when nothing added an error.
/// The request's settings errors.
///
/// An option the options API fails to save (a PHP exception in its filters, a database failure) stops the save: PHP
/// would have stopped there too.
pub fn update_options_page(
    ports: &ShellPorts,
    settings: &OptionsPageSettings<'_>,
    option_page: &str,
    options: Option<&[String]>,
    values: &mut Vec<(String, HookValue)>,
    args: OptionsPageArgs,
) -> Result<Vec<SettingsError>, OptionsError> {
    let helpers = ports.helpers.as_ref();
    if option_page == "general" {
        general(ports, settings, values)?;
    }
    match options.filter(|options| !options.is_empty()) {
        Some(options) => {
            // `get_user_locale()`: the current user's (user 0 is the current user, as WordPress reads it).
            let locale = || {
                ports
                    .profiles
                    .as_ref()
                    .and_then(|profiles| profiles.user_locale(UserId(0)).ok())
            };
            let user_language_old = locale();
            for option in options {
                if args.unregistered {
                    let message = helpers
                        .translate(
                            "The %1$s setting is unregistered. Unregistered settings are deprecated. See <a href=\"%2$s\">documentation on the Settings API</a>.",
                        )
                        .replacen("%1$s", &format!("<code>{}</code>", esc_html(option)), 1)
                        .replacen(
                            "%2$s",
                            &helpers.translate(
                                "https://developer.wordpress.org/plugins/settings/settings-api/",
                            ),
                            1,
                        );
                    helpers.deprecated_argument("options.php", "2.7.0", &message);
                }
                let option = php_trim(option);
                let value = match value_of(values, option) {
                    None if args.absent_unchanged => continue,
                    None | Some(HookValue::Null) => HookValue::Null,
                    Some(HookValue::Array(items)) => HookValue::Array(items.clone()),
                    // `trim()` makes a string of any other scalar.
                    Some(other) => match php_string(other) {
                        Some(text) => {
                            HookValue::Str(trim_slashed(&String::from_utf8_lossy(&text)).to_owned())
                        }
                        None => other.clone(),
                    },
                };
                ports
                    .options
                    .update_option(option, value, HookValue::Null)?;
            }
            // Switch translation in case WPLANG was changed.
            let user_language_new = locale();
            if let (Some(old), Some(new)) = (user_language_old, user_language_new)
                && old != new
            {
                helpers.load_default_textdomain(&new);
            }
        }
        None => settings.errors.add(general_error(
            helpers.translate("Settings save failed."),
            "error",
        )),
    }
    // If no settings errors were registered add a general 'updated' message.
    if settings.errors.all().is_empty() {
        settings.errors.add(general_error(
            helpers.translate("Settings saved."),
            "success",
        ));
    }
    Ok(settings.errors.all())
}

/// The `general` group's branch: the custom date and time formats, a `UTC±` zone as a manual offset, an unknown zone
/// reset to the current one (with its error), and the language pack of a new `WPLANG`.
fn general(
    ports: &ShellPorts,
    settings: &OptionsPageSettings<'_>,
    values: &mut Vec<(String, HookValue)>,
) -> Result<(), OptionsError> {
    // Handle custom date/time formats.
    for (format, custom) in [
        ("date_format", "date_format_custom"),
        ("time_format", "time_format_custom"),
    ] {
        let chosen_custom =
            matches!(value_of(values, format), Some(HookValue::Str(s)) if s == CUSTOM_FORMAT);
        let custom = value_of(values, custom).filter(|v| !matches!(v, HookValue::Null));
        if chosen_custom && let Some(custom) = custom.cloned() {
            set(values, format, custom);
        }
    }

    // Map UTC+- timezones to gmt_offsets and set timezone_string to empty.
    match value_of(values, "timezone_string").cloned() {
        None | Some(HookValue::Null) => {}
        Some(HookValue::Str(zone))
            if !php_empty(&HookValue::Str(zone.clone())) && is_utc(&zone) =>
        {
            // `preg_replace( '/UTC\+?/', '', $zone )`.
            let offset = zone.replace("UTC+", "").replace("UTC", "");
            set(values, "gmt_offset", HookValue::Str(offset));
            set(values, "timezone_string", HookValue::Str(String::new()));
        }
        Some(zone) => {
            let known =
                matches!(&zone, HookValue::Str(zone) if (settings.timezone_ids)().contains(zone));
            if !known {
                // Reset to the current value.
                let current = ports.options.get_option("timezone_string", None)?;
                if php_empty(&current) {
                    let offset = ports.options.get_option("gmt_offset", None)?;
                    set(values, "gmt_offset", offset);
                    set(values, "timezone_string", HookValue::Str(String::new()));
                } else {
                    set(values, "timezone_string", current);
                }
                settings.errors.add(general_error(
                    ports.helpers.translate(
                        "The timezone you have entered is not valid. Please select a valid timezone.",
                    ),
                    "error",
                ));
            }
        }
    }

    // Handle translation installation. The download arrives with phase 8's `LanguagePacks`; until then the value is
    // kept and the step is listed as skipped.
    if value_of(values, "WPLANG").is_some_and(|v| !php_empty(v))
        && (settings.can_install_languages)()
    {
        let mut skipped = settings.skipped.borrow_mut();
        if !skipped.contains(&"i18n") {
            skipped.push("i18n");
        }
    }
    Ok(())
}

/// `preg_match( '/^UTC[+-]/', $zone )`.
fn is_utc(zone: &str) -> bool {
    zone.strip_prefix("UTC")
        .is_some_and(|rest| rest.starts_with(['+', '-']))
}

/// `$values[ $name ] = $value`: replaced in place, or added last.
fn set(values: &mut Vec<(String, HookValue)>, name: &str, value: HookValue) {
    match values.iter_mut().find(|(key, _)| key == name) {
        Some((_, slot)) => *slot = value,
        None => values.push((name.to_owned(), value)),
    }
}

/// PHP's `empty()` on a set value: `null`, `false`, `0`, `0.0`, `''`, `'0'` and the empty array.
fn php_empty(value: &HookValue) -> bool {
    match value {
        HookValue::Null | HookValue::Bool(false) => true,
        HookValue::Int(i) => *i == 0,
        HookValue::Float(f) => *f == 0.0,
        HookValue::Str(s) => s.is_empty() || s == "0",
        HookValue::Bytes(b) => b.is_empty() || b == b"0",
        HookValue::Array(items) => items.is_empty(),
        _ => false,
    }
}

/// `add_settings_error( 'general', 'settings_updated', $message, $type )`.
fn general_error(message: String, kind: &str) -> SettingsError {
    SettingsError {
        setting: "general".into(),
        code: "settings_updated".into(),
        message,
        kind: kind.into(),
    }
}

/// `trim()` as the reference runs it on the slashed value: a NUL is `\0` there, so it is not trimmed.
fn trim_slashed(text: &str) -> &str {
    text.trim_matches([' ', '\t', '\n', '\r', '\x0B'])
}
