//! Building and sanitizing the clause tree: `WP_Meta_Query::__construct()` (class-wp-meta-query.php L168),
//! `sanitize_query()` (L192), `is_first_order_clause()` (L260) and `parse_query_vars()` (L271).

use speedyspec_php_serialize::semantics::{get, isset, unset};
use speedyspec_php_serialize::{PhpKey, PhpValue};
use speedyspec_wp_query_contracts::{MetaQueryState, QueryError};

use crate::php::{key, string, strtoupper, truthy};

/// `is_first_order_clause( $query )` (L260): a clause with a `key` or a `value` that is not null.
pub(crate) fn is_first_order_clause(query: &PhpValue) -> bool {
    match query {
        PhpValue::Array(items) => isset(items, "key").is_some() || isset(items, "value").is_some(),
        _ => false,
    }
}

/// `'OR' === strtoupper( $relation )`; a relation `strtoupper()` cannot take (an array) is its `TypeError`.
fn is_or(relation: &PhpValue) -> Result<bool, QueryError> {
    Ok(strtoupper(relation)? == b"OR")
}

/// `sanitize_query( $queries )` (L192-L247): empty groups and non-array items dropped, empty `value` arrays unset,
/// and a `relation` on every non-empty level. An `OR` relation anywhere sets `has_or_relation`.
pub(crate) fn sanitize_query(
    has_or_relation: &mut bool,
    queries: &PhpValue,
) -> Result<PhpValue, QueryError> {
    let PhpValue::Array(items) = queries else {
        return Ok(PhpValue::Array(Vec::new()));
    };
    let mut clean: Vec<(PhpKey, PhpValue)> = Vec::new();
    let mut relation: Option<&PhpValue> = None;
    for (k, query) in items {
        if *k == key("relation") {
            relation = Some(query);
        } else if !matches!(query, PhpValue::Array(_)) {
            continue;
        } else if is_first_order_clause(query) {
            let mut query = query.clone();
            if let PhpValue::Array(clause) = &mut query
                && matches!(isset(clause, "value"), Some(PhpValue::Array(v)) if v.is_empty())
            {
                unset(clause, "value");
            }
            clean.push((k.clone(), query));
        } else {
            let cleaned = sanitize_query(has_or_relation, query)?;
            if truthy(&cleaned) {
                clean.push((k.clone(), cleaned));
            }
        }
    }
    if clean.is_empty() {
        return Ok(PhpValue::Array(clean));
    }
    let or = match relation {
        Some(r) if !matches!(r, PhpValue::Null) => is_or(r)?,
        _ => false,
    };
    let relation = if or {
        *has_or_relation = true;
        "OR"
    } else if clean.len() == 1 {
        // A single clause is called `OR`: the value joins nothing, and it simplifies combining key-only queries.
        "OR"
    } else {
        "AND"
    };
    clean.push((key("relation"), string(relation)));
    Ok(PhpValue::Array(clean))
}

/// `__construct( $meta_query )` (L168-L180) on `state`: nothing for a falsy query, otherwise `relation` and the
/// sanitized `queries`. On a fresh state this is the constructor; `parse_query_vars()` calls it again on its own.
pub(crate) fn construct_into(
    state: &mut MetaQueryState,
    meta_query: &PhpValue,
) -> Result<(), QueryError> {
    if !truthy(meta_query) {
        return Ok(());
    }
    let or = match meta_query {
        PhpValue::Array(items) => match isset(items, "relation") {
            Some(relation) => is_or(relation)?,
            None => false,
        },
        _ => false,
    };
    state.relation = Some(if or { "OR" } else { "AND" }.into());
    state.queries = sanitize_query(&mut state.has_or_relation, meta_query)?;
    Ok(())
}

/// `parse_query_vars( $qv )` (L271-L309): the primary clause from `meta_key`, `meta_compare`, `meta_type`,
/// `meta_compare_key`, `meta_type_key` and `meta_value`, first and on its own, then `meta_query`.
pub(crate) fn query_from_vars(qv: &PhpValue) -> PhpValue {
    let vars: &[(PhpKey, PhpValue)] = match qv {
        PhpValue::Array(items) => items,
        _ => &[],
    };
    let mut primary: Vec<(PhpKey, PhpValue)> = Vec::new();
    for name in ["key", "compare", "type", "compare_key", "type_key"] {
        if let Some(value) = get(vars, &format!("meta_{name}")).filter(|v| truthy(v)) {
            primary.push((key(name), value.clone()));
        }
    }
    // WP_Query sets 'meta_value' = '' by default.
    if let Some(value) = isset(vars, "meta_value")
        && *value != string("")
        && (!matches!(value, PhpValue::Array(_)) || truthy(value))
    {
        primary.push((key("value"), value.clone()));
    }
    let existing = match isset(vars, "meta_query") {
        Some(PhpValue::Array(items)) => items.clone(),
        _ => Vec::new(),
    };
    match (primary.is_empty(), existing.is_empty()) {
        (false, false) => PhpValue::Array(vec![
            (key("relation"), string("AND")),
            (PhpKey::Int(0), PhpValue::Array(primary)),
            (PhpKey::Int(1), PhpValue::Array(existing)),
        ]),
        (false, true) => PhpValue::Array(vec![(PhpKey::Int(0), PhpValue::Array(primary))]),
        (true, false) => PhpValue::Array(existing),
        (true, true) => PhpValue::Array(Vec::new()),
    }
}
