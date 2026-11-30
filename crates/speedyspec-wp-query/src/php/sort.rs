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

/// Whether a value is an object, for `<=>`.
fn is_object(value: &PhpValue) -> bool {
    matches!(
        value,
        PhpValue::Object { .. } | PhpValue::Custom { .. } | PhpValue::Enum { .. }
    )
}

/// What `zend_std_compare_objects()` casts an object to when the other operand is not an object: `None` where the
/// cast fails and the object is greater either way round.
///
/// Against a string an object is its `__toString()` (through `strings`; one without it fails); against an int or a
/// float it is `1` (PHP notices that it cannot convert one); against a bool its truth (always true); against null
/// or an array the cast fails.
fn cast_object(
    strings: &dyn ObjectStrings,
    object: &PhpValue,
    other: &PhpValue,
) -> Result<Option<PhpValue>, QueryError> {
    Ok(match other {
        PhpValue::Str(_) => match object {
            PhpValue::Enum { .. } => None,
            _ => strings.to_string(object)?.map(PhpValue::Str),
        },
        PhpValue::Int(_) => Some(PhpValue::Int(1)),
        PhpValue::Float(_) => Some(PhpValue::Float(1.0)),
        PhpValue::Bool(_) => Some(PhpValue::Bool(true)),
        _ => None,
    })
}

/// Two arrays (or two objects' properties) under `<=>`: by size, then key by key; a key the other lacks makes them
/// uncomparable, which PHP reads as greater, as it does NaN (`ZEND_UNCOMPARABLE`).
fn compare_tables(
    strings: &dyn ObjectStrings,
    x: &[(PhpKey, PhpValue)],
    y: &[(PhpKey, PhpValue)],
) -> Result<Ordering, QueryError> {
    if x.len() != y.len() {
        return Ok(x.len().cmp(&y.len()));
    }
    for (key, value) in x {
        let Some((_, other)) = y.iter().find(|(k, _)| k == key) else {
            return Ok(Ordering::Greater);
        };
        let order = spaceship(strings, value, other)?;
        if order != Ordering::Equal {
            return Ok(order);
        }
    }
    Ok(Ordering::Equal)
}

/// PHP 8.5's `$a <=> $b` (`zend_compare()`) for the values a query var holds: null against a string is `""`
/// against it, a bool or null against anything else compares truth; numbers numerically; a number against a
/// string numerically when the string is numeric, else as strings; two strings numerically when both are numeric,
/// else by bytes; arrays as [`compare_tables`] compares them, and an array is greater than any other value but a
/// bool, null or an object.
///
/// An object against a value that is not one is compared as [`cast_object`] casts it (a `Stringable` against a
/// string through its `__toString()`, so `__toString()` throwing is the error), and is greater where the cast fails;
/// two objects of one class compare their properties, of two classes they are uncomparable (greater either way).
pub(crate) fn spaceship(
    strings: &dyn ObjectStrings,
    a: &PhpValue,
    b: &PhpValue,
) -> Result<Ordering, QueryError> {
    use PhpValue::{Array, Bool, Null, Object, Str};
    match (is_object(a), is_object(b)) {
        (true, true) => {
            return Ok(match (a, b) {
                (
                    Object {
                        class: c1,
                        properties: p1,
                    },
                    Object {
                        class: c2,
                        properties: p2,
                    },
                ) if c1 == c2 => compare_tables(strings, p1, p2)?,
                _ if a == b => Ordering::Equal,
                _ => Ordering::Greater,
            });
        }
        (true, false) => {
            return match cast_object(strings, a, b)? {
                Some(cast) => spaceship(strings, &cast, b),
                None => Ok(Ordering::Greater),
            };
        }
        (false, true) => {
            return match cast_object(strings, b, a)? {
                Some(cast) => spaceship(strings, a, &cast),
                None => Ok(Ordering::Less),
            };
        }
        (false, false) => {}
    }
    Ok(match (a, b) {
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
        (Array(x), Array(y)) => compare_tables(strings, x, y)?,
        (Array(_), _) => Ordering::Greater,
        (_, Array(_)) => Ordering::Less,
        _ => Ordering::Greater,
    })
}

