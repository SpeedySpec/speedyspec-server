//! PHP's natural-order comparison, as `_sort_uname_callback()` and `get_dropins()`'s `uksort()` use it, and PHP 8's
//! standard comparison, as `sort()` uses it.

use std::cmp::Ordering;

use speedyspec_php_serialize::semantics::{is_empty, to_php_string};
use speedyspec_php_serialize::{PhpKey, PhpValue};

/// PHP's `zend_sort()` (Zend/zend_sort.c): insertion sort up to 16 elements (sorting networks up to 5), else a
/// quicksort whose pivot is the median of 3 (or of 5 from 1024 elements), recursing into the smaller side. Ported
/// index for index, so an inconsistent comparison (PHP's `<=>` is not transitive across numeric and non-numeric
/// strings) gives PHP's order and never panics.
pub(crate) fn zend_sort<T>(v: &mut [T], cmp: &mut impl FnMut(&T, &T) -> Ordering) {
    sort_range(v, 0, v.len(), cmp);
}

/// `cmp( a, b ) > 0`.
fn gt<T>(v: &[T], a: usize, b: usize, cmp: &mut impl FnMut(&T, &T) -> Ordering) -> bool {
    cmp(&v[a], &v[b]) == Ordering::Greater
}

fn sort2<T>(v: &mut [T], a: usize, b: usize, cmp: &mut impl FnMut(&T, &T) -> Ordering) {
    if gt(v, a, b, cmp) {
        v.swap(a, b);
    }
}

fn sort3<T>(v: &mut [T], a: usize, b: usize, c: usize, cmp: &mut impl FnMut(&T, &T) -> Ordering) {
    if !gt(v, a, b, cmp) {
        if !gt(v, b, c, cmp) {
            return;
        }
        v.swap(b, c);
        if gt(v, a, b, cmp) {
            v.swap(a, b);
        }
        return;
    }
    if !gt(v, c, b, cmp) {
        v.swap(a, c);
        return;
    }
    v.swap(a, b);
    if gt(v, b, c, cmp) {
        v.swap(b, c);
    }
}

fn sort4<T>(v: &mut [T], [a, b, c, d]: [usize; 4], cmp: &mut impl FnMut(&T, &T) -> Ordering) {
    sort3(v, a, b, c, cmp);
    if gt(v, c, d, cmp) {
        v.swap(c, d);
        if gt(v, b, c, cmp) {
            v.swap(b, c);
            if gt(v, a, b, cmp) {
                v.swap(a, b);
            }
        }
    }
}

fn sort5<T>(v: &mut [T], [a, b, c, d, e]: [usize; 5], cmp: &mut impl FnMut(&T, &T) -> Ordering) {
    sort4(v, [a, b, c, d], cmp);
    if gt(v, d, e, cmp) {
        v.swap(d, e);
        if gt(v, c, d, cmp) {
            v.swap(c, d);
            if gt(v, b, c, cmp) {
                v.swap(b, c);
                if gt(v, a, b, cmp) {
                    v.swap(a, b);
                }
            }
        }
    }
}

/// `swp( k, k - 1 )` from `i` down to `j`: moves the element at `i` to `j`.
fn shift<T>(v: &mut [T], j: usize, i: usize) {
    v[j..=i].rotate_right(1);
}

/// `zend_insert_sort()` over `n` elements from `start`.
fn insert_sort<T>(v: &mut [T], start: usize, n: usize, cmp: &mut impl FnMut(&T, &T) -> Ordering) {
    match n {
        0 | 1 => {}
        2 => sort2(v, start, start + 1, cmp),
        3 => sort3(v, start, start + 1, start + 2, cmp),
        4 => sort4(v, [start, start + 1, start + 2, start + 3], cmp),
        5 => sort5(v, [start, start + 1, start + 2, start + 3, start + 4], cmp),
        _ => {
            let end = start + n;
            let sentry = start + 6;
            for i in start + 1..sentry {
                let mut j = i - 1;
                if !gt(v, j, i, cmp) {
                    continue;
                }
                while j != start {
                    j -= 1;
                    if !gt(v, j, i, cmp) {
                        j += 1;
                        break;
                    }
                }
                shift(v, j, i);
            }
            for i in sentry..end {
                let mut j = i - 1;
                if !gt(v, j, i, cmp) {
                    continue;
                }
                loop {
                    j -= 2;
                    if !gt(v, j, i, cmp) {
                        j += 1;
                        if !gt(v, j, i, cmp) {
                            j += 1;
                        }
                        break;
                    }
                    if j == start {
                        break;
                    }
                    if j == start + 1 {
                        j -= 1;
                        if gt(v, i, j, cmp) {
                            j += 1;
                        }
                        break;
                    }
                }
                shift(v, j, i);
            }
        }
    }
}

