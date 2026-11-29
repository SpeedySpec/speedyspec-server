//! PHP 8's `<=>`, `sort()` and `array_unique()` over [`PhpValue`]s.

use std::cmp::Ordering;

use speedyspec_php_serialize::semantics::{is_empty, to_php_string};
use speedyspec_php_serialize::{PhpKey, PhpValue};
use speedyspec_wp_query_contracts::{ObjectStrings, QueryError};

use super::{Number, numeric_string};
use crate::walk::interpolate;

/// A number's value as PHP 8 compares it: an int exactly, anything with a float as floats.
fn compare_numbers(a: Number, b: Number) -> Ordering {
    match (a, b) {
        (Number::Int(x), Number::Int(y)) => x.cmp(&y),
        (x, y) => x
            .as_f64()
            .partial_cmp(&y.as_f64())
            .unwrap_or(Ordering::Greater),
    }
}

/// `zend_binary_strcmp()`: the bytes, then the length.
fn compare_bytes(a: &[u8], b: &[u8]) -> Ordering {
    a.cmp(b)
}

/// Two strings under `<=>` (`zendi_smart_strcmp()`): numerically when both are numeric strings, else by bytes.
fn compare_strings(a: &[u8], b: &[u8]) -> Ordering {
    match (numeric_string(a), numeric_string(b)) {
        (Some(x), Some(y)) => compare_numbers(x, y),
        _ => compare_bytes(a, b),
    }
}

/// A number against a string (`compare_longs_to_string()`, `compare_doubles_to_string()`): numerically when the
/// string is numeric, else the number's string form against the string's bytes.
fn compare_number_to_string(n: Number, n_value: &PhpValue, s: &[u8]) -> Ordering {
    match numeric_string(s) {
        Some(m) => compare_numbers(n, m),
        None => compare_bytes(&to_php_string(n_value), s),
    }
}

/// The number a value is, when it is an int or a float.
fn as_number(value: &PhpValue) -> Option<Number> {
    match value {
        PhpValue::Int(i) => Some(Number::Int(*i)),
        PhpValue::Float(f) => Some(Number::Float(*f)),
        _ => None,
    }
}

/// PHP 8's `$a <=> $b` (`zend_compare()`) for the values a query var holds: null against a string is `""`
/// against it, a bool or null against anything else compares truth; numbers numerically; a number against a
/// string numerically when the string is numeric, else as strings; two strings numerically when both are numeric,
/// else by bytes; arrays by size, then key by key (a key the other lacks makes them uncomparable, which PHP reads
/// as greater); an array is greater than any other value but a bool or null. Objects are compared only as greater.
pub(crate) fn spaceship(a: &PhpValue, b: &PhpValue) -> Ordering {
    use PhpValue::{Array, Bool, Null, Str};
    match (a, b) {
        (Null, Null) => Ordering::Equal,
        (Null, Str(s)) => {
            if s.is_empty() {
                Ordering::Equal
            } else {
                Ordering::Less
            }
        }
        (Str(s), Null) => {
            if s.is_empty() {
                Ordering::Equal
            } else {
                Ordering::Greater
            }
        }
        (Null | Bool(_), _) | (_, Null | Bool(_)) => (!is_empty(a)).cmp(&!is_empty(b)),
        (Str(x), Str(y)) => compare_strings(x, y),
        (Str(s), n) if as_number(n).is_some() => {
            compare_number_to_string(as_number(n).expect("checked"), n, s).reverse()
        }
        (n, Str(s)) if as_number(n).is_some() => {
            compare_number_to_string(as_number(n).expect("checked"), n, s)
        }
        (x, y) if as_number(x).is_some() && as_number(y).is_some() => compare_numbers(
            as_number(x).expect("checked"),
            as_number(y).expect("checked"),
        ),
        (Array(x), Array(y)) => {
            if x.len() != y.len() {
                return x.len().cmp(&y.len());
            }
            for (key, value) in x {
                let Some((_, other)) = y.iter().find(|(k, _)| k == key) else {
                    return Ordering::Greater;
                };
                let order = spaceship(value, other);
                if order != Ordering::Equal {
                    return order;
                }
            }
            Ordering::Equal
        }
        (Array(_), _) => Ordering::Greater,
        (_, Array(_)) => Ordering::Less,
        _ => Ordering::Greater,
    }
}

/// `sort( $array )` (PHP 8, `SORT_REGULAR`): the values ordered by `<=>`, stably (equal values keep their order,
/// as PHP 8's sort does), and re-keyed `0, 1, …`. A value that is not an array is answered as it is (PHP's
/// `TypeError` is the caller's to raise where WordPress could reach it).
pub(crate) fn php_sort(value: &PhpValue) -> PhpValue {
    let PhpValue::Array(items) = value else {
        return value.clone();
    };
    let mut values: Vec<PhpValue> = items.iter().map(|(_, v)| v.clone()).collect();
    values.sort_by(spaceship);
    super::list(values)
}

/// `array_unique( $array )` (`SORT_STRING`): the first entry of each string form, with its key, in order. A
/// `Stringable` object is its `__toString()` (through `strings`) and any other object PHP's `Error`; an array is
/// `Array`, as PHP converts it (with only a warning).
pub(crate) fn array_unique(
    strings: &dyn ObjectStrings,
    items: &[(PhpKey, PhpValue)],
) -> Result<Vec<(PhpKey, PhpValue)>, QueryError> {
    let mut seen: Vec<Vec<u8>> = Vec::new();
    let mut out = Vec::new();
    for (key, value) in items {
        let text = interpolate(strings, value)?;
        if !seen.contains(&text) {
            seen.push(text);
            out.push((key.clone(), value.clone()));
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::php::{list, string};

    #[test]
    fn sort_orders_mixed_strings_as_php_8() {
        let sorted = |values: Vec<PhpValue>| php_sort(&list(values));
        assert_eq!(
            sorted(vec![string("b"), string("a"), string("10"), string("9")]),
            list(vec![string("9"), string("10"), string("a"), string("b")])
        );
        assert_eq!(
            sorted(vec![
                PhpValue::Int(1),
                string("uncategorized"),
                string("-1")
            ]),
            list(vec![
                string("-1"),
                PhpValue::Int(1),
                string("uncategorized")
            ])
        );
        assert_eq!(
            sorted(vec![string(""), string("0"), string("a"), PhpValue::Int(0)]),
            list(vec![string(""), string("0"), PhpValue::Int(0), string("a")])
        );
    }
}
