//! `build_value()` (L823) and `build_mysql_datetime()` (L896): a clause's value as SQL, and a date as MySQL's
//! `Y-m-d H:i:s`.

use speedyspec_php_serialize::semantics::{get, to_php_int, to_php_string};
use speedyspec_php_serialize::{PhpKey, PhpValue};
use speedyspec_wp_query_contracts::{ObjectStrings, ObjectValues, QueryError};

use super::DateQueryApi;
use super::validate::days_of_mktime_month;
use crate::php::{is_numeric, string, to_array, type_error};

/// What `build_mysql_datetime()` returns when `date_create()` fails: `gmdate( 'Y-m-d H:i:s', 0 )` (L942).
const EPOCH: &str = "1970-01-01 00:00:00";

/// The branch `switch ( $compare )` takes in `build_value()` (L828): the first `case` that `$compare` equals
/// loosely (`==`), in WordPress's order.
#[derive(Clone, Copy)]
pub(super) enum Branch {
    List,
    Range,
    Single,
}

impl Branch {
    /// The branch for a compare string.
    pub(super) fn of(compare: &[u8]) -> Branch {
        match compare {
            b"IN" | b"NOT IN" => Branch::List,
            b"BETWEEN" | b"NOT BETWEEN" => Branch::Range,
            _ => Branch::Single,
        }
    }

    /// The branch for a compare as PHP holds it (an override's `get_compare()` answer): `==` against each case
    /// string, which none of them is numeric, so a string compares by its bytes, `true` equals the first case
    /// (`IN`), a `Stringable` object compares by its `__toString()`, and anything else equals none.
    pub(super) fn of_value(
        strings: &dyn ObjectStrings,
        compare: &PhpValue,
    ) -> Result<Branch, QueryError> {
        Ok(match compare {
            PhpValue::Str(text) => Branch::of(text),
            PhpValue::Bool(true) => Branch::List,
            PhpValue::Object { .. } | PhpValue::Custom { .. } => {
                match strings.to_string(compare)? {
                    Some(text) => Branch::of(&text),
                    None => Branch::Single,
                }
            }
            _ => Branch::Single,
        })
    }
}

/// `build_value( $compare, $value )` (L823): a list string for `IN`/`NOT IN` (its numeric values as ints), an
/// `a AND b` string for `BETWEEN`/`NOT BETWEEN` (a scalar or a list not of two is used twice; any non-numeric value
/// is `false`), and the value as an int for every other operator. `None` where WordPress returns `false`.
pub(super) fn build_value(
    objects: &dyn ObjectValues,
    compare: Branch,
    value: &PhpValue,
) -> Result<Option<PhpValue>, QueryError> {
    if matches!(value, PhpValue::Null) {
        return Ok(None);
    }
    Ok(match compare {
        Branch::List => {
            let values: Vec<String> = to_array(objects, value.clone())?
                .into_iter()
                .filter(|(_, v)| is_numeric(v))
                .map(|(_, v)| to_php_int(&v).to_string())
                .collect();
            (!values.is_empty()).then(|| string(format!("({})", values.join(","))))
        }
        Branch::Range => {
            let pair = match value {
                PhpValue::Array(items) if items.len() == 2 => {
                    items.iter().map(|(_, v)| v.clone()).collect()
                }
                other => vec![other.clone(), other.clone()],
            };
            if !pair.iter().all(is_numeric) {
                return Ok(None);
            }
            Some(string(format!(
                "{} AND {}",
                to_php_int(&pair[0]),
                to_php_int(&pair[1])
            )))
        }
        Branch::Single => is_numeric(value).then(|| PhpValue::Int(to_php_int(value))),
    })
}

/// The string forms `build_mysql_datetime()` reads itself (L911-L935): `Y`, `Y-m`, `Y-m-d` and `Y-m-d H:i`, each
/// part ASCII digits of exactly its width. PCRE's `$` also matches before a final newline, so `"2026\n"` is a
/// year too.
fn datetime_parts(text: &[u8]) -> Option<Vec<(&'static str, i64)>> {
    let text = text.strip_suffix(b"\n").unwrap_or(text);
    let digits = |part: &[u8]| -> Option<i64> {
        part.iter()
            .all(u8::is_ascii_digit)
            .then(|| std::str::from_utf8(part).ok()?.parse().ok())?
    };
    let shape: &[(&str, usize, Option<u8>)] = match text.len() {
        4 => &[("year", 4, None)],
        7 => &[("year", 4, Some(b'-')), ("month", 2, None)],
        10 => &[
            ("year", 4, Some(b'-')),
            ("month", 2, Some(b'-')),
            ("day", 2, None),
        ],
        16 => &[
            ("year", 4, Some(b'-')),
            ("month", 2, Some(b'-')),
            ("day", 2, Some(b' ')),
            ("hour", 2, Some(b':')),
            ("minute", 2, None),
        ],
        _ => return None,
    };
    let mut parts = Vec::with_capacity(shape.len());
    let mut at = 0;
    for &(name, width, separator) in shape {
        parts.push((name, digits(&text[at..at + width])?));
        at += width;
        if let Some(separator) = separator {
            if text[at] != separator {
                return None;
            }
            at += 1;
        }
    }
    Some(parts)
}