/// `zend_sort()` over `n` elements from `base`.
fn sort_range<T>(
    v: &mut [T],
    mut base: usize,
    mut n: usize,
    cmp: &mut impl FnMut(&T, &T) -> Ordering,
) {
    loop {
        if n <= 16 {
            insert_sort(v, base, n, cmp);
            return;
        }
        let start = base;
        let end = start + n;
        let offset = n >> 1;
        let pivot = start + offset;
        if n >> 10 != 0 {
            let delta = offset >> 1;
            sort5(
                v,
                [start, start + delta, pivot, pivot + delta, end - 1],
                cmp,
            );
        } else {
            sort3(v, start, pivot, end - 1, cmp);
        }
        v.swap(start + 1, pivot);
        let pivot = start + 1;
        let mut i = pivot + 1;
        let mut j = end - 1;
        'done: loop {
            while gt(v, pivot, i, cmp) {
                i += 1;
                if i == j {
                    break 'done;
                }
            }
            j -= 1;
            if j == i {
                break 'done;
            }
            while gt(v, j, pivot, cmp) {
                j -= 1;
                if j == i {
                    break 'done;
                }
            }
            v.swap(i, j);
            i += 1;
            if i == j {
                break 'done;
            }
        }
        v.swap(pivot, i - 1);
        if (i - 1) - start < end - i {
            sort_range(v, start, i - start - 1, cmp);
            base = i;
            n = end - i;
        } else {
            sort_range(v, i, end - i, cmp);
            n = i - start - 1;
        }
    }
}

/// A numeric string's value, as `is_numeric_string()` reads it.
#[derive(Debug, Clone, Copy)]
enum Number {
    Int(i64),
    Float(f64),
}

impl Number {
    fn as_f64(self) -> f64 {
        match self {
            Number::Int(i) => i as f64,
            Number::Float(f) => f,
        }
    }
}

/// PHP 8's `is_numeric_string()`: optional leading and trailing whitespace around a sign, digits with an optional
/// fraction, and an optional exponent. Digits alone that fit an int are an int; anything else a float.
fn numeric_string(bytes: &[u8]) -> Option<Number> {
    let ws = |c: &u8| matches!(c, b' ' | b'\t' | b'\n' | b'\r' | 0x0b | 0x0c);
    let start = bytes.iter().position(|c| !ws(c))?;
    let end = bytes.iter().rposition(|c| !ws(c))? + 1;
    let s = &bytes[start..end];
    let mut i = usize::from(matches!(s.first(), Some(b'+' | b'-')));
    let digits = |i: &mut usize| {
        let from = *i;
        while s.get(*i).is_some_and(u8::is_ascii_digit) {
            *i += 1;
        }
        *i - from
    };
    let mut whole = digits(&mut i);
    let mut integer = true;
    if s.get(i) == Some(&b'.') {
        i += 1;
        integer = false;
        whole += digits(&mut i);
    }
    if whole == 0 {
        return None;
    }
    if matches!(s.get(i), Some(b'e' | b'E')) {
        let mut j = i + 1;
        if matches!(s.get(j), Some(b'+' | b'-')) {
            j += 1;
        }
        if digits(&mut j) > 0 {
            i = j;
            integer = false;
        }
    }
    if i != s.len() {
        return None;
    }
    let text = std::str::from_utf8(s).ok()?;
    if integer && let Ok(n) = text.parse::<i64>() {
        return Some(Number::Int(n));
    }
    text.parse::<f64>().ok().map(Number::Float)
}

fn compare_numbers(a: Number, b: Number) -> Ordering {
    match (a, b) {
        (Number::Int(a), Number::Int(b)) => a.cmp(&b),
        // ZEND_THREEWAY_COMPARE: NAN compares as greater.
        (a, b) => a
            .as_f64()
            .partial_cmp(&b.as_f64())
            .unwrap_or(Ordering::Greater),
    }
}

