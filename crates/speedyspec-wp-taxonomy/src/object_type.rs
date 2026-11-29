//! A taxonomy's object types: `get_object_taxonomies()`' match (taxonomy.php L316-L344), and the changes
//! `register_taxonomy_for_object_type()` and `unregister_taxonomy_for_object_type()` make (taxonomy.php
//! L782-L852), WordPress 7.2-RC2.

use speedyspec_php_serialize::semantics::{is_empty, to_array, to_php_string};
use speedyspec_php_serialize::{PhpKey, PhpValue};
use speedyspec_wp_taxonomy_contracts::{FieldRow, TaxonomyName};

/// The taxonomies whose `object_type` (each row's one field, `fields( &[ "object_type" ] )`) shares a type with
/// `object_types`: `array_intersect()`, which compares values as strings, over `(array) $tax_obj->object_type`.
pub fn object_taxonomies(rows: &[FieldRow], object_types: &[PhpValue]) -> Vec<TaxonomyName> {
    let wanted: Vec<Vec<u8>> = object_types.iter().map(to_php_string).collect();
    rows.iter()
        .filter(|(_, values)| {
            let types = values
                .first()
                .cloned()
                .flatten()
                .map(to_array)
                .unwrap_or_default();
            types
                .iter()
                .any(|(_, t)| wanted.contains(&to_php_string(t)))
        })
        .map(|(name, _)| name.clone())
        .collect()
}

/// `$object_type[] = $new` unless it is already there (strict `in_array()`), then `array_filter()`: falsy types
/// are dropped, keys kept.
pub fn add_object_type(current: &PhpValue, new: &PhpValue) -> PhpValue {
    let mut items = match current {
        PhpValue::Array(items) => items.clone(),
        _ => Vec::new(),
    };
    if !items.iter().any(|(_, v)| v == new) {
        let next = items
            .iter()
            .filter_map(|(k, _)| match k {
                PhpKey::Int(i) => Some(i + 1),
                PhpKey::Str(_) => None,
            })
            .max()
            .unwrap_or(0)
            .max(0);
        items.push((PhpKey::Int(next), new.clone()));
    }
    PhpValue::Array(items.into_iter().filter(|(_, v)| !is_empty(v)).collect())
}

/// `unset( $object_type[ array_search( $old, $object_type, true ) ] )`; `None` where `array_search()` finds
/// nothing (WordPress then returns `false`).
pub fn remove_object_type(current: &PhpValue, old: &PhpValue) -> Option<PhpValue> {
    let PhpValue::Array(items) = current else {
        return None;
    };
    let at = items.iter().position(|(_, v)| v == old)?;
    let mut items = items.clone();
    items.remove(at);
    Some(PhpValue::Array(items))
}
