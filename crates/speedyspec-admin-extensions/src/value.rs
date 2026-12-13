//! PHP's casts over the operation [`Value`], and the contracts' PHP values made operation values at the port edge.

use speedyspec_operation_contracts::Value;
use speedyspec_php_serialize::{PhpKey, PhpValue};

/// A PHP value a contract answered (a `plugins_api()` answer, a `WP_Error`'s data) as the routes answer it, the way
/// `json_encode()` writes it: an object is always a map; an array is a list when its keys are `0..n` in order (the
/// empty array too), otherwise a map with its keys as strings. Strings that are not UTF-8 are read lossily. What JSON
/// cannot carry (a `Serializable` payload, an enum case, a reference to another slot) is `null`.
pub fn php_value(value: &PhpValue) -> Value {
    match value {
        PhpValue::Null => Value::Null,
        PhpValue::Bool(b) => Value::Bool(*b),
        PhpValue::Int(i) => Value::Int(*i),
        PhpValue::Float(f) => Value::Float(*f),
        PhpValue::Str(bytes) => Value::String(String::from_utf8_lossy(bytes).into_owned()),
        PhpValue::Array(entries) if is_list(entries) => {
            Value::List(entries.iter().map(|(_, v)| php_value(v)).collect())
        }
        PhpValue::Array(entries)
        | PhpValue::Object {
            properties: entries,
            ..
        } => Value::Map(
            entries
                .iter()
                .map(|(k, v)| (key_string(k), php_value(v)))
                .collect(),
        ),
        PhpValue::Custom { .. }
        | PhpValue::Enum { .. }
        | PhpValue::Ref(_)
        | PhpValue::ObjectRef(_) => Value::Null,
    }
}

/// Whether an array's keys are `0, 1, …` in order (`array_is_list()`).
fn is_list(entries: &[(PhpKey, PhpValue)]) -> bool {
    entries
        .iter()
        .enumerate()
        .all(|(i, (k, _))| matches!(k, PhpKey::Int(n) if usize::try_from(*n) == Ok(i)))
}

fn key_string(key: &PhpKey) -> String {
    match key {
        PhpKey::Int(i) => i.to_string(),
        PhpKey::Str(bytes) => String::from_utf8_lossy(bytes).into_owned(),
    }
}

/// `(string) $value` for a scalar (`is_scalar()`); `None` for anything else.
pub(crate) fn scalar_string(value: &Value) -> Option<String> {
    match value {
        Value::Bool(true) => Some("1".into()),
        Value::Bool(false) => Some(String::new()),
        Value::Int(i) => Some(i.to_string()),
        Value::Float(f) => Some(float_string(*f)),
        Value::String(s) => Some(s.clone()),
        _ => None,
    }
}

/// `(string) $float`: `precision` (14) significant digits, in exponent form below `1.0E-4` and from `1.0E+14`.
pub(crate) fn float_string(f: f64) -> String {
    const PRECISION: i32 = 14;
    if f.is_nan() {
        return "NAN".into();
    }
    if f.is_infinite() {
        return if f > 0.0 { "INF" } else { "-INF" }.into();
    }
    if f == 0.0 {
        return if f.is_sign_negative() { "-0" } else { "0" }.into();
    }
    let sci = format!("{:.*e}", (PRECISION - 1) as usize, f.abs());
    let (mantissa, exp) = sci.split_once('e').expect("an exponent");
    let exp: i32 = exp.parse().expect("an integer exponent");
    let digits = mantissa.replace('.', "");
    let digits = digits.trim_end_matches('0');
    let sign = if f < 0.0 { "-" } else { "" };
    let n = digits.len() as i32;
    if !(-4..PRECISION).contains(&exp) {
        let fraction = if n > 1 { &digits[1..] } else { "0" };
        let exp_sign = if exp < 0 { '-' } else { '+' };
        return format!("{sign}{}.{fraction}E{exp_sign}{}", &digits[..1], exp.abs());
    }
    let body = if exp < 0 {
        format!("0.{}{digits}", "0".repeat((-exp - 1) as usize))
    } else if n > exp + 1 {
        let point = (exp + 1) as usize;
        format!("{}.{}", &digits[..point], &digits[point..])
    } else {
        format!("{digits}{}", "0".repeat((exp + 1 - n) as usize))
    };
    format!("{sign}{body}")
}

