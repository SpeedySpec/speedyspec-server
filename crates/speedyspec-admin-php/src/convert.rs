//! PHP values (`speedyspec_hooks::Value`) to and from the operation API's neutral values.

use speedyspec_hooks::{Key, Value as Php};
use speedyspec_operation_contracts::Value;

use crate::php_array::key_text;

/// A PHP value as a neutral value: a list for keys 0…n-1 in order, else a map; objects are `null`.
pub(crate) fn from_php(value: &Php) -> Value {
    match &*value.read() {
        Php::Null | Php::Opaque(_) => Value::Null,
        Php::Bool(b) => Value::Bool(*b),
        Php::Int(i) => Value::Int(*i),
        Php::Float(f) => Value::Float(*f),
        Php::Str(s) => Value::String(s.clone()),
        Php::Bytes(b) => match std::str::from_utf8(b) {
            Ok(s) => Value::String(s.to_owned()),
            Err(_) => Value::Binary(b.clone()),
        },
        Php::Array(items) => {
            let is_list = items
                .iter()
                .enumerate()
                .all(|(i, (k, _))| *k == Key::Int(i as i64));
            if is_list && !items.is_empty() {
                Value::List(items.iter().map(|(_, v)| from_php(v)).collect())
            } else {
                Value::map(items.iter().map(|(k, v)| (key_text(k), from_php(v))))
            }
        }
    }
}

/// A PHP value as `json_encode()` writes it, for values WordPress keeps and answers as stored (a transient): an array
/// with keys 0…n-1 in order is a list, the empty array included (`[]`, where [`from_php`] gives `{}`); any other
/// array is a map; an object is a map of its public properties (`{}` when it has none). Bytes that are not UTF-8 stay
/// binary.
pub(crate) fn from_php_json(value: &Php) -> Value {
    match &*value.read() {
        Php::Opaque(_) => Value::map(
            crate::wp::object_vars(value)
                .unwrap_or_default()
                .iter()
                .map(|(k, v)| (key_text(k), from_php_json(v))),
        ),
        Php::Array(items) => {
            let is_list = items
                .iter()
                .enumerate()
                .all(|(i, (k, _))| *k == Key::Int(i as i64));
            if is_list {
                Value::List(items.iter().map(|(_, v)| from_php_json(v)).collect())
            } else {
                Value::map(items.iter().map(|(k, v)| (key_text(k), from_php_json(v))))
            }
        }
        _ => from_php(value),
    }
}

/// A neutral value as a PHP value: a list as keys 0…n-1, a map's numeric-string keys as PHP stores them.
pub(crate) fn to_php(value: &Value) -> Php {
    match value {
        Value::Null => Php::Null,
        Value::Bool(b) => Php::Bool(*b),
        Value::Int(i) => Php::Int(*i),
        Value::Float(f) => Php::Float(*f),
        Value::String(s) => Php::Str(s.clone()),
        Value::Binary(b) => Php::Bytes(b.clone()),
        Value::DateTime(d) => Php::Str(d.to_string()),
        Value::List(items) => crate::php_array::list(items.iter().map(to_php).collect()),
        Value::Map(map) => Php::Array(
            map.iter()
                .map(|(k, v)| (crate::php_array::key_of_str(k), to_php(v)))
                .collect(),
        ),
    }
}
