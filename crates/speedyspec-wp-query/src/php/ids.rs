//! The id lists `WP_Query` builds with `absint()`: phase 2's `array_map( 'absint', … )` and
//! `sort( array_map( 'absint', array_unique( (array) … ) ) )` (`parse_orderby()`, `parse_tax_query()`), and
//! `wp_parse_id_list()` (functions.php L5163, 7.2-RC2) with its `wp_parse_list()`, as `get_posts()` reads
//! `author__not_in` (class-wp-query.php L2424).

use speedyspec_php_serialize::{PhpKey, PhpValue};
use speedyspec_wp_query_contracts::{ObjectStrings, ObjectValues, QueryError};

use super::cast::absint;
use super::list::wp_parse_list;
use super::sort::{array_unique, php_sort};
use super::{to_array, type_error};

/// `array_map( 'absint', $value )`: each entry's `absint()`, keys kept; anything but an array is PHP's `TypeError`.
pub(crate) fn absint_map(value: &PhpValue) -> Result<PhpValue, QueryError> {
    match value {
        PhpValue::Array(items) => Ok(PhpValue::Array(
            items
                .iter()
                .map(|(k, v)| (k.clone(), PhpValue::Int(absint(v))))
                .collect(),
        )),
        other => Err(type_error("array_map", 2, "array", "array", other)),
    }
}

/// `sort( array_map( $map, array_unique( (array) $value ) ) )`: keys kept by `array_map()` and dropped by `sort()`.
pub(crate) fn sorted_unique_map(
    strings: &dyn ObjectStrings,
    objects: &dyn ObjectValues,
    value: PhpValue,
    map: impl Fn(&PhpValue) -> Result<PhpValue, QueryError>,
) -> Result<PhpValue, QueryError> {
    let unique = array_unique(strings, &to_array(objects, value)?)?;
    let mapped = unique
        .into_iter()
        .map(|(k, v)| Ok((k, map(&v)?)))
        .collect::<Result<Vec<(PhpKey, PhpValue)>, QueryError>>()?;
    php_sort(strings, &PhpValue::Array(mapped))
}

/// `sort( array_map( 'absint', array_unique( (array) $value ) ) )`: the `category__*` and `tag__*` id lists
/// (`parse_tax_query()`, L1310-L1428).
pub(crate) fn sorted_unique_absints(
    strings: &dyn ObjectStrings,
    objects: &dyn ObjectValues,
    value: PhpValue,
) -> Result<PhpValue, QueryError> {
    sorted_unique_map(strings, objects, value, |v| Ok(PhpValue::Int(absint(v))))
}

/// `wp_parse_id_list( $input_list )` (functions.php L5163): `array_unique( array_map( 'absint', wp_parse_list(
/// $input_list ) ) )`, keys kept.
pub(crate) fn wp_parse_id_list(
    strings: &dyn ObjectStrings,
    value: &PhpValue,
) -> Result<PhpValue, QueryError> {
    let mapped: Vec<(PhpKey, PhpValue)> = wp_parse_list(strings, value)?
        .into_iter()
        .map(|(k, v)| (k, PhpValue::Int(absint(&v))))
        .collect();
    Ok(PhpValue::Array(array_unique(strings, &mapped)?))
}
