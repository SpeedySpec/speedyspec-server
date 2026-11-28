//! `WP_Date_Query` (class-wp-date-query.php, WordPress 7.2-RC2) over [`DateQueryState`]: [`DateQueryApi`] and
//! `wp_timezone_string()` ([`wp_timezone_string`]).
//!
//! - `mod.rs`: the operations' entry points, `__construct()`, `sanitize_query()`, `get_compare()`,
//!   `sanitize_relation()`, and the WordPress functions they lean on (`esc_sql()`, `esc_html()`, `get_option()`).
//! - `validate.rs`: `validate_date_values()`, `validate_column()` and the calendar arithmetic PHP's `mktime()`,
//!   `gmdate()` and `checkdate()` do for them.
//! - `sql.rs`: `get_sql()`, the recursive `get_sql_for_query()`, `get_sql_for_clause()`, `build_time_query()` and
//!   `_wp_mysql_week()`.
//! - `values.rs`: `build_value()` and `build_mysql_datetime()`.

mod sql;
mod validate;
mod values;

use std::rc::Rc;

use speedyspec_php_serialize::semantics::{get, is_empty, isset, set, to_php_string};
use speedyspec_php_serialize::{PhpKey, PhpValue, from_hook_value, to_hook_value};
use speedyspec_wp_db_contracts::Wpdb;
use speedyspec_wp_hooks_contracts::{HookApi, HookValue};
use speedyspec_wp_options_contracts::{Options, OptionsError};
use speedyspec_wp_query_contracts::{DateParser, DateQueries, DateQueryState, Notices, QueryError};

use crate::hooks::{apply_filters, hook_error};
use crate::php::{Number, numeric_string, string, string_cast, strtoupper, to_float};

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

/// How deep `sanitize_query()` recurses before it stops: WordPress itself never stops when a clause's `column` or
/// `compare` is an array, because each nested query inherits it from its parent and is sanitized as a query again,
/// until PHP runs out of memory (a fatal error). No real query nests this deep.
const MAX_DEPTH: usize = 256;

/// The error for [`MAX_DEPTH`]: PHP's fatal error, which nothing can catch there.
const RECURSION: &str = "Allowed memory size exhausted: WP_Date_Query::sanitize_query() recursed without end (an array column or compare is inherited by its own nested query)";

/// `__CLASS__`, the function every date query notice names.
const CLASS: &str = "WP_Date_Query";

