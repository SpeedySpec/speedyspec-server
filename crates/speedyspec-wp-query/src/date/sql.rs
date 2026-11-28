//! `get_sql()` (L563) and what it builds from: `get_sql_for_query()` (L622), `get_sql_for_clause()` (L724),
//! `build_time_query()` (L982) and `_wp_mysql_week()` (functions.php L7320).

use speedyspec_php_serialize::semantics::{
    bytes_truthy, get, is_empty, isset, to_php_int, to_php_string,
};
use speedyspec_php_serialize::{PhpKey, PhpValue, to_hook_value};
use speedyspec_wp_hooks_contracts::HookValue;
use speedyspec_wp_query_contracts::{DateQueryState, QueryError};

use super::values::build_value;
use super::{DateQueryApi, lossy};
use crate::hooks::apply_filters;
use crate::php::{string, truthy as php_truthy, two_digits};

/// How a date unit is compared (L771-L781).
#[derive(Clone, Copy)]
enum Unit {
    /// `FUNCTION( $column ) $compare $value`.
    Function(&'static str),
    /// `_wp_mysql_week( $column ) $compare $value`.
    Week,
    /// `WEEKDAY( $column ) + 1 $compare $value`: ISO days count from 1.
    IsoWeekday,
}

/// Each date unit and the clause keys that ask for it, in WordPress's order (L756-L764).
const DATE_UNITS: [(Unit, &[&str]); 7] = [
    (Unit::Function("YEAR"), &["year"]),
    (Unit::Function("MONTH"), &["month", "monthnum"]),
    (Unit::Week, &["week", "w"]),
    (Unit::Function("DAYOFYEAR"), &["dayofyear"]),
    (Unit::Function("DAYOFMONTH"), &["day"]),
    (Unit::Function("DAYOFWEEK"), &["dayofweek"]),
    (Unit::IsoWeekday, &["dayofweek_iso"]),
];

/// The operators whose values are lists, which `build_time_query()` cannot combine into one time (L991).
const MULTI_VALUE: [&str; 4] = ["IN", "NOT IN", "BETWEEN", "NOT BETWEEN"];

/// PHP's truth of a SQL fragment: `""` and `"0"` are false.
fn truthy(text: &str) -> bool {
    bytes_truthy(text.as_bytes())
}

impl DateQueryApi {
    /// `get_sql()` (L563): the `WHERE` fragment (with its leading ` AND `), through the `get_date_sql` filter with
    /// `owner` as `$this` (L576).
    pub(super) fn sql(
        &self,
        state: &DateQueryState,
        owner: &HookValue,
    ) -> Result<String, QueryError> {
        let mut where_ = self.sql_for_query(state, &state.queries, 0)?;
        if truthy(&where_) {
            where_ = format!(" AND {where_}");
        }
        let filtered = apply_filters(
            &*self.hooks,
            "get_date_sql",
            HookValue::Str(where_),
            vec![owner.clone()],
        )?;
        Ok(lossy(&to_php_string(&super::php(&filtered))))
    }

    /// `get_sql_for_query( $query, $depth )` (L622), recursing once per nesting level of the (finite) `queries`
    /// array, so as deep as the state a caller gives it: each first-order clause compiled, each nested query recursed
    /// one level deeper, the empty ones dropped, and the rest joined by the level's relation with WordPress's
    /// line breaks and two-space indentation. The `join` half is always empty for date queries, so only the
    /// `where` half is built.
    fn sql_for_query(
        &self,
        state: &DateQueryState,
        query: &PhpValue,
        depth: usize,
    ) -> Result<String, QueryError> {
        let PhpValue::Array(items) = query else {
            return Ok(String::new());
        };
        let indent = "  ".repeat(depth);
        let mut wheres: Vec<String> = Vec::new();
        let mut relation: Option<&PhpValue> = None;
        for (key, clause) in items {
            if *key == PhpKey::Str(b"relation".to_vec()) {
                relation = get(items, "relation");
            } else if let PhpValue::Array(fields) = clause {
                if Self::is_first_order_clause(state, fields) {
                    let parts = self.sql_for_clause(state, fields)?;
                    wheres.push(match parts.len() {
                        0 => String::new(),
                        1 => parts[0].clone(),
                        _ => format!("( {} )", parts.join(" AND ")),
                    });
                } else {
                    wheres.push(self.sql_for_query(state, clause, depth + 1)?);
                }
            }
        }
        // array_filter() drops the empty fragments (L680).
        wheres.retain(|w| truthy(w));
        if wheres.is_empty() {
            return Ok(String::new());
        }
        let relation = match relation {
            Some(r) if !is_empty(r) => lossy(&to_php_string(r)),
            _ => "AND".to_owned(),
        };
        let glue = format!(" \n  {indent}{relation} \n  {indent}");
        Ok(format!("( \n  {indent}{}\n{indent})", wheres.join(&glue)))
    }

