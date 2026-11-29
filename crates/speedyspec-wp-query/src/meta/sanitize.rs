//! Building and sanitizing the clause tree: `WP_Meta_Query::__construct()` (class-wp-meta-query.php L169),
//! `sanitize_query()` (L193), `sanitize_relation()` (L272), `is_first_order_clause()` (L291) and
//! `parse_query_vars()` (L302).

use speedyspec_php_serialize::semantics::{get, isset, unset};
use speedyspec_php_serialize::{PhpKey, PhpValue};
use speedyspec_wp_query_contracts::{MetaQueryState, QueryError};

use super::{MetaQueryApi, MetaQueryThis};
use crate::php::{key, string, truthy};

/// `is_first_order_clause( $query )` (L291): a clause with a `key` or a `value` that is not null.
pub(crate) fn is_first_order_clause(query: &PhpValue) -> bool {
    match query {
        PhpValue::Array(items) => isset(items, "key").is_some() || isset(items, "value").is_some(),
        _ => false,
    }
}

/// `sanitize_relation( $relation )` (L272, WordPress 7.1.5): `OR` for a string that upper-cases to `OR`, `AND` for
/// anything else.
pub(crate) fn sanitize_relation(relation: &PhpValue) -> &'static str {
    match relation {
        PhpValue::Str(text) if text.eq_ignore_ascii_case(b"OR") => "OR",
        _ => "AND",
    }
}

impl MetaQueryApi {
    /// `sanitize_query( $queries )` (L193-L264) with `this` for its `$this->` calls: empty groups and non-array
    /// items dropped, empty `value` arrays unset (a clause left without `key` or `value` then sanitized as a nested
    /// query), a first-order clause's own `relation` sanitized, and a `relation` on every non-empty level. An `OR`
    /// relation anywhere sets `has_or_relation`.
    pub fn sanitize_query_with(
        &self,
        this: &dyn MetaQueryThis,
        state: &mut MetaQueryState,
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
            } else if this.is_first_order_clause(state, query)? {
                let mut query = query.clone();
                if let PhpValue::Array(clause) = &mut query
                    && matches!(isset(clause, "value"), Some(PhpValue::Array(v)) if v.is_empty())
                {
                    unset(clause, "value");
                }
                // Dropping an empty value can leave a clause that is no longer first-order: sanitize it as a
                // nested query instead (L213-L224).
                if !this.is_first_order_clause(state, &query)? {
                    query = this.sanitize_query(state, &query)?;
                } else if let PhpValue::Array(clause) = &query
                    && let Some(own) = clause.iter().position(|(k, _)| *k == key("relation"))
                {
                    // A first-order clause has no relation of its own, but never store an unvalidated one.
                    let raw = clause[own].1.clone();
                    let sanitized = this.sanitize_relation(state, &raw)?;
                    if let PhpValue::Array(clause) = &mut query {
                        clause[own].1 = sanitized;
                    }
                }
                clean.push((k.clone(), query));
            } else {
                let cleaned = this.sanitize_query(state, query)?;
                if truthy(&cleaned) {
                    clean.push((k.clone(), cleaned));
                }
            }
        }
        if clean.is_empty() {
            return Ok(PhpValue::Array(clean));
        }
        let or = match relation {
            // `'OR' === $this->sanitize_relation( $relation )`: identical, so only the string `OR`.
            Some(r) if !matches!(r, PhpValue::Null) => {
                this.sanitize_relation(state, r)? == PhpValue::Str(b"OR".to_vec())
            }
            _ => false,
        };
        let relation = if or {
            state.has_or_relation = PhpValue::Bool(true);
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

    /// `__construct( $meta_query )` (L169-L181) on `state`, with `this` for its `$this->` calls: nothing for a falsy
    /// query, otherwise `relation` and the sanitized `queries`. On a fresh state this is the constructor;
    /// `parse_query_vars()` calls it again on its own.
    pub fn construct_with(
        &self,
        this: &dyn MetaQueryThis,
        state: &mut MetaQueryState,
        meta_query: &PhpValue,
    ) -> Result<(), QueryError> {
        if !truthy(meta_query) {
            return Ok(());
        }
        let relation = match meta_query {
            PhpValue::Array(items) => isset(items, "relation").cloned(),
            _ => None,
        };
        state.relation = match relation {
            Some(relation) => this.sanitize_relation(state, &relation)?,
            None => string("AND"),
        };
        state.queries = this.sanitize_query(state, meta_query)?;
        Ok(())
    }

    /// `parse_query_vars( $qv )` (L302-L340) with `this` for `$this->__construct()`.
    pub fn parse_query_vars_with(
        &self,
        this: &dyn MetaQueryThis,
        state: &mut MetaQueryState,
        qv: &PhpValue,
    ) -> Result<(), QueryError> {
        this.construct(state, &query_from_vars(qv))
    }
}

/// `parse_query_vars( $qv )` (L302-L337): the primary clause from `meta_key`, `meta_compare`, `meta_type`,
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