/// `WP_Date_Query`'s operations (Query Object): a date query is the plain [`DateQueryState`], and this turns it
/// into a `WHERE` fragment. The clause tree is the sanitized `queries` array itself, nested queries as branches
/// and first-order clauses as leaves (Composite), walked recursively by `get_sql()`; each first-order clause is
/// compiled unit by unit (`YEAR()`, `MONTH()`, `WEEK()`, … and the `DATE_FORMAT()` time comparison).
///
/// It calls out through ports only: the hooks contract (`date_query_valid_columns`, `get_date_sql`,
/// `wp_checkdate`, `esc_html`), the wpdb contract (`prepare()` and the `posts`, `comments`, `users` and `blogs`
/// table names), the options contract (`start_of_week`, `timezone_string`, `gmt_offset`, `blog_charset`),
/// [`DateParser`] (`date_create()`, and the clock through `"now"`) and [`Notices`] (`_doing_it_wrong()`).
pub struct DateQueryApi {
    hooks: Rc<dyn HookApi>,
    wpdb: Rc<dyn Wpdb>,
    options: Rc<dyn Options>,
    dates: Rc<dyn DateParser>,
    notices: Rc<dyn Notices>,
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
        notices: Rc<dyn Notices>,
        multisite: bool,
    ) -> Self {
        DateQueryApi {
            hooks,
            wpdb,
            options,
            dates,
            notices,
            multisite,
        }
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
                let text = String::from_utf8_lossy(&to_php_string(scalar)).into_owned();
                let quoted = self
                    .wpdb
                    .prepare(Some(b"%s"), &[HookValue::Str(text)])
                    .unwrap_or_default();
                let inner = quoted
                    .strip_prefix(b"'")
                    .and_then(|q| q.strip_suffix(b"'"))
                    .unwrap_or(&quoted);
                PhpValue::Str(inner.to_vec())
            }
        }
    }

    /// `esc_html( $text )` (formatting.php L4800): `wp_check_invalid_utf8()` (`''` for invalid UTF-8 when
    /// `blog_charset` is UTF-8, L1130), `_wp_specialchars( $text, ENT_QUOTES )` (L948), then the `esc_html` filter.
    ///
    /// A local copy until a formatting port exists; it moves there then. `_wp_specialchars()` normalizes entities
    /// with kses before `htmlspecialchars()`; this keeps any `&name;`, `&#NN;` or `&#xHH;` already in the text and
    /// encodes every other `&`, which is the same for the values a date query reports (numbers and words).
    fn esc_html(&self, value: &PhpValue) -> Result<String, QueryError> {
        let text = string_cast(value)?;
        let mut safe = text.clone();
        if !safe.is_empty() {
            let charset = self.option("blog_charset")?;
            let utf8 = matches!(&charset, PhpValue::Str(c)
                if c.eq_ignore_ascii_case(b"UTF-8") || c.eq_ignore_ascii_case(b"UTF8"));
            if utf8 && std::str::from_utf8(&safe).is_err() {
                safe.clear();
            }
            safe = special_chars(&safe);
        }
        let filtered = self.filter("esc_html", &PhpValue::Str(safe), &[PhpValue::Str(text)])?;
        Ok(lossy(&to_php_string(&filtered)))
    }

    /// `$this->get_compare( $query )` with `$this->compare` as `fallback` (L261).
    fn compare_or(&self, query: &PhpValue, fallback: &str) -> String {
        if let PhpValue::Array(items) = query
            && let Some(PhpValue::Str(compare)) = get(items, "compare")
            && !compare.is_empty()
            && let Some(valid) = COMPARES.iter().find(|c| c.as_bytes() == compare.as_slice())
        {
            return (*valid).to_owned();
        }
        fallback.to_owned()
    }

    /// `is_first_order_clause( $query )` (L246): whether any key is a time key (`array_intersect()` compares the
    /// keys as strings).
    fn is_first_order_clause(state: &DateQueryState, query: &[(PhpKey, PhpValue)]) -> bool {
        query.iter().any(|(k, _)| match k {
            PhpKey::Str(name) => state
                .time_keys
                .iter()
                .any(|t| t.as_bytes() == name.as_slice()),
            PhpKey::Int(i) => state.time_keys.iter().any(|t| *t == i.to_string()),
        })
    }

    /// `sanitize_query( $queries, $parent_query )` (L189), `depth` levels down. Where WordPress recurses without
    /// end (an array `column` or `compare`), this stops at [`MAX_DEPTH`] with [`QueryError::Type`].
    fn sanitize(
        &self,
        state: &DateQueryState,
        queries: &PhpValue,
        parent: Option<&PhpValue>,
        depth: usize,
    ) -> Result<PhpValue, QueryError> {
        if depth > MAX_DEPTH {
            return Err(QueryError::Type(RECURSION.into()));
        }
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
                return Err(QueryError::Type(format!(
                    "Cannot use object of type {class} as array"
                )));
            }
            _ => {
                return Err(QueryError::Type(
                    "Cannot use a scalar value as an array".into(),
                ));
            }
        };

        // Numeric keys should always have array values (L197).
        queries.retain(|(k, v)| {
            let numeric = match k {
                PhpKey::Int(_) => true,
                PhpKey::Str(name) => numeric_string(name).is_some(),
            };
            !numeric || matches!(v, PhpValue::Array(_))
        });

        // Each query has a value for each default key, inherited from the parent when it has one (L204).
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
            set(
                &mut queries,
                key,
                inherited.unwrap_or_else(|| string(default)),
            );
        }

        // Validate the dates passed in the query (L213); its notices are what matters, not its answer.
        if Self::is_first_order_clause(state, &queries) {
            self.validate_date_values(&PhpValue::Array(queries.clone()))?;
        }

        let relation =
            self.sanitize_relation(get(&queries, "relation").unwrap_or(&PhpValue::Null))?;
        set(&mut queries, "relation", string(relation));

        let whole = PhpValue::Array(queries.clone());
        let mut cleaned: Vec<(PhpKey, PhpValue)> = Vec::new();
        let mut next = 0;
        for (key, q) in &queries {
            let time_key = matches!(key, PhpKey::Str(name)
                if state.time_keys.iter().any(|t| t.as_bytes() == name.as_slice()));
            if !matches!(q, PhpValue::Array(_)) || time_key {
                // A first-order value: trusted here, sanitized when the SQL is built (L232).
                cleaned.push((key.clone(), q.clone()));
            } else {
                // Any array without a time key is another query (L236).
                cleaned.push((
                    PhpKey::Int(next),
                    self.sanitize(state, q, Some(&whole), depth + 1)?,
                ));
                next += 1;
            }
        }
        Ok(PhpValue::Array(cleaned))
    }
}

impl DateQueries for DateQueryApi {
    /// `__construct( $date_query, $default_column )` (L148). The column it validates is the property's default,
    /// `post_date`, as WordPress's does (L176), so `state.column` is `wp_posts.post_date` (or what the
    /// `date_query_valid_columns` filter makes of it) for every non-empty query.
    fn construct(
        &self,
        date_query: &PhpValue,
        default_column: &str,
    ) -> Result<DateQueryState, QueryError> {
        let mut state = DateQueryState::default();
        let PhpValue::Array(items) = date_query else {
            return Ok(state);
        };
        if items.is_empty() {
            return Ok(state);
        }
        state.relation = match isset(items, "relation") {
            Some(relation) => self.sanitize_relation(relation)?,
            None => "AND".into(),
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
            _ => self.esc_sql(&string(default_column)),
        };
        set(&mut items, "column", column);

        state.column = self.validate_column(&state.column)?;
        let query = PhpValue::Array(items);
        state.compare = self.compare_or(&query, &state.compare);
        state.queries = self.sanitize(&state, &query, None, 0)?;
        Ok(state)
    }

