//! `WP_Date_Query` (class-wp-date-query.php, WordPress 7.2-RC2) over [`DateQueryState`]: [`DateQueryApi`] and
//! `wp_timezone_string()` ([`wp_timezone_string`]).
//!
//! - `mod.rs`: the operations' entry points, `__construct()`, `sanitize_query()`, `get_compare()`,
//!   `sanitize_relation()`, and the WordPress functions they lean on (`esc_sql()`, `get_option()`).
//! - `validate.rs`: `validate_date_values()`, `validate_column()` and the calendar arithmetic PHP's `mktime()`,
//!   `gmdate()` and `checkdate()` do for them.
//! - `sql.rs`: `get_sql()`, the recursive `get_sql_for_query()`, `get_sql_for_clause()`, `build_time_query()` and
//!   `_wp_mysql_week()`.
//! - `values.rs`: `build_value()` and `build_mysql_datetime()`.

mod sql;
mod this;
mod validate;
mod values;

pub use this::{DateQueryThis, NativeDate};

use std::rc::Rc;

use speedyspec_php_serialize::semantics::{get, is_empty, isset, set, to_php_string};
use speedyspec_php_serialize::{PhpKey, PhpValue, from_hook_value, to_hook_value};
use speedyspec_wp_db_contracts::Wpdb;
use speedyspec_wp_hooks_contracts::{HookApi, HookValue};
use speedyspec_wp_options_contracts::{Options, OptionsError};
use speedyspec_wp_query_contracts::{
    DateParser, DateQueries, DateQueryState, Escaper, Notices, ObjectStrings, ObjectValues,
    QueryError,
};

use crate::hooks::{apply_filters, hook_error};
use crate::php::{identical, numeric_string, string, strtoupper, to_float};

/// The comparison operators `get_compare()` accepts (L263).
const COMPARES: [&str; 10] = [
    "=",
    "!=",
    ">",
    ">=",
    "<",
    "<=",
    "IN",
    "NOT IN",
    "BETWEEN",
    "NOT BETWEEN",
];

/// The default keys whose array value `sanitize_query()` recurses into as a nested query (`relation` is a string
/// by then, L229).
const INHERITED_QUERY_KEYS: [&str; 2] = ["column", "compare"];

/// `__CLASS__`, the function every date query notice names.
const CLASS: &str = "WP_Date_Query";

/// `WP_Date_Query`'s operations (Query Object): a date query is the plain [`DateQueryState`], and this turns it
/// into a `WHERE` fragment by a recursive walk over the sanitized `queries` array (nested queries and first-order
/// clauses); each first-order clause is compiled unit by unit (`YEAR()`, `MONTH()`, `WEEK()`, … and the
/// `DATE_FORMAT()` time comparison).
///
/// It calls out through ports only (Ports and Adapters): the hooks contract (`date_query_valid_columns`,
/// `get_date_sql`, `wp_checkdate`), the wpdb contract (`prepare()` and the `posts`, `comments`, `users` and
/// `blogs` table names), the options contract (`start_of_week`, `timezone_string`, `gmt_offset`), [`DateParser`]
/// (`date_create()`, and the clock through `"now"`), [`Escaper`] (`esc_html()`) and [`Notices`]
/// (`_doing_it_wrong()`).
pub struct DateQueryApi {
    hooks: Rc<dyn HookApi>,
    wpdb: Rc<dyn Wpdb>,
    options: Rc<dyn Options>,
    dates: Rc<dyn DateParser>,
    escaper: Rc<dyn Escaper>,
    notices: Rc<dyn Notices>,
    strings: Rc<dyn ObjectStrings>,
    objects: Rc<dyn ObjectValues>,
    multisite: bool,
}

impl DateQueryApi {
    /// The operations over their ports; `multisite` is `is_multisite()`, which makes `wp_blogs`' `registered`
    /// and `last_updated` valid columns (L489, L533).
    pub fn new(
        hooks: Rc<dyn HookApi>,
        wpdb: Rc<dyn Wpdb>,
        options: Rc<dyn Options>,
        dates: Rc<dyn DateParser>,
        escaper: Rc<dyn Escaper>,
        notices: Rc<dyn Notices>,
        multisite: bool,
    ) -> Self {
        DateQueryApi {
            hooks,
            wpdb,
            options,
            dates,
            escaper,
            notices,
            strings: Rc::new(crate::walk::NoObjectStrings),
            objects: Rc::new(crate::parse::neutral::PlainObjects),
            multisite,
        }
    }