    /// `get_sql_for_clause( $query, $parent_query )` (L724): the clause's `WHERE` parts. Its column is its own
    /// (`esc_sql()` then `validate_column()`) or the query's; its compare is its own or the query's. `after` and
    /// `before` become prepared comparisons with the date `build_mysql_datetime()` makes, each unit the first of its
    /// keys whose value builds, and `hour`/`minute`/`second` one time comparison.
    fn sql_for_clause(
        &self,
        state: &DateQueryState,
        query: &[(PhpKey, PhpValue)],
    ) -> Result<Vec<String>, QueryError> {
        let column = match get(query, "column") {
            Some(column) if !is_empty(column) => self.esc_sql(column),
            _ => string(&state.column),
        };
        let column = self.validate_column_value(&column)?;
        let compare = self.compare_or(&PhpValue::Array(query.to_vec()), &state.compare);
        let inclusive = get(query, "inclusive").is_some_and(|v| !is_empty(v));
        let (lt, gt) = if inclusive { ("<=", ">=") } else { ("<", ">") };

        let mut parts: Vec<String> = Vec::new();
        // Range queries (L748-L753).
        for (key, operator, default_to_max) in
            [("after", gt, !inclusive), ("before", lt, inclusive)]
        {
            if let Some(date) = get(query, key).filter(|v| !is_empty(v)) {
                let datetime = self.mysql_datetime(date, default_to_max)?;
                parts.push(self.prepare(&format!("{column} {operator} %s"), &[datetime]));
            }
        }

        // Specific value queries: the first key of each unit whose value builds (L767-L786).
        for (unit, keys) in DATE_UNITS {
            for key in keys {
                let Some(value) = isset(query, key) else {
                    continue;
                };
                // `if ( $value )` (L770): an int 0 builds nothing.
                let Some(value) = build_value(&compare, value).filter(php_truthy) else {
                    continue;
                };
                let value = lossy(&to_php_string(&value));
                parts.push(match unit {
                    Unit::Week => format!("{} {compare} {value}", self.mysql_week(&column)?),
                    Unit::IsoWeekday => format!("WEEKDAY( {column} ) + 1 {compare} {value}"),
                    Unit::Function(f) => format!("{f}( {column} ) {compare} {value}"),
                });
                break;
            }
        }

        // Time queries (L788-L799); a missing unit is null.
        if ["hour", "minute", "second"]
            .iter()
            .any(|k| isset(query, k).is_some())
        {
            let unit = |k: &str| get(query, k).cloned().unwrap_or(PhpValue::Null);
            if let Some(time) = self
                .time_query(
                    &column,
                    &compare,
                    &unit("hour"),
                    &unit("minute"),
                    &unit("second"),
                )
                .filter(|t| truthy(t))
            {
                parts.push(time);
            }
        }
        Ok(parts)
    }

    /// `build_time_query( $column, $compare, $hour, $minute, $second )` (L982): each set unit on its own for the
    /// list operators, one unit on its own, or `DATE_FORMAT()` compared with the units as a number (`9.3015` for
    /// 9:30:15). Hour and second without a minute cannot be compared, so that is `false` (`None`).
    pub(super) fn time_query(
        &self,
        column: &str,
        compare: &str,
        hour: &PhpValue,
        minute: &PhpValue,
        second: &PhpValue,
    ) -> Option<String> {
        let set = |v: &PhpValue| !matches!(v, PhpValue::Null);
        if !set(hour) && !set(minute) && !set(second) {
            return None;
        }
        let units = [("HOUR", hour), ("MINUTE", minute), ("SECOND", second)];

        // Complex combined queries aren't supported for multi-value queries (L990).
        if MULTI_VALUE.contains(&compare) {
            let parts: Vec<String> = units
                .iter()
                .filter_map(|(unit, v)| {
                    build_value(compare, v).map(|value| {
                        format!(
                            "{unit}( {column} ) {compare} {}",
                            lossy(&to_php_string(&value))
                        )
                    })
                })
                .collect();
            return Some(parts.join(" AND "));
        }

        // Cases where just one unit is set (L1012-L1027).
        let only: Vec<_> = units.iter().filter(|(_, v)| set(v)).collect();
        if let [(unit, value)] = only.as_slice()
            && let Some(value) = build_value(compare, value)
        {
            let value = lossy(&to_php_string(&value));
            return Some(format!("{unit}( {column} ) {compare} {value}"));
        }

        // Single units were already handled; hour and second without a minute is not supported (L1030).
        if !set(minute) {
            return None;
        }
        let (mut format, mut time) = if set(hour) {
            ("%H.".to_owned(), format!("{}.", two_digits(hour)))
        } else {
            ("0.".to_owned(), "0.".to_owned())
        };
        format.push_str("%i");
        time.push_str(&two_digits(minute));
        if set(second) {
            format.push_str("%s");
            time.push_str(&two_digits(second));
        }
        Some(self.prepare(
            &format!("DATE_FORMAT( {column}, %s ) {compare} %f"),
            &[format, time],
        ))
    }

    /// `_wp_mysql_week( $column )` (functions.php L7320): MySQL's `WEEK()` in the mode the `start_of_week` option
    /// asks for (Monday is mode 1; Tuesday to Saturday shift the date back first).
    fn mysql_week(&self, column: &str) -> Result<String, QueryError> {
        Ok(match to_php_int(&self.option("start_of_week")?) {
            1 => format!("WEEK( {column}, 1 )"),
            n @ 2..=6 => format!("WEEK( DATE_SUB( {column}, INTERVAL {n} DAY ), 0 )"),
            _ => format!("WEEK( {column}, 0 )"),
        })
    }

    /// `$wpdb->prepare( $query, ...$args )` with string arguments; a query `prepare()` refuses is `''`, as its
    /// null is in a `WHERE` part.
    fn prepare(&self, query: &str, args: &[String]) -> String {
        let args: Vec<HookValue> = args.iter().map(|a| to_hook_value(&string(a))).collect();
        self.wpdb
            .prepare(Some(query.as_bytes()), &args)
            .map(|sql| lossy(&sql))
            .unwrap_or_default()
    }
}
