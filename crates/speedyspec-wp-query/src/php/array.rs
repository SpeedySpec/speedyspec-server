//! PHP 8.5's array built-ins `get_posts()` and `generate_cache_key()` call, over [`PhpValue`] arrays, and the
//! WordPress helpers built on them: strict `in_array()` and `array_search()`, `array_diff()` and
//! `array_intersect()` (values compared as strings), `array_splice()` (re-keying), `array_walk_recursive()` over the
//! string leaves, `wp_slash()`, `wp_list_pluck()`, `wp_filter_object_list()`, and the `(int) ceil( $a / $b )` and
//! `max( 0, $n )` of `set_found_posts()`.

use speedyspec_php_serialize::semantics::to_array_key;
use speedyspec_php_serialize::{PhpKey, PhpValue};
use speedyspec_wp_query_contracts::{ObjectStrings, ObjectValues, QueryError};

use super::{identical, loosely_equal};
use crate::walk::interpolate;

/// `in_array( $needle, $haystack, true )`.
pub(crate) fn in_array_strict(needle: &PhpValue, haystack: &[(PhpKey, PhpValue)]) -> bool {
    haystack.iter().any(|(_, v)| identical(needle, v))
}

/// `array_search( $needle, $haystack, true )`: the first key holding the needle, `None` for PHP's `false`.
pub(crate) fn array_search_strict(
    needle: &PhpValue,
    haystack: &[(PhpKey, PhpValue)],
) -> Option<PhpKey> {
    haystack
        .iter()
        .find(|(_, v)| identical(needle, v))
        .map(|(k, _)| k.clone())
}

/// Each value's string form, as `array_diff()` and `array_intersect()` compare them (`(string) $a === (string) $b`):
/// a `Stringable` object its `__toString()`, any other object PHP's `Error`, an array `Array` (PHP only warns).
fn texts(
    strings: &dyn ObjectStrings,
    items: &[(PhpKey, PhpValue)],
) -> Result<Vec<Vec<u8>>, QueryError> {
    items.iter().map(|(_, v)| interpolate(strings, v)).collect()
}

/// `array_diff( $array, $other )`: the entries of `array` whose string form no value of `other` has, keys kept.
pub(crate) fn array_diff(
    strings: &dyn ObjectStrings,
    array: &[(PhpKey, PhpValue)],
    other: &[(PhpKey, PhpValue)],
) -> Result<Vec<(PhpKey, PhpValue)>, QueryError> {
    let excluded = texts(strings, other)?;
    let mut out = Vec::new();
    for (k, v) in array {
        if !excluded.contains(&interpolate(strings, v)?) {
            out.push((k.clone(), v.clone()));
        }
    }
    Ok(out)
}

/// `array_intersect( $array, $other )`: the entries of `array` whose string form a value of `other` has, keys and
/// order kept.
pub(crate) fn array_intersect(
    strings: &dyn ObjectStrings,
    array: &[(PhpKey, PhpValue)],
    other: &[(PhpKey, PhpValue)],
) -> Result<Vec<(PhpKey, PhpValue)>, QueryError> {
    if array.is_empty() || other.is_empty() {
        return Ok(Vec::new());
    }
    let kept = texts(strings, other)?;
    let mut out = Vec::new();
    for (k, v) in array {
        if kept.contains(&interpolate(strings, v)?) {
            out.push((k.clone(), v.clone()));
        }
    }
    Ok(out)
}