    /// The same operations with `strings` converting an object WordPress would interpolate into the SQL (by
    /// default none can be: [`NoObjectStrings`](crate::NoObjectStrings)).
    pub fn with_strings(mut self, strings: Rc<dyn ObjectStrings>) -> Self {
        self.strings = strings;
        self
    }

    /// The same operations with `objects` casting a live object to an array as PHP does (`(array) $value` in
    /// `build_value()` and `validate_date_values()`; by default a live object casts to `array()`:
    /// [`PlainObjects`](crate::PlainObjects)).
    pub fn with_objects(mut self, objects: Rc<dyn ObjectValues>) -> Self {
        self.objects = objects;
        self
    }

    /// `"$value"`, as WordPress's interpolation makes it (an object's `__toString()`, or PHP's `Error`).
    pub(crate) fn text(&self, value: &PhpValue) -> Result<Vec<u8>, QueryError> {
        crate::walk::interpolate(&*self.strings, value)
    }

    /// `apply_filters( $hook, $value, ...$args )` over PHP values.
    fn filter(
        &self,
        hook: &str,
        value: &PhpValue,
        args: &[PhpValue],
    ) -> Result<PhpValue, QueryError> {
        let filtered = apply_filters(
            &*self.hooks,
            hook,
            to_hook_value(value),
            args.iter().map(to_hook_value).collect(),
        )?;
        Ok(php(&filtered))
    }

    /// `get_option( $name )`.
    fn option(&self, name: &str) -> Result<PhpValue, QueryError> {
        get_option(&*self.options, name)
    }

    /// `esc_sql( $data )` (formatting.php L4573, `wpdb::_escape()` L1329): arrays escaped value by value,
    /// non-scalars `''` (`_real_escape()` L1289), and every scalar as `wpdb::prepare( '%s', $data )` writes it
    /// without its quotes, which is the same `mysqli_real_escape_string()` and placeholder escape: the wpdb contract
    /// has no `_escape()` of its own.
    fn esc_sql(&self, data: &PhpValue) -> PhpValue {
        match data {
            PhpValue::Array(items) => PhpValue::Array(
                items
                    .iter()
                    .map(|(k, v)| (k.clone(), self.esc_sql(v)))
                    .collect(),
            ),
            PhpValue::Null
            | PhpValue::Object { .. }
            | PhpValue::Custom { .. }
            | PhpValue::Enum { .. }
            | PhpValue::Ref(_)
            | PhpValue::ObjectRef(_) => string(""),
            scalar => {
                // The bytes as they are: a value that is not UTF-8 travels as bytes, unchanged.
                let text = to_hook_value(&PhpValue::Str(to_php_string(scalar)));
                let quoted = self.wpdb.prepare(Some(b"%s"), &[text]).unwrap_or_default();
                let inner = quoted
                    .strip_prefix(b"'")
                    .and_then(|q| q.strip_suffix(b"'"))
                    .unwrap_or(&quoted);
                PhpValue::Str(inner.to_vec())
            }
        }
    }

