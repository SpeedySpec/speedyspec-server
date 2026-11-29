//! The clause compiler of `WP_Meta_Query::get_sql_for_clause()` (class-wp-meta-query.php L565-L826), one function
//! per compare family (Interpreter): the join a clause needs, its `meta_key` condition by `compare_key`, and its
//! `meta_value` condition by `compare`. Every value reaches SQL through `wpdb::prepare()`.
//!
//! The SQL is bytes throughout, as PHP's strings are, and each property, alias and cast is interpolated where
//! WordPress interpolates it, in WordPress's order, so a `Stringable` object is its `__toString()` there and any
//! other object PHP's `Error` there, and only there.

use speedyspec_php_serialize::semantics::{get, isset};
use speedyspec_php_serialize::{PhpKey, PhpValue, to_hook_value};
use speedyspec_wp_db_contracts::{WpValue, Wpdb};
use speedyspec_wp_query_contracts::{ObjectStrings, QueryError};

use crate::php::strings::esc_like;
use crate::php::{count, identical, string, strtoupper, trim};
use crate::walk::{concat, interpolate};

/// The operators `compare` and `compare_key` accept that need no number (L579).
pub(crate) const NON_NUMERIC_OPERATORS: [&str; 11] = [
    "=",
    "!=",
    "LIKE",
    "NOT LIKE",
    "IN",
    "NOT IN",
    "EXISTS",
    "NOT EXISTS",
    "RLIKE",
    "REGEXP",
    "NOT REGEXP",
];

/// The operators only `compare` accepts (L593).
pub(crate) const NUMERIC_OPERATORS: [&str; 6] = [">", ">=", "<", "<=", "BETWEEN", "NOT BETWEEN"];

/// The `compare_key` operators whose condition is a flipped `NOT EXISTS` subquery (L687).
pub(crate) const NEGATIVE_KEY_OPERATORS: [&str; 5] =
    ["!=", "NOT IN", "NOT LIKE", "NOT EXISTS", "NOT REGEXP"];

/// The tables a clause is compiled against, as the properties hold them when WordPress reads them:
/// `$this->meta_table`, `$this->meta_id_column`, `$this->primary_table`, `$this->primary_id_column`, and
/// `$wpdb->postmeta`, which the negative key subquery names whatever the meta type (L694).
pub(crate) struct Tables<'a> {
    pub strings: &'a dyn ObjectStrings,
    pub meta_table: PhpValue,
    pub meta_id_column: PhpValue,
    pub primary_table: PhpValue,
    pub primary_id_column: PhpValue,
    pub postmeta: Vec<u8>,
}

impl Tables<'_> {
    /// `"$value"`.
    pub(crate) fn s(&self, value: &PhpValue) -> Result<Vec<u8>, QueryError> {
        interpolate(self.strings, value)
    }
}

/// `$wpdb->prepare( $query, ...$args )`, as bytes. `None` where WordPress's `prepare()` returns null.
fn prepare(wpdb: &dyn Wpdb, query: &[u8], args: &[&PhpValue]) -> Option<Vec<u8>> {
    let args: Vec<WpValue> = args.iter().map(|v| to_hook_value(v)).collect();
    wpdb.prepare(Some(query), &args)
}

/// `'%' . $wpdb->esc_like( $text ) . '%'`.
fn like_pattern(strings: &dyn ObjectStrings, text: &PhpValue) -> Result<PhpValue, QueryError> {
    let mut pattern = b"%".to_vec();
    pattern.extend(esc_like(strings, text)?);
    pattern.push(b'%');
    Ok(PhpValue::Str(pattern))
}

/// `substr( str_repeat( ',%s', count( $list ) ), 1 )`: one `%s` per item, comma-separated.
fn placeholders(list: &PhpValue) -> Result<Vec<u8>, QueryError> {
    Ok(vec!["%s"; count(list)?].join(",").into_bytes())
}

/// `$clause['name']`, null when unset.
fn field<'a>(clause: &'a [(PhpKey, PhpValue)], name: &str) -> &'a PhpValue {
    get(clause, name).unwrap_or(&PhpValue::Null)
}

/// The join of a clause that found no alias to share (L625-L643): `LEFT JOIN … ON (… AND meta_key = …)` for
/// `NOT EXISTS`, `INNER JOIN … ON (…)` otherwise, aliased past the first (`i`, the number of tables joined).
#[allow(clippy::too_many_arguments)]
pub(crate) fn join(
    wpdb: &dyn Wpdb,
    t: &Tables<'_>,
    alias: &PhpValue,
    i: usize,
    compare: &str,
    compare_key: &str,
    key: &PhpValue,
) -> Result<Vec<u8>, QueryError> {
    let left = compare == "NOT EXISTS";
    let mut join = concat(&[
        if left {
            b" LEFT JOIN "
        } else {
            b" INNER JOIN "
        },
        &t.s(&t.meta_table)?,
    ]);
    if i > 0 {
        join.extend(concat(&[b" AS ", &t.s(alias)?]));
    }
    let on = concat(&[
        b" ON ( ",
        &t.s(&t.primary_table)?,
        b".",
        &t.s(&t.primary_id_column)?,
        b" = ",
        &t.s(alias)?,
        b".",
        &t.s(&t.meta_id_column)?,
    ]);
    if !left {
        join.extend(concat(&[&on, b" )"]));
        return Ok(join);
    }
    let condition = if compare_key == "LIKE" {
        let query = concat(&[&on, b" AND ", &t.s(alias)?, b".meta_key LIKE %s )"]);
        let pattern = like_pattern(t.strings, key)?;
        prepare(wpdb, &query, &[&pattern])
    } else {
        let query = concat(&[&on, b" AND ", &t.s(alias)?, b".meta_key = %s )"]);
        prepare(wpdb, &query, &[key])
    };
    join.extend(condition.unwrap_or_default());
    Ok(join)
}

