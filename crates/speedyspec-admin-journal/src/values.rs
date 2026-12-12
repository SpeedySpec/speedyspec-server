//! Loose equality of stored values.
//!
//! Options and meta come back from the database as strings, while the client's `base` may hold `1`, `true` or `"1"`.
//! Scalars are therefore compared by the string PHP would make of them; lists and maps by JSON equality.

use speedyspec_operation_contracts::Value;

/// Significant digits PHP uses when it turns a float into a string (the `precision` ini setting's default).
const PHP_PRECISION: usize = 14;

/// Whether `a` and `b` are the same stored value.
///
/// Scalars compare by their PHP string form: `true` is `"1"`, `false` and `null` are `""`, integers are decimal and
/// floats print as PHP prints them (`1.5` is `"1.5"`, `1.0` is `"1"`). So `"1"` and `1` are the same, while `"01"`
/// and `1` are not. Lists and maps compare as JSON does: element by element, with no loose equality inside them,
/// and maps without regard to key order. A scalar never equals a list or a map.
pub fn same_value(a: &Value, b: &Value) -> bool {
    match (scalar_form(a), scalar_form(b)) {
        (Some(a), Some(b)) => a == b,
        (None, None) => a == b,
        _ => false,
    }
}

/// The bytes PHP's `(string)` cast makes of a scalar; `None` for a list or a map.
fn scalar_form(value: &Value) -> Option<Vec<u8>> {
    Some(match value {
        Value::Null | Value::Bool(false) => Vec::new(),
        Value::Bool(true) => b"1".to_vec(),
        Value::Int(n) => n.to_string().into_bytes(),
        Value::Float(f) => php_float(*f).into_bytes(),
        Value::String(text) => text.clone().into_bytes(),
        Value::Binary(bytes) => bytes.clone(),
        Value::DateTime(at) => at.format("%Y-%m-%d %H:%M:%S").to_string().into_bytes(),
        Value::List(_) | Value::Map(_) => return None,
    })
}

/// A float as PHP 8's `(string)` cast prints it: 14 significant digits, `%G` style, with `.0` added to a lone
/// mantissa digit in exponent form (`1.0E+15`).
fn php_float(f: f64) -> String {
    if f.is_nan() {
        return "NAN".into();
    }
    if f.is_infinite() {
        return if f > 0.0 { "INF" } else { "-INF" }.into();
    }
    if f == 0.0 {
        return if f.is_sign_negative() { "-0" } else { "0" }.into();
    }
    let formatted = format!("{:.*e}", PHP_PRECISION - 1, f);
    let (mantissa, exponent) = formatted
        .split_once('e')
        .unwrap_or((formatted.as_str(), "0"));
    let exponent: i32 = exponent.parse().unwrap_or(0);
    let (sign, mantissa) = match mantissa.strip_prefix('-') {
        Some(rest) => ("-", rest),
        None => ("", mantissa),
    };
    let digits: String = mantissa.chars().filter(char::is_ascii_digit).collect();
    let digits = digits.trim_end_matches('0');
    let digits = if digits.is_empty() { "0" } else { digits };
    let precision = i32::try_from(PHP_PRECISION).unwrap_or(14);
    if exponent < -4 || exponent >= precision {
        let (first, rest) = digits.split_at(1);
        let rest = if rest.is_empty() { "0" } else { rest };
        let exp_sign = if exponent < 0 { '-' } else { '+' };
        return format!("{sign}{first}.{rest}E{exp_sign}{}", exponent.unsigned_abs());
    }
    if exponent < 0 {
        let zeros = "0".repeat(exponent.unsigned_abs() as usize - 1);
        return format!("{sign}0.{zeros}{digits}");
    }
    let point = exponent as usize + 1;
    if digits.len() <= point {
        format!("{sign}{digits}{}", "0".repeat(point - digits.len()))
    } else {
        let (whole, fraction) = digits.split_at(point);
        format!("{sign}{whole}.{fraction}")
    }
}

#[cfg(test)]
mod tests {
    use super::php_float;

    #[test]
    fn floats_print_as_php_prints_them() {
        for (f, expected) in [
            (1.5, "1.5"),
            (1.0, "1"),
            (-1.0, "-1"),
            (100.0, "100"),
            (0.1 + 0.2, "0.3"),
            (1e14 - 1.0, "99999999999999"),
            (1e14, "1.0E+14"),
            (1e15, "1.0E+15"),
            (1.25e20, "1.25E+20"),
            (0.0001, "0.0001"),
            (0.00001, "1.0E-5"),
            (-2.5e-7, "-2.5E-7"),
            (123.456, "123.456"),
            (1.0 / 3.0, "0.33333333333333"),
            (0.0, "0"),
            (-0.0, "-0"),
            (f64::INFINITY, "INF"),
            (f64::NEG_INFINITY, "-INF"),
            (f64::NAN, "NAN"),
        ] {
            assert_eq!(php_float(f), expected, "{f:?}");
        }
    }
}
