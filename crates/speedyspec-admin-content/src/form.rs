//! The content controllers' `form_values()`: a request's JSON fields made what the classic form posts, strings in
//! arrays where the form has them.
//!
//! Pattern: Value Object ([`FormValues`]).

use indexmap::IndexMap;
use speedyspec_admin_contracts::AdminError;
use speedyspec_admin_shell::errors::error;
use speedyspec_operation_contracts::Value;
use speedyspec_php_serialize::{PhpKey, PhpValue};

use crate::ContentPorts;
use crate::php::{addslashes, integer_key, scalar_string};

/// One form value: a string, or an array of them (a list, or keyed as the request keyed it).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum FormValue {
    Text(String),
    /// An array with the keys 0, 1, 2…
    List(Vec<FormValue>),
    /// An array with other keys, in order (a list whose dropped items left gaps keeps its indexes here).
    Map(IndexMap<String, FormValue>),
}

/// The form's fields, in the request's order.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct FormValues(pub IndexMap<String, FormValue>);

/// A field whose value is an array where the form has a string, or a string where it has an array.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FormShapeError {
    pub field: String,
}

impl FormShapeError {
    /// `rest_invalid_param`, 400: "The field %s does not have the form's shape."
    pub fn error(&self, ports: &ContentPorts) -> AdminError {
        let message = ports
            .helpers
            .translate("The field %s does not have the form's shape.")
            .replacen("%s", &self.field, 1);
        error("rest_invalid_param", message, 400)
    }
}

/// `form_values( array_intersect_key( $fields, array_flip( $allowed ) ), $arrays )`: the fields named in `allowed`,
/// each made a form string (`true` is `"1"`, `false` `""`, numbers as PHP writes them; `null` left out), and those
/// named in `arrays` arrays of strings or of arrays of strings (an item that is neither is left out, keys kept).
///
/// A field in `arrays` that is not an array, or one outside it that is, is a [`FormShapeError`].
pub fn form_values(
    fields: &Value,
    allowed: &[&str],
    arrays: &[&str],
) -> Result<FormValues, FormShapeError> {
    let mut values = IndexMap::new();
    for (name, value) in entries(fields) {
        if !allowed.contains(&name.as_str()) || matches!(value, Value::Null) {
            continue;
        }
        let is_array = arrays.contains(&name.as_str());
        if is_php_array(value) != is_array {
            return Err(FormShapeError { field: name });
        }
        if !is_array {
            // A field outside `arrays` that is not an array is a scalar here (null was left out above).
            if let Some(text) = scalar_string(value) {
                values.insert(name, FormValue::Text(text));
            }
            continue;
        }
        let items = entries(value)
            .into_iter()
            .map(|(key, item)| {
                let item = if is_php_array(item) {
                    Some(array_of(
                        entries(item)
                            .into_iter()
                            .map(|(k, v)| (k, scalar_string(v).map(FormValue::Text)))
                            .collect(),
                        matches!(item, Value::List(_)),
                    ))
                } else {
                    scalar_string(item).map(FormValue::Text)
                };
                (key, item)
            })
            .collect();
        values.insert(name, array_of(items, matches!(value, Value::List(_))));
    }
    Ok(FormValues(values))
}

/// A PHP array of the items kept: a list when it was one and nothing was left out, else keyed by the request's keys.
fn array_of(items: Vec<(String, Option<FormValue>)>, was_list: bool) -> FormValue {
    let complete = items.iter().all(|(_, item)| item.is_some());
    let kept = items
        .into_iter()
        .filter_map(|(key, item)| item.map(|item| (key, item)));
    if was_list && complete {
        FormValue::List(kept.map(|(_, item)| item).collect())
    } else {
        FormValue::Map(kept.collect())
    }
}

/// `is_array()` of a decoded JSON value.
fn is_php_array(value: &Value) -> bool {
    matches!(value, Value::List(_) | Value::Map(_))
}

/// A PHP array's entries: a list's by index, a map's by key; nothing for anything else.
fn entries(value: &Value) -> Vec<(String, &Value)> {
    match value {
        Value::List(items) => items
            .iter()
            .enumerate()
            .map(|(i, v)| (i.to_string(), v))
            .collect(),
        Value::Map(map) => map.iter().map(|(k, v)| (k.clone(), v)).collect(),
        _ => Vec::new(),
    }
}

impl FormValue {
    /// The value slashed, as `wp_slash()` leaves it.
    pub fn slashed(&self) -> FormValue {
        match self {
            FormValue::Text(text) => FormValue::Text(addslashes(text)),
            FormValue::List(items) => {
                FormValue::List(items.iter().map(FormValue::slashed).collect())
            }
            FormValue::Map(map) => FormValue::Map(
                map.iter()
                    .map(|(key, value)| (key.clone(), value.slashed()))
                    .collect(),
            ),
        }
    }

    fn php(&self, slash: bool) -> PhpValue {
        match self {
            FormValue::Text(text) => PhpValue::Str(
                if slash {
                    addslashes(text)
                } else {
                    text.clone()
                }
                .into_bytes(),
            ),
            FormValue::List(items) => PhpValue::Array(
                items
                    .iter()
                    .enumerate()
                    .map(|(i, item)| (PhpKey::Int(i as i64), item.php(slash)))
                    .collect(),
            ),
            FormValue::Map(map) => php_array(map, slash),
        }
    }
}

/// A PHP array of `map`: a key PHP reads as an integer (`"5"`) is one.
fn php_array(map: &IndexMap<String, FormValue>, slash: bool) -> PhpValue {
    PhpValue::Array(
        map.iter()
            .map(|(key, value)| {
                let key = match integer_key(key) {
                    Some(i) => PhpKey::Int(i),
                    None => PhpKey::Str(key.clone().into_bytes()),
                };
                (key, value.php(slash))
            })
            .collect(),
    )
}

impl FormValues {
    /// The fields as the PHP array the form would post, unslashed.
    pub fn to_php(&self) -> PhpValue {
        php_array(&self.0, false)
    }

    /// The fields slashed, as `wp_slash()` leaves them (the strings, not the keys): what `edit_post()` and the
    /// other classic save functions expect of `$_POST`.
    pub fn slashed(&self) -> PhpValue {
        php_array(&self.0, true)
    }

    /// The fields slashed, as `wp_slash()` leaves them (the strings, not the keys), still as form values: what a
    /// classic save function prepares further before it takes them.
    pub fn slashed_values(&self) -> FormValues {
        FormValues(
            self.0
                .iter()
                .map(|(key, value)| (key.clone(), value.slashed()))
                .collect(),
        )
    }

    /// The field `name`, if the form has it.
    pub fn get(&self, name: &str) -> Option<&FormValue> {
        self.0.get(name)
    }
}
