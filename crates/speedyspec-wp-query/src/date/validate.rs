//! `validate_date_values()` (L283) and `validate_column()` (L479), with the calendar arithmetic of PHP's
//! `mktime()`, `gmdate( 'z' | 'W' | 't' )` and `checkdate()` they rely on.

use speedyspec_php_serialize::PhpValue;
use speedyspec_php_serialize::semantics::{get, to_array, to_php_int, to_php_string};
use speedyspec_wp_query_contracts::{DateQueryState, QueryError};

use super::{CLASS, DateQueryApi, DateQueryThis};
use crate::php::{
    identical, is_numeric, list, nullable_int_arg, number, string, truthy, type_error,
};
use crate::walk::concat;

/// The columns WordPress knows (L482-L490), by table, in its order.
const KNOWN_COLUMNS: [(&str, &[&str]); 3] = [
    (
        "posts",
        &[
            "post_date",
            "post_date_gmt",
            "post_modified",
            "post_modified_gmt",
        ],
    ),
    ("comments", &["comment_date", "comment_date_gmt"]),
    ("users", &["user_registered"]),
];

/// `wp_blogs`' columns, valid only on multisite (L492, L533).
const BLOG_COLUMNS: [&str; 2] = ["registered", "last_updated"];

/// The seconds `mktime()` can return: beyond them it returns `false`, which `gmdate()` reads as the epoch.
const MAX_YEAR: i64 = 292_277_026_596;