/// `zend_binary_strcmp()`.
fn binary_strcmp(a: &[u8], b: &[u8]) -> Ordering {
    a.cmp(b)
}

/// A number compared with a string: numerically when the string is numeric, else as the number's text.
fn compare_number_to_string(n: Number, s: &[u8]) -> Ordering {
    match numeric_string(s) {
        Some(m) => compare_numbers(n, m),
        None => {
            let text = match n {
                Number::Int(i) => to_php_string(&PhpValue::Int(i)),
                Number::Float(f) => to_php_string(&PhpValue::Float(f)),
            };
            binary_strcmp(&text, s)
        }
    }
}

fn truthy(value: &PhpValue) -> bool {
    !is_empty(value)
}

/// PHP 8's `zend_compare()` (the `<=>` operator), as `sort()`'s default `SORT_REGULAR` uses it, for the values the
/// active plugins option can hold; `None` for an object, which Rust can't compare.
pub(crate) fn php_compare(a: &PhpValue, b: &PhpValue) -> Option<Ordering> {
    use PhpValue::{Array, Bool, Float, Int, Null, Str};
    let number = |v: &PhpValue| match v {
        Int(i) => Some(Number::Int(*i)),
        Float(f) => Some(Number::Float(*f)),
        _ => None,
    };
    Some(match (a, b) {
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
        (Str(x), Str(y)) => match (numeric_string(x), numeric_string(y)) {
            (Some(m), Some(n)) => compare_numbers(m, n),
            _ => binary_strcmp(x, y),
        },
        (Int(_) | Float(_), Int(_) | Float(_)) => compare_numbers(number(a)?, number(b)?),
        (Int(_) | Float(_), Str(s)) => compare_number_to_string(number(a)?, s),
        (Str(s), Int(_) | Float(_)) => compare_number_to_string(number(b)?, s).reverse(),
        (Array(x), Array(y)) => compare_arrays(x, y)?,
        (Null | Bool(false), other) if !is_object(other) => {
            if truthy(other) {
                Ordering::Less
            } else {
                Ordering::Equal
            }
        }
        (Bool(true), other) if !is_object(other) => {
            if truthy(other) {
                Ordering::Equal
            } else {
                Ordering::Greater
            }
        }
        (other, Null | Bool(false)) if !is_object(other) => {
            if truthy(other) {
                Ordering::Greater
            } else {
                Ordering::Equal
            }
        }
        (other, Bool(true)) if !is_object(other) => {
            if truthy(other) {
                Ordering::Equal
            } else {
                Ordering::Less
            }
        }
        (Array(_), Int(_) | Float(_) | Str(_)) => Ordering::Greater,
        (Int(_) | Float(_) | Str(_), Array(_)) => Ordering::Less,
        _ => return None,
    })
}

fn is_object(value: &PhpValue) -> bool {
    !matches!(
        value,
        PhpValue::Null
            | PhpValue::Bool(_)
            | PhpValue::Int(_)
            | PhpValue::Float(_)
            | PhpValue::Str(_)
            | PhpValue::Array(_)
    )
}

/// `zend_compare_arrays()`: the shorter array is smaller; otherwise each of the first array's entries against the
/// second's entry under the same key, the first difference deciding, and a key the second lacks making the first
/// greater.
fn compare_arrays(a: &[(PhpKey, PhpValue)], b: &[(PhpKey, PhpValue)]) -> Option<Ordering> {
    if a.len() != b.len() {
        return Some(a.len().cmp(&b.len()));
    }
    for (key, value) in a {
        let Some((_, other)) = b.iter().find(|(k, _)| k == key) else {
            return Some(Ordering::Greater);
        };
        match php_compare(value, other)? {
            Ordering::Equal => {}
            order => return Some(order),
        }
    }
    Some(Ordering::Equal)
}

