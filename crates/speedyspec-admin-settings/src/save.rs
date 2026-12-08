//! The settings save (`wp_admin_save_settings_page()`): a screen's values as the classic form posts them, plus the
//! plugins' controls (`legacy`) for the options of the screen's group that are not its fields, saved through
//! `_wp_update_options_page()` with absent options kept.
//!
//! The legacy bridge (`$_POST`) and the menu (`admin_init`) are the write pipeline's, run before the save; the
//! pipeline restores the superglobals after it (Memento).

use speedyspec_admin_contracts::AdminError;
use speedyspec_admin_shell::errors::{error, failed};
use speedyspec_admin_shell::{
    OptionsPageArgs, OptionsPageSettings, SettingsError, update_options_page,
};
use speedyspec_wp_hooks_contracts::HookValue;

use crate::legacy_args::hook_value;
use crate::{SettingsPorts, SubmittedValues};

/// `wp_admin_save_settings_page( $page, $fields, $values, $legacy, $legacy_names, $checkbox_values )` after its
/// `_wp_admin_settings_page_load()` (the pipeline's): the group's allowed options as `options.php` computes them
/// (`_wp_admin_classic_allowed_options()`, read after `admin_init`, so a `register_setting()` there counts), then
///
/// - each of `fields` given: a boolean as its checkbox posts it (its on-value when true, its off-value when false;
///   `1` and nothing without an entry in `checkbox_values`), anything else as given;
/// - with `legacy`, each allowed option of the group that is not a field: its `legacy` value, or null when it is
///   among `legacy_names` without one (an unchecked control); an option with no control keeps its value;
///
/// saved with `absent_unchanged`. The request's settings errors.
///
/// The controller refuses an unbound `settings` area (501) before the save, so the area is not checked here: the
/// `let … else` below only unwraps the two ports, defensively.
pub fn save_settings_page(
    p: &SettingsPorts,
    page: &str,
    fields: &[&str],
    values: SubmittedValues,
    checkbox_values: &[(&str, &str, Option<&str>)],
) -> Result<Vec<SettingsError>, AdminError> {
    let (Some(allowed), Some(errors)) = (&p.allowed, &p.errors) else {
        return Err(AdminError::Unavailable {
            area: "settings".into(),
        });
    };
    let group = checked(p, allowed.classic_allowed_options())?
        .into_iter()
        .find(|(name, _)| name == page)
        .map(|(_, options)| options);

    let mut submitted: Vec<(String, HookValue)> = Vec::new();
    for (field, value) in &values.values {
        if !fields.contains(&field.as_str()) {
            continue;
        }
        let value = match value {
            speedyspec_operation_contracts::Value::Bool(checked) => {
                // As a checkbox posts it: its on-value, or its off-value ('1', or nothing, by default).
                let (on, off) = checkbox_values
                    .iter()
                    .find(|(name, _, _)| name == field)
                    .map_or(("1", None), |(_, on, off)| (*on, *off));
                let posted = if *checked { Some(on) } else { off };
                posted.map_or(HookValue::Null, |v| HookValue::Str(v.to_owned()))
            }
            value => hook_value(value),
        };
        set(&mut submitted, field, value);
    }

    if let (Some(legacy), Some(group)) = (&values.legacy, &group) {
        for option in group {
            let option = option.trim_matches([' ', '\t', '\n', '\r', '\0', '\x0B']);
            if fields.contains(&option) {
                continue;
            }
            if let Some(value) = legacy.get(option) {
                set(&mut submitted, option, hook_value(value));
            } else if values.legacy_names.iter().any(|name| name == option) {
                set(&mut submitted, option, HookValue::Null);
            }
        }
    }

    let timezone_ids = || p.helpers.timezone_identifiers_list();
    // `current_user_can( 'install_languages' )`, through the identity port `options.php`'s save uses too.
    let user = values.user;
    let can_install_languages = || p.shell.identity.can(user, "install_languages", &[]);
    let settings = OptionsPageSettings {
        errors: errors.as_ref(),
        timezone_ids: &timezone_ids,
        can_install_languages: &can_install_languages,
        skipped: &p.skipped,
    };
    update_options_page(
        &p.shell,
        &settings,
        page,
        group.as_deref(),
        &mut submitted,
        OptionsPageArgs {
            unregistered: false,
            absent_unchanged: true,
        },
    )
    .map_err(|_| captured(p).unwrap_or_else(|| internal(p)))
}

/// `$submitted[ $name ] = $value`.
fn set(values: &mut Vec<(String, HookValue)>, name: &str, value: HookValue) {
    match values.iter_mut().find(|(key, _)| key == name) {
        Some((_, slot)) => *slot = value,
        None => values.push((name.to_owned(), value)),
    }
}

/// A settings port's answer, or its failure: the plugin failure the helpers captured (a filter's `wp_die()` or
/// exception, answered as WordPress answers it), else 500.
pub(crate) fn checked<T, E>(p: &SettingsPorts, answer: Result<T, E>) -> Result<T, AdminError> {
    if let Some(failure) = captured(p) {
        return Err(failure);
    }
    answer.map_err(|_| internal(p))
}

/// The plugin failure the helpers captured since the last call, as the answer.
fn captured(p: &SettingsPorts) -> Option<AdminError> {
    p.shell
        .helpers
        .take_failure()
        .map(|failure| failed(&p.shell, failure))
}

/// A failure the save cannot answer otherwise (the allowed options' filter, the options API): 500.
pub(crate) fn internal(p: &SettingsPorts) -> AdminError {
    error(
        "ss_admin_error",
        p.shell
            .helpers
            .translate("The request could not be processed."),
        500,
    )
}