impl DateQueryApi {
    /// `validate_date_values( $date_query )` (L283), with `this` for its `$this->validate_date_values()` calls on
    /// `before` and `after`: every out-of-range value reported through `_doing_it_wrong()`, then, when all are in
    /// range, the day, month and year checked together (`wp_checkdate()`, with its filter).
    pub fn validate_date_values_with(
        &self,
        this: &dyn DateQueryThis,
        state: &mut DateQueryState,
        date_query: &PhpValue,
    ) -> Result<bool, QueryError> {
        if speedyspec_php_serialize::semantics::is_empty(date_query) {
            return Ok(false);
        }
        let PhpValue::Array(query) = date_query else {
            return Err(type_error(
                "array_key_exists",
                2,
                "array",
                "array",
                date_query,
            ));
        };

        // Validate the before and after values when they are arrays; the last one decides (L296-L302).
        let mut valid = true;
        for key in ["before", "after"] {
            if let Some(nested @ PhpValue::Array(_)) = get(query, key) {
                valid = this.validate_date_values(state, nested)?;
            }
        }

        // Days per year: the given year's, or 366 (L311-L322). `$_year` is the year, or an array's first value.
        let year = get(query, "year").map(|year| match year {
            PhpValue::Array(items) => items
                .first()
                .map_or(PhpValue::Bool(false), |(_, v)| v.clone()),
            other => other.clone(),
        });
        let max_days_of_year = match &year {
            Some(year) => {
                let y = self.mktime_year(year)?;
                match y {
                    Some(y) if is_leap(y) => 366,
                    Some(_) => 365,
                    // mktime() is false; gmdate( 'z', false ) is the epoch's day 0.
                    None => 1,
                }
            }
            None => 366,
        };

        // Weeks per year: the given year's ISO weeks, `gmdate( 'W' )` of 28 December as the two-digit string it
        // is (`"01"` when mktime() is false and the date is the epoch's), or the int 53 (L345-L357).
        let week_count = match &year {
            Some(year) if !matches!(year, PhpValue::Null) => match self.mktime_year(year)? {
                Some(y) => string(format!("{:02}", iso_weeks(y))),
                None => string("01"),
            },
            _ => PhpValue::Int(53),
        };

        let int = PhpValue::Int;
        let checks: [(&str, i64, PhpValue); 9] = [
            ("dayofyear", 1, int(max_days_of_year)),
            ("dayofweek", 1, int(7)),
            ("dayofweek_iso", 1, int(7)),
            ("month", 1, int(12)),
            ("week", 1, week_count),
            ("day", 1, int(31)),
            ("hour", 0, int(23)),
            ("minute", 0, int(59)),
            ("second", 0, int(59)),
        ];
        // A notice for each invalid value (L397-L413).
        for (key, min, max) in checks {
            let Some(value) = get(query, key) else {
                continue;
            };
            let (min_n, max_n) = (number(&int(min)), number(&max));
            for (_, value) in to_array(value.clone()) {
                let between = match (number(&value), min_n, max_n) {
                    (Some(n), Some(lo), Some(hi)) => n.ge(lo) && n.le(hi),
                    _ => false,
                };
                if !between {
                    // esc_html() of each value as WordPress passes it (L404-L407), its bytes as they are.
                    let error = concat(&[
                        b"Invalid value ",
                        &code(&self.escaper.esc_html(&value)?),
                        b" for ",
                        &code(&self.escaper.esc_html(&string(key))?),
                        b". Expected value should be between ",
                        &code(&self.escaper.esc_html(&int(min))?),
                        b" and ",
                        &code(&self.escaper.esc_html(&max)?),
                        b".",
                    ]);
                    self.notices.doing_it_wrong(CLASS, &error, "4.1.0");
                    valid = false;
                }
            }
        }

        // With invalid values already reported, checkdate() is not run (L417).
        if !valid {
            return Ok(valid);
        }

        let numeric = |key: &str| get(query, key).filter(|v| is_numeric(v));
        let mut message: Vec<u8> = Vec::new();
        match (numeric("day"), numeric("month"), numeric("year")) {
            (Some(day), Some(month), Some(year)) => {
                let source = concat(&[
                    &to_php_string(year),
                    b"-",
                    &to_php_string(month),
                    b"-",
                    &to_php_string(day),
                ]);
                if !self.wp_checkdate(month, day, year, &source)? {
                    message = concat(&[
                        b"The following values do not describe a valid date: year ",
                        &code(&self.escaper.esc_html(year)?),
                        b", month ",
                        &code(&self.escaper.esc_html(month)?),
                        b", day ",
                        &code(&self.escaper.esc_html(day)?),
                        b".",
                    ]);
                    valid = false;
                }
            }
            (Some(day), Some(month), None) => {
                // Without a year, a leap year (2012) allows 29 February (L440-L455).
                let source = concat(&[b"2012-", &to_php_string(month), b"-", &to_php_string(day)]);
                if !self.wp_checkdate(month, day, &PhpValue::Int(2012), &source)? {
                    message = concat(&[
                        b"The following values do not describe a valid date: month ",
                        &code(&self.escaper.esc_html(month)?),
                        b", day ",
                        &code(&self.escaper.esc_html(day)?),
                        b".",
                    ]);
                    valid = false;
                }
            }
            _ => {}
        }
        if !message.is_empty() {
            self.notices.doing_it_wrong(CLASS, &message, "4.1.0");
        }
        Ok(valid)
    }

    /// The year `mktime( 0, 0, 0, …, $year )` lands in: `$year` coerced as an `?int` parameter (a `TypeError` for a
    /// non-numeric one), null as the current year (UTC, PHP's default time zone, which WordPress sets), and 0-69
    /// and 70-100 moved to 2000-2069 and 1970-2000. `None` where `mktime()` overflows and returns `false`.
    fn mktime_year(&self, year: &PhpValue) -> Result<Option<i64>, QueryError> {
        let year = match nullable_int_arg("mktime", 6, "year", year)? {
            Some(year) => year,
            None => self.current_year(b"UTC")?,
        };
        Ok(Some(mktime_century(year)).filter(|y| y.abs() <= MAX_YEAR))
    }

    /// The year of `new DateTime( 'now', new DateTimeZone( $timezone ) )`, from
    /// [`DateParser`](speedyspec_wp_query_contracts::DateParser): a bad zone is the exception PHP throws.
    pub(super) fn current_year(&self, timezone: &[u8]) -> Result<i64, QueryError> {
        let now = self
            .dates
            .parse(b"now", timezone)?
            .ok_or_else(|| QueryError::Thrown {
                class: "Exception".into(),
                message: "DateTime::__construct(): Failed to parse time string (now)".into(),
            })?;
        let digits = now.strip_prefix('-').unwrap_or(&now);
        let year = digits.split('-').next().unwrap_or("");
        let year = if now.starts_with('-') {
            format!("-{year}")
        } else {
            year.to_owned()
        };
        year.parse().map_err(|_| QueryError::Thrown {
            class: "Exception".into(),
            message: format!("the date parser's answer for now is not Y-m-d H:i:s: {now}"),
        })
    }

