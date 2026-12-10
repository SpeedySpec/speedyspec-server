//! `PhpSettingsState`: the settings state *is* WordPress's globals (`$wp_settings_errors`, `$wp_settings_sections`,
//! `$wp_settings_fields`, `$new_allowed_options`, `$allowed_options`), read each time, so a plugin editing them
//! directly is seen, and written the way WordPress's functions write them.

use speedyspec_hooks::{Key, Value};
use speedyspec_wp_hooks_contracts::HookValue;
use speedyspec_wp_settings::SettingsState;
use speedyspec_wp_settings_contracts::{SettingsError, SettingsField, SettingsSection};

use crate::php::{empty, get, isset, push_global, text_of, truthy};

/// The settings globals as the settings state (Repository).
#[derive(Clone, Copy, Default)]
pub struct PhpSettingsState;

fn global(name: &str) -> Value {
    speedyspec_php::global(name).unwrap_or(Value::Null)
}

fn field(entry: &Value, name: &str) -> Value {
    get(entry, &Key::Str(name.to_owned()))
        .cloned()
        .unwrap_or(Value::Null)
}

fn values(value: Option<&Value>) -> Vec<Value> {
    match value {
        Some(Value::Array(items)) => items.iter().map(|(_, v)| v.clone()).collect(),
        _ => Vec::new(),
    }
}

/// `! empty( $array[ $key ] ) ? (string) $array[ $key ] : ''`.
fn non_empty_text(array: &Value, key: &str) -> String {
    let value = get(array, &Key::Str(key.to_owned()));
    if empty(value) {
        String::new()
    } else {
        value.map(text_of).unwrap_or_default()
    }
}

/// One `$wp_settings_errors` entry as WordPress's `add_settings_error()` writes it.
pub(crate) fn error_entry(setting: Value, code: Value, message: Value, kind: Value) -> Value {
    Value::Array(vec![
        (Key::Str("setting".into()), setting),
        (Key::Str("code".into()), code),
        (Key::Str("message".into()), message),
        (Key::Str("type".into()), kind),
    ])
}

impl SettingsState for PhpSettingsState {
    fn errors(&self) -> Vec<SettingsError> {
        values(Some(&global("wp_settings_errors")))
            .iter()
            .map(|entry| SettingsError {
                setting: text_of(&field(entry, "setting")),
                code: text_of(&field(entry, "code")),
                message: text_of(&field(entry, "message")),
                kind: text_of(&field(entry, "type")),
            })
            .collect()
    }

    fn push_error(&self, error: SettingsError) {
        let entry = error_entry(
            Value::Str(error.setting),
            Value::Str(error.code),
            Value::Str(error.message),
            Value::Str(error.kind),
        );
        let _ = push_global("wp_settings_errors", &entry);
    }

    fn sections(&self, page: &str) -> Vec<SettingsSection> {
        let sections = global("wp_settings_sections");
        values(isset(&sections, &crate::php::php_key(page)))
            .iter()
            .map(|section| SettingsSection {
                id: text_of(&field(section, "id")),
                title: text_of(&field(section, "title")),
                before_section: text_of(&field(section, "before_section")),
                after_section: text_of(&field(section, "after_section")),
                section_class: text_of(&field(section, "section_class")),
                has_callback: truthy(&field(section, "callback")),
            })
            .collect()
    }

    fn fields(&self, page: &str, section: &str) -> Vec<SettingsField> {
        let fields = global("wp_settings_fields");
        let in_section = isset(&fields, &crate::php::php_key(page))
            .and_then(|page| isset(page, &crate::php::php_key(section)));
        values(in_section)
            .iter()
            .map(|f| {
                let args = field(f, "args");
                SettingsField {
                    id: text_of(&field(f, "id")),
                    title: text_of(&field(f, "title")),
                    label_for: non_empty_text(&args, "label_for"),
                    class: non_empty_text(&args, "class"),
                }
            })
            .collect()
    }

    fn registered_raw(&self) -> HookValue {
        global("new_allowed_options")
    }

    fn set_registered_raw(&self, value: HookValue) {
        let _ = speedyspec_php::set_global("new_allowed_options", &value);
    }

    fn allowed_global(&self) -> HookValue {
        global("allowed_options")
    }

    fn set_allowed_global(&self, value: HookValue) {
        let _ = speedyspec_php::set_global("allowed_options", &value);
    }
}
