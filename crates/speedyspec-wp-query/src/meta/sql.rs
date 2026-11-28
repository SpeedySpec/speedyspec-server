//! The clause compiler of `WP_Meta_Query::get_sql_for_clause()` (class-wp-meta-query.php L587-L783), one function
//! per compare family (Interpreter): the join a clause needs, its `meta_key` condition by `compare_key`, and its
//! `meta_value` condition by `compare`. Every value reaches SQL through `wpdb::prepare()`.

use speedyspec_php_serialize::semantics::{get, isset};
use speedyspec_php_serialize::{PhpKey, PhpValue, to_hook_value};
use speedyspec_wp_db_contracts::{WpValue, Wpdb};
use speedyspec_wp_query_contracts::QueryError;

use crate::php::{count, esc_like, strtoupper, trim};

/// The operators `compare` and `compare_key` accept that need no number (L547).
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

/// The operators only `compare` accepts (L561).
pub(crate) const NUMERIC_OPERATORS: [&str; 6] = [">", ">=", "<", "<=", "BETWEEN", "NOT BETWEEN"];

/// The `compare_key` operators whose condition is a flipped `NOT EXISTS` subquery (L655).
pub(crate) const NEGATIVE_KEY_OPERATORS: [&str; 5] =
    ["!=", "NOT IN", "NOT LIKE", "NOT EXISTS", "NOT REGEXP"];

/// The tables a clause is compiled against: `$this->meta_table`, `$this->meta_id_column`, `$this->primary_table`,
/// `$this->primary_id_column` (empty while unset), and `$wpdb->postmeta`, which the negative key subquery names
/// whatever the meta type (L662).
pub(crate) struct Tables<'a> {
    pub meta_table: &'a str,
    pub meta_id_column: &'a str,
    pub primary_table: &'a str,
    pub primary_id_column: &'a str,
    pub postmeta: String,
}

/// `$wpdb->prepare( $query, ...$args )`, as text. `None` where WordPress's `prepare()` returns null.
fn prepare(wpdb: &dyn Wpdb, query: &str, args: &[&PhpValue]) -> Option<String> {
    let args: Vec<WpValue> = args.iter().map(|v| to_hook_value(v)).collect();
    wpdb.prepare(Some(query.as_bytes()), &args)
        .map(|sql| String::from_utf8_lossy(&sql).into_owned())
}

/// `'%' . $wpdb->esc_like( $text ) . '%'`.
fn like_pattern(text: &PhpValue) -> Result<PhpValue, QueryError> {
    let mut pattern = b"%".to_vec();
    pattern.extend(esc_like(text)?);
    pattern.push(b'%');
    Ok(PhpValue::Str(pattern))
}

/// `substr( str_repeat( ',%s', count( $list ) ), 1 )`: one `%s` per item, comma-separated.
fn placeholders(list: &PhpValue) -> Result<String, QueryError> {
    Ok(vec!["%s"; count(list)?].join(","))
}

/// `$clause['name']`, null when unset.
fn field<'a>(clause: &'a [(PhpKey, PhpValue)], name: &str) -> &'a PhpValue {
    get(clause, name).unwrap_or(&PhpValue::Null)
}

/// The join of a clause that found no alias to share (L593-L611): `LEFT JOIN … ON (… AND meta_key = …)` for
/// `NOT EXISTS`, `INNER JOIN … ON (…)` otherwise, aliased past the first.
pub(crate) fn join(
    wpdb: &dyn Wpdb,
    t: &Tables<'_>,
    alias: &str,
    aliased: bool,
    compare: &str,
    compare_key: &str,
    key: &PhpValue,
) -> Result<String, QueryError> {
    let on = format!(
        "{}.{} = {alias}.{}",
        t.primary_table, t.primary_id_column, t.meta_id_column
    );
    let as_alias = if aliased {
        format!(" AS {alias}")
    } else {
        String::new()
    };
    if compare == "NOT EXISTS" {
        let condition = if compare_key == "LIKE" {
            let pattern = like_pattern(key)?;
            prepare(
                wpdb,
                &format!(" ON ( {on} AND {alias}.meta_key LIKE %s )"),
                &[&pattern],
            )
        } else {
            prepare(
                wpdb,
                &format!(" ON ( {on} AND {alias}.meta_key = %s )"),
                &[key],
            )
        };
        Ok(format!(
            " LEFT JOIN {}{as_alias}{}",
            t.meta_table,
            condition.unwrap_or_default()
        ))
    } else {
        Ok(format!(
            " INNER JOIN {}{as_alias} ON ( {on} )",
            t.meta_table
        ))
    }
}

/// The `NOT EXISTS (SELECT 1 FROM … LIMIT 1)` around a negative key condition (L657-L665).
pub(crate) struct Negative {
    pub subquery_alias: String,
    start: String,
    end: &'static str,
}