    /// `wp_checkdate( $month, $day, $year, $source_date )` (functions.php L7678): `checkdate()` of the three as
    /// ints, then the `wp_checkdate` filter.
    fn wp_checkdate(
        &self,
        month: &PhpValue,
        day: &PhpValue,
        year: &PhpValue,
        source: &[u8],
    ) -> Result<bool, QueryError> {
        let valid = checkdate(to_php_int(month), to_php_int(day), to_php_int(year));
        let filtered = self.filter("wp_checkdate", &PhpValue::Bool(valid), &[string(source)])?;
        Ok(truthy(&filtered))
    }

    /// `validate_column( $column )` (L479) for a value as PHP holds it: `str_contains()` reads it as a string (a
    /// `Stringable` object's `__toString()`; an array or any other object its `TypeError`, L503), while
    /// `in_array( $column, …, true )` compares the value itself, so only a string can be a valid column without a
    /// table, and `preg_replace()` reads it as a string again.
    pub fn validate_column_value(&self, column: &PhpValue) -> Result<String, QueryError> {
        let text = |value: &PhpValue| -> Result<Vec<u8>, QueryError> {
            match value {
                PhpValue::Array(_) | PhpValue::Enum { .. } => {
                    Err(type_error("str_contains", 1, "haystack", "string", value))
                }
                PhpValue::Object { .. } | PhpValue::Custom { .. } => self
                    .strings
                    .to_string(value)?
                    .ok_or_else(|| type_error("str_contains", 1, "haystack", "string", value)),
                other => Ok(to_php_string(other)),
            }
        };
        let haystack = text(column)?;
        self.validate_column_of(column, &haystack, &|value| match value {
            PhpValue::Object { .. } | PhpValue::Custom { .. } => self
                .strings
                .to_string(value)?
                .ok_or_else(|| type_error("preg_replace", 3, "subject", "array|string", value)),
            other => Ok(to_php_string(other)),
        })
    }

    /// `validate_column( $column )` (L479) for a string.
    pub(super) fn validate_column_text(&self, column: &[u8]) -> Result<String, QueryError> {
        self.validate_column_of(&PhpValue::Str(column.to_vec()), column, &|value| {
            Ok(to_php_string(value))
        })
    }

    /// `validate_column( $column )` (L479): a column without a table (`haystack`, the column as `str_contains()`
    /// read it) must be one the `date_query_valid_columns` filter allows (else `post_date`), and gets its table's
    /// prefix when WordPress knows it; then every character but `[a-zA-Z0-9_$.]` is removed from the column as
    /// `subject` reads it.
    fn validate_column_of(
        &self,
        column: &PhpValue,
        haystack: &[u8],
        subject: &dyn Fn(&PhpValue) -> Result<Vec<u8>, QueryError>,
    ) -> Result<String, QueryError> {
        let mut column = column.clone();
        if !haystack.contains(&b'.') {
            let mut valid: Vec<&str> = KNOWN_COLUMNS
                .iter()
                .flat_map(|(_, columns)| columns.iter().copied())
                .collect();
            if self.multisite {
                valid.extend(BLOG_COLUMNS);
            }
            let valid = list(valid.into_iter().map(string).collect());
            let filtered = self.filter("date_query_valid_columns", &valid, &[])?;
            let PhpValue::Array(allowed) = &filtered else {
                return Err(type_error("in_array", 2, "haystack", "array", &filtered));
            };
            if !allowed.iter().any(|(_, v)| identical(v, &column)) {
                column = string("post_date");
            }

            // A known column gets its table's prefix (L520-L545).
            let blogs = [("blogs", &BLOG_COLUMNS[..])];
            let known = KNOWN_COLUMNS
                .iter()
                .copied()
                .chain(blogs.into_iter().filter(|_| self.multisite));
            for (table, columns) in known {
                if columns.iter().any(|c| identical(&string(c), &column)) {
                    let mut prefixed = self.wpdb.table_name(table).into_bytes();
                    prefixed.push(b'.');
                    prefixed.extend_from_slice(&to_php_string(&column));
                    column = PhpValue::Str(prefixed);
                    break;
                }
            }
        }
        // Remove unsafe characters (L549): only ASCII is left.
        let mut column = subject(&column)?;
        column.retain(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'$' | b'.'));
        Ok(String::from_utf8(column).expect("only ASCII is left"))
    }
}

