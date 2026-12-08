//! Printing the registered sections and fields (`do_settings_sections()`, `do_settings_fields()`), and running one
//! section's or field's callback for the admin API ([`PhpSettingsCallbacks`]). The markup, the helpers called
//! (`wp_kses_post()`, `esc_attr()`, `wp_unique_id()`) and the order things are printed in are WordPress's.

use speedyspec_hooks::{Key, Value};
use speedyspec_php::PhpError;
use speedyspec_php::native::NativeError;
use speedyspec_wp_settings::SettingsCallbacks;
use speedyspec_wp_settings_contracts::RenderedPart;

use crate::php::{
    bytes_of, call, call_value, cast_array, echo, empty, get, is_empty_string, isset, key_of,
    php_key, read_global, string_of, string_value, truthy,
};

fn entry(array: &Value, key: &str) -> Value {
    get(array, &Key::Str(key.to_owned()))
        .cloned()
        .unwrap_or(Value::Null)
}

/// The parts of a PHP string concatenation, joined.
fn concat(parts: &[&[u8]]) -> Vec<u8> {
    parts.concat()
}

/// `name( $value )`, as a string.
fn helper(name: &str, value: Value) -> Result<Vec<u8>, NativeError> {
    string_of(&call(name, &[value])?)
}

/// `do_settings_sections( $page )`.
pub(crate) fn do_settings_sections(page: &Value) -> Result<(), NativeError> {
    let page_key = key_of(page)?;
    let sections = read_global("wp_settings_sections")?;
    let Some(page_sections) = isset(&sections, &page_key) else {
        return Ok(());
    };
    for (_, section) in cast_array(page_sections.clone()) {
        let before = entry(&section, "before_section");
        if !is_empty_string(&before) {
            let class = entry(&section, "section_class");
            let markup = if !is_empty_string(&class) {
                let class = call("esc_attr", &[class])?;
                call("sprintf", &[before, class])?
            } else {
                before
            };
            echo(helper("wp_kses_post", markup)?)?;
        }
        let id = entry(&section, "id");
        let title = entry(&section, "title");
        if truthy(&title) {
            let prefix = concat(&[b"wp-settings-section-", &string_of(&id)?, b"-"]);
            let unique = call("wp_unique_id", &[string_value(prefix)])?;
            let unique = helper("esc_attr", unique)?;
            echo(concat(&[
                b"<h2 id=\"",
                &unique,
                b"\">",
                &string_of(&title)?,
                b"</h2>\n",
            ]))?;
        }
        let callback = entry(&section, "callback");
        if truthy(&callback) {
            call_value(&callback, std::slice::from_ref(&section))?;
        }
        let fields = read_global("wp_settings_fields")?;
        let section_key = key_of(&id)?;
        let has_fields = isset(&fields, &page_key)
            .and_then(|page| isset(page, &section_key))
            .is_some();
        if has_fields {
            echo(b"<table class=\"form-table\" role=\"presentation\">".to_vec())?;
            do_settings_fields(page, &id)?;
            echo(b"</table>".to_vec())?;
        }
        let after = entry(&section, "after_section");
        if !is_empty_string(&after) {
            echo(helper("wp_kses_post", after)?)?;
        }
    }
    Ok(())
}

/// `do_settings_fields( $page, $section )`.
pub(crate) fn do_settings_fields(page: &Value, section: &Value) -> Result<(), NativeError> {
    let fields = read_global("wp_settings_fields")?;
    let Some(in_section) = isset(&fields, &key_of(page)?)
        .and_then(|page| key_of(section).ok().and_then(|key| isset(page, &key)))
    else {
        return Ok(());
    };
    for (_, field) in cast_array(in_section.clone()) {
        let args = entry(&field, "args");
        let class_arg = get(&args, &Key::Str("class".into()));
        let class = if empty(class_arg) {
            Vec::new()
        } else {
            let escaped = helper("esc_attr", class_arg.cloned().unwrap_or(Value::Null))?;
            concat(&[b" class=\"", &escaped, b"\""])
        };
        echo(concat(&[b"<tr", &class, b">"]))?;
        let title = string_of(&entry(&field, "title"))?;
        let label_for = get(&args, &Key::Str("label_for".into()));
        if !empty(label_for) {
            let escaped = helper("esc_attr", label_for.cloned().unwrap_or(Value::Null))?;
            echo(concat(&[
                b"<th scope=\"row\"><label for=\"",
                &escaped,
                b"\">",
                &title,
                b"</label></th>",
            ]))?;
        } else {
            echo(concat(&[b"<th scope=\"row\">", &title, b"</th>"]))?;
        }
        echo(b"<td>".to_vec())?;
        call_value(&entry(&field, "callback"), &[args])?;
        echo(b"</td>".to_vec())?;
        echo(b"</tr>".to_vec())?;
    }
    Ok(())
}

