//! The settings screens (one [`SettingsPage`](crate::SettingsPage) Strategy each), their plain routes, and the
//! privacy screen's own handlers.

mod all;
mod discussion;
mod general;
mod general_preview;
mod media;
mod privacy;
mod reading;
mod writing;

pub use all::AllSettings;
pub use discussion::DiscussionSettings;
pub use general::GeneralSettings;
pub use general_preview::{DismissPendingAdminEmail, GeneralPreview};
pub use media::MediaSettings;
pub(crate) use privacy::page_args as privacy_page_args;
pub use privacy::{CreatePrivacyPage, PrivacySettings, SetPrivacyPage};
pub use reading::ReadingSettings;
pub use writing::WritingSettings;

use std::cell::RefCell;
use std::rc::Rc;

use indexmap::IndexMap;
use speedyspec_admin::Restore;
use speedyspec_admin_contracts::AdminError;
use speedyspec_admin_shell::errors::failed;
use speedyspec_operation_contracts::Value;
use speedyspec_wp_hooks_contracts::HookValue;
use speedyspec_wp_options_contracts::{php_empty, php_string};

use crate::SettingsPorts;
use crate::legacy_args::{hook_value, numeric};
use crate::save::checked;

/// `get_option( $name )`: a failure of a plugin's option filter is answered as it failed, any other 500.
fn option(p: &SettingsPorts, name: &str) -> Result<HookValue, AdminError> {
    checked(p, p.shell.options.get_option(name, None))
}

/// A plugin failure a helper kept (a filter's `wp_die()` or exception, which PHP would not have got past), answered
/// as WordPress answers it.
fn helpers_ok(p: &SettingsPorts) -> Result<(), AdminError> {
    match p.shell.helpers.take_failure() {
        Some(failure) => Err(failed(&p.shell, failure)),
        None => Ok(()),
    }
}

/// PHP's `(string)` cast (an array is `Array`).
fn text(value: &HookValue) -> String {
    match php_string(&value.read()) {
        Some(bytes) => String::from_utf8_lossy(&bytes).into_owned(),
        None => "Array".into(),
    }
}

/// PHP's `(float)` cast: a string's leading number, `0` without one.
fn php_float(value: &HookValue) -> f64 {
    match &*value.read() {
        HookValue::Bool(b) => f64::from(u8::from(*b)),
        HookValue::Int(i) => *i as f64,
        HookValue::Float(f) => *f,
        HookValue::Array(items) => f64::from(u8::from(!items.is_empty())),
        HookValue::Null | HookValue::Opaque(_) => 0.0,
        other => leading_number(&text(other)),
    }
}

/// PHP's `(int)` cast.
fn php_int(value: &HookValue) -> i64 {
    match &*value.read() {
        HookValue::Int(i) => *i,
        other => php_float(other) as i64,
    }
}

/// The number a string starts with (after leading whitespace), as PHP's numeric casts read it.
fn leading_number(text: &str) -> f64 {
    let text = text.trim_start_matches([' ', '\t', '\n', '\r', '\x0B', '\x0C']);
    let bytes = text.as_bytes();
    let mut end = 0;
    if matches!(bytes.first(), Some(b'+' | b'-')) {
        end = 1;
    }
    let digits = |from: usize| {
        bytes[from..]
            .iter()
            .take_while(|b| b.is_ascii_digit())
            .count()
    };
    let whole = digits(end);
    end += whole;
    let mut fraction = 0;
    if bytes.get(end) == Some(&b'.') {
        fraction = digits(end + 1);
        if whole + fraction > 0 {
            end += 1 + fraction;
        }
    }
    if whole + fraction == 0 {
        return 0.0;
    }
    if matches!(bytes.get(end), Some(b'e' | b'E')) {
        let sign = usize::from(matches!(bytes.get(end + 1), Some(b'+' | b'-')));
        let exponent = digits(end + 1 + sign);
        if exponent > 0 {
            end += 1 + sign + exponent;
        }
    }
    text[..end].parse().unwrap_or(0.0)
}

/// A choice's label as text, as the reference's `html_entity_decode( wp_strip_all_tags( $label ), ENT_QUOTES |
/// ENT_HTML5, 'UTF-8' )`, but decoded with `ENT_QUOTES` only (`ShellHelpers::html_entity_decode`): a known drift for
/// the named references only HTML5 defines.
fn label(p: &SettingsPorts, html: &str) -> String {
    p.shell
        .helpers
        .html_entity_decode(&p.shell.helpers.strip_tags(html))
}

