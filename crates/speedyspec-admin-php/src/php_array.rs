//! PHP array semantics over `Value::Array`: key normalization, appending, removal and `ksort`, for the menu globals.

use std::cmp::Ordering;

use speedyspec_hooks::{Key, Value};

use crate::wp::{float_to_string, numeric};

/// The key PHP stores for `value` used as an array key: canonical integer strings, bools and floats become integers.
pub(crate) fn key_of(value: &Value) -> Key {
    match value {
        Value::Int(i) => Key::Int(*i),
        Value::Bool(b) => Key::Int(i64::from(*b)),
        Value::Float(f) => Key::Int(f.trunc() as i64),
        Value::Null => Key::Str(String::new()),
        other => key_of_str(&crate::wp::text_of(other)),
    }
}

/// The key PHP stores for the string `s`.
pub(crate) fn key_of_str(s: &str) -> Key {
    let canonical = s == "0"
        || (!s.is_empty() && {
            let digits = s.strip_prefix('-').unwrap_or(s);
            !digits.is_empty()
                && !digits.starts_with('0')
                && digits.bytes().all(|b| b.is_ascii_digit())
        });
    match canonical.then(|| s.parse::<i64>().ok()).flatten() {
        Some(i) => Key::Int(i),
        None => Key::Str(s.to_owned()),
    }
}

/// The items of an array value; anything else reads as empty, as `(array) null` does.
pub(crate) fn items(value: Option<Value>) -> Vec<(Key, Value)> {
    match value {
        Some(Value::Array(items)) => items,
        _ => Vec::new(),
    }
}

pub(crate) fn get<'a>(items: &'a [(Key, Value)], key: &Key) -> Option<&'a Value> {
    items.iter().find(|(k, _)| k == key).map(|(_, v)| v)
}

pub(crate) fn get_mut<'a>(items: &'a mut [(Key, Value)], key: &Key) -> Option<&'a mut Value> {
    items.iter_mut().find(|(k, _)| k == key).map(|(_, v)| v)
}

/// `$array[$key] = $value`.
pub(crate) fn set(items: &mut Vec<(Key, Value)>, key: Key, value: Value) {
    match get_mut(items, &key) {
        Some(slot) => *slot = value,
        None => items.push((key, value)),
    }
}

/// `$array[] = $value`: the next integer key after the largest one (0 for none).
pub(crate) fn push(items: &mut Vec<(Key, Value)>, value: Value) {
    let next = items
        .iter()
        .filter_map(|(k, _)| match k {
            Key::Int(i) => Some(*i),
            Key::Str(_) => None,
        })
        .max()
        .map_or(0, |max| max.saturating_add(1).max(0));
    items.push((Key::Int(next), value));
}

/// `unset( $array[$key] )`, returning what was there.
pub(crate) fn remove(items: &mut Vec<(Key, Value)>, key: &Key) -> Option<Value> {
    let index = items.iter().position(|(k, _)| k == key)?;
    Some(items.remove(index).1)
}

/// The values with integer keys renumbered from 0, as `array_merge` and `array_unshift` leave them.
pub(crate) fn renumber(items: Vec<(Key, Value)>) -> Vec<(Key, Value)> {
    let mut next = 0;
    items
        .into_iter()
        .map(|(k, v)| match k {
            Key::Int(_) => {
                let key = Key::Int(next);
                next += 1;
                (key, v)
            }
            Key::Str(_) => (k, v),
        })
        .collect()
}

/// PHP 8's comparison of two array keys, as `ksort` uses it: numbers (and numeric strings) by value, else as strings.
pub(crate) fn compare_keys(a: &Key, b: &Key) -> Ordering {
    let number = |k: &Key| match k {
        Key::Int(i) => Some(*i as f64),
        Key::Str(s) => numeric(&Value::Str(s.clone())),
    };
    let text = |k: &Key| match k {
        Key::Int(i) => i.to_string(),
        Key::Str(s) => s.clone(),
    };
    match (number(a), number(b)) {
        (Some(x), Some(y)) => x.total_cmp(&y),
        _ => text(a).cmp(&text(b)),
    }
}

/// `ksort( $array )` (stable, as PHP 8's sort is).
pub(crate) fn ksort(items: &mut [(Key, Value)]) {
    items.sort_by(|(a, _), (b, _)| compare_keys(a, b));
}

/// A key as PHP's `(string)` reads it.
pub(crate) fn key_text(key: &Key) -> String {
    match key {
        Key::Int(i) => i.to_string(),
        Key::Str(s) => s.clone(),
    }
}

/// A PHP list of `values` (keys 0…n-1).
pub(crate) fn list(values: Vec<Value>) -> Value {
    Value::Array(
        values
            .into_iter()
            .enumerate()
            .map(|(i, v)| (Key::Int(i as i64), v))
            .collect(),
    )
}

/// A float position as the key `(string) $position` stores.
pub(crate) fn position_key(position: f64) -> Key {
    key_of_str(&float_to_string(position))
}

/// The global array `name`, changed by `change` and written back.
pub(crate) fn with_global<R>(name: &str, change: impl FnOnce(&mut Vec<(Key, Value)>) -> R) -> R {
    let mut items = items(speedyspec_php::global(name));
    let result = change(&mut items);
    // Writing a global only fails with no request open; the menu functions run inside one.
    let _ = speedyspec_php::set_global(name, &Value::Array(items));
    result
}

/// `$GLOBALS[$name][$outer][$inner] = $value`.
pub(crate) fn set_global_2(name: &str, outer: Key, inner: Key, value: Value) {
    with_global(name, |items| {
        let mut nested = match get(items, &outer) {
            Some(Value::Array(nested)) => nested.clone(),
            _ => Vec::new(),
        };
        set(&mut nested, inner, value);
        set(items, outer, Value::Array(nested));
    });
}

/// `$GLOBALS[$name]`'s items (none when it is not an array).
pub(crate) fn global_items(name: &str) -> Vec<(Key, Value)> {
    items(speedyspec_php::global(name))
}

/// `$item[$i]`, or `null`.
pub(crate) fn field(item: &Value, i: i64) -> Value {
    match item {
        Value::Array(fields) => get(fields, &Key::Int(i)).cloned().unwrap_or(Value::Null),
        _ => Value::Null,
    }
}