/// PHP's `strnatcasecmp()`: `strnatcmp_ex( $a, $b, true )` from `ext/standard/strnatcmp.c`, over bytes.
///
/// Leading zeros of the whole string are skipped, whitespace runs are skipped, digit runs compare by value (or
/// left-aligned when either starts with `0`), and other bytes compare after ASCII `toupper()` (PHP 8 runs in the
/// `C` locale). Reading one past the end sees PHP's terminating NUL, as the C code does.
pub fn strnatcasecmp(a: impl AsRef<[u8]>, b: impl AsRef<[u8]>) -> Ordering {
    natural(a.as_ref(), b.as_ref())
}

/// The byte at `i`, or the terminating NUL at and past the end.
fn at(s: &[u8], i: usize) -> u8 {
    s.get(i).copied().unwrap_or(0)
}

/// C's `isspace()` in the `C` locale.
fn is_space(c: u8) -> bool {
    matches!(c, b' ' | b'\t' | b'\n' | 0x0b | 0x0c | b'\r')
}

/// A digit at `i`, before the end.
fn digit_at(s: &[u8], i: usize) -> bool {
    i < s.len() && s[i].is_ascii_digit()
}

/// `compare_right()`: the longest run of digits wins; on equal length, the first difference.
fn compare_right(a: &[u8], ai: &mut usize, b: &[u8], bi: &mut usize) -> Ordering {
    let mut bias = Ordering::Equal;
    loop {
        let (da, db) = (digit_at(a, *ai), digit_at(b, *bi));
        match (da, db) {
            (false, false) => return bias,
            (false, true) => return Ordering::Less,
            (true, false) => return Ordering::Greater,
            (true, true) => {
                if bias == Ordering::Equal {
                    bias = a[*ai].cmp(&b[*bi]);
                }
            }
        }
        *ai += 1;
        *bi += 1;
    }
}

/// `compare_left()`: left-aligned (fractional) digits, the first difference wins.
fn compare_left(a: &[u8], ai: &mut usize, b: &[u8], bi: &mut usize) -> Ordering {
    loop {
        let (da, db) = (digit_at(a, *ai), digit_at(b, *bi));
        match (da, db) {
            (false, false) => return Ordering::Equal,
            (false, true) => return Ordering::Less,
            (true, false) => return Ordering::Greater,
            (true, true) => match a[*ai].cmp(&b[*bi]) {
                Ordering::Equal => {}
                other => return other,
            },
        }
        *ai += 1;
        *bi += 1;
    }
}

fn natural(a: &[u8], b: &[u8]) -> Ordering {
    if a.is_empty() || b.is_empty() {
        return a.len().cmp(&b.len());
    }
    let (mut ai, mut bi) = (0usize, 0usize);
    let (mut ca, mut cb) = (a[0], b[0]);

    // Skip over leading zeros.
    while ca == b'0' && ai + 1 < a.len() && a[ai + 1].is_ascii_digit() {
        ai += 1;
        ca = a[ai];
    }
    while cb == b'0' && bi + 1 < b.len() && b[bi + 1].is_ascii_digit() {
        bi += 1;
        cb = b[bi];
    }

    loop {
        // Skip consecutive whitespace.
        while is_space(ca) {
            ai += 1;
            ca = at(a, ai);
        }
        while is_space(cb) {
            bi += 1;
            cb = at(b, bi);
        }

        // Process a run of digits.
        if ca.is_ascii_digit() && cb.is_ascii_digit() {
            let fractional = ca == b'0' || cb == b'0';
            let result = if fractional {
                compare_left(a, &mut ai, b, &mut bi)
            } else {
                compare_right(a, &mut ai, b, &mut bi)
            };
            if result != Ordering::Equal {
                return result;
            }
            match (ai == a.len(), bi == b.len()) {
                (true, true) => return Ordering::Equal,
                (true, false) => return Ordering::Less,
                (false, true) => return Ordering::Greater,
                (false, false) => {
                    ca = a[ai];
                    cb = b[bi];
                }
            }
        }

        match ca.to_ascii_uppercase().cmp(&cb.to_ascii_uppercase()) {
            Ordering::Equal => {}
            other => return other,
        }

        ai += 1;
        bi += 1;
        match (ai >= a.len(), bi >= b.len()) {
            (true, true) => return Ordering::Equal,
            (true, false) => return Ordering::Less,
            (false, true) => return Ordering::Greater,
            (false, false) => {}
        }
        ca = a[ai];
        cb = b[bi];
    }
}