/// `(int) $string`: the integer of its numeric prefix (`"3abc"` is 3, `"1e3"` is 1000, `"2.9"` is 2), 0 when there is
/// none; an integer prefix past `i64` saturates.
pub(crate) fn int_of(s: &str) -> i64 {
    let s = s.trim_start_matches([' ', '\t', '\n', '\r', '\x0b', '\x0c']);
    let bytes = s.as_bytes();
    let digits = |from: usize| {
        bytes[from.min(bytes.len())..]
            .iter()
            .take_while(|b| b.is_ascii_digit())
            .count()
    };
    let mut end = usize::from(matches!(bytes.first(), Some(b'+' | b'-')));
    let whole = digits(end);
    end += whole;
    let mut float = false;
    if bytes.get(end) == Some(&b'.') {
        let fraction = digits(end + 1);
        if whole + fraction > 0 {
            float = true;
            end += 1 + fraction;
        }
    }
    if end == 0 || (whole == 0 && !float) {
        return 0;
    }
    if matches!(bytes.get(end), Some(b'e' | b'E')) {
        let sign = usize::from(matches!(bytes.get(end + 1), Some(b'+' | b'-')));
        let exponent = digits(end + 1 + sign);
        if exponent > 0 {
            float = true;
            end += 1 + sign + exponent;
        }
    }
    let number = &s[..end];
    if float {
        return number
            .parse::<f64>()
            .ok()
            .filter(|f| f.is_finite())
            .map_or(0, |f| f as i64);
    }
    number
        .parse::<i64>()
        .unwrap_or(if bytes[0] == b'-' { i64::MIN } else { i64::MAX })
}

/// `(float) $string`: the number of its numeric prefix (`"4.5abc"` is 4.5, `"1e3"` is 1000), 0 when there is none.
pub(crate) fn float_of(s: &str) -> f64 {
    let s = s.trim_start_matches([' ', '\t', '\n', '\r', '\x0b', '\x0c']);
    let bytes = s.as_bytes();
    let digits = |from: usize| {
        bytes[from.min(bytes.len())..]
            .iter()
            .take_while(|b| b.is_ascii_digit())
            .count()
    };
    let mut end = usize::from(matches!(bytes.first(), Some(b'+' | b'-')));
    let whole = digits(end);
    end += whole;
    let mut fraction = 0;
    if bytes.get(end) == Some(&b'.') {
        fraction = digits(end + 1);
        if whole + fraction > 0 {
            end += 1 + fraction;
        }
    }
    if whole + fraction == 0 {
        return 0.0;
    }
    if matches!(bytes.get(end), Some(b'e' | b'E')) {
        let sign = usize::from(matches!(bytes.get(end + 1), Some(b'+' | b'-')));
        let exponent = digits(end + 1 + sign);
        if exponent > 0 {
            end += 1 + sign + exponent;
        }
    }
    s[..end].parse().unwrap_or(0.0)
}

/// `is_numeric( $string )`: an optional sign, digits with an optional fraction (or a fraction alone), an optional
/// exponent, with whitespace allowed before and after.
pub(crate) fn is_numeric(s: &str) -> bool {
    const WHITESPACE: [char; 6] = [' ', '\t', '\n', '\r', '\x0b', '\x0c'];
    let s = s
        .trim_start_matches(WHITESPACE)
        .trim_end_matches(WHITESPACE);
    let bytes = s.as_bytes();
    let digits = |from: usize| {
        bytes[from.min(bytes.len())..]
            .iter()
            .take_while(|b| b.is_ascii_digit())
            .count()
    };
    let mut end = usize::from(matches!(bytes.first(), Some(b'+' | b'-')));
    let whole = digits(end);
    end += whole;
    let mut fraction = 0;
    if bytes.get(end) == Some(&b'.') {
        fraction = digits(end + 1);
        end += 1 + fraction;
    }
    if whole + fraction == 0 {
        return false;
    }
    if matches!(bytes.get(end), Some(b'e' | b'E')) {
        let sign = usize::from(matches!(bytes.get(end + 1), Some(b'+' | b'-')));
        let exponent = digits(end + 1 + sign);
        if exponent == 0 {
            return false;
        }
        end += 1 + sign + exponent;
    }
    end == bytes.len()
}

