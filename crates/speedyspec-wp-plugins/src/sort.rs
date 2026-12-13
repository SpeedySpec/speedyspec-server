//! PHP's natural-order comparison, as `_sort_uname_callback()` and `get_dropins()`'s `uksort()` use it.

use std::cmp::Ordering;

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
