//! PHP's `version_compare()` and WordPress's `is_wp_version_compatible()` and `is_php_version_compatible()`
//! (wp-includes/functions.php, WordPress 7.2-RC2).
//!
//! `version_compare()` follows `ext/standard/versioning.c`: both versions are canonicalized (`-`, `_`, `+` and any
//! other non-alphanumeric become `.`, and a `.` goes between a digit and a non-digit), then compared part by part:
//! numbers as numbers, the special forms in the order `dev` < `alpha`/`a` < `beta`/`b` < `RC`/`rc` < a number <
//! `pl`/`p`. An empty version is the smallest. A version that starts with `#` is not canonicalized, as in PHP. As in
//! PHP 8.5, canonicalizing drops a trailing `.` (`1-` is `1`).

use std::cmp::Ordering;

/// PHP's two-argument `version_compare( $a, $b )`, as an ordering (`-1`, `0`, `1`).
///
/// Like PHP, which reads C strings, each version ends at its first NUL byte.
#[must_use]
pub fn version_compare(a: &str, b: &str) -> Ordering {
    sign(c_string(a.as_bytes()), c_string(b.as_bytes())).cmp(&0)
}

/// `is_wp_version_compatible( $required )` against `wp_version` (`wp_get_wp_version()`): the version's `-alpha`,
/// `-RC1` or other suffix is dropped, a trimmed requirement with more than one `.` that ends in `.0` loses that
/// `.0`, and an empty requirement (`''` or `'0'`) is always met.
#[must_use]
pub fn is_wp_version_compatible(required: &str, wp_version: &str) -> bool {
    // list( $version ) = explode( '-', $wp_version );
    let version = wp_version.split('-').next().unwrap_or("");
    let trimmed = php_trim(required);
    let required = if trimmed.matches('.').count() > 1 && trimmed.ends_with(".0") {
        &trimmed[..trimmed.len() - 2]
    } else {
        required
    };
    is_version_compatible(required, version)
}

/// `is_php_version_compatible( $required )` against `php_version` (`PHP_VERSION`).
#[must_use]
pub fn is_php_version_compatible(required: &str, php_version: &str) -> bool {
    is_version_compatible(required, php_version)
}

/// `empty( $required ) || version_compare( $current, $required, '>=' )`, the test both compatibility checks end in.
#[must_use]
pub fn is_version_compatible(required: &str, current: &str) -> bool {
    required.is_empty() || required == "0" || version_compare(current, required) != Ordering::Less
}

/// PHP's `trim()` with its default characters: space, `\t`, `\n`, `\r`, NUL and `\v`.
pub(crate) fn php_trim(s: &str) -> &str {
    s.trim_matches([' ', '\t', '\n', '\r', '\0', '\x0b'])
}

/// The bytes up to the first NUL, as C reads a string.
fn c_string(bytes: &[u8]) -> &[u8] {
    bytes
        .iter()
        .position(|c| *c == 0)
        .map_or(bytes, |at| &bytes[..at])
}

/// `php_version_compare()`: -1, 0 or 1.
fn sign(a: &[u8], b: &[u8]) -> i32 {
    if a.is_empty() || b.is_empty() {
        return match (a.is_empty(), b.is_empty()) {
            (true, true) => 0,
            (false, _) => 1,
            _ => -1,
        };
    }
    let a = canonical(a);
    let b = canonical(b);
    let (mut p1, mut p2): (&[u8], &[u8]) = (&a, &b);
    // n1 and n2: whether the part just read was followed by a `.`.
    let (mut n1, mut n2) = (true, true);
    let mut compare = 0;
    while !p1.is_empty() && !p2.is_empty() && n1 && n2 {
        let (part1, rest1) = split_dot(p1);
        let (part2, rest2) = split_dot(p2);
        n1 = rest1.is_some();
        n2 = rest2.is_some();
        let digit = |part: &[u8]| part.first().is_some_and(u8::is_ascii_digit);
        compare = match (digit(part1), digit(part2)) {
            (true, true) => strtol(part1).cmp(&strtol(part2)) as i32,
            (false, false) => special_form_sign(part1, part2),
            (true, false) => special_form_sign(b"#N#", part2),
            (false, true) => special_form_sign(part1, b"#N#"),
        };
        if compare != 0 {
            break;
        }
        if let Some(rest) = rest1 {
            p1 = rest;
        }
        if let Some(rest) = rest2 {
            p2 = rest;
        }
    }
    if compare == 0 {
        if n1 {
            compare = if p1.first().is_some_and(u8::is_ascii_digit) {
                1
            } else {
                sign(p1, b"#N#")
            };
        } else if n2 {
            compare = if p2.first().is_some_and(u8::is_ascii_digit) {
                -1
            } else {
                sign(b"#N#", p2)
            };
        }
    }
    compare
}

/// PHP 8.5's `php_canonicalize_version()`, skipped for a version that starts with `#` as `php_version_compare()` skips it.
fn canonical(version: &[u8]) -> Vec<u8> {
    if version[0] == b'#' {
        return version.to_vec();
    }
    let is_digit = |c: u8| c.is_ascii_digit();
    let is_non_digit = |c: u8| !c.is_ascii_digit() && c != b'.';
    let dot = |out: &mut Vec<u8>| {
        if out.last() != Some(&b'.') {
            out.push(b'.');
        }
    };
    let mut out = vec![version[0]];
    let mut last = version[0];
    for &c in &version[1..] {
        if matches!(c, b'-' | b'_' | b'+') {
            dot(&mut out);
        } else if (is_non_digit(last) && is_digit(c)) || (is_digit(last) && is_non_digit(c)) {
            dot(&mut out);
            out.push(c);
        } else if !c.is_ascii_alphanumeric() {
            dot(&mut out);
        } else {
            out.push(c);
        }
        last = c;
    }
    // PHP 8.5 drops an empty last component (a trailing `.`).
    if out.last() == Some(&b'.') {
        out.pop();
    }
    out
}

/// The part up to the first `.`, and what follows that `.` (`None` without one).
fn split_dot(version: &[u8]) -> (&[u8], Option<&[u8]>) {
    match version.iter().position(|c| *c == b'.') {
        Some(at) => (&version[..at], Some(&version[at + 1..])),
        None => (version, None),
    }
}

/// `strtol( $part, NULL, 10 )` of a part that starts with a digit, saturating at `LONG_MAX` as `strtol()` does.
fn strtol(part: &[u8]) -> i64 {
    part.iter()
        .take_while(|c| c.is_ascii_digit())
        .fold(0i64, |n, c| {
            n.saturating_mul(10).saturating_add(i64::from(c - b'0'))
        })
}

/// `compare_special_version_forms()`: each form's order by the first special form it starts with, -1 for none.
fn special_form_sign(a: &[u8], b: &[u8]) -> i32 {
    const FORMS: [(&[u8], i32); 10] = [
        (b"dev", 0),
        (b"alpha", 1),
        (b"a", 1),
        (b"beta", 2),
        (b"b", 2),
        (b"RC", 3),
        (b"rc", 3),
        (b"#", 4),
        (b"pl", 5),
        (b"p", 5),
    ];
    let order = |form: &[u8]| {
        FORMS
            .iter()
            .find(|(name, _)| form.starts_with(name))
            .map_or(-1, |(_, order)| *order)
    };
    (order(a) - order(b)).signum()
}