/// An operation value handed to PHP as an array: a list with the keys `0..n`, a map with its keys (a decimal
/// integer key as an integer, as PHP casts it).
pub(crate) fn php_array(value: &Value) -> PhpValue {
    match value {
        Value::Null => PhpValue::Null,
        Value::Bool(b) => PhpValue::Bool(*b),
        Value::Int(i) => PhpValue::Int(*i),
        Value::Float(f) => PhpValue::Float(*f),
        Value::String(s) => PhpValue::Str(s.clone().into_bytes()),
        Value::Binary(b) => PhpValue::Str(b.clone()),
        Value::DateTime(d) => PhpValue::Str(d.to_string().into_bytes()),
        Value::List(items) => PhpValue::Array(
            items
                .iter()
                .enumerate()
                .map(|(i, v)| {
                    (
                        PhpKey::Int(i64::try_from(i).unwrap_or(i64::MAX)),
                        php_array(v),
                    )
                })
                .collect(),
        ),
        Value::Map(map) => PhpValue::Array(
            map.iter()
                .map(|(k, v)| (array_key(k), php_array(v)))
                .collect(),
        ),
    }
}

/// An array key as PHP casts a string key: a canonical decimal integer is an integer.
fn array_key(key: &str) -> PhpKey {
    match key.parse::<i64>() {
        Ok(i) if i.to_string() == key => PhpKey::Int(i),
        _ => PhpKey::Str(key.as_bytes().to_vec()),
    }
}

/// `(float) $value` for a scalar; 0 for anything else.
pub(crate) fn float_value(value: &Value) -> f64 {
    match value {
        Value::Bool(b) => f64::from(u8::from(*b)),
        Value::Int(i) => *i as f64,
        Value::Float(f) => *f,
        Value::String(s) => float_of(s),
        _ => 0.0,
    }
}

/// `(int) $value` for a scalar; 0 for anything else.
pub(crate) fn int_value(value: &Value) -> i64 {
    match value {
        Value::Bool(b) => i64::from(*b),
        Value::Int(i) => *i,
        Value::Float(f) if f.is_finite() => *f as i64,
        Value::String(s) => int_of(s),
        _ => 0,
    }
}

/// `empty( $value )`.
pub(crate) fn is_empty(value: &Value) -> bool {
    match value {
        Value::Null | Value::Bool(false) => true,
        Value::Int(i) => *i == 0,
        Value::Float(f) => *f == 0.0,
        Value::String(s) => s.is_empty() || s == "0",
        Value::List(items) => items.is_empty(),
        Value::Map(map) => map.is_empty(),
        _ => false,
    }
}

/// PHP's `rawurlencode()`: letters, digits and `-_.~` kept, every other byte as `%XX`.
pub(crate) fn rawurlencode(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for &b in s.as_bytes() {
        match b {
            b'a'..=b'z' | b'A'..=b'Z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                out.push(char::from(b))
            }
            _ => out.push_str(&format!("%{b:02X}")),
        }
    }
    out
}

/// PHP's `urlencode()`: letters, digits and `-_.` kept, a space as `+`, every other byte as `%XX`.
pub(crate) fn urlencode(s: &str) -> String {
    urlencode_bytes(s.as_bytes())
}

/// [`urlencode`] over a PHP string's bytes, which need not be UTF-8.
pub(crate) fn urlencode_bytes(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len());
    for &b in bytes {
        match b {
            b'a'..=b'z' | b'A'..=b'Z' | b'0'..=b'9' | b'-' | b'_' | b'.' => out.push(char::from(b)),
            b' ' => out.push('+'),
            _ => out.push_str(&format!("%{b:02X}")),
        }
    }
    out
}

/// PHP's `version_compare( $a, $b )` (`ext/standard/versioning.c`): both canonicalized (`-`, `_`, `+` and other
/// non-alphanumerics as `.`, a `.` between a digit and a non-digit), then compared part by part: numbers as numbers,
/// the special forms in the order `dev` < `alpha`/`a` < `beta`/`b` < `RC`/`rc` < a number < `pl`/`p`; an empty
/// version is the smallest.
pub(crate) fn version_compare(a: &str, b: &str) -> std::cmp::Ordering {
    version_sign(a.as_bytes(), b.as_bytes()).cmp(&0)
}

