//! Typed reads of a directory answer (`plugins_api()`, `themes_api()`): whatever object or array the filters left,
//! made an operation value by [`php_value`](crate::php_value), so both are maps.

use speedyspec_operation_contracts::Value;

use crate::value::scalar_string;

/// The field `name` of an answer, as a string: a scalar as `(string)` casts it; `None` when the answer is not an
/// object or array, or the field is missing, `null`, an array or an object.
pub fn str_field(v: &Value, name: &str) -> Option<String> {
    v.get(name).and_then(scalar_string)
}
