//! `parse_orderby()` (class-wp-query.php L1721-L1840) and `parse_order()` (L1849-L1859).
//!
//! `parse_orderby()` reads the meta query's clauses through `$this->meta_query->get_clauses()`
//! ([`QueryThis::meta_clauses`]) and `$this->query_vars`; its `switch` compares loosely, case by case in
//! WordPress's order, as PHP's `switch` does.

use speedyspec_php_serialize::semantics::{is_empty, to_array_key};
use speedyspec_php_serialize::{PhpKey, PhpValue};
use speedyspec_wp_query_contracts::{QueryError, QueryState};

use super::vars::{empty, read};
use super::{QueryParserApi, QueryThis};
use crate::php::cast::{absint, int_cast};
use crate::php::patterns::RAND_SEED;
use crate::php::strings::sanitize_key_value;
use crate::php::{identical, implode, loosely_equal, string, string_arg, type_error};
use crate::walk::{concat, empty_offset, interpolate, offset};

/// The orderby values `parse_orderby()` allows before the meta query's (L1725-L1747), in its order.
const ALLOWED_KEYS: [&str; 21] = [
    "post_name",
    "post_author",
    "post_date",
    "post_title",
    "post_modified",
    "post_parent",
    "post_type",
    "name",
    "author",
    "date",
    "title",
    "modified",
    "parent",
    "type",
    "ID",
    "menu_order",
    "comment_count",
    "rand",
    "post__in",
    "post_parent__in",
    "post_name__in",
];

/// The `switch` cases that order by the post column of their name (L1782-L1792).
const POST_COLUMNS: [&str; 10] = [
    "post_name",
    "post_author",
    "post_date",
    "post_title",
    "post_modified",
    "post_parent",
    "post_type",
    "ID",
    "menu_order",
    "comment_count",
];

/// The `switch` arms of `parse_orderby()` (L1781-L1836).
enum Arm {
    PostColumn,
    Rand,
    MetaValue,
    MetaValueNum,
    PostIn,
    PostParentIn,
    PostNameIn,
    Default,
}

impl QueryParserApi {
    /// `parse_orderby( $orderby )` (L1721): the table-prefixed `ORDER BY` value an allowed orderby stands for,
    /// `None` (WordPress's `false`) for one it does not allow.
    pub(super) fn parse_orderby_body(
        &self,
        this: &dyn QueryThis,
        state: &mut QueryState,
        orderby: &PhpValue,
    ) -> Result<Option<Vec<u8>>, QueryError> {
        let strings = &*self.ports.strings;
        let posts = self.ports.wpdb.table_name("posts").into_bytes();
        let mut allowed_keys: Vec<PhpValue> = ALLOWED_KEYS.iter().map(string).collect();

        let mut primary_meta_key = string("");
        let mut primary_meta_query = PhpValue::Bool(false);
        let meta_clauses = this.meta_clauses(state)?;
        if !is_empty(&meta_clauses) {
            primary_meta_query = match &meta_clauses {
                PhpValue::Array(items) => items
                    .first()
                    .map_or(PhpValue::Bool(false), |(_, v)| v.clone()),
                other => return Err(type_error("reset", 1, "array", "array", other)),
            };
            if !empty_offset(&primary_meta_query, "key")? {
                primary_meta_key = offset(&primary_meta_query, &PhpKey::Str(b"key".to_vec()))?;
                allowed_keys.push(primary_meta_key.clone());
            }
            allowed_keys.push(string("meta_value"));
            allowed_keys.push(string("meta_value_num"));
            if let PhpValue::Array(items) = &meta_clauses {
                allowed_keys.extend(items.iter().map(|(k, _)| match k {
                    PhpKey::Int(i) => PhpValue::Int(*i),
                    PhpKey::Str(s) => PhpValue::Str(s.clone()),
                }));
            }
        }

        // If RAND() contains a seed value, sanitize and add to allowed keys.
        let mut orderby = orderby.clone();
        let mut rand_with_seed = false;
        let subject = string_arg(strings, "preg_match", 2, "subject", &orderby)?;
        if let Some(seed) = RAND_SEED.capture(&subject, 1)? {
            let seed = int_cast(&PhpValue::Str(seed));
            orderby = string(format!("RAND({seed})"));
            allowed_keys.push(orderby.clone());
            rand_with_seed = true;
        }

        if !allowed_keys.iter().any(|key| identical(&orderby, key)) {
            return Ok(None);
        }

        let field =
            |clause: &PhpValue, name: &str| offset(clause, &PhpKey::Str(name.as_bytes().to_vec()));
        let clause = match self.orderby_arm(&orderby, &primary_meta_key)? {
            Arm::PostColumn => concat(&[&posts[..], b".", &interpolate(strings, &orderby)?]),
            Arm::Rand => b"RAND()".to_vec(),
            Arm::MetaValue => {
                let alias = interpolate(strings, &field(&primary_meta_query, "alias")?)?;
                if empty_offset(&primary_meta_query, "type")? {
                    concat(&[&alias[..], b".meta_value"])
                } else {
                    let cast = interpolate(strings, &field(&primary_meta_query, "cast")?)?;
                    concat(&[b"CAST(", &alias[..], b".meta_value AS ", &cast, b")"])
                }
            }
            Arm::MetaValueNum => {
                let alias = interpolate(strings, &field(&primary_meta_query, "alias")?)?;
                concat(&[&alias[..], b".meta_value+0"])
            }
            Arm::PostIn => match self.absint_list(state, "post__in")? {
                Some(ids) => concat(&[
                    b"FIELD(",
                    &posts[..],
                    b".ID,",
                    &implode(strings, b",", &ids)?,
                    b")",
                ]),
                None => Vec::new(),
            },
            Arm::PostParentIn => match self.absint_list(state, "post_parent__in")? {
                Some(ids) => concat(&[
                    b"FIELD( ",
                    &posts[..],
                    b".post_parent,",
                    &implode(strings, b", ", &ids)?,
                    b" )",
                ]),
                None => Vec::new(),
            },
            Arm::PostNameIn => {
                let vars = state.query_vars.as_ref().unwrap_or(&PhpValue::Null);
                if empty(vars, &string("post_name__in"))? {
                    Vec::new()
                } else {
                    let names = self.query_var(state, "post_name__in")?;
                    let PhpValue::Array(items) = &names else {
                        return Err(type_error("array_map", 2, "array", "array", &names));
                    };
                    let mut sanitized = Vec::with_capacity(items.len());
                    for (k, v) in items {
                        sanitized.push((
                            k.clone(),
                            self.ports.formatting.sanitize_title_for_query(v)?,
                        ));
                    }
                    let names = implode(strings, b"','", &PhpValue::Array(sanitized))?;
                    concat(&[b"FIELD( ", &posts[..], b".post_name,'", &names, b"' )"])
                }
            }
            Arm::Default => {
                let PhpValue::Array(clauses) = &meta_clauses else {
                    return Err(type_error(
                        "array_key_exists",
                        2,
                        "array",
                        "array",
                        &meta_clauses,
                    ));
                };
                let key = to_array_key(&orderby);
                match clauses.iter().find(|(k, _)| Some(k) == key.as_ref()) {
                    // $orderby corresponds to a meta_query clause.
                    Some((_, meta_clause)) => {
                        let alias = interpolate(strings, &field(meta_clause, "alias")?)?;
                        let cast = interpolate(strings, &field(meta_clause, "cast")?)?;
                        concat(&[b"CAST(", &alias[..], b".meta_value AS ", &cast, b")"])
                    }
                    None if rand_with_seed => interpolate(strings, &orderby)?,
                    // Default: order by post field.
                    None => {
                        let key = sanitize_key_value(&*self.ports.hooks, &orderby)?;
                        concat(&[&posts[..], b".post_", &interpolate(strings, &key)?])
                    }
                }
            }
        };
        Ok(Some(clause))
    }