    /// The `$this` that runs every step here, in Rust, with `owner` as `$this` for the filters.
    pub fn native(&self, owner: HookValue) -> NativeDate<'_> {
        NativeDate::new(self, owner)
    }

    /// `get_compare( $query )` (L261) with `$this->compare` as `fallback`, which is answered as it is.
    pub fn compare_or(&self, query: &PhpValue, fallback: &PhpValue) -> PhpValue {
        if let PhpValue::Array(items) = query
            && let Some(PhpValue::Str(compare)) = get(items, "compare")
            && !compare.is_empty()
            && let Some(valid) = COMPARES.iter().find(|c| c.as_bytes() == compare.as_slice())
        {
            return string(valid);
        }
        fallback.clone()
    }

    /// `$this->time_keys` as `array_intersect()` and `in_array()` read it; anything but an array is their
    /// `TypeError`.
    fn time_keys<'s>(
        state: &'s DateQueryState,
        function: &str,
        position: u8,
        parameter: &str,
    ) -> Result<&'s [(PhpKey, PhpValue)], QueryError> {
        match &state.time_keys {
            PhpValue::Array(items) => Ok(items),
            other => Err(crate::php::type_error(
                function, position, parameter, "array", other,
            )),
        }
    }

    /// `is_first_order_clause( $query )` (L246) of any value: whether any key is a time key (`array_intersect()`
    /// compares them as strings); `array_keys()`'s `TypeError` for a query that is not an array, and
    /// `array_intersect()`'s for `time_keys` that are not.
    pub fn is_first_order_clause_value(
        state: &DateQueryState,
        query: &PhpValue,
    ) -> Result<bool, QueryError> {
        // `array_intersect( $this->time_keys, array_keys( $query ) )`: PHP evaluates array_keys() first.
        let PhpValue::Array(items) = query else {
            return Err(crate::php::type_error(
                "array_keys",
                1,
                "array",
                "array",
                query,
            ));
        };
        let time_keys = Self::time_keys(state, "array_intersect", 1, "array")?;
        Ok(items.iter().any(|(k, _)| {
            let key = match k {
                PhpKey::Str(name) => name.clone(),
                PhpKey::Int(i) => i.to_string().into_bytes(),
            };
            time_keys.iter().any(|(_, t)| to_php_string(t) == key)
        }))
    }

    /// `sanitize_query( $queries, $parent_query )` (L189), with `this` for its `$this->` calls.
    ///
    /// WordPress never returns for one shape: a nested query (an array `column` or `compare`, L236) that lacks
    /// that key inherits it from its parent (L208), and the inherited value is that same array, so the nested
    /// query is sanitized again with the same input, without end, until PHP's memory runs out. That inherited
    /// key is [`QueryError::Recursion`] here, raised where WordPress would descend into it; every other query,
    /// however deep, is sanitized as WordPress sanitizes it.
    pub fn sanitize_query_with(
        &self,
        this: &dyn DateQueryThis,
        state: &mut DateQueryState,
        queries: &PhpValue,
        parent: Option<&PhpValue>,
    ) -> Result<PhpValue, QueryError> {
        let source = queries;
        let error = |message: &str| QueryError::Thrown {
            class: "Error".into(),
            message: message.into(),
        };
        let mut queries = match queries {
            PhpValue::Array(items) => items.clone(),
            // `$queries[ $dkey ] = …` on null or false makes an array (false only with a deprecation).
            PhpValue::Null | PhpValue::Bool(false) => Vec::new(),
            PhpValue::Str(_) => {
                return Err(QueryError::Type(
                    "Cannot access offset of type string on string".into(),
                ));
            }
            PhpValue::Object { class, .. } | PhpValue::Custom { class, .. } => {
                return Err(error(&format!(
                    "Cannot use object of type {class} as array"
                )));
            }
            _ => return Err(error("Cannot use a scalar value as an array")),
        };

        // Numeric keys should always have array values (L197).
        queries.retain(|(k, v)| {
            let numeric = match k {
                PhpKey::Int(_) => true,
                PhpKey::Str(name) => numeric_string(name).is_some(),
            };
            !numeric || matches!(v, PhpValue::Array(_))
        });

        // Each query has a value for each default key, inherited from the parent when it has one (L204). An
        // inherited array that is this query itself is the endless case.
        let mut runaway: Vec<&str> = Vec::new();
        for (key, default) in [
            ("column", "post_date"),
            ("compare", "="),
            ("relation", "AND"),
        ] {
            if isset(&queries, key).is_some() {
                continue;
            }
            let inherited = match parent {
                Some(PhpValue::Array(p)) => isset(p, key).cloned(),
                _ => None,
            };
            if let Some(value @ PhpValue::Array(_)) = &inherited
                && INHERITED_QUERY_KEYS.contains(&key)
                && identical(value, source)
            {
                runaway.push(key);
            }
            set(
                &mut queries,
                key,
                inherited.unwrap_or_else(|| string(default)),
            );
        }

        // Validate the dates passed in the query (L213); its notices are what matters, not its answer.
        let whole = PhpValue::Array(queries.clone());
        if this.is_first_order_clause(state, &whole)? {
            this.validate_date_values(state, &whole)?;
        }

        let raw = get(&queries, "relation").cloned().unwrap_or(PhpValue::Null);
        let relation = this.sanitize_relation(state, &raw)?;
        set(&mut queries, "relation", relation);

        let whole = PhpValue::Array(queries.clone());
        let mut cleaned: Vec<(PhpKey, PhpValue)> = Vec::new();
        let mut next = 0;
        for (key, q) in &queries {
            // `in_array( $key, $this->time_keys, true )`: identical, so a string key only matches a string.
            let key_value = match key {
                PhpKey::Str(name) => PhpValue::Str(name.clone()),
                PhpKey::Int(i) => PhpValue::Int(*i),
            };
            // `! is_array( $q ) || in_array( $key, $this->time_keys, true )`: the in_array() only for an array.
            let first_order = !matches!(q, PhpValue::Array(_))
                || Self::time_keys(state, "in_array", 2, "haystack")?
                    .iter()
                    .any(|(_, t)| identical(t, &key_value));
            if first_order {
                // A first-order value: trusted here, sanitized when the SQL is built (L232).
                cleaned.push((key.clone(), q.clone()));
            } else {
                // Any array without a time key is another query (L236).
                if let PhpKey::Str(name) = key
                    && runaway.iter().any(|k| k.as_bytes() == name.as_slice())
                {
                    return Err(QueryError::Recursion(format!(
                        "WP_Date_Query::sanitize_query(): the nested query `{}` inherits itself as its own `{0}`",
                        String::from_utf8_lossy(name)
                    )));
                }
                cleaned.push((
                    PhpKey::Int(next),
                    this.sanitize_query(state, q, Some(&whole))?,
                ));
                next += 1;
            }
        }
        Ok(PhpValue::Array(cleaned))
    }

    /// `__construct( $date_query, $default_column )` (L148) on `state`, with `this` for its `$this->` calls. The
    /// column it validates is the property (`post_date` by default), as WordPress's does (L170), so `state.column`
    /// is `wp_posts.post_date` (or what the `date_query_valid_columns` filter makes of it) for every non-empty
    /// query. An empty or non-array query leaves `state` as it is.
    pub fn construct_with(
        &self,
        this: &dyn DateQueryThis,
        state: &mut DateQueryState,
        date_query: &PhpValue,
        default_column: &PhpValue,
    ) -> Result<(), QueryError> {
        let PhpValue::Array(items) = date_query else {
            return Ok(());
        };
        if items.is_empty() {
            return Ok(());
        }
        let relation = isset(items, "relation").cloned();
        state.relation = match relation {
            Some(relation) => this.sanitize_relation(state, &relation)?,
            None => string("AND"),
        };

        // Support for passing time-based keys in the top level of the $date_query array (L160).
        let has_first = items
            .iter()
            .any(|(k, v)| *k == PhpKey::Int(0) && !matches!(v, PhpValue::Null));
        let mut items = if has_first {
            items.clone()
        } else {
            vec![(PhpKey::Int(0), date_query.clone())]
        };

        let column = match get(&items, "column") {
            Some(column) if !is_empty(column) => self.esc_sql(column),
            _ => self.esc_sql(default_column),
        };
        set(&mut items, "column", column);

        let column = state.column.clone();
        state.column = this.validate_column(state, &column)?;
        let query = PhpValue::Array(items);
        state.compare = this.get_compare(state, &query)?;
        state.queries = this.sanitize_query(state, &query, None)?;
        Ok(())
    }

    /// `new DateTimeZone( wp_timezone_string() )` (functions.php L157)'s argument, as the constructor reads it in a
    /// file without `strict_types`: a string's bytes as they are, a scalar as `(string)`, a `Stringable` object its
    /// `__toString()`, and anything else its `TypeError`.
    pub(super) fn timezone(&self) -> Result<Vec<u8>, QueryError> {
        let zone = wp_timezone_string(&*self.options)?;
        let error =
            || crate::php::type_error("DateTimeZone::__construct", 1, "timezone", "string", &zone);
        match &zone {
            PhpValue::Array(_) | PhpValue::Enum { .. } => Err(error()),
            PhpValue::Object { .. } | PhpValue::Custom { .. } => {
                self.strings.to_string(&zone)?.ok_or_else(error)
            }
            other => Ok(to_php_string(other)),
        }
    }

    /// `build_value( $compare, $value )` (L823) with `compare` as PHP holds it: `switch` compares it loosely.
    pub fn build_value_of(
        &self,
        compare: &PhpValue,
        value: &PhpValue,
    ) -> Result<Option<PhpValue>, QueryError> {
        let branch = values::Branch::of_value(&*self.strings, compare)?;
        values::build_value(&*self.objects, branch, value)
    }

    /// `sanitize_relation( $relation )` (L1067): `OR` when `strtoupper()` makes it `OR`, `AND` otherwise.
    pub fn sanitize_relation_value(&self, relation: &PhpValue) -> Result<String, QueryError> {
        Ok(if strtoupper(&*self.strings, relation)? == b"OR" {
            "OR".into()
        } else {
            "AND".into()
        })
    }
}

