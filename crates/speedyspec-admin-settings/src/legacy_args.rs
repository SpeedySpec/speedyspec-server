//! The `legacy` and `legacyNames` arguments: the controls plugins added to a screen, parsed as PHP parses a posted
//! form (the reference's `parse_legacy_values()` and `parse_legacy_names()`), and the conversions between request
//! values and PHP values.

use indexmap::IndexMap;
use speedyspec_admin_contracts::FormPost;
use speedyspec_admin_shell::form_values;
use speedyspec_operation_contracts::Value;
use speedyspec_wp_hooks_contracts::{HookValue, Key};
use speedyspec_wp_options_contracts::php_string;

/// `parse_str()` over each `{name, value}` pair, `rawurlencode`d: `acme[color]` nests and `acme[]` appends, as in
/// `$_POST`. A pair that is not a map with a non-empty string `name` and a non-null `value` is skipped; the value is
/// `(string)`-cast.
pub fn parse_legacy_values(pairs: &[Value]) -> IndexMap<String, Value> {
    let fields = pairs
        .iter()
        .filter_map(|pair| {
            let (Some(Value::String(name)), Some(value)) = (pair.get("name"), pair.get("value"))
            else {
                return None;
            };
            if name.is_empty() || matches!(value, Value::Null) {
                return None;
            }
            Some((name.clone(), php_text(value)))
        })
        .collect();
    parsed(fields)
        .into_iter()
        .map(|(name, value)| (name, neutral(&value)))
        .collect()
}

/// The option names of the plugins' controls (`acme[color]` and `acme[]` name `acme`): `parse_str()`'s keys over
/// each non-empty string name, `rawurlencode`d.
pub fn parse_legacy_names(names: &[Value]) -> Vec<String> {
    let fields = names
        .iter()
        .filter_map(|name| match name {
            Value::String(name) if !name.is_empty() => Some((name.clone(), String::new())),
            _ => None,
        })
        .collect();
    parsed(fields).into_iter().map(|(name, _)| name).collect()
}

/// `parse_str()` over `name=value` pairs whose parts were `rawurlencode`d: the names as PHP registers them.
fn parsed(fields: Vec<(String, String)>) -> Vec<(String, HookValue)> {
    form_values(&FormPost {
        fields,
        query: Default::default(),
    })
}

/// PHP's `(string)` cast of a request value (an array is `Array`, as PHP casts one, with a warning).
pub(crate) fn php_text(value: &Value) -> String {
    match php_string(&hook_value(value)) {
        Some(bytes) => String::from_utf8_lossy(&bytes).into_owned(),
        None => "Array".into(),
    }
}

/// A request value as PHP holds it: a list and a map are arrays (a canonical decimal key is an integer key).
pub(crate) fn hook_value(value: &Value) -> HookValue {
    match value {
        Value::Null => HookValue::Null,
        Value::Bool(b) => HookValue::Bool(*b),
        Value::Int(i) => HookValue::Int(*i),
        Value::Float(f) => HookValue::Float(*f),
        Value::String(s) => HookValue::Str(s.clone()),
        Value::Binary(b) => HookValue::Bytes(b.clone()),
        Value::DateTime(t) => HookValue::Str(t.to_string()),
        Value::List(items) => HookValue::Array(
            items
                .iter()
                .enumerate()
                .map(|(i, v)| (Key::Int(i as i64), hook_value(v)))
                .collect(),
        ),
        Value::Map(entries) => HookValue::Array(
            entries
                .iter()
                .map(|(k, v)| (key_of(k), hook_value(v)))
                .collect(),
        ),
    }
}

/// A PHP value as a request value: an array with the keys 0, 1, … in order is a list (as `json_encode()` writes it),
/// any other array a map.
pub(crate) fn neutral(value: &HookValue) -> Value {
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
            if list {
                Value::List(items.iter().map(|(_, v)| neutral(v)).collect())
            } else {
                Value::Map(
                    items
                        .iter()
                        .map(|(k, v)| (key_text(k), neutral(v)))
                        .collect(),
                )
            }
        }
    }
}

/// An array key as PHP makes it from a string: a canonical decimal integer is an integer key.
fn key_of(s: &str) -> Key {
    let digits = s.strip_prefix('-').unwrap_or(s);
    let canonical = s == "0"
        || (!digits.is_empty()
            && !digits.starts_with('0')
            && digits.bytes().all(|b| b.is_ascii_digit()));
    match canonical.then(|| s.parse::<i64>().ok()).flatten() {
        Some(i) => Key::Int(i),
        None => Key::Str(s.to_owned()),
    }
}

fn key_text(key: &Key) -> String {
    match key {
        Key::Int(i) => i.to_string(),
        Key::Str(s) => s.clone(),
    }
}