/// A page select's option text as the Tag Processor reads what `Walker_PageDropdown` prints: three no-break spaces
/// (`&nbsp;`) per `depth`, then the label `esc_html()`'d (which keeps the entities it already has) and decoded back to
/// text, so the label decoded (`ShellHelpers::html_entity_decode`, the same known drift as [`label`]).
fn indented_label(p: &SettingsPorts, label: &str, depth: u32) -> String {
    "\u{a0}".repeat(3 * depth as usize) + &p.shell.helpers.html_entity_decode(label)
}

/// PHP's `trim()`.
fn php_trim(text: &str) -> &str {
    text.trim_matches([' ', '\t', '\n', '\r', '\0', '\x0B'])
}

/// What a screen keeps for the save running (the reference's controller properties, such as Writing's `$flags`):
/// set when the save begins, cleared when its guard drops at the end of the save (Memento).
struct SaveState<T>(Rc<RefCell<Option<T>>>);

impl<T> Default for SaveState<T> {
    fn default() -> Self {
        SaveState(Rc::default())
    }
}

impl<T: Copy + 'static> SaveState<T> {
    /// What the save running keeps, if a save is running.
    fn get(&self) -> Option<T> {
        *self.0.borrow()
    }

    /// Keeps `value` until the guard drops.
    fn begin(&self, value: T) -> Box<dyn Restore> {
        *self.0.borrow_mut() = Some(value);
        Box::new(EndSave(self.0.clone()))
    }
}

/// Clears a [`SaveState`] when dropped.
struct EndSave<T>(Rc<RefCell<Option<T>>>);

impl<T> Drop for EndSave<T> {
    fn drop(&mut self) {
        self.0.borrow_mut().take();
    }
}

impl<T> Restore for EndSave<T> {}

/// PHP's `(bool)` cast of a filter's answer.
fn truthy(value: &Value) -> bool {
    !php_empty(&hook_value(value))
}

/// PHP 8's loose `$value < $number`: a bool or null compared as bools, a numeric string as a number, any other string
/// with the number's string, an array never less.
fn php_less_than(value: &HookValue, number: i64) -> bool {
    match &*value.read() {
        HookValue::Null => number != 0,
        HookValue::Bool(b) => !*b && number != 0,
        HookValue::Int(i) => *i < number,
        HookValue::Float(f) => *f < number as f64,
        HookValue::Str(s) => match numeric(&Value::String(s.clone())) {
            Some(n) => n < number as f64,
            None => s.as_bytes() < number.to_string().as_bytes(),
        },
        HookValue::Bytes(b) => b.as_slice() < number.to_string().as_bytes(),
        HookValue::Array(_) => false,
        // An object compared with a number is 1.
        HookValue::Opaque(_) => 1 < number,
    }
}

/// The read body, with `"unavailable": [areas]` last when an area it needs is unbound.
fn with_unavailable(
    mut data: IndexMap<String, Value>,
    areas: &[&'static str],
) -> IndexMap<String, Value> {
    let mut unavailable = Vec::new();
    for area in areas {
        unavailable_area(&mut unavailable, area);
    }
    if !unavailable.is_empty() {
        let areas = unavailable.into_iter().map(Value::from).collect();
        data.insert("unavailable".into(), Value::List(areas));
    }
    data
}

/// Adds `area` to `unavailable` once.
fn unavailable_area(unavailable: &mut Vec<&'static str>, area: &'static str) {
    if !unavailable.contains(&area) {
        unavailable.push(area);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn numeric_casts_read_the_leading_number() {
        assert_eq!(leading_number("2"), 2.0);
        assert_eq!(leading_number(" -3.5abc"), -3.5);
        assert_eq!(leading_number("1e3"), 1000.0);
        assert_eq!(leading_number(".5"), 0.5);
        assert_eq!(leading_number("abc"), 0.0);
        assert_eq!(leading_number("-"), 0.0);
        assert_eq!(php_int(&HookValue::Str("9.9".into())), 9);
        assert_eq!(php_float(&HookValue::Bool(true)), 1.0);
    }
}