impl DateQueries for DateQueryApi {
    /// `__construct( $date_query, $default_column )` (L148). The column it validates is the property's default,
    /// `post_date`, as WordPress's does (L176), so `state.column` is `wp_posts.post_date` (or what the
    /// `date_query_valid_columns` filter makes of it) for every non-empty query.
    fn construct(
        &self,
        date_query: &PhpValue,
        default_column: &[u8],
    ) -> Result<DateQueryState, QueryError> {
        let mut state = DateQueryState::default();
        self.construct_with(
            &self.native(HookValue::Null),
            &mut state,
            date_query,
            &string(default_column),
        )?;
        Ok(state)
    }

    fn sanitize_query(
        &self,
        state: &DateQueryState,
        queries: &PhpValue,
        parent_query: Option<&PhpValue>,
    ) -> Result<PhpValue, QueryError> {
        let mut state = state.clone();
        self.sanitize_query_with(
            &self.native(HookValue::Null),
            &mut state,
            queries,
            parent_query,
        )
    }

    fn get_compare(&self, state: &DateQueryState, query: &PhpValue) -> Result<Vec<u8>, QueryError> {
        self.text(&self.compare_or(query, &state.compare))
    }

    fn validate_date_values(&self, date_query: &PhpValue) -> Result<bool, QueryError> {
        let mut state = DateQueryState::default();
        self.validate_date_values_with(&self.native(HookValue::Null), &mut state, date_query)
    }

