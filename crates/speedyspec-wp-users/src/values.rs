//! PHP array reads and writes by any key, as the role and capability rules need them.

use speedyspec_php_serialize::semantics::to_array_key;
use speedyspec_php_serialize::{PhpKey, PhpValue};

/// `$array[ $key ]`, or `None` when the value isn't an array or lacks the key.
pub(crate) fn entry<'a>(array: &'a PhpValue, key: &PhpKey) -> Option<&'a PhpValue> {
    match array {
        PhpValue::Array(items) => items.iter().find(|(k, _)| k == key).map(|(_, v)| v),
        _ => None,
    }
}

/// `isset( $array[ $key ] )`.
pub(crate) fn isset(array: &PhpValue, key: &PhpKey) -> bool {
    entry(array, key).is_some_and(|v| !matches!(v, PhpValue::Null))
}

/// The array a value holds, made into one where PHP would make it (an unset value, `null` or `false`).
pub(crate) fn items_mut(value: &mut PhpValue) -> &mut Vec<(PhpKey, PhpValue)> {
    if !matches!(value, PhpValue::Array(_)) {
        *value = PhpValue::Array(Vec::new());
    }
    match value {
        PhpValue::Array(items) => items,
        _ => unreachable!("made an array above"),
    }
}

/// `$array[ $key ] = $value`: replaces in place, or appends.
pub(crate) fn set(array: &mut PhpValue, key: PhpKey, value: PhpValue) {
    let items = items_mut(array);
    match items.iter_mut().find(|(k, _)| *k == key) {
        Some(slot) => slot.1 = value,
        None => items.push((key, value)),
    }
}

/// `$array[ $key ]` for writing, made an array where PHP would.
pub(crate) fn slot_mut(array: &mut PhpValue, key: PhpKey) -> &mut PhpValue {
    let items = items_mut(array);
    let at = match items.iter().position(|(k, _)| *k == key) {
        Some(at) => at,
        None => {
            items.push((key, PhpValue::Null));
            items.len() - 1
        }
    };
    &mut items[at].1
}

/// `unset( $array[ $key ] )`; nothing when the value isn't an array.
pub(crate) fn unset(array: &mut PhpValue, key: &PhpKey) {
    if let PhpValue::Array(items) = array {
        items.retain(|(k, _)| k != key);
    }
}

/// A value as the key PHP would store it under; an array or object (PHP's "Illegal offset type") as `""`.
pub(crate) fn key_of(value: &PhpValue) -> PhpKey {
    to_array_key(value).unwrap_or(PhpKey::Str(Vec::new()))
}