/// The `NOT EXISTS (SELECT 1 FROM … LIMIT 1)` around a negative key condition (L689-L697).
pub(crate) struct Negative {
    /// `$subquery_alias`, as WordPress set it (`mtN`, or `$this->meta_table` itself).
    pub subquery_alias: PhpValue,
    start: Vec<u8>,
    end: &'static [u8],
}

impl Negative {
    /// The subquery over `$wpdb->postmeta` as `subquery_alias`, correlated with `alias` on `post_ID`.
    pub(crate) fn new(
        t: &Tables<'_>,
        subquery_alias: PhpValue,
        alias: &PhpValue,
    ) -> Result<Negative, QueryError> {
        let sub = t.s(&subquery_alias)?;
        let start = concat(&[
            b"NOT EXISTS (",
            b"SELECT 1 FROM ",
            &t.postmeta,
            b" ",
            &sub,
            b" ",
            b"WHERE ",
            &t.s(&subquery_alias)?,
            b".post_ID = ",
            &t.s(alias)?,
            b".post_ID ",
        ]);
        Ok(Negative {
            subquery_alias,
            start,
            end: b"LIMIT 1)",
        })
    }

    /// `$meta_compare_string_start . "AND $subquery_alias{middle} " . $meta_compare_string_end`.
    fn wrap(&self, t: &Tables<'_>, middle: &[u8]) -> Result<Vec<u8>, QueryError> {
        Ok(concat(&[
            &self.start,
            b"AND ",
            &t.s(&self.subquery_alias)?,
            middle,
            b" ",
            self.end,
        ]))
    }
}

/// `isset( $clause['type_key'] ) && 'BINARY' === strtoupper( $clause['type_key'] )` (L716, L744).
fn binary_key(
    strings: &dyn ObjectStrings,
    clause: &[(PhpKey, PhpValue)],
) -> Result<bool, QueryError> {
    Ok(match isset(clause, "type_key") {
        Some(type_key) => strtoupper(strings, type_key)? == b"BINARY",
        None => false,
    })
}

/// The `meta_key` condition (L700-L755) for `compare_key`, which is one of [`NON_NUMERIC_OPERATORS`]; `negative` is
/// the subquery for the [`NEGATIVE_KEY_OPERATORS`]. `None` where `prepare()` returns null.
pub(crate) fn key_where(
    wpdb: &dyn Wpdb,
    t: &Tables<'_>,
    clause: &[(PhpKey, PhpValue)],
    alias: &PhpValue,
    compare_key: &str,
    negative: Option<&Negative>,
) -> Result<Option<Vec<u8>>, QueryError> {
    let strings = t.strings;
    let key = field(clause, "key");
    Ok(match (compare_key, negative) {
        ("=" | "EXISTS", _) => {
            let query = concat(&[&t.s(alias)?, b".meta_key = %s"]);
            let key = PhpValue::Str(trim(strings, key)?);
            prepare(wpdb, &query, &[&key])
        }
        ("LIKE", _) => {
            let pattern = like_pattern(strings, &PhpValue::Str(trim(strings, key)?))?;
            let query = concat(&[&t.s(alias)?, b".meta_key LIKE %s"]);
            prepare(wpdb, &query, &[&pattern])
        }
        ("IN", _) => {
            let alias = t.s(alias)?;
            let query = concat(&[&alias, b".meta_key IN (", &placeholders(key)?, b")"]);
            prepare(wpdb, &query, &[key])
        }
        ("RLIKE" | "REGEXP", _) => {
            let (cast, meta_key) = if binary_key(strings, clause)? {
                (
                    "BINARY",
                    concat(&[b"CAST(", &t.s(alias)?, b".meta_key AS BINARY)"]),
                )
            } else {
                ("", concat(&[&t.s(alias)?, b".meta_key"]))
            };
            let query = concat(&[
                &meta_key,
                b" ",
                compare_key.as_bytes(),
                b" ",
                cast.as_bytes(),
                b" %s",
            ]);
            let key = PhpValue::Str(trim(strings, key)?);
            prepare(wpdb, &query, &[&key])
        }
        ("!=" | "NOT EXISTS", Some(n)) => {
            let query = n.wrap(t, b".meta_key = %s")?;
            prepare(wpdb, &query, &[key])
        }
        ("NOT LIKE", Some(n)) => {
            let query = n.wrap(t, b".meta_key LIKE %s")?;
            let pattern = like_pattern(strings, &PhpValue::Str(trim(strings, key)?))?;
            prepare(wpdb, &query, &[&pattern])
        }
        ("NOT IN", Some(n)) => {
            let list = concat(&[b"(", &placeholders(key)?, b") "]);
            let query = concat(&[
                &n.start,
                b"AND ",
                &t.s(&n.subquery_alias)?,
                b".meta_key IN ",
                &list,
                n.end,
            ]);
            prepare(wpdb, &query, &[key])
        }
        ("NOT REGEXP", Some(n)) => {
            let (cast, meta_key) = if binary_key(strings, clause)? {
                (
                    "BINARY",
                    concat(&[b"CAST(", &t.s(&n.subquery_alias)?, b".meta_key AS BINARY)"]),
                )
            } else {
                ("", concat(&[&t.s(&n.subquery_alias)?, b".meta_key"]))
            };
            let query = concat(&[
                &n.start,
                b"AND ",
                &meta_key,
                b" REGEXP ",
                cast.as_bytes(),
                b" %s ",
                n.end,
            ]);
            prepare(wpdb, &query, &[key])
        }
        _ => None,
    })
}