    fn validate_column(&self, column: &[u8]) -> Result<String, QueryError> {
        self.validate_column_text(column)
    }

    fn get_sql(&self, state: &DateQueryState, owner: &HookValue) -> Result<PhpValue, QueryError> {
        let mut state = state.clone();
        self.get_sql_with(&self.native(owner.clone()), &mut state)
    }

    fn build_value(&self, compare: &[u8], value: &PhpValue) -> Option<PhpValue> {
        // Infallible in the contract: a cast PHP failed answers `false` (the binding's guarded rules drain what it
        // kept, and its PHP class goes through the fallible `build_value_of()`).
        values::build_value(&*self.objects, values::Branch::of(compare), value).unwrap_or(None)
    }

    fn build_mysql_datetime(
        &self,
        datetime: &PhpValue,
        default_to_max: bool,
    ) -> Result<Option<String>, QueryError> {
        self.mysql_datetime(datetime, default_to_max).map(Some)
    }

    fn build_time_query(
        &self,
        column: &[u8],
        compare: &[u8],
        hour: &PhpValue,
        minute: &PhpValue,
        second: &PhpValue,
    ) -> Result<Option<Vec<u8>>, QueryError> {
        let mut state = DateQueryState::default();
        let time = self.build_time_query_with(
            &self.native(HookValue::Null),
            &mut state,
            &string(column),
            &string(compare),
            hour,
            minute,
            second,
        )?;
        Ok(match time {
            PhpValue::Str(text) => Some(text),
            _ => None,
        })
    }

    /// `sanitize_relation( $relation )` (L1067): `OR` when `strtoupper()` makes it `OR`, `AND` otherwise.
    fn sanitize_relation(&self, relation: &PhpValue) -> Result<String, QueryError> {
        self.sanitize_relation_value(relation)
    }
}

/// `wp_timezone_string()` (functions.php L128): the `timezone_string` option as it is when it is set (any value
/// `empty()` does not reject, bytes and all), otherwise `gmt_offset` as `±HH:MM` (`5.5` is `+05:30`, `-3.75` is
/// `-03:45`).
pub fn wp_timezone_string(options: &dyn Options) -> Result<PhpValue, QueryError> {
    let timezone = get_option(options, "timezone_string")?;
    if !is_empty(&timezone) {
        return Ok(timezone);
    }
    let offset = to_float(&get_option(options, "gmt_offset")?);
    let hours = float_to_int(offset);
    let minutes = offset - hours as f64;
    let sign = if offset < 0.0 { '-' } else { '+' };
    Ok(string(format!(
        "{sign}{:02}:{:02}",
        hours.unsigned_abs(),
        float_to_int((minutes * 60.0).abs())
    )))
}

/// `get_option( $name )` as a PHP value; a hook failure stays a hook failure.
pub(crate) fn get_option(options: &dyn Options, name: &str) -> Result<PhpValue, QueryError> {
    let value = options.get_option(name, None).map_err(|e| match e {
        OptionsError::Hook(e) => hook_error(e),
        other => QueryError::Options(other.to_string()),
    })?;
    Ok(php(&value))
}

/// A hook value as a PHP value (a foreign opaque value reads as null).
fn php(value: &HookValue) -> PhpValue {
    from_hook_value(value).unwrap_or(PhpValue::Null)
}

/// `(int) $float`: truncation toward zero, 0 for NaN and the infinities.
fn float_to_int(f: f64) -> i64 {
    speedyspec_php_serialize::semantics::to_php_int(&PhpValue::Float(f))
}
