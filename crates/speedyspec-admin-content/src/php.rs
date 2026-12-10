//! PHP's casts and string functions the shared pieces stand on, over the request's values.

use speedyspec_operation_contracts::Value;
use speedyspec_php_serialize::semantics::is_empty;
use speedyspec_php_serialize::{PhpKey, PhpValue};
use speedyspec_wp_posts_contracts::PostReturn;

/// `is_scalar( $value )` then `(string) $value`, `true` as `"1"` and `false` as `""`; `None` for `null`, arrays and
/// anything else that is not a PHP scalar.
pub(crate) fn scalar_string(value: &Value) -> Option<String> {
    match value {
        Value::Bool(b) => Some(if *b { "1".to_owned() } else { String::new() }),
        Value::Int(i) => Some(i.to_string()),
        Value::Float(f) => Some(float_string(*f)),
        Value::String(s) => Some(s.clone()),
        Value::Binary(b) => Some(String::from_utf8_lossy(b).into_owned()),
        Value::DateTime(_) | Value::Null | Value::List(_) | Value::Map(_) => None,
    }
}

/// `(string) $float`: 14 significant digits (`precision`), exponent form below `1.0E-4` and from `1.0E+14`.
pub fn float_string(f: f64) -> String {
    if f.is_nan() {
        return "NAN".to_owned();
    }
    if f.is_infinite() {
        return if f > 0.0 { "INF" } else { "-INF" }.to_owned();
    }
    if f == 0.0 {
        return if f.is_sign_negative() { "-0" } else { "0" }.to_owned();
    }
    // d.ddddddddddddde±x, 14 significant digits.
    let formatted = format!("{:.13e}", f.abs());
    let (mantissa, exponent) = formatted
        .split_once('e')
        .expect("a formatted float has an exponent");
    let exponent: i32 = exponent.parse().expect("the exponent is a number");
    let digits: String = mantissa.chars().filter(char::is_ascii_digit).collect();
    let digits = digits.trim_end_matches('0');
    let digits = if digits.is_empty() { "0" } else { digits };
    let sign = if f < 0.0 { "-" } else { "" };
    if !(-4..14).contains(&exponent) {
        let (first, rest) = digits.split_at(1);
        let rest = if rest.is_empty() { "0" } else { rest };
        let exp_sign = if exponent < 0 { '-' } else { '+' };
        return format!("{sign}{first}.{rest}E{exp_sign}{}", exponent.abs());
    }
    let text = if exponent < 0 {
        format!("0.{}{digits}", "0".repeat((-exponent - 1) as usize))
    } else {
        let int_len = exponent as usize + 1;
        if digits.len() <= int_len {
            format!("{digits}{}", "0".repeat(int_len - digits.len()))
        } else {
            format!("{}.{}", &digits[..int_len], &digits[int_len..])
        }
    };
    format!("{sign}{text}")
}

/// `(int) $value`.
pub fn int(value: &Value) -> i64 {
    match value {
        Value::Bool(b) => i64::from(*b),
        Value::Int(i) => *i,
        Value::Float(f) => float_int(*f),
        Value::String(s) => leading_int(s),
        Value::Binary(b) => leading_int(&String::from_utf8_lossy(b)),
        Value::List(items) => i64::from(!items.is_empty()),
        Value::Map(map) => i64::from(!map.is_empty()),
        Value::Null | Value::DateTime(_) => 0,
    }
}

/// `absint( $value )`: `abs( (int) $value )`.
pub(crate) fn absint(value: &Value) -> u64 {
    int(value).unsigned_abs()
}

fn float_int(f: f64) -> i64 {
    if f.is_finite() { f as i64 } else { 0 }
}