    fn sanitize_query(
        &self,
        state: &DateQueryState,
        queries: &PhpValue,
        parent_query: Option<&PhpValue>,
    ) -> Result<PhpValue, QueryError> {
        self.sanitize(state, queries, parent_query, 0)
    }

    fn get_compare(&self, state: &DateQueryState, query: &PhpValue) -> String {
        self.compare_or(query, &state.compare)
    }

    fn validate_date_values(&self, date_query: &PhpValue) -> Result<bool, QueryError> {
        self.validate_values(date_query)
    }

    fn validate_column(&self, column: &str) -> Result<String, QueryError> {
        self.validate_column_text(column.as_bytes())
    }

    fn get_sql(&self, state: &DateQueryState, owner: &HookValue) -> Result<String, QueryError> {
        self.sql(state, owner)
    }

    fn build_value(&self, compare: &str, value: &PhpValue) -> Option<String> {
        values::build_value(compare, value)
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
        column: &str,
        compare: &str,
        hour: &PhpValue,
        minute: &PhpValue,
        second: &PhpValue,
    ) -> Option<String> {
        self.time_query(column, compare, hour, minute, second)
    }

    /// `sanitize_relation( $relation )` (L1067): `OR` when `strtoupper()` makes it `OR`, `AND` otherwise.
    fn sanitize_relation(&self, relation: &PhpValue) -> Result<String, QueryError> {
        Ok(if strtoupper(relation)? == b"OR" {
            "OR".into()
        } else {
            "AND".into()
        })
    }
}

/// `wp_timezone_string()` (functions.php L128): the `timezone_string` option when it is set, otherwise
/// `gmt_offset` as `±HH:MM` (`5.5` is `+05:30`, `-3.75` is `-03:45`).
pub fn wp_timezone_string(options: &dyn Options) -> Result<String, QueryError> {
    let timezone = get_option(options, "timezone_string")?;
    if !is_empty(&timezone) {
        return Ok(lossy(&to_php_string(&timezone)));
    }
    let offset = to_float(&get_option(options, "gmt_offset")?);
    let hours = float_to_int(offset);
    let minutes = offset - hours as f64;
    let sign = if offset < 0.0 { '-' } else { '+' };
    Ok(format!(
        "{sign}{:02}:{:02}",
        hours.unsigned_abs(),
        float_to_int((minutes * 60.0).abs())
    ))
}

/// `get_option( $name )` as a PHP value; a hook failure stays a hook failure.
fn get_option(options: &dyn Options, name: &str) -> Result<PhpValue, QueryError> {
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

/// Bytes as text, as the contract's `String`s carry them.
fn lossy(bytes: &[u8]) -> String {
    String::from_utf8_lossy(bytes).into_owned()
}

/// `(int) $float`: truncation toward zero, 0 for NaN and the infinities.
fn float_to_int(f: f64) -> i64 {
    speedyspec_php_serialize::semantics::to_php_int(&PhpValue::Float(f))
}

/// `htmlspecialchars( $text, ENT_QUOTES )` keeping the entities the text already has (`$double_encode` false):
/// `&`, `<`, `>`, `"` and `'` (as `&#039;`).
fn special_chars(text: &[u8]) -> Vec<u8> {
    if !text
        .iter()
        .any(|b| matches!(b, b'&' | b'<' | b'>' | b'"' | b'\''))
    {
        return text.to_vec();
    }
    let mut out = Vec::with_capacity(text.len() + 16);
    for (i, &b) in text.iter().enumerate() {
        match b {
            b'&' if entity_at(&text[i..]) => out.push(b'&'),
            b'&' => out.extend_from_slice(b"&amp;"),
            b'<' => out.extend_from_slice(b"&lt;"),
            b'>' => out.extend_from_slice(b"&gt;"),
            b'"' => out.extend_from_slice(b"&quot;"),
            b'\'' => out.extend_from_slice(b"&#039;"),
            other => out.push(other),
        }
    }
    out
}

/// Whether `text` starts with an entity: `&name;`, `&#NN;` or `&#xHH;`.
fn entity_at(text: &[u8]) -> bool {
    let rest = &text[1..];
    let (body, digit): (&[u8], fn(&u8) -> bool) = match rest {
        [b'#', b'x' | b'X', tail @ ..] => (tail, u8::is_ascii_hexdigit),
        [b'#', tail @ ..] => (tail, u8::is_ascii_digit),
        [first, ..] if first.is_ascii_alphabetic() => (rest, u8::is_ascii_alphanumeric),
        _ => return false,
    };
    let len = body.iter().take_while(|b| digit(b)).count();
    len > 0 && body.get(len) == Some(&b';')
}

/// A number as PHP's `>=`/`<=` read a check's bound.
fn bound(value: i64) -> Number {
    Number::Int(value)
}
