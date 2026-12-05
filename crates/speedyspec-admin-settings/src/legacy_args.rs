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

/// Why an argument fails its schema, as `rest_validate_value_from_schema()` reports it: the error's code, message and
/// data (`null` when it has none).
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct SchemaError {
    pub code: &'static str,
    pub message: String,
    pub data: Value,
}

/// `legacy` against the reference's schema: an array of objects with the string properties `name` and `value`, both
/// required, and no other. `translate` is `__()`.
pub(crate) fn validate_legacy(
    value: &Value,
    translate: &dyn Fn(&str) -> String,
) -> Result<(), SchemaError> {
    let param = "legacy";
    let items = rest_list(value).ok_or_else(|| not_of_type(param, "array", translate))?;
    for (index, item) in items.iter().enumerate() {
        let param = format!("{param}[{index}]");
        let properties: Vec<(String, &Value)> = match item {
            Value::Map(entries) => entries.iter().map(|(k, v)| (k.clone(), v)).collect(),
            Value::List(entries) => entries
                .iter()
                .enumerate()
                .map(|(i, v)| (i.to_string(), v))
                .collect(),
            // `rest_is_object( '' )`: an empty object.
            Value::String(s) if s.is_empty() => Vec::new(),
            _ => return Err(not_of_type(&param, "object", translate)),
        };
        for required in ["name", "value"] {
            if !properties.iter().any(|(name, _)| name == required) {
                return Err(SchemaError {
                    code: "rest_property_required",
                    message: translate("%1$s is a required property of %2$s.")
                        .replace("%1$s", required)
                        .replace("%2$s", &param),
                    data: Value::Null,
                });
            }
        }
        for (name, value) in properties {
            if name != "name" && name != "value" {
                return Err(SchemaError {
                    code: "rest_additional_properties_forbidden",
                    message: translate("%1$s is not a valid property of Object.")
                        .replace("%1$s", &name),
                    data: Value::Null,
                });
            }
            if !matches!(value, Value::String(_)) {
                return Err(not_of_type(
                    &format!("{param}[{name}]"),
                    "string",
                    translate,
                ));
            }
        }
    }
    Ok(())
}

/// `legacyNames` against the reference's schema: an array of strings.
pub(crate) fn validate_legacy_names(
    value: &Value,
    translate: &dyn Fn(&str) -> String,
) -> Result<(), SchemaError> {
    let param = "legacyNames";
    let items = rest_list(value).ok_or_else(|| not_of_type(param, "array", translate))?;
    match items
        .iter()
        .position(|item| !matches!(item, Value::String(_)))
    {
        Some(index) => Err(not_of_type(
            &format!("{param}[{index}]"),
            "string",
            translate,
        )),
        None => Ok(()),
    }
}

/// `rest_invalid_type`: `{param} is not of type {kind}.`, with `data.param`.
fn not_of_type(param: &str, kind: &str, translate: &dyn Fn(&str) -> String) -> SchemaError {
    SchemaError {
        code: "rest_invalid_type",
        message: translate("%1$s is not of type %2$s.")
            .replace("%1$s", param)
            .replace("%2$s", kind),
        data: Value::map([("param", Value::from(param))]),
    }
}

/// `rest_is_array()` then `rest_sanitize_array()`: a list, a map with integer keys (its values), or a scalar split as
/// `wp_parse_list()` splits it (on commas and whitespace); `None` for anything else.
pub(crate) fn rest_list(value: &Value) -> Option<Vec<Value>> {
    let split = |text: &str| {
        text.split([',', ' ', '\t', '\n', '\x0b', '\x0c', '\r'])
            .filter(|part| !part.is_empty())
            .map(Value::from)
            .collect()
    };
    match value {
        Value::List(items) => Some(items.clone()),
        Value::Map(entries) => entries
            .keys()
            .all(|key| matches!(key_of(key), Key::Int(_)))
            .then(|| entries.values().cloned().collect()),
        // `wp_parse_list( $int )` keeps the integer's string whole.
        Value::Int(i) => Some(vec![Value::from(i.to_string())]),
        Value::Bool(_) | Value::Float(_) | Value::String(_) | Value::Binary(_) => {
            Some(split(&php_text(value)))
        }
        Value::Null | Value::DateTime(_) => None,
    }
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
