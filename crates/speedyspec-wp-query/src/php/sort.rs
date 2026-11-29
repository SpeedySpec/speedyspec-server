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
/// as greater, as it does NaN: `ZEND_UNCOMPARABLE`); an array is greater than any other value but a bool or null.
/// Object comparison is not ported: an object is always greater.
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

/// `sort( $array )` (PHP 8.5, `SORT_REGULAR`): the values ordered as `zend_hash_sort()` orders them, and re-keyed
/// `0, 1, …`. The comparison is `<=>` with PHP 8's stable tiebreak (equal values by their original position,
/// `stable_sort_fallback()`), and the algorithm is `zend_sort()`'s own (Zend/zend_sort.c), so where `<=>` is not
/// transitive (`"9" < "1e1" < "1f" < "9"`) the order is PHP's exact one, not just some valid one. A value that is not
/// an array is answered as it is (PHP's `TypeError` is the caller's to raise where WordPress could reach it).
pub(crate) fn php_sort(value: &PhpValue) -> PhpValue {
    let PhpValue::Array(items) = value else {
        return value.clone();
    };
    let mut entries: Vec<(usize, PhpValue)> =
        items.iter().map(|(_, v)| v.clone()).enumerate().collect();
    let greater = |a: &(usize, PhpValue), b: &(usize, PhpValue)| match spaceship(&a.1, &b.1) {
        Ordering::Greater => true,
        Ordering::Less => false,
        Ordering::Equal => a.0 > b.0,
    };
    zend_sort(&mut entries, &greater);
    super::list(entries.into_iter().map(|(_, v)| v).collect())
}

/// `cmp( a, b ) > 0` over two slots of the slice.
type Greater<'a, T> = &'a dyn Fn(&T, &T) -> bool;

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
fn zend_sort<T>(mut v: &mut [T], gt: Greater<'_, T>) {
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
                php_sort(&list(given.clone())),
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
        let PhpValue::Array(sorted) = php_sort(&list(given)) else {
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
}