/// `array_splice( $array, $offset, $length, $replacement )` (`php_splice()`): `array` changed in place, its int keys
/// renumbered from 0 and its string keys kept, with `replacement`'s values (their keys dropped) where the removed
/// entries were; answers the removed entries, keyed the same way. `length` `None` is PHP's null (to the end). The
/// offset counts from the end when negative and is clamped to the array; a negative length stops that many entries
/// before the end.
pub(crate) fn array_splice(
    array: &mut Vec<(PhpKey, PhpValue)>,
    offset: i64,
    length: Option<i64>,
    replacement: Vec<PhpValue>,
) -> Vec<(PhpKey, PhpValue)> {
    let count = array.len() as i64;
    let offset = if offset < 0 {
        (count + offset).max(0)
    } else {
        offset.min(count)
    };
    let length = length.unwrap_or(count);
    let length = if length < 0 {
        (count - offset + length).max(0)
    } else {
        length.min(count - offset)
    };
    let (offset, length) = (offset as usize, length as usize);

    let mut before: Vec<(PhpKey, PhpValue)> = std::mem::take(array);
    let after = before.split_off(offset + length);
    let removed = before.split_off(offset);

    let mut next = 0i64;
    let renumbered = |key: PhpKey, next: &mut i64| match key {
        PhpKey::Int(_) => {
            let k = PhpKey::Int(*next);
            *next += 1;
            k
        }
        other => other,
    };
    for (k, v) in before {
        let k = renumbered(k, &mut next);
        array.push((k, v));
    }
    for v in replacement {
        array.push((PhpKey::Int(next), v));
        next += 1;
    }
    for (k, v) in after {
        let k = renumbered(k, &mut next);
        array.push((k, v));
    }

    let mut removed_next = 0i64;
    removed
        .into_iter()
        .map(|(k, v)| (renumbered(k, &mut removed_next), v))
        .collect()
}

/// `array_walk_recursive( $value, … )` with a callback that changes only the string leaves (`generate_cache_key()`'s
/// placeholder removal, L5120-L5135): `change` runs on every string held in `value` or in an array inside it,
/// depth first, in order. An object is a leaf, as PHP's walk descends only into arrays.
pub(crate) fn array_walk_recursive_strings(
    value: &mut PhpValue,
    change: &mut dyn FnMut(&mut Vec<u8>) -> Result<(), QueryError>,
) -> Result<(), QueryError> {
    match value {
        PhpValue::Array(items) => {
            for (_, v) in items.iter_mut() {
                array_walk_recursive_strings(v, change)?;
            }
            Ok(())
        }
        PhpValue::Str(text) => change(text),
        _ => Ok(()),
    }
}

/// `addslashes( $string )`: a backslash before each `'`, `"` and `\`, and a NUL byte as `\0`.
pub(crate) fn addslashes(text: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(text.len());
    for &b in text {
        match b {
            b'\'' | b'"' | b'\\' => {
                out.push(b'\\');
                out.push(b);
            }
            0 => out.extend_from_slice(b"\\0"),
            _ => out.push(b),
        }
    }
    out
}

/// `wp_slash( $value )` (formatting.php L5941): an array's entries slashed in turn (keys kept, as `array_map()`
/// keeps one array's), a string `addslashes()`ed, anything else as it is.
pub(crate) fn wp_slash(value: &PhpValue) -> PhpValue {
    match value {
        PhpValue::Array(items) => PhpValue::Array(
            items
                .iter()
                .map(|(k, v)| (k.clone(), wp_slash(v)))
                .collect(),
        ),
        PhpValue::Str(text) => PhpValue::Str(addslashes(text)),
        other => other.clone(),
    }
}

/// `wp_list_pluck( $input_list, $field )` (functions.php L5593, `WP_List_Util::pluck()` without an index key): each
/// entry's `$value->$field` (through `objects`; null where it is unset) or `$value[ $field ]` (null where missing),
/// keys kept. An entry that is neither an object nor an array is skipped, after `doing_it_wrong` raises
/// class-wp-list-util.php L174-L178's `_doing_it_wrong()` for it, in the walk's order: the caller translates the
/// message through `__()` and lends its state, since `gettext` and `doing_it_wrong_run` run callbacks. Anything but
/// an array gives `array()`.
pub(crate) fn wp_list_pluck(
    objects: &dyn ObjectValues,
    list: &PhpValue,
    field: &[u8],
    doing_it_wrong: &mut dyn FnMut() -> Result<(), QueryError>,
) -> Result<Vec<(PhpKey, PhpValue)>, QueryError> {
    let PhpValue::Array(items) = list else {
        return Ok(Vec::new());
    };
    let offset = to_array_key(&PhpValue::Str(field.to_vec()));
    let mut out = Vec::new();
    for (key, value) in items {
        match value {
            PhpValue::Object { .. } | PhpValue::Custom { .. } | PhpValue::Enum { .. } => {
                let read = objects.property(value, field)?.unwrap_or(PhpValue::Null);
                out.push((key.clone(), read));
            }
            PhpValue::Array(entries) => {
                let read = entries
                    .iter()
                    .find(|(k, _)| Some(k) == offset.as_ref())
                    .map_or(PhpValue::Null, |(_, v)| v.clone());
                out.push((key.clone(), read));
            }
            _ => doing_it_wrong()?,
        }
    }
    Ok(out)
}