    /// The arm PHP's `switch ( $orderby )` takes: the first case `$orderby` loosely equals, in WordPress's order.
    fn orderby_arm(
        &self,
        orderby: &PhpValue,
        primary_meta_key: &PhpValue,
    ) -> Result<Arm, QueryError> {
        let strings = &*self.ports.strings;
        let is = |case: &PhpValue| loosely_equal(strings, orderby, case);
        for column in POST_COLUMNS {
            if is(&string(column))? {
                return Ok(Arm::PostColumn);
            }
        }
        let cases: [(PhpValue, Arm); 7] = [
            (string("rand"), Arm::Rand),
            (primary_meta_key.clone(), Arm::MetaValue),
            (string("meta_value"), Arm::MetaValue),
            (string("meta_value_num"), Arm::MetaValueNum),
            (string("post__in"), Arm::PostIn),
            (string("post_parent__in"), Arm::PostParentIn),
            (string("post_name__in"), Arm::PostNameIn),
        ];
        for (case, arm) in cases {
            if is(&case)? {
                return Ok(arm);
            }
        }
        Ok(Arm::Default)
    }

    /// `$this->query_vars[ $name ]`, null where the property is unset.
    fn query_var(&self, state: &QueryState, name: &str) -> Result<PhpValue, QueryError> {
        read(
            state.query_vars.as_ref().unwrap_or(&PhpValue::Null),
            &string(name),
        )
    }

    /// `array_map( 'absint', $this->query_vars[ $name ] )` when it is not empty, `None` when it is.
    fn absint_list(&self, state: &QueryState, name: &str) -> Result<Option<PhpValue>, QueryError> {
        let vars = state.query_vars.as_ref().unwrap_or(&PhpValue::Null);
        if empty(vars, &string(name))? {
            return Ok(None);
        }
        match self.query_var(state, name)? {
            PhpValue::Array(items) => Ok(Some(PhpValue::Array(
                items
                    .into_iter()
                    .map(|(k, v)| (k, PhpValue::Int(absint(&v))))
                    .collect(),
            ))),
            other => Err(type_error("array_map", 2, "array", "array", &other)),
        }
    }

    /// `parse_order( $order )` (L1849): `ASC` for a string that upper-cases to `ASC`, `DESC` for anything else.
    pub(super) fn parse_order_body(&self, order: &PhpValue) -> &'static str {
        match order {
            PhpValue::Str(text) if !is_empty(order) && text.eq_ignore_ascii_case(b"ASC") => "ASC",
            _ => "DESC",
        }
    }
}