/// PHP's integer reading of a string: its leading numeric part (`"12abc"` is 12, `"1e3"` is 1000, `" 7"` is 7).
pub(crate) fn leading_int(s: &str) -> i64 {
    let s = s.trim_start_matches([' ', '\t', '\n', '\r', '\x0b', '\x0c']);
    let end = s
        .char_indices()
        .take_while(|(i, c)| {
            c.is_ascii_digit() || ((*c == '-' || *c == '+') && *i == 0) || "eE.".contains(*c)
        })
        .last()
        .map_or(0, |(i, c)| i + c.len_utf8());
    let mut text = &s[..end];
    while !text.is_empty() {
        if let Ok(i) = text.parse::<i64>() {
            return i;
        }
        if let Ok(f) = text.parse::<f64>() {
            return float_int(f);
        }
        text = &text[..text.len() - 1];
    }
    0
}

/// `is_numeric( $s )` for a string: optional leading and trailing whitespace, a sign, digits with an optional
/// fraction, an optional exponent.
pub fn numeric_string(s: &str) -> Option<f64> {
    let ws = [' ', '\t', '\n', '\r', '\x0b', '\x0c'];
    let t = s.trim_start_matches(ws).trim_end_matches(ws);
    let body = t.strip_prefix(['+', '-']).unwrap_or(t);
    let (mantissa, exponent) = match body.find(['e', 'E']) {
        Some(at) => (&body[..at], Some(&body[at + 1..])),
        None => (body, None),
    };
    let (whole, fraction) = mantissa.split_once('.').unwrap_or((mantissa, ""));
    let digits = |p: &str| p.chars().all(|c| c.is_ascii_digit());
    if !digits(whole) || !digits(fraction) || (whole.is_empty() && fraction.is_empty()) {
        return None;
    }
    if let Some(exponent) = exponent {
        let exponent = exponent.strip_prefix(['+', '-']).unwrap_or(exponent);
        if exponent.is_empty() || !digits(exponent) {
            return None;
        }
    }
    t.parse::<f64>().ok()
}

/// `is_numeric( $value )`, and the number.
pub(crate) fn numeric(value: &Value) -> Option<f64> {
    match value {
        Value::Int(i) => Some(*i as f64),
        Value::Float(f) => Some(*f),
        Value::String(s) => numeric_string(s),
        _ => None,
    }
}

/// Whether PHP stores `key` as an integer array key: `"0"`, or a decimal without a leading zero, in range.
pub fn integer_key(key: &str) -> Option<i64> {
    let digits = key.strip_prefix('-').unwrap_or(key);
    let canonical = !digits.is_empty()
        && digits.chars().all(|c| c.is_ascii_digit())
        && (digits == "0" || !digits.starts_with('0'))
        && key != "-0";
    if canonical { key.parse().ok() } else { None }
}

pub(crate) use speedyspec_admin::text::rawurlencode;

/// `addslashes( $s )`: a backslash before `'`, `"` and `\`, and NUL as `\0`.
pub fn addslashes(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '\'' | '"' | '\\' => {
                out.push('\\');
                out.push(c);
            }
            '\0' => out.push_str("\\0"),
            _ => out.push(c),
        }
    }
    out
}

/// PHP's `(string)` of a request value: a scalar as PHP writes it, `null` empty, an array `Array`.
pub fn php_string(value: &Value) -> String {
    match value {
        Value::Null => String::new(),
        Value::List(_) | Value::Map(_) => "Array".to_owned(),
        other => speedyspec_admin_shell::area::php_strval(other).unwrap_or_default(),
    }
}

/// A request value as PHP holds it, for a write through the metadata API (`update_user_meta()`): a list as the keys
/// 0, 1, 2…, a map's keys as PHP stores them (a canonical decimal an integer key), a date as its text.
pub fn php_value(value: &Value) -> PhpValue {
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
                .map(|(i, v)| (PhpKey::Int(i as i64), php_value(v)))
                .collect(),
        ),
        Value::Map(map) => PhpValue::Array(
            map.iter()
                .map(|(k, v)| {
                    let key = match integer_key(k) {
                        Some(i) => PhpKey::Int(i),
                        None => PhpKey::Str(k.clone().into_bytes()),
                    };
                    (key, php_value(v))
                })
                .collect(),
        ),
    }
}