/// `<code>$text</code>`.
fn code(text: &[u8]) -> Vec<u8> {
    concat(&[b"<code>", text, b"</code>"])
}

/// `mktime()`'s two-digit years: 0-69 are 2000-2069, 70-100 are 1970-2000.
pub(super) fn mktime_century(year: i64) -> i64 {
    match year {
        0..=69 => year + 2000,
        70..=100 => year + 1900,
        _ => year,
    }
}

/// A leap year of the proleptic Gregorian calendar (astronomical numbering, so year 0 is one).
pub(super) fn is_leap(year: i64) -> bool {
    year.rem_euclid(4) == 0 && (year.rem_euclid(100) != 0 || year.rem_euclid(400) == 0)
}

/// The days of `month` (1-12) in `year`.
pub(super) fn days_in_month(year: i64, month: i64) -> i64 {
    match month {
        2 if is_leap(year) => 29,
        2 => 28,
        4 | 6 | 9 | 11 => 30,
        _ => 31,
    }
}

/// `gmdate( 't', mktime( 0, 0, 0, $month, 1, $year ) )` (L954): the days of the month `mktime()` lands in, its
/// month overflowing into the years around it (month 13 is January of the next year, 0 December of the last).
pub(super) fn days_of_mktime_month(year: i64, month: i64) -> i64 {
    let total = i128::from(mktime_century(year)) * 12 + i128::from(month) - 1;
    let (y, m) = (total.div_euclid(12), total.rem_euclid(12) + 1);
    if y.abs() > i128::from(MAX_YEAR) {
        // mktime() is false; gmdate( 't', false ) is January 1970's.
        return 31;
    }
    days_in_month(y as i64, m as i64)
}

/// The ISO-8601 weeks of `year`, `gmdate( 'W' )` of its 28 December: 53 when it starts on a Thursday, or on a
/// Wednesday in a leap year.
fn iso_weeks(year: i64) -> i64 {
    // The weekday of 31 December (0 is Sunday).
    let p = |y: i64| (y + y.div_euclid(4) - y.div_euclid(100) + y.div_euclid(400)).rem_euclid(7);
    if p(year) == 4 || p(year - 1) == 3 {
        53
    } else {
        52
    }
}

/// PHP's `checkdate( $month, $day, $year )`: month 1-12, a day of that month, year 1-32767.
fn checkdate(month: i64, day: i64, year: i64) -> bool {
    (1..=12).contains(&month)
        && (1..=32767).contains(&year)
        && day >= 1
        && day <= days_in_month(year, month)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn calendar_arithmetic_matches_php() {
        // gmdate( 'W', mktime( 0, 0, 0, 12, 28, $y ) ).
        assert_eq!(iso_weeks(2026), 53);
        assert_eq!(iso_weeks(2020), 53);
        assert_eq!(iso_weeks(2025), 52);
        assert_eq!(iso_weeks(-5), 52);
        // gmdate( 't', mktime( 0, 0, 0, $m, 1, $y ) ).
        assert_eq!(days_of_mktime_month(2026, 0), 31);
        assert_eq!(days_of_mktime_month(2026, 14), 28);
        assert_eq!(days_of_mktime_month(100, 2), 29);
        assert_eq!(days_of_mktime_month(3, 2), 28);
        assert!(is_leap(mktime_century(0)));
        assert!(!is_leap(-5));
        assert!(checkdate(2, 29, 2024));
        assert!(!checkdate(2, 29, 2025));
        assert!(!checkdate(1, 1, 0));
    }
}
