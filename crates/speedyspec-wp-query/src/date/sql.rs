//! `get_sql()` (L563) and what it builds from: `get_sql_for_query()` (L622), `get_sql_for_clause()` (L724),
//! `build_time_query()` (L982) and `_wp_mysql_week()` (functions.php L7320).

use speedyspec_php_serialize::semantics::{get, is_empty, isset, to_php_int};
use speedyspec_php_serialize::{PhpKey, PhpValue, from_hook_value, to_hook_value};
use speedyspec_wp_hooks_contracts::{Count, HookName, HookValue};
use speedyspec_wp_query_contracts::{DateQueryState, QueryError};

use super::DateQueryApi;
use super::DateQueryThis;
use crate::php::{identical, string, truthy as php_truthy, two_digits};
use crate::walk::concat;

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

impl DateQueryApi {
    /// `get_sql()` (L563) with `this` for `$this->get_sql_clauses()`: the answer's `where` (normally the `WHERE`
    /// fragment with its leading ` AND `), through the `get_date_sql` filter with `this.owner()` as `$this` (L576),
    /// whose answer is returned exactly as the filter answered it.
    pub fn get_sql_with(
        &self,
        this: &dyn DateQueryThis,
        state: &mut DateQueryState,
    ) -> Result<PhpValue, QueryError> {
        let sql = this.get_sql_clauses(state)?;
        let where_ = crate::walk::offset(&sql, &crate::php::key("where"))?;
        let hook = HookName::from("get_date_sql");
        if self
            .hooks
            .skip_if_empty(&hook, Count::Filters)
            .map_err(crate::hooks::hook_error)?
        {
            return Ok(where_);
        }
        let owner = this.owner();
        let mut value = Some(to_hook_value(&where_));
        let filtered = this.expose(state, &mut || {
            self.hooks
                .apply_filters(
                    &hook,
                    value.take().unwrap_or(HookValue::Null),
                    vec![owner.clone()],
                )
                .map_err(crate::hooks::hook_error)
        })?;
        from_hook_value(&filtered).map_err(|_| {
            QueryError::Hook("the get_date_sql filter answered a value that is not PHP's".into())
        })
    }

    /// `get_sql_clauses()` (L594) with `this` for `$this->get_sql_for_query()`: ` AND ` before a non-empty
    /// `where`; the answer is `array( 'join' => …, 'where' => … )`, or what an override answered.
    pub fn get_sql_clauses_with(
        &self,
        this: &dyn DateQueryThis,
        state: &mut DateQueryState,
    ) -> Result<PhpValue, QueryError> {
        let queries = state.queries.clone();
        let sql = this.get_sql_for_query(state, &queries, 0)?;
        crate::walk::and_where(&*self.strings, sql)
    }

    /// `get_sql_for_query( $query, $depth )` (L622) with `this` for its `$this->` calls, recursing once per nesting
    /// level of the (finite) query: each first-order clause compiled, each nested query recursed one level deeper,
    /// the empty ones dropped, and the rest joined by the level's relation with WordPress's line breaks and
    /// two-space indentation. The steps' answers are used as WordPress uses them, PHP's errors included.
    pub fn get_sql_for_query_with(
        &self,
        this: &dyn DateQueryThis,
        state: &mut DateQueryState,
        query: &PhpValue,
        depth: usize,
    ) -> Result<PhpValue, QueryError> {
        let mut chunks = crate::walk::Chunks::default();
        let mut relation: Option<&PhpValue> = None;
        if let PhpValue::Array(items) = query {
            for (key, clause) in items {
                if *key == PhpKey::Str(b"relation".to_vec()) {
                    relation = get(items, "relation");
                } else if matches!(clause, PhpValue::Array(_)) {
                    if this.is_first_order_clause(state, clause)? {
                        let answer = this.get_sql_for_clause(state, clause, query)?;
                        chunks.clause(&*self.strings, &answer)?;
                    } else {
                        let answer = this.get_sql_for_query(state, clause, depth + 1)?;
                        chunks.subquery(&answer)?;
                    }
                }
            }
        }
        // `if ( empty( $relation ) ) $relation = 'AND';`; it is interpolated only if there is a condition to join.
        let relation = match relation {
            Some(r) if !is_empty(r) => r.clone(),
            _ => string("AND"),
        };
        chunks.finish(&*self.strings, &relation, depth)
    }