/// `php_version_compare()`: -1, 0 or 1.
fn version_sign(a: &[u8], b: &[u8]) -> i32 {
    if a.is_empty() || b.is_empty() {
        return match (a.is_empty(), b.is_empty()) {
            (true, true) => 0,
            (false, _) => 1,
            _ => -1,
        };
    }
    let (a, b) = (canonical_version(a), canonical_version(b));
    let (mut p1, mut p2): (&[u8], &[u8]) = (&a, &b);
    let (mut more1, mut more2) = (true, true);
    let mut compare = 0;
    while !p1.is_empty() && !p2.is_empty() && more1 && more2 {
        let (part1, rest1) = split_dot(p1);
        let (part2, rest2) = split_dot(p2);
        more1 = rest1.is_some();
        more2 = rest2.is_some();
        let digit = |part: &[u8]| part.first().is_some_and(u8::is_ascii_digit);
        compare = match (digit(part1), digit(part2)) {
            (true, true) => leading_number(part1).cmp(&leading_number(part2)) as i32,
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
        if more1 {
            compare = if p1.first().is_some_and(u8::is_ascii_digit) {
                1
            } else {
                version_sign(p1, b"#N#")
            };
        } else if more2 {
            compare = if p2.first().is_some_and(u8::is_ascii_digit) {
                -1
            } else {
                version_sign(b"#N#", p2)
            };
        }
    }
    compare
}

/// `php_canonicalize_version()`.
fn canonical_version(version: &[u8]) -> Vec<u8> {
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
    out
}

/// The part up to the first `.`, and what follows that `.` (`None` without one).
fn split_dot(version: &[u8]) -> (&[u8], Option<&[u8]>) {
    match version.iter().position(|c| *c == b'.') {
        Some(at) => (&version[..at], Some(&version[at + 1..])),
        None => (version, None),
    }
}

/// `strtol( $part, NULL, 10 )` of a part that starts with a digit (saturating).
fn leading_number(part: &[u8]) -> i64 {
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

/// PHP's `ucwords()`: the first letter of every word (after a space, tab, newline, carriage return, form feed or
/// vertical tab) in upper case, ASCII only.
pub(crate) fn ucwords(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut start = true;
    for c in text.chars() {
        out.push(if start { c.to_ascii_uppercase() } else { c });
        start = matches!(c, ' ' | '\t' | '\r' | '\n' | '\x0c' | '\x0b');
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn versions_compare_as_php_does() {
        use std::cmp::Ordering::{Equal, Greater, Less};
        for (a, b, expected) in [
            ("1.0", "1.0", Equal),
            ("1.0", "1.0.0", Less),
            ("1.10", "1.9", Greater),
            ("1.0-beta", "1.0", Less),
            ("1.0RC1", "1.0rc1", Equal),
            ("1.0-dev", "1.0-alpha", Less),
            ("1.0pl1", "1.0", Greater),
            ("6.5", "6.4.3", Greater),
            ("", "1.0", Less),
            ("1.0", "", Greater),
            ("1.0", "1.0a", Greater),
        ] {
            assert_eq!(version_compare(a, b), expected, "{a} vs {b}");
        }
    }

    #[test]
    fn ucwords_as_php() {
        assert_eq!(ucwords("other notes"), "Other Notes");
        assert_eq!(ucwords("a\tb"), "A\tB");
    }

    #[test]
    fn floats_cast_as_php_does() {
        for (f, s) in [
            (1.5, "1.5"),
            (3.0, "3"),
            (0.1 + 0.2, "0.3"),
            (1e25, "1.0E+25"),
            (1e14, "1.0E+14"),
            (1e13, "10000000000000"),
            (0.0001, "0.0001"),
            (0.00001, "1.0E-5"),
            (-2.5e-7, "-2.5E-7"),
            (123.456, "123.456"),
        ] {
            assert_eq!(float_string(f), s, "{f}");
        }
    }

    #[test]
    fn ints_cast_as_php_does() {
        for (s, i) in [
            ("2", 2),
            ("0", 0),
            ("3abc", 3),
            ("abc", 0),
            ("", 0),
            (" 12", 12),
            ("-4", -4),
            ("1e3", 1000),
            ("2.9", 2),
            (".5", 0),
            ("+7", 7),
            ("1e", 1),
        ] {
            assert_eq!(int_of(s), i, "{s:?}");
        }
    }

    #[test]
    fn floats_of_strings_as_php_casts_them() {
        for (s, f) in [
            ("92.5", 92.5),
            ("4.5abc", 4.5),
            ("1e3", 1000.0),
            (".5", 0.5),
            ("abc", 0.0),
            ("", 0.0),
            (" -2", -2.0),
            ("7.", 7.0),
        ] {
            assert_eq!(float_of(s), f, "{s:?}");
        }
    }

    #[test]
    fn rawurlencode_matches_php() {
        assert_eq!(rawurlencode("1.0 beta~"), "1.0%20beta~");
    }

    #[test]
    fn urlencode_matches_php() {
        assert_eq!(urlencode("a b&c/d~é"), "a+b%26c%2Fd%7E%C3%A9");
    }
}
