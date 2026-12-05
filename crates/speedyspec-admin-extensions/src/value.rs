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
    let mut out = String::with_capacity(s.len());
    for &b in s.as_bytes() {
        match b {
            b'a'..=b'z' | b'A'..=b'Z' | b'0'..=b'9' | b'-' | b'_' | b'.' => out.push(char::from(b)),
            b' ' => out.push('+'),
            _ => out.push_str(&format!("%{b:02X}")),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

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