impl DateQueryApi {
    /// `build_mysql_datetime( $datetime, $default_to_max )` (L896). A string in one of the `Y`…`Y-m-d H:i` forms,
    /// or an array, is completed part by part: each part `absint()`, a missing year the site's current one
    /// (`current_time( 'Y' )`), the rest the start of the range, or its end with `default_to_max` (the last day
    /// of the month as `mktime()` normalizes it). Any other string goes to `date_create()` ([`DateParser`]) in the
    /// site's time zone, and is the epoch when that fails.
    ///
    /// [`DateParser`]: speedyspec_wp_query_contracts::DateParser
    pub(super) fn mysql_datetime(
        &self,
        datetime: &PhpValue,
        default_to_max: bool,
    ) -> Result<String, QueryError> {
        // preg_match() and date_create() read the value as a string: a `Stringable` object is its `__toString()`.
        let subject = |function: &str, position: u8, parameter: &str| match datetime {
            PhpValue::Object { .. } | PhpValue::Custom { .. } => self
                .strings
                .to_string(datetime)?
                .ok_or_else(|| type_error(function, position, parameter, "string", datetime)),
            PhpValue::Enum { .. } => Err(type_error(
                function, position, parameter, "string", datetime,
            )),
            other => Ok(to_php_string(other)),
        };
        let parts: Vec<(PhpKey, PhpValue)> = match datetime {
            PhpValue::Array(items) => items.clone(),
            _ => {
                let text = subject("preg_match", 2, "subject")?;
                match datetime_parts(&text) {
                    Some(parts) => parts
                        .into_iter()
                        .map(|(name, value)| {
                            (PhpKey::Str(name.as_bytes().to_vec()), PhpValue::Int(value))
                        })
                        .collect(),
                    None => {
                        let timezone = self.timezone()?;
                        let text = match datetime {
                            PhpValue::Object { .. } | PhpValue::Custom { .. } => {
                                subject("date_create", 1, "datetime")?
                            }
                            _ => text,
                        };
                        return Ok(self
                            .dates
                            .parse(&text, &timezone)?
                            .unwrap_or_else(|| EPOCH.to_owned()));
                    }
                }
            }
        };

        // array_map( 'absint', $datetime ) (L947), then each missing part (L952-L957).
        let parts: Vec<(PhpKey, PhpValue)> = parts
            .into_iter()
            .map(|(k, v)| {
                (
                    k,
                    PhpValue::Int(to_php_int(&v).checked_abs().unwrap_or(i64::MAX)),
                )
            })
            .collect();
        let part = |name: &str| get(&parts, name).map(to_php_int);
        let year = match part("year") {
            Some(year) => year,
            None => self.current_year(&self.timezone()?)?,
        };
        let month = part("month").unwrap_or(if default_to_max { 12 } else { 1 });
        let day = part("day").unwrap_or_else(|| {
            if default_to_max {
                days_of_mktime_month(year, month)
            } else {
                1
            }
        });
        let max_or = |max: i64| if default_to_max { max } else { 0 };
        let hour = part("hour").unwrap_or(max_or(23));
        let minute = part("minute").unwrap_or(max_or(59));
        let second = part("second").unwrap_or(max_or(59));
        Ok(format!(
            "{year:04}-{month:02}-{day:02} {hour:02}:{minute:02}:{second:02}"
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_four_forms_are_read_here() {
        assert_eq!(datetime_parts(b"2026"), Some(vec![("year", 2026)]));
        assert_eq!(datetime_parts(b"2026\n"), Some(vec![("year", 2026)]));
        assert_eq!(
            datetime_parts(b"2026-13"),
            Some(vec![("year", 2026), ("month", 13)])
        );
        assert_eq!(
            datetime_parts(b"2026-03-15 25:61"),
            Some(vec![
                ("year", 2026),
                ("month", 3),
                ("day", 15),
                ("hour", 25),
                ("minute", 61)
            ])
        );
        for text in [
            "202",
            "2026-3",
            "2026-03-15 8:30",
            "2026-03-15T08:30",
            "2026-03-15 08:30:45",
            " 2026",
            "２０２６",
        ] {
            assert_eq!(datetime_parts(text.as_bytes()), None, "{text:?}");
        }
    }

    #[test]
    fn values_build_as_wordpress_builds_them() {
        let s = |t: &str| PhpValue::Str(t.as_bytes().to_vec());
        let build_value = |compare, value: &PhpValue| {
            super::build_value(&crate::parse::neutral::PlainObjects, compare, value).unwrap()
        };
        assert_eq!(
            build_value(Branch::of(b"="), &s(" 3")),
            Some(PhpValue::Int(3))
        );
        assert_eq!(build_value(Branch::of(b"="), &s("3abc")), None);
        assert_eq!(build_value(Branch::of(b"!="), &PhpValue::Bool(true)), None);
        assert_eq!(
            build_value(Branch::of(b"BETWEEN"), &s("4")),
            Some(s("4 AND 4"))
        );
        assert_eq!(build_value(Branch::of(b"IN"), &PhpValue::Null), None);
    }
}
