//! What the conditionals match their arguments against: `array_map( 'strval', (array) $x )` and the strict
//! `in_array()` of the queried object's id, title and name (class-wp-query.php L4259-L4270 and the like).

use speedyspec_php_serialize::{PhpKey, PhpValue};
use speedyspec_wp_query_contracts::{ObjectStrings, ObjectValues, QueryError};

use crate::php::array::in_array_strict;
use crate::php::{string, to_array};
use crate::walk::interpolate;

/// `strval( $value )`: a string as it is, a scalar or null as `(string)` makes it, an array `'Array'` (PHP warns),
/// a `Stringable` object its `__toString()`, and any other object PHP's `Error`.
pub(crate) fn strval(
    strings: &dyn ObjectStrings,
    value: &PhpValue,
) -> Result<PhpValue, QueryError> {
    interpolate(strings, value).map(string)
}

/// `array_map( 'strval', (array) $value )`: the cast's entries, keys kept, each value through [`strval`].
pub(crate) fn strvals(
    strings: &dyn ObjectStrings,
    objects: &dyn ObjectValues,
    value: &PhpValue,
) -> Result<Vec<(PhpKey, PhpValue)>, QueryError> {
    to_array(objects, value.clone())?
        .into_iter()
        .map(|(k, v)| Ok((k, strval(strings, &v)?)))
        .collect()
}

/// `in_array( $needle, $haystack, true )`.
pub(crate) fn listed(needle: &PhpValue, haystack: &[(PhpKey, PhpValue)]) -> bool {
    in_array_strict(needle, haystack)
}