/// `$meta_value` as the compare reads it (L763-L771): split into a list for `IN`, `NOT IN`, `BETWEEN` and
/// `NOT BETWEEN` unless it is one already, trimmed when it is a string.
pub(crate) fn meta_value(
    strings: &dyn ObjectStrings,
    compare: &str,
    value: &PhpValue,
) -> Result<PhpValue, QueryError> {
    if ["IN", "NOT IN", "BETWEEN", "NOT BETWEEN"].contains(&compare) {
        if matches!(value, PhpValue::Array(_)) {
            Ok(value.clone())
        } else {
            crate::php::split_list(strings, value)
        }
    } else if matches!(value, PhpValue::Str(_)) {
        Ok(PhpValue::Str(trim(strings, value)?))
    } else {
        Ok(value.clone())
    }
}

/// The `meta_value` condition (L773-L806) for `compare`: the operator the condition uses (`EXISTS` with a value
/// is `=`) and the prepared operand, `None` for `NOT EXISTS` (the value is ignored) or where `prepare()` returns
/// null.
pub(crate) fn value_where(
    wpdb: &dyn Wpdb,
    strings: &dyn ObjectStrings,
    compare: &str,
    value: &PhpValue,
) -> Result<(&'static str, Option<Vec<u8>>), QueryError> {
    let operator = operator(compare);
    Ok(match compare {
        "IN" | "NOT IN" => {
            let query = concat(&[b"(", &placeholders(value)?, b")"]);
            (operator, prepare(wpdb, &query, &[value]))
        }
        "BETWEEN" | "NOT BETWEEN" => (operator, value_range(wpdb, value)),
        "LIKE" | "NOT LIKE" => {
            let pattern = like_pattern(strings, value)?;
            (operator, prepare(wpdb, b"%s", &[&pattern]))
        }
        // EXISTS with a value is interpreted as '='.
        "EXISTS" => ("=", prepare(wpdb, b"%s", &[value])),
        // 'value' is ignored for NOT EXISTS.
        "NOT EXISTS" => (operator, None),
        _ => (operator, prepare(wpdb, b"%s", &[value])),
    })
}

/// `compare` as a static operator; it is always one of the two operator lists by now (L602).
fn operator(compare: &str) -> &'static str {
    NON_NUMERIC_OPERATORS
        .iter()
        .chain(NUMERIC_OPERATORS.iter())
        .find(|op| **op == compare)
        .copied()
        .unwrap_or("=")
}

/// `BETWEEN` and `NOT BETWEEN` (L780-L783): `'a' AND 'b'` from items 0 and 1 (null when missing).
fn value_range(wpdb: &dyn Wpdb, value: &PhpValue) -> Option<Vec<u8>> {
    let item = |i: i64| match value {
        PhpValue::Array(items) => items
            .iter()
            .find(|(k, _)| *k == PhpKey::Int(i))
            .map_or(PhpValue::Null, |(_, v)| v.clone()),
        _ => PhpValue::Null,
    };
    prepare(wpdb, b"%s AND %s", &[&item(0), &item(1)])
}

/// `"$alias.meta_value {$meta_compare} {$where}"`, or with the column cast when the cast is not identical to
/// `'CHAR'` (L808-L814): `cast` is `get_cast_for_type()`'s answer as given, interpolated only here.
pub(crate) fn value_condition(
    t: &Tables<'_>,
    alias: &PhpValue,
    cast: &PhpValue,
    operator: &str,
    operand: &[u8],
) -> Result<Vec<u8>, QueryError> {
    let tail = concat(&[b" ", operator.as_bytes(), b" ", operand]);
    Ok(if identical(cast, &string("CHAR")) {
        concat(&[&t.s(alias)?, b".meta_value", &tail])
    } else {
        concat(&[
            b"CAST(",
            &t.s(alias)?,
            b".meta_value AS ",
            &t.s(cast)?,
            b")",
            &tail,
        ])
    })
}
