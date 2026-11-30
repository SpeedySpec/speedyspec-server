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

/// A neutral value as a PHP value.
pub(crate) fn to_php(value: &Value) -> Php {
    match value {
        Value::Null => Php::Null,
        Value::Bool(b) => Php::Bool(*b),
        Value::Int(i) => Php::Int(*i),
        Value::Float(f) => Php::Float(*f),
        Value::String(s) => Php::Str(s.clone()),
        Value::Binary(b) => Php::Bytes(b.clone()),
        Value::DateTime(d) => Php::Str(d.to_string()),
        Value::List(items) => Php::Array(
            items
                .iter()
                .enumerate()
                .map(|(i, v)| (Key::Int(i as i64), to_php(v)))
                .collect(),
        ),
        Value::Map(map) => Php::Array(
            map.iter()
                .map(|(k, v)| (crate::php_array::key_of_str(k), to_php(v)))
                .collect(),
        ),
    }
}