/// `sort( $array )` (PHP 8.5, `SORT_REGULAR`): the values ordered as `zend_hash_sort()` orders them, and re-keyed
/// `0, 1, …`. The comparison is [`spaceship`] with PHP 8's stable tiebreak (equal values by their original position,
/// `stable_sort_fallback()`), and the algorithm is `zend_sort()`'s own (Zend/zend_sort.c), so where `<=>` is not
/// transitive (`"9" < "1e1" < "1f" < "9"`) the order is PHP's exact one, not just some valid one. A value that is not
/// an array is answered as it is (PHP's `TypeError` is the caller's to raise where WordPress could reach it). An
/// object's `__toString()` that throws is the error (the first one; the sort stops comparing after it).
pub(crate) fn php_sort(
    strings: &dyn ObjectStrings,
    value: &PhpValue,
) -> Result<PhpValue, QueryError> {
    let PhpValue::Array(items) = value else {
        return Ok(value.clone());
    };
    let mut entries: Vec<(usize, PhpValue)> =
        items.iter().map(|(_, v)| v.clone()).enumerate().collect();
    let failed: std::cell::RefCell<Option<QueryError>> = std::cell::RefCell::new(None);
    let greater = |a: &(usize, PhpValue), b: &(usize, PhpValue)| {
        if failed.borrow().is_some() {
            return false;
        }
        match spaceship(strings, &a.1, &b.1) {
            Ok(Ordering::Greater) => true,
            Ok(Ordering::Less) => false,
            Ok(Ordering::Equal) => a.0 > b.0,
            Err(e) => {
                *failed.borrow_mut() = Some(e);
                false
            }
        }
    };
    zend_sort(&mut entries, &greater);
    if let Some(e) = failed.into_inner() {
        return Err(e);
    }
    Ok(super::list(entries.into_iter().map(|(_, v)| v).collect()))
}

/// `cmp( a, b ) > 0` over two slots of the slice.
pub(crate) type Greater<'a, T> = &'a dyn Fn(&T, &T) -> bool;

/// `zend_sort_2()`.
fn sort2<T>(v: &mut [T], a: usize, b: usize, gt: Greater<'_, T>) {
    if gt(&v[a], &v[b]) {
        v.swap(a, b);
    }
}

/// `zend_sort_3()`.
fn sort3<T>(v: &mut [T], a: usize, b: usize, c: usize, gt: Greater<'_, T>) {
    if !gt(&v[a], &v[b]) {
        if !gt(&v[b], &v[c]) {
            return;
        }
        v.swap(b, c);
        if gt(&v[a], &v[b]) {
            v.swap(a, b);
        }
        return;
    }
    if !gt(&v[c], &v[b]) {
        v.swap(a, c);
        return;
    }
    v.swap(a, b);
    if gt(&v[b], &v[c]) {
        v.swap(b, c);
    }
}

/// `zend_sort_4()`.
fn sort4<T>(v: &mut [T], a: usize, b: usize, c: usize, d: usize, gt: Greater<'_, T>) {
    sort3(v, a, b, c, gt);
    if gt(&v[c], &v[d]) {
        v.swap(c, d);
        if gt(&v[b], &v[c]) {
            v.swap(b, c);
            if gt(&v[a], &v[b]) {
                v.swap(a, b);
            }
        }
    }
}

/// `zend_sort_5()`.
fn sort5<T>(v: &mut [T], [a, b, c, d, e]: [usize; 5], gt: Greater<'_, T>) {
    sort4(v, a, b, c, d, gt);
    if gt(&v[d], &v[e]) {
        v.swap(d, e);
        if gt(&v[c], &v[d]) {
            v.swap(c, d);
            if gt(&v[b], &v[c]) {
                v.swap(b, c);
                if gt(&v[a], &v[b]) {
                    v.swap(a, b);
                }
            }
        }
    }
}

/// Moves `v[i]` down to `j` (`for ( k = i; k > j; k-- ) swp( k, k - 1 )`).
fn rotate_into<T>(v: &mut [T], j: usize, i: usize) {
    for k in (j + 1..=i).rev() {
        v.swap(k, k - 1);
    }
}