    /// `get_sql_for_subquery( $query )` (L704): `$this->get_sql_for_clause( $query, array() )`.
    pub fn get_sql_for_subquery_with(
        &self,
        this: &dyn DateQueryThis,
        state: &mut DateQueryState,
        query: &PhpValue,
    ) -> Result<PhpValue, QueryError> {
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
    ) -> Result<PhpValue, QueryError> {
        let empty = Vec::new();
        let fields: &[(PhpKey, PhpValue)] = match query {
            PhpValue::Array(items) => items,
            _ => &empty,
        };
        let column = match get(fields, "column") {
            Some(column) if !is_empty(column) => self.esc_sql(column),
            _ => state.column.clone(),
        };
        // Both are kept as the steps answer them, and interpolated where WordPress interpolates them.
        let column = this.validate_column(state, &column)?;
        let compare = this.get_compare(state, query)?;
        let inclusive = get(fields, "inclusive").is_some_and(|v| !is_empty(v));
        let (lt, gt) = if inclusive { ("<=", ">=") } else { ("<", ">") };

        let mut parts: Vec<PhpValue> = Vec::new();
        // Range queries (L748-L753): the query string first, then the datetime, which goes to prepare() as the step
        // answered it.
        for (key, operator, default_to_max) in
            [("after", gt, !inclusive), ("before", lt, inclusive)]
        {
            if let Some(date) = get(fields, key).filter(|v| !is_empty(v)) {
                let query = concat(&[&self.text(&column)?, b" ", operator.as_bytes(), b" %s"]);
                let datetime = this.build_mysql_datetime(state, date, default_to_max)?;
                parts.push(PhpValue::Str(
                    self.prepare_values(&query, &[to_hook_value(&datetime)]),
                ));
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
                let tail = |api: &Self| -> Result<Vec<u8>, QueryError> {
                    Ok(concat(&[
                        b" ",
                        &api.text(&compare)?,
                        b" ",
                        &api.text(&value)?,
                    ]))
                };
                parts.push(PhpValue::Str(match unit {
                    Unit::Week => concat(&[&self.mysql_week(&column)?, &tail(self)?]),
                    Unit::IsoWeekday => {
                        let column = self.text(&column)?;
                        concat(&[b"WEEKDAY( ", &column, b" ) + 1", &tail(self)?])
                    }
                    Unit::Function(f) => {
                        let column = self.text(&column)?;
                        concat(&[f.as_bytes(), b"( ", &column, b" )", &tail(self)?])
                    }
                }));
                break;
            }
        }

        // Time queries (L788-L799); a missing unit is null, and the answer is kept as the step gave it.
        if ["hour", "minute", "second"]
            .iter()
            .any(|k| isset(fields, k).is_some())
        {
            let unit = |k: &str| get(fields, k).cloned().unwrap_or(PhpValue::Null);
            let (hour, minute, second) = (unit("hour"), unit("minute"), unit("second"));
            let time = this.build_time_query(state, &column, &compare, &hour, &minute, &second)?;
            if php_truthy(&time) {
                parts.push(time);
            }
        }
        Ok(PhpValue::Array(vec![
            (crate::php::key("where"), crate::php::list(parts)),
            (crate::php::key("join"), PhpValue::Array(Vec::new())),
        ]))
    }

