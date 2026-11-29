//! PHP's scalar casts and the WordPress helpers built on them: `is_scalar()`, `(int)`, `absint()` and
//! `wp_checkdate()` with PHP's `checkdate()`.

use speedyspec_php_serialize::semantics::to_php_int;
use speedyspec_php_serialize::{PhpValue, from_hook_value, to_hook_value};
use speedyspec_wp_hooks_contracts::HookApi;
use speedyspec_wp_query_contracts::QueryError;

use super::{string, truthy};
use crate::hooks::apply_filters;

/// `is_scalar( $value )`: a bool, an int, a float or a string; never null, an array or an object.
pub(crate) fn is_scalar(value: &PhpValue) -> bool {
    matches!(
        value,
        PhpValue::Bool(_) | PhpValue::Int(_) | PhpValue::Float(_) | PhpValue::Str(_)
    )
}

/// `(int) $value` (and `intval( $value )`, the same cast): a string's leading number (`"5abc"` 5, `"0x1A"` 0,
/// `"1e3"` 1000), a float truncated, an array 0 or 1, an object 1 (PHP warns that it cannot convert one).
pub(crate) fn int_cast(value: &PhpValue) -> i64 {
    to_php_int(value)
}

/// `absint( $maybeint )` (load.php L1482, 7.2-RC2): a non-finite float is 0, a float beyond the int range
/// `PHP_INT_MAX`; anything else `abs( (int) $maybeint )`, with `PHP_INT_MIN` (whose `abs()` would overflow to a
/// float) capped at `PHP_INT_MAX`. Always an int.
pub(crate) fn absint(value: &PhpValue) -> i64 {
    if let PhpValue::Float(f) = value {
        if !f.is_finite() {
            return 0;
        }
        if *f <= i64::MIN as f64 || *f >= i64::MAX as f64 {
            return i64::MAX;
        }
    }
    match int_cast(value) {
        i64::MIN => i64::MAX,
        i => i.abs(),
    }
}

/// A leap year of the proleptic Gregorian calendar (astronomical numbering, so year 0 is one).
pub(crate) fn is_leap(year: i64) -> bool {
    year.rem_euclid(4) == 0 && (year.rem_euclid(100) != 0 || year.rem_euclid(400) == 0)
}

/// The days of `month` (1-12) in `year`.
pub(crate) fn days_in_month(year: i64, month: i64) -> i64 {
    match month {
        2 if is_leap(year) => 29,
        2 => 28,
        4 | 6 | 9 | 11 => 30,
        _ => 31,
    }
}

/// PHP's `checkdate( $month, $day, $year )`: month 1-12, a day of that month, year 1-32767.
pub(crate) fn checkdate(month: i64, day: i64, year: i64) -> bool {
    (1..=12).contains(&month)
        && (1..=32767).contains(&year)
        && day >= 1
        && day <= days_in_month(year, month)
}

/// `wp_checkdate( $month, $day, $year, $source_date )` (functions.php L7678): `checkdate()` of the three as ints,
/// then the `wp_checkdate` filter (skipped when nothing is hooked), whose answer is read for its truth.
pub(crate) fn wp_checkdate(
    hooks: &dyn HookApi,
    month: &PhpValue,
    day: &PhpValue,
    year: &PhpValue,
    source: &[u8],
) -> Result<bool, QueryError> {
    let valid = checkdate(int_cast(month), int_cast(day), int_cast(year));
    let filtered = apply_filters(
        hooks,
        "wp_checkdate",
        to_hook_value(&PhpValue::Bool(valid)),
        vec![to_hook_value(&string(source))],
    )?;
    Ok(truthy(
        &from_hook_value(&filtered).unwrap_or(PhpValue::Null),
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn absint_caps_what_abs_cannot_hold() {
        assert_eq!(absint(&PhpValue::Int(i64::MIN)), i64::MAX);
        assert_eq!(absint(&string("-9223372036854775808")), i64::MAX);
        assert_eq!(absint(&PhpValue::Float(-1.9)), 1);
        assert_eq!(absint(&PhpValue::Float(1e30)), i64::MAX);
        assert_eq!(absint(&PhpValue::Float(f64::NAN)), 0);
        assert_eq!(absint(&string("12abc")), 12);
    }

    #[test]
    fn checkdate_follows_php() {
        assert!(checkdate(2, 29, 2024));
        assert!(!checkdate(2, 29, 2025));
        assert!(!checkdate(1, 1, 0));
    }
}