/// `zend_insert_sort()`: the sorting networks up to five, then insertion with a two-step probe past the sixth.
fn insert_sort<T>(v: &mut [T], gt: Greater<'_, T>) {
    let n = v.len();
    match n {
        0 | 1 => {}
        2 => sort2(v, 0, 1, gt),
        3 => sort3(v, 0, 1, 2, gt),
        4 => sort4(v, 0, 1, 2, 3, gt),
        5 => sort5(v, [0, 1, 2, 3, 4], gt),
        _ => {
            for i in 1..6 {
                let mut j = i - 1;
                if !gt(&v[j], &v[i]) {
                    continue;
                }
                while j != 0 {
                    j -= 1;
                    if !gt(&v[j], &v[i]) {
                        j += 1;
                        break;
                    }
                }
                rotate_into(v, j, i);
            }
            for i in 6..n {
                let mut j = i - 1;
                if !gt(&v[j], &v[i]) {
                    continue;
                }
                loop {
                    j -= 2;
                    if !gt(&v[j], &v[i]) {
                        j += 1;
                        if !gt(&v[j], &v[i]) {
                            j += 1;
                        }
                        break;
                    }
                    if j == 0 {
                        break;
                    }
                    if j == 1 {
                        j -= 1;
                        if gt(&v[i], &v[j]) {
                            j += 1;
                        }
                        break;
                    }
                }
                rotate_into(v, j, i);
            }
        }
    }
}

/// `zend_sort()`: insertion sort up to 16, else a quicksort partition around the median of three (of five from
/// 1024 on), recursing into the smaller side and looping on the larger.
pub(crate) fn zend_sort<T>(mut v: &mut [T], gt: Greater<'_, T>) {
    loop {
        let n = v.len();
        if n <= 16 {
            insert_sort(v, gt);
            return;
        }
        let end = n;
        let offset = n >> 1;
        let pivot = offset;
        if n >> 10 != 0 {
            let delta = offset >> 1;
            sort5(v, [0, delta, pivot, pivot + delta, end - 1], gt);
        } else {
            sort3(v, 0, pivot, end - 1, gt);
        }
        v.swap(1, pivot);
        let pivot = 1;
        let mut i = pivot + 1;
        let mut j = end - 1;
        'partition: loop {
            while gt(&v[pivot], &v[i]) {
                i += 1;
                if i == j {
                    break 'partition;
                }
            }
            j -= 1;
            if j == i {
                break 'partition;
            }
            while gt(&v[j], &v[pivot]) {
                j -= 1;
                if j == i {
                    break 'partition;
                }
            }
            v.swap(i, j);
            i += 1;
            if i == j {
                break 'partition;
            }
        }
        v.swap(pivot, i - 1);
        let (left, right) = std::mem::take(&mut v).split_at_mut(i);
        let left_len = left.len() - 1;
        if left_len < right.len() {
            zend_sort(&mut left[..left_len], gt);
            v = right;
        } else {
            zend_sort(right, gt);
            v = &mut left[..left_len];
        }
    }
}