/// A stored PHP value as `json_encode()` writes it: an array with keys 0…n-1 in order a list (the empty array
/// included), any other array or an object a map, a string as UTF-8 text (invalid bytes replaced).
pub fn from_php_value(value: &PhpValue) -> Value {
    match value {
        PhpValue::Null => Value::Null,
        PhpValue::Bool(b) => Value::Bool(*b),
        PhpValue::Int(i) => Value::Int(*i),
        PhpValue::Float(f) => Value::Float(*f),
        PhpValue::Str(bytes) => Value::String(String::from_utf8_lossy(bytes).into_owned()),
        PhpValue::Array(items)
        | PhpValue::Object {
            properties: items, ..
        } => {
            let is_list = items
                .iter()
                .enumerate()
                .all(|(i, (k, _))| matches!(k, PhpKey::Int(n) if *n == i as i64));
            if is_list && matches!(value, PhpValue::Array(_)) {
                Value::List(items.iter().map(|(_, v)| from_php_value(v)).collect())
            } else {
                Value::Map(
                    items
                        .iter()
                        .map(|(k, v)| {
                            let key = match k {
                                PhpKey::Int(n) => n.to_string(),
                                PhpKey::Str(s) => String::from_utf8_lossy(s).into_owned(),
                            };
                            (key, from_php_value(v))
                        })
                        .collect(),
                )
            }
        }
        _ => Value::Null,
    }
}

/// Whether `wp_trash_post()`, `wp_untrash_post()` or `wp_delete_post()` returned something truthy (the reference's
/// `! wp_trash_post( $post_id )` is the failure).
pub fn returned(answer: &PostReturn) -> bool {
    match answer {
        PostReturn::Post(_) => true,
        PostReturn::Value(value) => !is_empty(value),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn floats_read_as_php_writes_them() {
        assert_eq!(float_string(1.0), "1");
        assert_eq!(float_string(1.5), "1.5");
        assert_eq!(float_string(-2.25), "-2.25");
        assert_eq!(float_string(0.1 + 0.2), "0.3");
        assert_eq!(float_string(0.0001), "0.0001");
        assert_eq!(float_string(0.00001), "1.0E-5");
        assert_eq!(float_string(1e15), "1.0E+15");
        assert_eq!(float_string(100000000000000.0), "1.0E+14");
        assert_eq!(float_string(12345678901234.0), "12345678901234");
    }

    #[test]
    fn strings_read_as_integers_as_php_does() {
        assert_eq!(leading_int("12abc"), 12);
        assert_eq!(leading_int("1e3"), 1000);
        assert_eq!(leading_int(" 7"), 7);
        assert_eq!(leading_int("-3"), -3);
        assert_eq!(leading_int("1.9"), 1);
        assert_eq!(leading_int("abc"), 0);
    }

    #[test]
    fn numeric_strings_are_what_is_numeric_accepts() {
        assert_eq!(numeric_string(" 5 "), Some(5.0));
        assert_eq!(numeric_string("1.5e3"), Some(1500.0));
        assert_eq!(numeric_string(".5"), Some(0.5));
        assert_eq!(numeric_string("5."), Some(5.0));
        assert_eq!(numeric_string("abc"), None);
        assert_eq!(numeric_string(""), None);
        assert_eq!(numeric_string("1e"), None);
        assert_eq!(numeric_string("0x1A"), None);
    }

    #[test]
    fn integer_keys_are_the_ones_php_casts() {
        assert_eq!(integer_key("5"), Some(5));
        assert_eq!(integer_key("0"), Some(0));
        assert_eq!(integer_key("-4"), Some(-4));
        assert_eq!(integer_key("05"), None);
        assert_eq!(integer_key("-0"), None);
        assert_eq!(integer_key("a"), None);
    }
}