    /// `build_time_query( $column, $compare, $hour, $minute, $second )` (L982) with `this` for
    /// `$this->build_value()`: each set unit on its own for the list operators, one unit on its own, or
    /// `DATE_FORMAT()` compared with the units as a number (`9.3015` for 9:30:15). Hour and second without a
    /// minute cannot be compared, so that is `false`. `column` and `compare` are the arguments as given,
    /// interpolated where WordPress interpolates them.
    #[allow(clippy::too_many_arguments)]
    pub fn build_time_query_with(
        &self,
        this: &dyn DateQueryThis,
        state: &mut DateQueryState,
        column: &PhpValue,
        compare: &PhpValue,
        hour: &PhpValue,
        minute: &PhpValue,
        second: &PhpValue,
    ) -> Result<PhpValue, QueryError> {
        let set = |v: &PhpValue| !matches!(v, PhpValue::Null);
        if !set(hour) && !set(minute) && !set(second) {
            return Ok(PhpValue::Bool(false));
        }
        let units = [("HOUR", hour), ("MINUTE", minute), ("SECOND", second)];
        let part = |unit: &str, value: &PhpValue| -> Result<Vec<u8>, QueryError> {
            Ok(concat(&[
                unit.as_bytes(),
                b"( ",
                &self.text(column)?,
                b" ) ",
                &self.text(compare)?,
                b" ",
                &self.text(value)?,
            ]))
        };

        // Complex combined queries aren't supported for multi-value queries (L990): `in_array( …, true )`.
        if MULTI_VALUE.iter().any(|m| identical(compare, &string(m))) {
            let mut parts: Vec<Vec<u8>> = Vec::new();
            for (unit, v) in units {
                if let Some(value) = this.build_value(state, compare, v)? {
                    parts.push(part(unit, &value)?);
                }
            }
            return Ok(PhpValue::Str(parts.join(b" AND ".as_slice())));
        }

        // Cases where just one unit is set (L1012-L1027).
        let only: Vec<_> = units.iter().filter(|(_, v)| set(v)).collect();
        if let [(unit, value)] = only.as_slice()
            && let Some(value) = this.build_value(state, compare, value)?
        {
            return Ok(PhpValue::Str(part(unit, &value)?));
        }

        // Single units were already handled; hour and second without a minute is not supported (L1030).
        if !set(minute) {
            return Ok(PhpValue::Bool(false));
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
        let query = concat(&[
            b"DATE_FORMAT( ",
            &self.text(column)?,
            b", %s ) ",
            &self.text(compare)?,
            b" %f",
        ]);
        Ok(PhpValue::Str(self.prepare(&query, &[format, time])))
    }

    /// `_wp_mysql_week( $column )` (functions.php L7320): MySQL's `WEEK()` in the mode the `start_of_week` option
    /// asks for (Monday is mode 1; Tuesday to Saturday shift the date back first), the column interpolated after
    /// the option is read.
    fn mysql_week(&self, column: &PhpValue) -> Result<Vec<u8>, QueryError> {
        let start_of_week = to_php_int(&self.option("start_of_week")?);
        let column = self.text(column)?;
        Ok(match start_of_week {
            1 => concat(&[b"WEEK( ", &column, b", 1 )"]),
            n @ 2..=6 => concat(&[
                b"WEEK( DATE_SUB( ",
                &column,
                format!(", INTERVAL {n} DAY ), 0 )").as_bytes(),
            ]),
            _ => concat(&[b"WEEK( ", &column, b", 0 )"]),
        })
    }

    /// `$wpdb->prepare( $query, ...$args )` with string arguments; a query `prepare()` refuses is `''`, as its
    /// null is in a `WHERE` part.
    fn prepare(&self, query: &[u8], args: &[String]) -> Vec<u8> {
        let args: Vec<HookValue> = args.iter().map(|a| to_hook_value(&string(a))).collect();
        self.prepare_values(query, &args)
    }

    /// `$wpdb->prepare( $query, ...$args )` with the arguments as PHP holds them, as bytes.
    fn prepare_values(&self, query: &[u8], args: &[HookValue]) -> Vec<u8> {
        self.wpdb.prepare(Some(query), args).unwrap_or_default()
    }
}
