//! PHP's casts, over the values the shell reads.

use speedyspec_operation_contracts::Value;
use speedyspec_wp_hooks_contracts::{HookValue, Key};

/// A PHP `array()` built by key, as an answer's value: a map, or `[]` when it is empty. An empty map reaches PHP as an
/// object (`{}`, as the reference's `(object) array()`), so a port whose reference starts from a plain `array()` that
/// may stay empty answers it through here: `json_encode()` prints `[]` and a hook reads an array.
pub fn php_array(map: indexmap::IndexMap<String, Value>) -> Value {
    if map.is_empty() {
        Value::List(Vec::new())
    } else {
        Value::Map(map)
    }
}

/// `(int) $value`.
pub fn php_int(value: &Value) -> i64 {
    match value {
        Value::Bool(b) => i64::from(*b),
        Value::Int(i) => *i,
        Value::Float(f) if f.is_finite() => *f as i64,
        Value::String(s) => leading_int(s),
        _ => 0,
    }
}

/// `(int) $value`, for a value read from the options.
pub fn hook_int(value: &HookValue) -> i64 {
    match &*value.read() {
        HookValue::Bool(b) => i64::from(*b),
        HookValue::Int(i) => *i,
        HookValue::Float(f) if f.is_finite() => *f as i64,
        HookValue::Str(s) => leading_int(s),
        HookValue::Bytes(b) => leading_int(&String::from_utf8_lossy(b)),
        _ => 0,
    }
}

/// PHP's integer reading of a numeric string's leading part (`"12abc"` is 12, `"1e3"` is 1000).
fn leading_int(s: &str) -> i64 {
    let s = s.trim_start_matches([' ', '\t', '\n', '\r', '\x0b', '\x0c']);
    let end = s
        .char_indices()
        .take_while(|(i, c)| {
            c.is_ascii_digit() || ((*c == '-' || *c == '+') && *i == 0) || "eE.".contains(*c)
        })
        .last()
        .map_or(0, |(i, c)| i + c.len_utf8());
    let mut text = &s[..end];
    while !text.is_empty() {
        if let Ok(f) = text.parse::<f64>() {
            return if f.is_finite() { f as i64 } else { 0 };
        }
        text = &text[..text.len() - 1];
    }
    0
}

/// PHP's truthiness of a request value read as a boolean argument (`rest_sanitize_boolean()`), or `None` when it is
/// not one (`rest_is_boolean()`).
pub(crate) fn rest_boolean(value: &Value) -> Option<bool> {
    match value {
        Value::Bool(b) => Some(*b),
        Value::Int(0) => Some(false),
        Value::Int(1) => Some(true),
        Value::String(s) => match s.to_ascii_lowercase().as_str() {
            "" | "false" | "0" => Some(false),
            "true" | "1" => Some(true),
            _ => None,
        },
        _ => None,
    }
}

/// A request value read as an integer argument (`rest_is_integer()`), or `None`.
pub fn rest_integer(value: &Value) -> Option<i64> {
    match value {
        Value::Int(i) => Some(*i),
        Value::Float(f) if f.fract() == 0.0 && f.is_finite() => Some(*f as i64),
        Value::String(s) => {
            let f: f64 = s.trim().parse().ok()?;
            (f.fract() == 0.0 && f.is_finite() && !s.trim().is_empty()).then_some(f as i64)
        }
        _ => None,
    }
}

/// PHP's truthiness of a value a filter answered.
pub fn truthy(value: &Value) -> bool {
    match value {
        Value::Null => false,
        Value::Bool(b) => *b,
        Value::Int(i) => *i != 0,
        Value::Float(f) => *f != 0.0,
        Value::String(s) => !s.is_empty() && s != "0",
        Value::Binary(b) => !b.is_empty() && b.as_slice() != b"0",
        Value::DateTime(_) => true,
        Value::List(items) => !items.is_empty(),
        Value::Map(map) => !map.is_empty(),
    }
}

/// PHP's truthiness of a value read from the options.
pub fn hook_truthy(value: &HookValue) -> bool {
    match &*value.read() {
        HookValue::Null => false,
        HookValue::Bool(b) => *b,
        HookValue::Int(i) => *i != 0,
        HookValue::Float(f) => *f != 0.0,
        HookValue::Str(s) => !s.is_empty() && s != "0",
        HookValue::Bytes(b) => !b.is_empty() && b.as_slice() != b"0",
        HookValue::Array(items) => !items.is_empty(),
        _ => true,
    }
}

/// A value read from the options, as the JSON answer carries it: a list for an array with keys 0, 1, 2…, else a map
/// (integer keys as text); a string that is not UTF-8 is read lossily; an object is `null`.
pub(crate) fn hook_value(value: &HookValue) -> Value {
    match &*value.read() {
        HookValue::Null | HookValue::Opaque(_) => Value::Null,
        HookValue::Bool(b) => Value::Bool(*b),
        HookValue::Int(i) => Value::Int(*i),
        HookValue::Float(f) => Value::Float(*f),
        HookValue::Str(s) => Value::String(s.clone()),
        HookValue::Bytes(b) => Value::String(String::from_utf8_lossy(b).into_owned()),
        HookValue::Array(items) => {
            let list = items
                .iter()
                .enumerate()
                .all(|(i, (k, _))| *k == Key::Int(i as i64));
            if list && !items.is_empty() {
                Value::List(items.iter().map(|(_, v)| hook_value(v)).collect())
            } else {
                Value::map(items.iter().map(|(k, v)| {
                    let key = match k {
                        Key::Int(i) => i.to_string(),
                        Key::Str(s) => s.clone(),
                    };
                    (key, hook_value(v))
                }))
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A PHP `array()` built by key answers `[]` when it is empty (as `json_encode()` prints it, and as a hook reads it:
    /// an array, never an object) and a map otherwise.
    #[test]
    fn an_empty_php_array_is_a_list() {
        assert_eq!(php_array(Default::default()), Value::List(Vec::new()));
        let one: indexmap::IndexMap<String, Value> =
            [("all".to_owned(), Value::Int(2))].into_iter().collect();
        assert_eq!(php_array(one.clone()), Value::Map(one));
    }
}
