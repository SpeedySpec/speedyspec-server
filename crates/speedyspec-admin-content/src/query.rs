//! A list's query as the content routes carry it: `_wp_admin_comments_scalar_query()` ([`ScalarQuery`]) and the ids
//! of a bulk action ([`absint_ids`]).
//!
//! Pattern: Value Object ([`ScalarQuery`]).

use speedyspec_operation_contracts::Value;

use crate::php::{absint, scalar_string};

/// A list's query arguments, scalars only, as strings (`true` is `"1"`, `false` `""`), in the request's order (never
/// sorted).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ScalarQuery(pub Vec<(String, String)>);

impl ScalarQuery {
    /// `_wp_admin_comments_scalar_query( $list )`: the scalar values of `list` (arrays, objects and `null` left out,
    /// as an empty key), in order. Anything but a map or a list is an empty query.
    pub fn from_list(list: &Value) -> Self {
        let entries: Vec<(String, &Value)> = match list {
            Value::Map(map) => map.iter().map(|(k, v)| (k.clone(), v)).collect(),
            Value::List(items) => items
                .iter()
                .enumerate()
                .map(|(i, v)| (i.to_string(), v))
                .collect(),
            _ => Vec::new(),
        };
        ScalarQuery(
            entries
                .into_iter()
                .filter(|(key, _)| !key.is_empty())
                .filter_map(|(key, value)| scalar_string(value).map(|text| (key, text)))
                .collect(),
        )
    }

    /// `array_diff_key( $query, array_flip( $keys ) )`: the query without `keys`.
    pub fn without(&self, keys: &[&str]) -> Self {
        ScalarQuery(
            self.0
                .iter()
                .filter(|(key, _)| !keys.contains(&key.as_str()))
                .cloned()
                .collect(),
        )
    }

    /// The value of `key`, if the query has it.
    pub fn get(&self, key: &str) -> Option<&str> {
        self.0
            .iter()
            .find(|(k, _)| k == key)
            .map(|(_, v)| v.as_str())
    }

    /// Whether the query has no arguments.
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }
}

/// `array_values( array_filter( array_map( 'absint', (array) $ids ) ) )`, as the posts and media controllers read a
/// bulk action's `ids`: each id `absint()`ed, the zeros dropped (`array_filter()`), in order. `null` is no ids; a
/// scalar is one; a map's values are its ids.
pub fn absint_ids(ids: &Value) -> Vec<u64> {
    let items: Vec<&Value> = match ids {
        Value::Null => Vec::new(),
        Value::List(items) => items.iter().collect(),
        Value::Map(map) => map.values().collect(),
        other => vec![other],
    };
    items
        .into_iter()
        .map(absint)
        .filter(|id| *id != 0)
        .collect()
}