/// `array_unique( $array )` (`SORT_STRING`): the first entry of each string form, with its key, in order. A
/// `Stringable` object is its `__toString()` (through `strings`) and any other object PHP's `Error`; an array is
/// `Array`, as PHP converts it (with only a warning). An array of one entry or none is answered as it is, without
/// converting anything, as PHP does.
pub(crate) fn array_unique(
    strings: &dyn ObjectStrings,
    items: &[(PhpKey, PhpValue)],
) -> Result<Vec<(PhpKey, PhpValue)>, QueryError> {
    if items.len() <= 1 {
        return Ok(items.to_vec());
    }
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
    use crate::walk::NoObjectStrings;

    /// `sort()`'s answers from the static PHP 8.5.12 CLI (`php -r 'sort($a); var_export($a);'`): a cycle
    /// (`"9" < "1e1" < "1f" < "9"`), n of 1, 2, 6, 7, 16, 17 and 40 (the networks, the insertion sort and the
    /// partition), duplicates, and ints mixed with numeric strings.
    #[test]
    fn sort_is_zend_sort() {
        let s = string;
        let i = PhpValue::Int;
        let cases: Vec<(Vec<PhpValue>, Vec<PhpValue>)> = vec![
            (
                vec![s("1f"), s("1e1"), s("9")],
                vec![s("9"), s("1e1"), s("1f")],
            ),
            (vec![s("z")], vec![s("z")]),
            (vec![s("1e1"), s("1f")], vec![s("1e1"), s("1f")]),
            (
                vec![s("b"), s("a"), s("b"), s("a"), s("1"), s("1")],
                vec![s("1"), s("1"), s("a"), s("a"), s("b"), s("b")],
            ),
            (
                vec![i(10), s("9"), s("10"), i(9), s("1e1"), i(1), s("01")],
                vec![i(1), s("01"), s("9"), i(9), i(10), s("10"), s("1e1")],
            ),
            (
                vec![
                    s(""),
                    s("a"),
                    s("A"),
                    s("A"),
                    i(9),
                    s("A"),
                    i(10),
                    s("01"),
                    s("0"),
                    s("0"),
                    i(1),
                    s("1"),
                    i(0),
                    s("1e1"),
                    s(" 1"),
                    s("x1"),
                ],
                vec![
                    s(""),
                    s("0"),
                    s("0"),
                    i(0),
                    s("01"),
                    i(1),
                    s("1"),
                    s(" 1"),
                    i(9),
                    i(10),
                    s("1e1"),
                    s("A"),
                    s("A"),
                    s("A"),
                    s("a"),
                    s("x1"),
                ],
            ),
            (
                vec![
                    i(0),
                    s("1e1"),
                    i(10),
                    s("9"),
                    s("1"),
                    i(10),
                    i(9),
                    s("01"),
                    i(10),
                    s("9"),
                    s("1"),
                    i(10),
                    i(1),
                    i(10),
                    s("A"),
                    s(""),
                    i(1),
                ],
                vec![
                    s(""),
                    i(0),
                    s("1"),
                    s("01"),
                    s("1"),
                    i(1),
                    i(1),
                    s("9"),
                    i(9),
                    s("9"),
                    s("1e1"),
                    i(10),
                    i(10),
                    i(10),
                    i(10),
                    i(10),
                    s("A"),
                ],
            ),
            (
                vec![
                    s("01"),
                    s("A"),
                    s("10"),
                    s("0"),
                    s("1.0"),
                    s("A"),
                    s(" 1"),
                    s("a"),
                    s("9"),
                    s("1e1"),
                    s("01"),
                    i(-1),
                    s("01"),
                    s("a"),
                    s("01"),
                    s("x1"),
                    s(""),
                    s("1f"),
                    s("01"),
                    s("1"),
                    s(""),
                    s("0"),
                    i(1),
                    s("x1"),
                    s("x1"),
                    i(-1),
                    s("10"),
                    i(0),
                    s("0"),
                    s("9"),
                    s("10"),
                    i(1),
                    i(-1),
                    s("x1"),
                    s("x1"),
                    s("A"),
                    s("a"),
                    s("01"),
                    i(10),
                    s("A"),
                ],
                vec![
                    s(""),
                    s(""),
                    i(-1),
                    i(-1),
                    i(-1),
                    s("0"),
                    s("0"),
                    i(0),
                    s("0"),
                    s("01"),
                    s("1.0"),
                    s(" 1"),
                    s("01"),
                    s("01"),
                    s("01"),
                    s("01"),
                    s("1"),
                    i(1),
                    i(1),
                    s("01"),
                    s("9"),
                    s("9"),
                    s("10"),
                    s("1e1"),
                    s("10"),
                    s("10"),
                    i(10),
                    s("1f"),
                    s("A"),
                    s("A"),
                    s("A"),
                    s("A"),
                    s("a"),
                    s("a"),
                    s("a"),
                    s("x1"),
                    s("x1"),
                    s("x1"),
                    s("x1"),
                    s("x1"),
                ],
            ),
            (
                vec![i(0), s("a"), s(" 1"), i(10), s("1.0"), s("a")],
                vec![i(0), s(" 1"), s("1.0"), i(10), s("a"), s("a")],
            ),
            (
                vec![s(""), i(-1), s("x1"), s("10"), i(1), s("1"), i(1)],
                vec![s(""), i(-1), i(1), s("1"), i(1), s("10"), s("x1")],
            ),
        ];
        for (given, sorted) in cases {
            assert_eq!(
                php_sort(&NoObjectStrings, &list(given.clone())).unwrap(),
                list(sorted),
                "sort({given:?})"
            );
        }
    }

    /// 1100 values (`$a[] = $pool[ ( $k * 7919 + 3 ) % 18 ]`), past 1024, where `zend_sort()` takes the median
    /// of five: the pool indices of PHP 8.5.12's sorted answer.
    #[test]
    fn sort_of_1100_is_zend_sort() {
        let pool: Vec<PhpValue> = [
            "1f", "1e1", "9", "10", "a", "A", "1", "01", " 1", "1.0", "x1", "0", "",
        ]
        .into_iter()
        .map(string)
        .chain([1, 9, 10, 0, -1].into_iter().map(PhpValue::Int))
        .collect();
        let given: Vec<PhpValue> = (0..1100)
            .map(|k| pool[(k * 7919 + 3) % pool.len()].clone())
            .collect();
        let want: Vec<usize> = [
        "12,12,12,12,12,12,12,12,12,12,12,12,12,12,12,12,12,12,12,12,12,12,12,12,12,12,12,12,12,12,12,12,12,",
        "12,12,12,12,12,12,12,12,12,12,12,12,12,12,12,12,12,12,12,12,12,12,12,12,12,12,12,12,17,17,17,17,17,",
        "17,17,17,17,17,17,17,17,17,17,17,17,17,17,17,17,17,17,17,17,17,17,17,17,17,17,17,17,17,17,17,17,17,",
        "17,17,17,17,17,17,17,17,17,17,17,17,17,17,17,17,17,17,17,17,17,17,17,16,11,16,11,16,11,16,11,16,11,",
        "16,11,16,11,16,11,16,11,16,11,16,11,16,11,16,11,16,11,16,11,16,11,16,11,16,11,16,11,16,11,16,11,16,",
        "11,16,11,16,11,16,11,16,11,16,11,16,11,16,11,16,11,16,11,16,11,16,11,16,11,16,11,16,11,16,11,16,11,",
        "16,11,16,11,16,11,16,11,16,11,16,11,16,11,16,11,16,11,16,11,16,11,16,11,16,11,16,11,16,11,16,11,16,",
        "11,16,11,16,11,16,11,16,11,16,11,16,11,13,9,8,7,6,13,9,8,7,6,13,9,8,7,6,13,9,8,7,6,13,9,8,7,6,13,9,",
        "8,7,6,13,9,8,7,6,13,9,8,7,6,13,9,8,7,6,13,9,8,7,6,13,9,8,7,6,13,9,8,7,6,13,9,8,7,6,13,9,8,7,6,13,9,",
        "8,7,6,13,9,8,7,6,13,9,8,7,6,13,9,8,7,6,13,9,8,7,6,13,9,8,7,6,13,9,8,7,6,13,9,8,7,6,13,9,8,7,6,13,9,",
        "8,7,6,13,9,8,7,6,13,9,8,7,6,13,9,8,7,6,13,9,8,7,6,13,9,8,7,6,13,9,8,7,6,13,9,8,7,6,13,9,8,7,6,13,9,",
        "8,7,6,13,9,8,7,6,13,9,8,7,6,13,9,8,7,6,13,9,8,7,6,13,9,8,7,6,13,9,8,7,6,13,9,8,7,6,13,9,8,7,6,13,9,",
        "8,7,6,13,9,8,7,6,13,9,8,7,6,13,9,8,7,6,13,9,8,7,6,13,9,8,7,6,13,9,8,7,6,13,9,8,7,6,13,9,8,7,6,13,9,",
        "8,7,6,13,9,8,7,6,13,9,8,7,6,13,9,8,7,6,13,9,8,7,6,13,9,8,7,6,13,9,8,7,6,13,9,8,7,6,13,9,8,7,6,13,9,",
        "8,7,6,13,9,8,7,6,2,14,2,14,2,14,2,14,2,14,2,14,2,14,2,14,2,14,2,14,2,14,2,14,2,14,2,14,2,14,2,14,2,",
        "14,2,14,2,14,2,14,2,14,2,14,2,14,2,14,2,14,2,14,2,14,2,14,2,14,2,14,2,14,2,14,2,14,2,14,2,14,2,14,2,",
        "14,2,14,2,14,2,14,2,14,2,14,2,14,2,14,2,14,2,14,2,14,2,14,2,14,2,14,2,14,2,14,2,14,2,14,2,14,2,14,2,",
        "14,2,14,2,14,2,14,2,14,2,3,1,15,3,1,15,3,1,15,3,1,15,3,1,15,3,1,15,3,1,15,3,1,15,3,1,15,3,1,15,3,1,",
        "15,3,1,15,3,1,15,3,1,15,3,1,15,3,1,15,3,1,15,3,1,15,3,1,15,3,1,15,3,1,15,3,1,15,3,1,15,3,1,15,3,1,",
        "15,3,1,15,3,1,15,3,1,15,3,1,15,3,1,15,3,1,15,3,1,15,3,1,15,3,1,15,3,1,15,3,1,15,3,1,15,3,1,15,3,1,",
        "15,3,1,15,3,1,15,3,1,15,3,1,15,3,1,15,3,1,15,3,1,15,3,1,15,3,1,15,3,1,15,3,1,15,3,1,15,3,1,15,3,1,",
        "15,3,1,15,3,1,15,3,1,15,3,1,15,3,1,15,3,1,15,3,1,15,3,1,15,3,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,",
        "0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,5,5,5,5,5,5,5,5,",
        "5,5,5,5,5,5,5,5,5,5,5,5,5,5,5,5,5,5,5,5,5,5,5,5,5,5,5,5,5,5,5,5,5,5,5,5,5,5,5,5,5,5,5,5,5,5,5,5,5,5,",
        "5,5,5,4,4,4,4,4,4,4,4,4,4,4,4,4,4,4,4,4,4,4,4,4,4,4,4,4,4,4,4,4,4,4,4,4,4,4,4,4,4,4,4,4,4,4,4,4,4,4,",
        "4,4,4,4,4,4,4,4,4,4,4,4,4,4,10,10,10,10,10,10,10,10,10,10,10,10,10,10,10,10,10,10,10,10,10,10,10,10,",
        "10,10,10,10,10,10,10,10,10,10,10,10,10,10,10,10,10,10,10,10,10,10,10,10,10,10,10,10,10,10,10,10,10,",
        "10,10,10,10,",
        ]
        .concat()
        .split(',')
        .filter(|t| !t.is_empty())
        .map(|t| t.parse().unwrap())
        .collect();
        let PhpValue::Array(sorted) = php_sort(&NoObjectStrings, &list(given)).unwrap() else {
            panic!("an array");
        };
        let got: Vec<usize> = sorted
            .iter()
            .map(|(_, v)| pool.iter().position(|p| p == v).unwrap())
            .collect();
        assert_eq!(got, want);
    }

    #[test]
    fn sort_orders_mixed_strings_as_php_8() {
        let sorted = |values: Vec<PhpValue>| php_sort(&NoObjectStrings, &list(values)).unwrap();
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

    #[test]
    fn array_unique_of_one_converts_nothing() {
        // PHP 8.5.12: `array_unique( [ new stdClass ] )` answers the array; with two entries it converts each.
        let object = PhpValue::Object {
            class: "stdClass".into(),
            properties: Vec::new(),
        };
        let one = vec![(PhpKey::Int(0), object.clone())];
        assert_eq!(array_unique(&NoObjectStrings, &one).unwrap(), one);
        let two = vec![(PhpKey::Int(0), object), (PhpKey::Int(1), PhpValue::Int(1))];
        assert!(matches!(
            array_unique(&NoObjectStrings, &two),
            Err(QueryError::Thrown { message, .. }) if message == "Object of class stdClass could not be converted to string"
        ));
    }

    /// `class S { function __toString(): string { return $this->t; } }`, and one whose `__toString()` throws.
    struct Stringables;

    impl ObjectStrings for Stringables {
        fn to_string(&self, object: &PhpValue) -> Result<Option<Vec<u8>>, QueryError> {
            match object {
                PhpValue::Object { class, properties } if class == "S" => {
                    Ok(Some(to_php_string(&properties[0].1)))
                }
                PhpValue::Object { class, .. } if class == "Throws" => Err(QueryError::Thrown {
                    class: "RuntimeException".into(),
                    message: "no string".into(),
                }),
                _ => Ok(None),
            }
        }
    }

    fn stringable(text: &str) -> PhpValue {
        PhpValue::Object {
            class: "S".into(),
            properties: vec![(PhpKey::Str(b"t".to_vec()), string(text))],
        }
    }

    fn object(class: &str, properties: Vec<(&str, PhpValue)>) -> PhpValue {
        PhpValue::Object {
            class: class.into(),
            properties: properties
                .into_iter()
                .map(|(k, v)| (PhpKey::Str(k.as_bytes().to_vec()), v))
                .collect(),
        }
    }

    #[test]
    fn objects_compare_as_php_8_5_does() {
        // PHP 8.5.12: `$o <=> $v`, `$v <=> $o` and `$o == $v` for a stdClass, S("m") and S("5").
        let values = [
            ("a", string("a")),
            ("z", string("z")),
            ("5", string("5")),
            ("''", string("")),
            ("0", PhpValue::Int(0)),
            ("1", PhpValue::Int(1)),
            ("2", PhpValue::Int(2)),
            ("1.5", PhpValue::Float(1.5)),
            ("null", PhpValue::Null),
            ("true", PhpValue::Bool(true)),
            ("false", PhpValue::Bool(false)),
            ("[]", list(vec![])),
            ("[1]", list(vec![PhpValue::Int(1)])),
        ];
        let objects = [
            (
                "std",
                object("stdClass", vec![]),
                [1, 1, 1, 1, 1, 0, -1, -1, 1, 0, 1, 1, 1],
            ),
            (
                "S(m)",
                stringable("m"),
                [1, -1, 1, 1, 1, 0, -1, -1, 1, 0, 1, 1, 1],
            ),
            (
                "S(5)",
                stringable("5"),
                [-1, -1, 0, 1, 1, 0, -1, -1, 1, 0, 1, 1, 1],
            ),
        ];
        let int = |o: Ordering| o as i8;
        for (name, object, want) in &objects {
            for ((value_name, value), want) in values.iter().zip(want) {
                let forward = spaceship(&Stringables, object, value).unwrap();
                let back = spaceship(&Stringables, value, object).unwrap();
                assert_eq!(int(forward), *want, "{name} <=> {value_name}");
                assert_eq!(int(back), -*want, "{value_name} <=> {name}");
                assert_eq!(
                    crate::php::loosely_equal(&Stringables, object, value).unwrap(),
                    *want == 0,
                    "{name} == {value_name}"
                );
            }
        }
        assert!(crate::php::loosely_equal(&Stringables, &stringable("5"), &string("05")).unwrap());
        // Two objects: of one class by their properties, of two classes uncomparable (1 both ways).
        let a = object("stdClass", vec![("a", PhpValue::Int(1))]);
        let b = object("stdClass", vec![("a", PhpValue::Int(2))]);
        let c = object("stdClass", vec![("b", PhpValue::Int(1))]);
        let d = object(
            "stdClass",
            vec![("a", PhpValue::Int(1)), ("b", PhpValue::Int(2))],
        );
        let cmp = |x: &PhpValue, y: &PhpValue| int(spaceship(&Stringables, x, y).unwrap());
        assert_eq!(
            [
                cmp(&a, &b),
                cmp(&b, &a),
                cmp(&a, &c),
                cmp(&c, &a),
                cmp(&a, &d),
                cmp(&d, &a)
            ],
            [-1, 1, 1, 1, -1, 1]
        );
        assert_eq!(cmp(&stringable("a"), &stringable("b")), -1);
        let std = object("stdClass", vec![]);
        assert_eq!(
            (cmp(&stringable("m"), &std), cmp(&std, &stringable("m"))),
            (1, 1)
        );
        // An array holding a Stringable compares it the same way: `[ S("m") ] <=> [ "a" ]` is 1.
        assert_eq!(
            cmp(&list(vec![stringable("m")]), &list(vec![string("a")])),
            1
        );
        assert_eq!(
            cmp(&list(vec![string("a")]), &list(vec![stringable("m")])),
            -1
        );
    }

    #[test]
    fn sort_with_objects_is_php_8_5s() {
        // PHP 8.5.12: `sort( $a )` of each.
        let sorted = |values: Vec<PhpValue>| php_sort(&Stringables, &list(values)).unwrap();
        assert_eq!(
            sorted(vec![string("z"), stringable("m"), string("a")]),
            list(vec![string("a"), stringable("m"), string("z")])
        );
        let std = object("stdClass", vec![]);
        assert_eq!(
            sorted(vec![
                string("z"),
                std.clone(),
                string("a"),
                PhpValue::Int(1)
            ]),
            list(vec![string("a"), string("z"), std, PhpValue::Int(1)])
        );
        assert_eq!(
            sorted(vec![
                PhpValue::Int(3),
                stringable("2"),
                string("10"),
                stringable("b"),
                PhpValue::Null,
                string("a"),
            ]),
            list(vec![
                PhpValue::Null,
                stringable("2"),
                PhpValue::Int(3),
                string("10"),
                string("a"),
                stringable("b"),
            ])
        );
        // A `__toString()` that throws is the sort's error.
        let thrown = php_sort(
            &Stringables,
            &list(vec![string("a"), object("Throws", vec![])]),
        );
        assert!(
            matches!(thrown, Err(QueryError::Thrown { message, .. }) if message == "no string")
        );
    }
}
