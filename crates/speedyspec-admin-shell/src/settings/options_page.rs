//! `_wp_update_options_page()` (`wp-includes/admin/options.php`): an options group's options saved from a settings
//! form's values. The `general` group's branch (custom date and time formats, the timezone, the language pack) is not
//! here yet: its native page saves through phase 3's settings route, which adds that branch to this function so the
//! settings save has one home.

use speedyspec_wp_hooks_contracts::HookValue;
use speedyspec_wp_options_contracts::OptionsError;
use speedyspec_wp_users_contracts::UserId;

use super::esc_html;
use super::form_values::{SettingsError, value_of};
use crate::ShellPorts;
use crate::notices::php_trim;

/// `_wp_update_options_page( $option_page, $options, $values, array( 'unregistered' => $unregistered ) )` without
/// its `general` branch: each of `options` (trimmed; `_deprecated_argument()` first when `unregistered`) saved with
/// `update_option()` from `values` (`null` when absent, a string trimmed; `values` are already unslashed), the default
/// text domain reloaded when the user's locale changed (read through the users area; not when it is unbound), "Settings
/// save failed." for no options and "Settings saved." when nothing added an error. The request's settings errors.
///
/// An option the options API fails to save (a PHP exception in its filters, a database failure) stops the save: PHP
/// would have stopped there too.
// `values` is a `Vec`: the `general` branch phase 3 adds sets values that may not be there (`gmt_offset`).
#[allow(clippy::ptr_arg)]
pub fn update_options_page(
    ports: &ShellPorts,
    _option_page: &str,
    options: Option<&[String]>,
    values: &mut Vec<(String, HookValue)>,
    unregistered: bool,
) -> Result<Vec<SettingsError>, OptionsError> {
    let helpers = ports.helpers.as_ref();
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
                if unregistered {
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
                    None | Some(HookValue::Null) => HookValue::Null,
                    Some(HookValue::Str(text)) => HookValue::Str(trim_slashed(text).to_owned()),
                    Some(other) => other.clone(),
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
        None => helpers.add_settings_error(
            "general",
            "settings_updated",
            &helpers.translate("Settings save failed."),
            "error",
        ),
    }
    // If no settings errors were registered add a general 'updated' message.
    if helpers.get_settings_errors().is_empty() {
        helpers.add_settings_error(
            "general",
            "settings_updated",
            &helpers.translate("Settings saved."),
            "success",
        );
    }
    Ok(helpers.get_settings_errors())
}

/// `trim()` as the reference runs it on the slashed value: a NUL is `\0` there, so it is not trimmed.
fn trim_slashed(text: &str) -> &str {
    text.trim_matches([' ', '\t', '\n', '\r', '\x0B'])
}
