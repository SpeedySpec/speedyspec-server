//! The link form's fields: `wp_admin_link_fields()` (the allowlist) and the controller's `fields()`, which keeps
//! them as a form posts them.
//!
//! Pattern: Value Object (`FormValues`).

use indexmap::IndexMap;
use speedyspec_admin_content::{FormValue, FormValues, php_string};
use speedyspec_operation_contracts::Value;

/// `wp_admin_link_fields()`: the fields of the link form a route may pass to `wp_admin_save_link()`.
pub const LINK_FIELDS: [&str; 11] = [
    "link_name",
    "link_url",
    "link_description",
    "link_target",
    "link_visible",
    "link_rel",
    "link_image",
    "link_rss",
    "link_notes",
    "link_rating",
    "link_category",
];

/// The controller's `fields( $request )`: of `$request['fields']` (nothing unless it is an object), each field of
/// [`LINK_FIELDS`] it has, in that order: `link_category`, when it is an array, the list of its scalar items as
/// strings; any other field when it is a scalar, as a string (`true` `"1"`, `false` `""`). Anything else is left out.
pub fn fields(given: &Value) -> FormValues {
    let Value::Map(given) = given else {
        return FormValues::default();
    };
    let mut fields = IndexMap::new();
    for name in LINK_FIELDS {
        let Some(value) = given.get(name) else {
            continue;
        };
        if name == "link_category" {
            let items: Vec<&Value> = match value {
                Value::List(items) => items.iter().collect(),
                Value::Map(items) => items.values().collect(),
                _ => continue,
            };
            let strings = items
                .into_iter()
                .filter(|item| is_scalar(item))
                .map(|item| FormValue::Text(php_string(item)))
                .collect();
            fields.insert(name.to_owned(), FormValue::List(strings));
        } else if is_scalar(value) {
            fields.insert(name.to_owned(), FormValue::Text(php_string(value)));
        }
    }
    FormValues(fields)
}

/// `is_scalar( $value )` of a decoded JSON value.
fn is_scalar(value: &Value) -> bool {
    matches!(
        value,
        Value::Bool(_) | Value::Int(_) | Value::Float(_) | Value::String(_) | Value::Binary(_)
    )
}