impl Negative {
    /// The subquery over `$wpdb->postmeta` as `subquery_alias`, correlated with `alias` on `post_ID`.
    pub(crate) fn new(postmeta: &str, subquery_alias: String, alias: &str) -> Negative {
        let start = format!(
            "NOT EXISTS (SELECT 1 FROM {postmeta} {subquery_alias} WHERE {subquery_alias}.post_ID = {alias}.post_ID "
        );
        Negative {
            subquery_alias,
            start,
            end: "LIMIT 1)",
        }
    }

    fn wrap(&self, condition: &str) -> String {
        format!("{}{condition} {}", self.start, self.end)
    }
}

/// `CAST(… AS BINARY)` when `type_key` is `BINARY` (L684, L712): the cast keyword and the key column.
fn key_column(
    clause: &[(PhpKey, PhpValue)],
    table: &str,
) -> Result<(&'static str, String), QueryError> {
    let binary = match isset(clause, "type_key") {
        Some(type_key) => strtoupper(type_key)? == b"BINARY",
        None => false,
    };
    Ok(if binary {
        ("BINARY", format!("CAST({table}.meta_key AS BINARY)"))
    } else {
        ("", format!("{table}.meta_key"))
    })
}

/// The `meta_key` condition (L668-L723) for `compare_key`, which is one of [`NON_NUMERIC_OPERATORS`]; `negative` is
/// the subquery for the [`NEGATIVE_KEY_OPERATORS`]. `None` where `prepare()` returns null.
pub(crate) fn key_where(
    wpdb: &dyn Wpdb,
    clause: &[(PhpKey, PhpValue)],
    alias: &str,
    compare_key: &str,
    negative: Option<&Negative>,
) -> Result<Option<String>, QueryError> {
    let key = field(clause, "key");
    match (compare_key, negative) {
        ("=" | "EXISTS", _) => key_equals(wpdb, alias, key),
        ("LIKE", _) => key_like(wpdb, alias, key),
        ("IN", _) => key_in(wpdb, alias, key),
        ("RLIKE" | "REGEXP", _) => key_regexp(wpdb, clause, alias, compare_key, key),
        ("!=" | "NOT EXISTS", Some(n)) => key_not_equals(wpdb, n, key),
        ("NOT LIKE", Some(n)) => key_not_like(wpdb, n, key),
        ("NOT IN", Some(n)) => key_not_in(wpdb, n, key),
        ("NOT REGEXP", Some(n)) => key_not_regexp(wpdb, clause, n, key),
        _ => Ok(None),
    }
}

/// `=` and `EXISTS` (L669-L672): `alias.meta_key = 'key'`, the key trimmed.
fn key_equals(wpdb: &dyn Wpdb, alias: &str, key: &PhpValue) -> Result<Option<String>, QueryError> {
    let key = PhpValue::Str(trim(key)?);
    Ok(prepare(wpdb, &format!("{alias}.meta_key = %s"), &[&key]))
}

/// `LIKE` (L673-L676): `alias.meta_key LIKE '%key%'`, the key trimmed and escaped.
fn key_like(wpdb: &dyn Wpdb, alias: &str, key: &PhpValue) -> Result<Option<String>, QueryError> {
    let pattern = like_pattern(&PhpValue::Str(trim(key)?))?;
    Ok(prepare(
        wpdb,
        &format!("{alias}.meta_key LIKE %s"),
        &[&pattern],
    ))
}

/// `IN` (L677-L680): `alias.meta_key IN ('a','b')`; a key that is not an array is `count()`'s `TypeError`.
fn key_in(wpdb: &dyn Wpdb, alias: &str, key: &PhpValue) -> Result<Option<String>, QueryError> {
    let query = format!("{alias}.meta_key IN ({})", placeholders(key)?);
    Ok(prepare(wpdb, &query, &[key]))
}

/// `RLIKE` and `REGEXP` (L681-L692): `alias.meta_key REGEXP  'key'`, or `CAST(… AS BINARY) REGEXP BINARY 'key'`.
fn key_regexp(
    wpdb: &dyn Wpdb,
    clause: &[(PhpKey, PhpValue)],
    alias: &str,
    operator: &str,
    key: &PhpValue,
) -> Result<Option<String>, QueryError> {
    let (cast, meta_key) = key_column(clause, alias)?;
    let key = PhpValue::Str(trim(key)?);
    Ok(prepare(
        wpdb,
        &format!("{meta_key} {operator} {cast} %s"),
        &[&key],
    ))
}

/// `!=` and `NOT EXISTS` (L694-L698): no row of the post with this key.
fn key_not_equals(
    wpdb: &dyn Wpdb,
    n: &Negative,
    key: &PhpValue,
) -> Result<Option<String>, QueryError> {
    let query = n.wrap(&format!("AND {}.meta_key = %s", n.subquery_alias));
    Ok(prepare(wpdb, &query, &[key]))
}

/// `NOT LIKE` (L699-L704): no row of the post with a key like this one.
fn key_not_like(
    wpdb: &dyn Wpdb,
    n: &Negative,
    key: &PhpValue,
) -> Result<Option<String>, QueryError> {
    let query = n.wrap(&format!("AND {}.meta_key LIKE %s", n.subquery_alias));
    let pattern = like_pattern(&PhpValue::Str(trim(key)?))?;
    Ok(prepare(wpdb, &query, &[&pattern]))
}

