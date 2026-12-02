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
