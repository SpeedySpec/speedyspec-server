//! The settings screens (one [`SettingsPage`](crate::SettingsPage) Strategy each) and their plain routes.

mod general;
mod general_preview;

pub use general::GeneralSettings;
pub use general_preview::{DismissPendingAdminEmail, GeneralPreview};

use speedyspec_admin_contracts::AdminError;
use speedyspec_admin_shell::errors::failed;
use speedyspec_wp_hooks_contracts::HookValue;
use speedyspec_wp_options_contracts::php_string;

use crate::SettingsPorts;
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

/// PHP's `trim()`.
fn php_trim(text: &str) -> &str {
    text.trim_matches([' ', '\t', '\n', '\r', '\0', '\x0B'])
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
