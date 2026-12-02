//! Calling the WordPress functions the runtime's prepared release loads (`__`, `_doing_it_wrong`, `current_user_can`,
//! `sanitize_title`, …) and PHP built-ins, from native functions.

use speedyspec_hooks::{Key, Value};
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

/// `function_exists( $name )`.
pub(crate) fn function_exists(name: &str) -> bool {
    call("function_exists", &[Value::Str(name.to_owned())]).is_ok_and(|v| truthy(&v))
}

/// `did_action( $hook )`.
pub(crate) fn did_action(hook: &str) -> Result<bool, NativeError> {
    Ok(truthy(&call("did_action", &[Value::Str(hook.to_owned())])?))
}

/// `do_action( $hook, ...$args )`.
pub(crate) fn do_action(hook: &str, args: &[Value]) -> Result<(), NativeError> {
    let mut all = vec![Value::Str(hook.to_owned())];
    all.extend_from_slice(args);
    call("do_action", &all).map(|_| ())
}

/// `apply_filters( $hook, $value )`.
pub(crate) fn apply_filters(hook: &str, value: Value) -> Result<Value, NativeError> {
    call("apply_filters", &[Value::Str(hook.to_owned()), value])
}

/// `html_entity_decode( $text, ENT_QUOTES | ENT_HTML5, 'UTF-8' )`.
pub(crate) fn html_entity_decode(text: &str) -> Result<String, NativeError> {
    Ok(text_of(&call(
        "html_entity_decode",
        &[
            Value::Str(text.to_owned()),
            Value::Int(3 | 48),
            Value::Str("UTF-8".into()),
        ],
    )?))
}

/// `error_log( $message )`: a note in the server's log, for what the admin cannot show.
pub(crate) fn error_log(message: &str) {
    let _ = call("error_log", &[Value::Str(message.to_owned())]);
}

/// `get_current_user_id()`.
pub(crate) fn current_user_id() -> Result<i64, NativeError> {
    Ok(php_int(&call("get_current_user_id", &[])?))
}

/// A PHP string's bytes (`(string)` for other scalars).
pub(crate) fn php_bytes(value: &Value) -> Vec<u8> {
    match &*value.read() {
        Value::Str(s) => s.as_bytes().to_vec(),
        Value::Bytes(b) => b.clone(),
        other => text_of(other).into_bytes(),
    }
}

/// The PHP string of `bytes`.
pub(crate) fn php_string(bytes: Vec<u8>) -> Value {
    match String::from_utf8(bytes) {
        Ok(text) => Value::Str(text),
        Err(error) => Value::Bytes(error.into_bytes()),
    }
}

/// Whether `value` is a PHP string.
pub(crate) fn is_string(value: &Value) -> bool {
    matches!(&*value.read(), Value::Str(_) | Value::Bytes(_))
}

/// `$value === $text`: a PHP string with exactly these bytes.
pub(crate) fn same_string(value: &Value, text: &str) -> bool {
    is_string(value) && php_bytes(value) == text.as_bytes()
}

/// PHP's `(int)`: a string's leading number (`"7 days"` is 7, `"soon"` 0), a float truncated, an array 0 when empty
/// and 1 otherwise.
pub(crate) fn php_int(value: &Value) -> i64 {
    match &*value.read() {
        Value::Null | Value::Bool(false) => 0,
        Value::Bool(true) => 1,
        Value::Int(i) => *i,
        Value::Float(f) if f.is_finite() => *f as i64,
        Value::Float(_) => 0,
        Value::Str(s) => int_prefix(s.as_bytes()),
        Value::Bytes(b) => int_prefix(b),
        Value::Array(items) => i64::from(!items.is_empty()),
        _ => 1,
    }
}

/// The integer of a string's leading numeric part, as PHP casts it (leading whitespace allowed; a float prefix
/// such as `1e3` or `7.9` is truncated; overflow saturates).
fn int_prefix(bytes: &[u8]) -> i64 {
    let start = bytes
        .iter()
        .position(|b| !matches!(b, b' ' | b'\t' | b'\n' | b'\r' | 0x0b | 0x0c))
        .unwrap_or(bytes.len());
    let rest = &bytes[start..];
    let mut end = usize::from(matches!(rest.first(), Some(b'+' | b'-')));
    let digits = |from: usize| {
        rest[from..]
            .iter()
            .take_while(|b| b.is_ascii_digit())
            .count()
    };
    let whole = digits(end);
    end += whole;
    let mut float = false;
    if rest.get(end) == Some(&b'.') && (whole > 0 || digits(end + 1) > 0) {
        float = true;
        end += 1 + digits(end + 1);
    }
    if whole == 0 && !float {
        return 0;
    }
    if matches!(rest.get(end), Some(b'e' | b'E')) {
        let sign = usize::from(matches!(rest.get(end + 1), Some(b'+' | b'-')));
        let exponent = digits(end + 1 + sign);
        if exponent > 0 {
            float = true;
            end += 1 + sign + exponent;
        }
    }
    let text = std::str::from_utf8(&rest[..end]).unwrap_or("0");
    if float {
        text.parse::<f64>().map_or(0, |f| f as i64)
    } else {
        text.parse::<i64>().unwrap_or_else(|_| {
            if text.starts_with('-') {
                i64::MIN
            } else {
                i64::MAX
            }
        })
    }
}