/// `$GLOBALS[ $name ][ $path[0] ][ $path[1] ]...`, when every step is set.
fn lookup(name: &str, path: &[&str]) -> Option<Value> {
    let mut value = speedyspec_php::global(name)?;
    for step in path {
        value = isset(&value, &php_key(step))?.clone();
    }
    Some(value)
}

/// Runs registered callbacks under an output buffer (`_wp_admin_capture_settings_callback()`): what they print, or no
/// HTML and `error` when they throw (every buffer they opened closed, the failure logged under `WP_DEBUG`).
#[derive(Clone, Copy, Default)]
pub struct PhpSettingsCallbacks;

fn ob_level() -> i64 {
    match call("ob_get_level", &[]) {
        Ok(Value::Int(level)) => level,
        _ => 0,
    }
}

fn failed() -> RenderedPart {
    RenderedPart {
        html: String::new(),
        error: true,
    }
}

/// `_wp_admin_capture_callback_as( $callback, array( $argument ), 'Settings API callback for ' . $label )`.
fn capture(callback: &Value, argument: Value, label: &str) -> RenderedPart {
    let level = ob_level();
    if call("ob_start", &[]).is_err() {
        return failed();
    }
    match speedyspec_php::call_catching(callback, &[argument]) {
        Ok(_) => {
            let html = call("ob_get_clean", &[])
                .map(|v| bytes_of(&v))
                .unwrap_or_default();
            RenderedPart {
                html: String::from_utf8_lossy(&html).into_owned(),
                error: false,
            }
        }
        Err(failure) => {
            while ob_level() > level {
                if call("ob_end_clean", &[]).is_err() {
                    break;
                }
            }
            let message = match &failure.error {
                PhpError::Exception { message, .. } => message.clone(),
                other => other.to_string(),
            };
            let debug = call("defined", &[Value::Str("WP_DEBUG".into())]).is_ok_and(|v| truthy(&v))
                && call("constant", &[Value::Str("WP_DEBUG".into())]).is_ok_and(|v| truthy(&v));
            if debug {
                let _ = call(
                    "error_log",
                    &[Value::Str(format!(
                        "Settings API callback for {label} failed: {message}"
                    ))],
                );
            }
            failed()
        }
    }
}

fn nothing() -> RenderedPart {
    RenderedPart {
        html: String::new(),
        error: false,
    }
}

impl SettingsCallbacks for PhpSettingsCallbacks {
    fn section(&self, page: &str, section: &str) -> RenderedPart {
        let Some(registered) = lookup("wp_settings_sections", &[page, section]) else {
            return nothing();
        };
        let callback = entry(&registered, "callback");
        if !truthy(&callback) {
            return nothing();
        }
        let label = format!(
            "section {}",
            String::from_utf8_lossy(&string_of(&entry(&registered, "id")).unwrap_or_default())
        );
        capture(&callback, registered, &label)
    }

    fn field(&self, page: &str, section: &str, field: &str) -> RenderedPart {
        let Some(registered) = lookup("wp_settings_fields", &[page, section, field]) else {
            return nothing();
        };
        let label = format!(
            "field {}",
            String::from_utf8_lossy(&string_of(&entry(&registered, "id")).unwrap_or_default())
        );
        capture(
            &entry(&registered, "callback"),
            entry(&registered, "args"),
            &label,
        )
    }
}
