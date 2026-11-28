//! `get_sql()` (L563) and what it builds from: `get_sql_for_query()` (L622), `get_sql_for_clause()` (L724),
//! `build_time_query()` (L982) and `_wp_mysql_week()` (functions.php L7320).

use speedyspec_php_serialize::semantics::{
    bytes_truthy, get, is_empty, isset, to_php_int, to_php_string,
};
use speedyspec_php_serialize::{PhpKey, PhpValue, to_hook_value};
use speedyspec_wp_hooks_contracts::HookValue;
use speedyspec_wp_query_contracts::{ClauseSql, DateQueryState, MetaSql, QueryError};

use super::{DateQueryApi, DateQueryThis, lossy};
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
    /// `get_sql()` (L563) with `this` for `$this->get_sql_clauses()`: the `WHERE` fragment (with its leading
    /// ` AND `), through the `get_date_sql` filter with `this.owner()` as `$this` (L576).
    pub fn get_sql_with(
        &self,
        this: &dyn DateQueryThis,
        state: &mut DateQueryState,
    ) -> Result<String, QueryError> {
        let sql = this.get_sql_clauses(state)?;
        let owner = this.owner();
        let mut where_ = Some(sql.where_);
        let filtered = this.expose(state, &mut || {
            apply_filters(
                &*self.hooks,
                "get_date_sql",
                HookValue::Str(where_.take().unwrap_or_default()),
                vec![owner.clone()],
            )
        })?;
        Ok(lossy(&to_php_string(&super::php(&filtered))))
    }

    /// `get_sql_clauses()` (L594) with `this` for `$this->get_sql_for_query()`: ` AND ` before a non-empty `where`.
    pub fn get_sql_clauses_with(
        &self,
        this: &dyn DateQueryThis,
        state: &mut DateQueryState,
    ) -> Result<MetaSql, QueryError> {
        let queries = state.queries.clone();
        let mut sql = this.get_sql_for_query(state, &queries, 0)?;
        if truthy(&sql.where_) {
            sql.where_ = format!(" AND {}", sql.where_);
        }
        Ok(sql)
    }

    /// `get_sql_for_query( $query, $depth )` (L622) with `this` for its `$this->` calls, recursing once per nesting
    /// level of the (finite) query: each first-order clause compiled, each nested query recursed one level deeper,
    /// the empty ones dropped, and the rest joined by the level's relation with WordPress's line breaks and
    /// two-space indentation. The joins a clause reports (none, unless a subclass adds some) are kept once each.
    pub fn get_sql_for_query_with(
        &self,
        this: &dyn DateQueryThis,
        state: &mut DateQueryState,
        query: &PhpValue,
        depth: usize,
    ) -> Result<MetaSql, QueryError> {
        let PhpValue::Array(items) = query else {
            return Ok(MetaSql::default());
        };
        let indent = "  ".repeat(depth);
        let mut joins: Vec<String> = Vec::new();
        let mut wheres: Vec<String> = Vec::new();
        let mut relation: Option<&PhpValue> = None;
        for (key, clause) in items {
            if *key == PhpKey::Str(b"relation".to_vec()) {
                relation = get(items, "relation");
            } else if matches!(clause, PhpValue::Array(_)) {
                if this.is_first_order_clause(state, clause)? {
                    let parts = this.get_sql_for_clause(state, clause, query)?;
                    wheres.push(match parts.where_.len() {
                        0 => String::new(),
                        1 => parts.where_[0].clone(),
                        _ => format!("( {} )", parts.where_.join(" AND ")),
                    });
                    joins.extend(parts.join);
                } else {
                    let nested = this.get_sql_for_query(state, clause, depth + 1)?;
                    wheres.push(nested.where_);
                    joins.push(nested.join);
                }
            }
        }
        // array_filter() drops the empty fragments (L680).
        joins.retain(|j| truthy(j));
        wheres.retain(|w| truthy(w));
        let mut unique: Vec<String> = Vec::with_capacity(joins.len());
        for join in joins {
            if !unique.contains(&join) {
                unique.push(join);
            }
        }
        let join = unique.join(" ");
        if wheres.is_empty() {
            return Ok(MetaSql {
                join,
                where_: String::new(),
            });
        }
        let relation = match relation {
            Some(r) if !is_empty(r) => lossy(&to_php_string(r)),
            _ => "AND".to_owned(),
        };
        let glue = format!(" \n  {indent}{relation} \n  {indent}");
        Ok(MetaSql {
            join,
            where_: format!("( \n  {indent}{}\n{indent})", wheres.join(&glue)),
        })
    }

    /// `get_sql_for_subquery( $query )` (L704): `$this->get_sql_for_clause( $query, array() )`.
    pub fn get_sql_for_subquery_with(
        &self,
        this: &dyn DateQueryThis,
        state: &mut DateQueryState,
        query: &PhpValue,
    ) -> Result<ClauseSql, QueryError> {
        this.get_sql_for_clause(state, query, &PhpValue::Array(Vec::new()))
    }

    /// `get_sql_for_clause( $query, $parent_query )` (L724) with `this` for its `$this->` calls: the clause's
    /// `WHERE` parts. Its column is its own (`esc_sql()` then `validate_column()`) or the query's; its compare is
    /// its own or the query's. `after` and `before` become prepared comparisons with the date
    /// `build_mysql_datetime()` makes, each unit the first of its keys whose value builds, and
    /// `hour`/`minute`/`second` one time comparison. `parent` is unread, as in WordPress.
    pub fn get_sql_for_clause_with(
        &self,
        this: &dyn DateQueryThis,
        state: &mut DateQueryState,
        query: &PhpValue,
        _parent: &PhpValue,
    ) -> Result<ClauseSql, QueryError> {
        let empty = Vec::new();
        let fields: &[(PhpKey, PhpValue)] = match query {
            PhpValue::Array(items) => items,
            _ => &empty,
        };
        let column = match get(fields, "column") {
            Some(column) if !is_empty(column) => self.esc_sql(column),
            _ => state.column.clone(),
        };
        // Both are interpolated into the SQL, so they are read as the strings they are interpolated as.
        let column = lossy(&to_php_string(&this.validate_column(state, &column)?));
        let compare = lossy(&to_php_string(&this.get_compare(state, query)?));
        let inclusive = get(fields, "inclusive").is_some_and(|v| !is_empty(v));
        let (lt, gt) = if inclusive { ("<=", ">=") } else { ("<", ">") };

        let mut parts: Vec<String> = Vec::new();
        // Range queries (L748-L753).
        for (key, operator, default_to_max) in
            [("after", gt, !inclusive), ("before", lt, inclusive)]
        {
            if let Some(date) = get(fields, key).filter(|v| !is_empty(v)) {
                let datetime = this
                    .build_mysql_datetime(state, date, default_to_max)?
                    .unwrap_or_default();
                parts.push(self.prepare(&format!("{column} {operator} %s"), &[datetime]));
            }
        }

        // Specific value queries: the first key of each unit whose value builds (L767-L786).
        for (unit, keys) in DATE_UNITS {
            for key in keys {
                let Some(value) = isset(fields, key) else {
                    continue;
                };
                // `if ( $value )` (L770): an int 0 builds nothing.
                let Some(value) = this.build_value(state, &compare, value)?.filter(php_truthy)
                else {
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
            .any(|k| isset(fields, k).is_some())
        {
            let unit = |k: &str| get(fields, k).cloned().unwrap_or(PhpValue::Null);
            let (hour, minute, second) = (unit("hour"), unit("minute"), unit("second"));
            if let Some(time) = this
                .build_time_query(state, &column, &compare, &hour, &minute, &second)?
                .filter(|t| truthy(t))
            {
                parts.push(time);
            }
        }
        Ok(ClauseSql {
            join: Vec::new(),
            where_: parts,
        })
    }

    /// `build_time_query( $column, $compare, $hour, $minute, $second )` (L982) with `this` for
    /// `$this->build_value()`: each set unit on its own for the list operators, one unit on its own, or
    /// `DATE_FORMAT()` compared with the units as a number (`9.3015` for 9:30:15). Hour and second without a
    /// minute cannot be compared, so that is `false` (`None`).
    #[allow(clippy::too_many_arguments)]
    pub fn build_time_query_with(
        &self,
        this: &dyn DateQueryThis,
        state: &mut DateQueryState,
        column: &str,
        compare: &str,
        hour: &PhpValue,
        minute: &PhpValue,
        second: &PhpValue,
    ) -> Result<Option<String>, QueryError> {
        let set = |v: &PhpValue| !matches!(v, PhpValue::Null);
        if !set(hour) && !set(minute) && !set(second) {
            return Ok(None);
        }
        let units = [("HOUR", hour), ("MINUTE", minute), ("SECOND", second)];

        // Complex combined queries aren't supported for multi-value queries (L990).
        if MULTI_VALUE.contains(&compare) {
            let mut parts: Vec<String> = Vec::new();
            for (unit, v) in units {
                if let Some(value) = this.build_value(state, compare, v)? {
                    parts.push(format!(
                        "{unit}( {column} ) {compare} {}",
                        lossy(&to_php_string(&value))
                    ));
                }
            }
            return Ok(Some(parts.join(" AND ")));
        }

        // Cases where just one unit is set (L1012-L1027).
        let only: Vec<_> = units.iter().filter(|(_, v)| set(v)).collect();
        if let [(unit, value)] = only.as_slice()
            && let Some(value) = this.build_value(state, compare, value)?
        {
            let value = lossy(&to_php_string(&value));
            return Ok(Some(format!("{unit}( {column} ) {compare} {value}")));
        }

        // Single units were already handled; hour and second without a minute is not supported (L1030).
        if !set(minute) {
            return Ok(None);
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
        Ok(Some(self.prepare(
            &format!("DATE_FORMAT( {column}, %s ) {compare} %f"),
            &[format, time],
        )))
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