/// One value of a parsed query string: a string (bytes, as sent), or an array (`key[]=…`).
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum QueryValue {
    Text(Vec<u8>),
    Array,
}

impl QueryValue {
    /// The value when it is a string.
    pub(crate) fn text(&self) -> Option<Value> {
        match self {
            QueryValue::Text(bytes) => Some(php_string(bytes.clone())),
            QueryValue::Array => None,
        }
    }
}

/// `urldecode()`: `+` is a space, `%XX` a byte.
fn urldecode(input: &str) -> Vec<u8> {
    let bytes = input.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        match bytes[i] {
            b'+' => out.push(b' '),
            b'%' if i + 2 < bytes.len()
                && bytes[i + 1].is_ascii_hexdigit()
                && bytes[i + 2].is_ascii_hexdigit() =>
            {
                let hex = |b: u8| (b as char).to_digit(16).unwrap_or(0) as u8;
                out.push(hex(bytes[i + 1]) * 16 + hex(bytes[i + 2]));
                i += 2;
            }
            b => out.push(b),
        }
        i += 1;
    }
    out
}

/// `parse_str( $query )` for the keys the admin reads: each key with its last value. A key's leading spaces are
/// dropped and its dots and spaces become underscores, as PHP stores them; `key[…]` is an array.
pub(crate) fn parse_query(query: &str) -> Vec<(String, QueryValue)> {
    let mut out: Vec<(String, QueryValue)> = Vec::new();
    for pair in query.split('&').filter(|p| !p.is_empty()) {
        let (key, value) = pair.split_once('=').unwrap_or((pair, ""));
        let key = String::from_utf8_lossy(&urldecode(key)).into_owned();
        let key = key.trim_start_matches(' ');
        let (base, array) = match key.find('[') {
            Some(open) if open > 0 && key[open..].contains(']') => (&key[..open], true),
            _ => (key, false),
        };
        if base.is_empty() {
            continue;
        }
        let base: String = base
            .chars()
            .map(|c| if c == '.' || c == ' ' { '_' } else { c })
            .collect();
        let value = if array {
            QueryValue::Array
        } else {
            QueryValue::Text(urldecode(value))
        };
        match out.iter_mut().find(|(k, _)| *k == base) {
            Some(slot) => slot.1 = value,
            None => out.push((base, value)),
        }
    }
    out
}

/// A parsed query's string value of `key`.
pub(crate) fn query_text(query: &[(String, QueryValue)], key: &str) -> Option<Value> {
    query
        .iter()
        .find(|(k, _)| k == key)
        .and_then(|(_, v)| v.text())
}

/// `constant( $name )` when `defined( $name )`, as text.
pub(crate) fn constant(name: &str) -> Option<String> {
    let defined = call("defined", &[Value::Str(name.into())]).is_ok_and(|v| truthy(&v));
    defined
        .then(|| {
            call("constant", &[Value::Str(name.into())])
                .ok()
                .map(|v| text_of(&v))
        })
        .flatten()
}

/// `get_object_vars( $value )` for an object (an array is its own items); anything else has none.
pub(crate) fn object_vars(value: &Value) -> Result<Vec<(Key, Value)>, NativeError> {
    let vars = match &*value.read() {
        Value::Array(items) => return Ok(items.clone()),
        Value::Opaque(_) => call("get_object_vars", std::slice::from_ref(value))?,
        _ => return Ok(Vec::new()),
    };
    Ok(match vars.read().into_owned() {
        Value::Array(items) => items,
        _ => Vec::new(),
    })
}

/// `$object->$name` from [`object_vars`], or `null`.
pub(crate) fn prop(vars: &[(Key, Value)], name: &str) -> Value {
    vars.iter()
        .find(|(k, _)| *k == Key::Str(name.to_owned()))
        .map_or(Value::Null, |(_, v)| v.clone())
}

/// The PHP string of `parts` joined (`.`), bytes kept.
pub(crate) fn concat(parts: &[&Value]) -> Value {
    php_string(parts.iter().flat_map(|part| php_bytes(part)).collect())
}