/// `NOT IN` (L705-L709): no row of the post with any of these keys.
fn key_not_in(wpdb: &dyn Wpdb, n: &Negative, key: &PhpValue) -> Result<Option<String>, QueryError> {
    let list = format!("({}) ", placeholders(key)?);
    let query = format!(
        "{}AND {}.meta_key IN {list}{}",
        n.start, n.subquery_alias, n.end
    );
    Ok(prepare(wpdb, &query, &[key]))
}

/// `NOT REGEXP` (L710-L722): no row of the post with a key matching this pattern.
fn key_not_regexp(
    wpdb: &dyn Wpdb,
    clause: &[(PhpKey, PhpValue)],
    n: &Negative,
    key: &PhpValue,
) -> Result<Option<String>, QueryError> {
    let (cast, meta_key) = key_column(clause, &n.subquery_alias)?;
    let query = n.wrap(&format!("AND {meta_key} REGEXP {cast} %s"));
    Ok(prepare(wpdb, &query, &[key]))
}

/// `$meta_value` as the compare reads it (L731-L739): split into a list for `IN`, `NOT IN`, `BETWEEN` and
/// `NOT BETWEEN` unless it is one already, trimmed when it is a string.
pub(crate) fn meta_value(compare: &str, value: &PhpValue) -> Result<PhpValue, QueryError> {
    if ["IN", "NOT IN", "BETWEEN", "NOT BETWEEN"].contains(&compare) {
        if matches!(value, PhpValue::Array(_)) {
            Ok(value.clone())
        } else {
            crate::php::split_list(value)
        }
    } else if matches!(value, PhpValue::Str(_)) {
        Ok(PhpValue::Str(trim(value)?))
    } else {
        Ok(value.clone())
    }
}

/// The `meta_value` condition (L741-L774) for `compare`: the operator the condition uses (`EXISTS` with a value
/// is `=`) and the prepared operand, `None` for `NOT EXISTS` (the value is ignored) or where `prepare()` returns
/// null.
pub(crate) fn value_where(
    wpdb: &dyn Wpdb,
    compare: &str,
    value: &PhpValue,
) -> Result<(&'static str, Option<String>), QueryError> {
    let operator = operator(compare);
    Ok(match compare {
        "IN" | "NOT IN" => (operator, value_list(wpdb, value)?),
        "BETWEEN" | "NOT BETWEEN" => (operator, value_range(wpdb, value)),
        "LIKE" | "NOT LIKE" => (operator, value_like(wpdb, value)?),
        // EXISTS with a value is interpreted as '='.
        "EXISTS" => ("=", value_single(wpdb, value)),
        // 'value' is ignored for NOT EXISTS.
        "NOT EXISTS" => (operator, None),
        _ => (operator, value_single(wpdb, value)),
    })
}

/// `compare` as a static operator; it is always one of the two operator lists by now (L570).
fn operator(compare: &str) -> &'static str {
    NON_NUMERIC_OPERATORS
        .iter()
        .chain(NUMERIC_OPERATORS.iter())
        .find(|op| **op == compare)
        .copied()
        .unwrap_or("=")
}

/// `IN` and `NOT IN` (L742-L746): `('a','b')`.
fn value_list(wpdb: &dyn Wpdb, value: &PhpValue) -> Result<Option<String>, QueryError> {
    let query = format!("({})", placeholders(value)?);
    Ok(prepare(wpdb, &query, &[value]))
}

/// `BETWEEN` and `NOT BETWEEN` (L748-L751): `'a' AND 'b'` from items 0 and 1 (null when missing).
fn value_range(wpdb: &dyn Wpdb, value: &PhpValue) -> Option<String> {
    let item = |i: i64| match value {
        PhpValue::Array(items) => items
            .iter()
            .find(|(k, _)| *k == PhpKey::Int(i))
            .map_or(PhpValue::Null, |(_, v)| v.clone()),
        _ => PhpValue::Null,
    };
    prepare(wpdb, "%s AND %s", &[&item(0), &item(1)])
}

/// `LIKE` and `NOT LIKE` (L753-L757): `'%value%'`, escaped.
fn value_like(wpdb: &dyn Wpdb, value: &PhpValue) -> Result<Option<String>, QueryError> {
    let pattern = like_pattern(value)?;
    Ok(prepare(wpdb, "%s", &[&pattern]))
}

/// Every other compare (L760-L772): `'value'`.
fn value_single(wpdb: &dyn Wpdb, value: &PhpValue) -> Option<String> {
    prepare(wpdb, "%s", &[value])
}

/// `"$alias.meta_value {$compare} {$where}"`, or with the column cast when the type is not `CHAR` (L776-L782).
pub(crate) fn value_condition(alias: &str, cast: &str, operator: &str, operand: &str) -> String {
    if cast == "CHAR" {
        format!("{alias}.meta_value {operator} {operand}")
    } else {
        format!("CAST({alias}.meta_value AS {cast}) {operator} {operand}")
    }
}