/// One registered object `wp_filter_object_list()` walks: its key in the registry (`$wp_post_types`,
/// `$wp_post_statuses`) and its properties, in order.
pub(crate) struct Listed<'a> {
    pub(crate) key: PhpKey,
    pub(crate) properties: &'a [(PhpKey, PhpValue)],
}

/// `wp_filter_object_list( $input_list, $args, 'and', 'name' )` (functions.php L5527, over `WP_List_Util`), as
/// `get_post_types( $args )` and `get_post_stati( $args )` call it over their registries of objects: the objects
/// for which every `$m_key => $m_value` of `args` holds `isset( $obj->{$m_key} ) && $m_value == $obj->{$m_key}`
/// (PHP 8's loose `==`; a property holding null is not set, so it matches nothing), each as its `name` property
/// (null where it has none), keyed as the registry keys it. Empty `args` keep every object.
pub(crate) fn wp_filter_object_list(
    strings: &dyn ObjectStrings,
    list: &[Listed<'_>],
    args: &[(PhpKey, PhpValue)],
) -> Result<Vec<(PhpKey, PhpValue)>, QueryError> {
    let property = |properties: &[(PhpKey, PhpValue)], name: &PhpKey| {
        properties
            .iter()
            .find(|(k, _)| k == name)
            .map(|(_, v)| v.clone())
    };
    let mut out = Vec::new();
    for listed in list {
        let mut matched = 0;
        for (m_key, m_value) in args {
            if let Some(value) = property(listed.properties, m_key)
                && !matches!(value, PhpValue::Null)
                && loosely_equal(strings, m_value, &value)?
            {
                matched += 1;
            }
        }
        if matched == args.len() {
            let name = property(listed.properties, &PhpKey::Str(b"name".to_vec()))
                .unwrap_or(PhpValue::Null);
            out.push((listed.key.clone(), name));
        }
    }
    Ok(out)
}

/// `$a / $b` of two ints, as PHP 8 divides them: an int where the division is exact (and fits), else a float;
/// PHP's `DivisionByZeroError` for a zero divisor.
fn divide(a: i64, b: i64) -> Result<PhpValue, QueryError> {
    if b == 0 {
        return Err(QueryError::Thrown {
            class: "DivisionByZeroError".into(),
            message: "Division by zero".into(),
        });
    }
    if b == -1 && a == i64::MIN {
        return Ok(PhpValue::Float(-(a as f64)));
    }
    if a % b == 0 {
        return Ok(PhpValue::Int(a / b));
    }
    Ok(PhpValue::Float(a as f64 / b as f64))
}

/// `(int) ceil( $a / $b )` of two ints (`set_found_posts()`'s `max_num_pages`, L3763): `ceil()` answers a float
/// either way, and `(int)` casts it back as PHP 8.5 casts a float.
pub(crate) fn ceil_div(a: i64, b: i64) -> Result<i64, QueryError> {
    let quotient = match divide(a, b)? {
        PhpValue::Int(i) => i as f64,
        PhpValue::Float(f) => f,
        _ => unreachable!("a division answers a number"),
    };
    Ok(speedyspec_php_serialize::semantics::to_php_int(
        &PhpValue::Float(quotient.ceil()),
    ))
}

/// `max( 0, $n )` of an int.
pub(crate) fn php_max0(n: i64) -> i64 {
    n.max(0)
}
