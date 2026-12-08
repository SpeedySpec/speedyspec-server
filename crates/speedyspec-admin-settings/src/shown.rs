//! What the classic controls show over a stored value (ruling P7): the native page shows and sends what a classic
//! save would post, and `unshown` names the fields where that differs from the stored value.

use speedyspec_operation_contracts::Value;
use speedyspec_wp_hooks_contracts::HookValue;
use speedyspec_wp_options_contracts::php_string;

use crate::SettingsPorts;
use crate::legacy_args::php_text;

/// What a select shows over a stored value (Value Object).
#[derive(Clone, Debug, PartialEq)]
pub struct ShownChoice {
    /// The value the select shows, which a classic save stores.
    pub value: Value,
    /// Whether that differs from the stored value.
    pub unshown: bool,
}

/// `_wp_admin_settings_shown_choice()`: a stored value that is none of the choices (each a map with its `value`,
/// compared as strings) shows the first choice; with no choices, `nothing` (what a classic save stores for a select
/// without options), else the stored value.
pub fn shown_choice(value: &Value, choices: &[Value], nothing: Option<Value>) -> ShownChoice {
    let stored = php_text(value);
    let choice_value = |choice: &Value| choice.get("value").cloned().unwrap_or_default();
    let shown = match choices.first() {
        None => nothing.unwrap_or_else(|| value.clone()),
        Some(first) => {
            if choices.iter().any(|c| php_text(&choice_value(c)) == stored) {
                value.clone()
            } else {
                choice_value(first)
            }
        }
    };
    let unshown = php_text(&shown) != stored;
    ShownChoice {
        value: shown,
        unshown,
    }
}

/// `_wp_admin_settings_unshown_checkboxes()`: of the checkboxes `names` (each posting `1`) that are `fields` of the
/// site, those whose stored value is not `1`, empty or `0` (an array counts as `array`), in the order given. An option
/// that cannot be read counts as unset (`false`).
pub fn unshown_checkboxes(p: &SettingsPorts, names: &[&str], fields: &[&str]) -> Vec<String> {
    names
        .iter()
        .filter(|name| fields.contains(name))
        .filter(|name| {
            let stored = p
                .shell
                .options
                .get_option(name, None)
                .unwrap_or(HookValue::Bool(false));
            let text = match &*stored.read() {
                // `is_scalar()` is false for null and arrays.
                HookValue::Null | HookValue::Array(_) => b"array".to_vec(),
                scalar => php_string(scalar).unwrap_or_else(|| b"array".to_vec()),
            };
            !matches!(text.as_slice(), b"1" | b"" | b"0")
        })
        .map(|name| (*name).to_owned())
        .collect()
}
