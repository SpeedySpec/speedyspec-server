//! Calling the WordPress functions the runtime's prepared release loads (`__`, `_doing_it_wrong`, `current_user_can`,
//! `sanitize_title`, …) and PHP built-ins, from native functions.

use speedyspec_hooks::Value;
use speedyspec_php::native::NativeError;

/// `name(args…)` in PHP; a thrown exception is rethrown to the native function's caller.
pub(crate) fn call(name: &str, args: &[Value]) -> Result<Value, NativeError> {
    speedyspec_php::call_catching(&Value::Str(name.to_owned()), args).map_err(|failure| {
        match failure.exception {
            Some(exception) => NativeError::Rethrow(exception),
            None => NativeError::throw("Error", failure.error.to_string()),
        }
    })
}

/// `__( $text )`.
pub(crate) fn translate(text: &str) -> Result<String, NativeError> {
    Ok(text_of(&call("__", &[Value::Str(text.to_owned())])?))
}

/// `_doing_it_wrong( $function, $message, $version )`.
pub(crate) fn doing_it_wrong(
    function: &str,
    message: &str,
    version: &str,
) -> Result<(), NativeError> {
    call(
        "_doing_it_wrong",
        &[
            Value::Str(function.to_owned()),
            Value::Str(message.to_owned()),
            Value::Str(version.to_owned()),
        ],
    )
    .map(|_| ())
}

/// `esc_html( $text )`.
pub(crate) fn esc_html(text: &str) -> Result<String, NativeError> {
    Ok(text_of(&call("esc_html", &[Value::Str(text.to_owned())])?))
}

/// `current_user_can( $capability )`.
pub(crate) fn current_user_can(capability: &Value) -> Result<bool, NativeError> {
    Ok(truthy(&call(
        "current_user_can",
        std::slice::from_ref(capability),
    )?))
}

/// `is_callable( $value )`.
pub(crate) fn is_callable(value: &Value) -> Result<bool, NativeError> {
    Ok(truthy(&call("is_callable", std::slice::from_ref(value))?))
}

/// PHP's `(string)` for scalars; arrays and objects are `""`.
pub(crate) fn text_of(value: &Value) -> String {
    match &*value.read() {
        Value::Str(s) => s.clone(),
        Value::Bytes(b) => String::from_utf8_lossy(b).into_owned(),
        Value::Int(i) => i.to_string(),
        Value::Float(f) => float_to_string(*f),
        Value::Bool(true) => "1".to_owned(),
        _ => String::new(),
    }
}

/// PHP's truthiness (`(bool)`).
pub(crate) fn truthy(value: &Value) -> bool {
    !empty(value)
}

/// PHP's `empty()` for a value that is set.
pub(crate) fn empty(value: &Value) -> bool {
    match &*value.read() {
        Value::Null | Value::Bool(false) => true,
        Value::Int(0) => true,
        Value::Float(f) => *f == 0.0,
        Value::Str(s) => s.is_empty() || s == "0",
        Value::Bytes(b) => b.is_empty() || b == b"0",
        Value::Array(items) => items.is_empty(),
        _ => false,
    }
}

/// A numeric string's value, as PHP's `is_numeric()` reads it (surrounding whitespace allowed).
fn numeric_str(s: &str) -> Option<f64> {
    let t = s.trim_matches(|c: char| matches!(c, ' ' | '\t' | '\n' | '\r' | '\x0b' | '\x0c'));
    if t.is_empty()
        || t.chars()
            .any(|c| c.is_ascii_alphabetic() && c != 'e' && c != 'E')
    {
        return None;
    }
    t.parse::<f64>().ok().filter(|f| f.is_finite())
}

/// `is_numeric( $value )`, and the number when it is.
pub(crate) fn numeric(value: &Value) -> Option<f64> {
    match &*value.read() {
        Value::Int(i) => Some(*i as f64),
        Value::Float(f) => Some(*f),
        Value::Str(s) => numeric_str(s),
        Value::Bytes(b) => std::str::from_utf8(b).ok().and_then(numeric_str),
        _ => None,
    }
}

/// PHP's `(string)` of a float: `precision` (14) significant digits, as `%.14G`, trailing zeros dropped.
pub(crate) fn float_to_string(f: f64) -> String {
    if f.is_nan() {
        return "NAN".to_owned();
    }
    if f.is_infinite() {
        return if f > 0.0 {
            "INF".to_owned()
        } else {
            "-INF".to_owned()
        };
    }
    if f == 0.0 {
        return if f.is_sign_negative() {
            "-0".to_owned()
        } else {
            "0".to_owned()
        };
    }
    let scientific = format!("{:.13e}", f);
    let (mantissa, exponent) = scientific
        .split_once('e')
        .expect("formatted with an exponent");
    let exponent: i32 = exponent.parse().expect("an integer exponent");
    let trim = |s: &str| -> String {
        if s.contains('.') {
            s.trim_end_matches('0').trim_end_matches('.').to_owned()
        } else {
            s.to_owned()
        }
    };
    if !(-4..14).contains(&exponent) {
        let sign = if exponent < 0 { '-' } else { '+' };
        return format!("{}E{sign}{}", trim(mantissa), exponent.abs());
    }
    let decimals = (13 - exponent).max(0) as usize;
    trim(&format!("{:.*}", decimals, f))
}
