//! PHP values as the natives read and write them: strings by their bytes, array keys as PHP casts them, truthiness,
//! identity (`===`), and PHP failures turned back into what PHP throws.

use speedyspec_php::CallFailure;
use speedyspec_php::native::NativeError;
use speedyspec_php_ext::{Key, Value};
use speedyspec_wp_hooks_contracts::{HookError, HookName};
use speedyspec_wp_options_contracts::OptionsError;

/// The `i`th argument, `null` when it was not passed.
pub(crate) fn arg(args: &[Value], i: usize) -> Value {
    args.get(i)
        .map(|v| v.read().into_owned())
        .unwrap_or(Value::Null)
}

/// A PHP string of `bytes`: `Str` when they are UTF-8, else `Bytes`.
pub(crate) fn bytes_value(bytes: Vec<u8>) -> Value {
    match String::from_utf8(bytes) {
        Ok(s) => Value::Str(s),
        Err(e) => Value::Bytes(e.into_bytes()),
    }
}

/// A hook name from its bytes.
pub(crate) fn hook_name(bytes: Vec<u8>) -> HookName {
    HookName::from(bytes_value(bytes))
}

/// PHP's name of a value's type, as a `TypeError` message gives it ("array given", "true given").
pub(crate) fn type_given(value: &Value) -> String {
    match value {
        Value::Null => "null".into(),
        Value::Bool(true) => "true".into(),
        Value::Bool(false) => "false".into(),
        Value::Int(_) => "int".into(),
        Value::Float(_) => "float".into(),
        Value::Str(_) | Value::Bytes(_) => "string".into(),
        Value::Array(_) => "array".into(),
        Value::Opaque(_) => php("get_debug_type", std::slice::from_ref(value))
            .ok()
            .and_then(|v| match v {
                Value::Str(s) => Some(s),
                _ => None,
            })
            .unwrap_or_else(|| "object".into()),
    }
}

/// `(string) $value`: scalars as PHP casts them, an object through `strval()` (its `__toString()`, or PHP's
/// `Error`), an array as `"Array"` (PHP also warns).
pub(crate) fn php_string(value: &Value) -> Result<Vec<u8>, NativeError> {
    if let Some(bytes) = speedyspec_wp_options_contracts::php_string(value) {
        return Ok(bytes);
    }
    match value {
        Value::Array(_) => Ok(b"Array".to_vec()),
        _ => match php("strval", std::slice::from_ref(value))? {
            Value::Str(s) => Ok(s.into_bytes()),
            Value::Bytes(b) => Ok(b),
            _ => Ok(Vec::new()),
        },
    }
}

/// PHP's truthiness.
pub(crate) fn truthy(value: &Value) -> bool {
    match value {
        Value::Null => false,
        Value::Bool(b) => *b,
        Value::Int(i) => *i != 0,
        Value::Float(f) => *f != 0.0,
        Value::Str(s) => !(s.is_empty() || s == "0"),
        Value::Bytes(b) => !(b.is_empty() || b.as_slice() == b"0"),
        Value::Array(entries) => !entries.is_empty(),
        Value::Opaque(_) => true,
    }
}

/// The array key PHP makes of a string: a canonical decimal integer becomes an int key.
pub(crate) fn string_key(bytes: &[u8]) -> Key {
    let text = String::from_utf8_lossy(bytes);
    let canonical = match text.strip_prefix('-') {
        Some(rest) => {
            !rest.is_empty() && !rest.starts_with('0') && rest.bytes().all(|b| b.is_ascii_digit())
        }
        None => {
            !text.is_empty()
                && (text == "0" || !text.starts_with('0'))
                && text.bytes().all(|b| b.is_ascii_digit())
        }
    };
    match text.parse::<i64>() {
        Ok(i) if canonical => Key::Int(i),
        _ => Key::Str(text.into_owned()),
    }
}

/// The array key PHP makes of a value used as one (`array_combine()`'s keys, `$a[$value]`).
pub(crate) fn value_key(value: &Value) -> Key {
    match value {
        Value::Int(i) => Key::Int(*i),
        Value::Bool(b) => Key::Int(i64::from(*b)),
        Value::Float(f) => Key::Int(*f as i64),
        Value::Null => Key::Str(String::new()),
        Value::Str(s) => string_key(s.as_bytes()),
        Value::Bytes(b) => string_key(b),
        Value::Array(_) | Value::Opaque(_) => Key::Str("Array".into()),
    }
}

/// A key as its string (`$dir` in `foreach ( $wp_plugin_paths as $dir => $realdir )`).
pub(crate) fn key_string(key: &Key) -> String {
    match key {
        Key::Int(i) => i.to_string(),
        Key::Str(s) => s.clone(),
    }
}

/// `$a === $b`.
pub(crate) fn identical(a: &Value, b: &Value) -> bool {
    let bytes = |v: &Value| match v {
        Value::Str(s) => Some(s.as_bytes().to_vec()),
        Value::Bytes(b) => Some(b.clone()),
        _ => None,
    };
    match (a, b) {
        (Value::Null, Value::Null) => true,
        (Value::Bool(x), Value::Bool(y)) => x == y,
        (Value::Int(x), Value::Int(y)) => x == y,
        (Value::Float(x), Value::Float(y)) => x == y,
        (Value::Str(_) | Value::Bytes(_), Value::Str(_) | Value::Bytes(_)) => bytes(a) == bytes(b),
        (Value::Array(x), Value::Array(y)) => {
            x.len() == y.len()
                && x.iter()
                    .zip(y)
                    .all(|((kx, vx), (ky, vy))| kx == ky && identical(&vx.read(), &vy.read()))
        }
        (Value::Opaque(_), Value::Opaque(_)) => {
            matches!((speedyspec_php::object_id(a), speedyspec_php::object_id(b)), (Some(x), Some(y)) if x == y)
        }
        _ => false,
    }
}

/// `$array[ $key ]`, or `None` when the key is not there.
pub(crate) fn lookup<'a>(entries: &'a [(Key, Value)], key: &Key) -> Option<&'a Value> {
    entries.iter().find(|(k, _)| k == key).map(|(_, v)| v)
}

/// `$array[ $key ] = $value`, keeping an existing key's place.
pub(crate) fn assign(entries: &mut Vec<(Key, Value)>, key: Key, value: Value) {
    match entries.iter_mut().find(|(k, _)| *k == key) {
        Some(entry) => entry.1 = value,
        None => entries.push((key, value)),
    }
}

/// `$array[] = $value`: the next integer key after the largest one (0 when none).
pub(crate) fn push(entries: &mut Vec<(Key, Value)>, value: Value) {
    let next = entries
        .iter()
        .filter_map(|(k, _)| match k {
            Key::Int(i) => Some(*i + 1),
            Key::Str(_) => None,
        })
        .max()
        .unwrap_or(0)
        .max(0);
    entries.push((Key::Int(next), value));
}

/// `(array) $value` for what is not an object: an array stays, `null` is empty, a scalar is `[0 => $value]`.
pub(crate) fn to_array(value: Value) -> Vec<(Key, Value)> {
    match value {
        Value::Array(entries) => entries,
        Value::Null => Vec::new(),
        other => vec![(Key::Int(0), other)],
    }
}

/// What a failed PHP call throws again: its exception, or nothing while PHP unwinds.
pub(crate) fn rethrow(failure: CallFailure) -> NativeError {
    match failure.exception {
        Some(exception) => NativeError::Rethrow(exception),
        None => NativeError::Silent,
    }
}

/// Calls the PHP function `name`; a failure is rethrown as PHP threw it.
pub(crate) fn php(name: &str, args: &[Value]) -> Result<Value, NativeError> {
    speedyspec_php::call_catching(&Value::Str(name.into()), args).map_err(rethrow)
}

/// What a failed hook call throws again.
pub(crate) fn hook_error(hook: HookError) -> NativeError {
    match hook.payload.as_ref() {
        Some(payload) => match payload.downcast_ref::<Value>() {
            Some(exception) => NativeError::Rethrow(exception.clone()),
            None => NativeError::Silent,
        },
        None => NativeError::throw("Error", hook.message),
    }
}

/// What a failed option call throws again.
pub(crate) fn options_error(e: OptionsError) -> NativeError {
    match e {
        OptionsError::Hook(hook) => hook_error(hook),
        OptionsError::Php(exception) => NativeError::Rethrow(exception),
        other => NativeError::throw("Error", other.to_string()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn numeric_strings_become_int_keys_as_php_casts_them() {
        assert_eq!(string_key(b"123"), Key::Int(123));
        assert_eq!(string_key(b"-5"), Key::Int(-5));
        assert_eq!(string_key(b"0"), Key::Int(0));
        assert_eq!(string_key(b"0123"), Key::Str("0123".into()));
        assert_eq!(string_key(b"-0"), Key::Str("-0".into()));
        assert_eq!(string_key(b"1.5"), Key::Str("1.5".into()));
        assert_eq!(
            string_key(b"99999999999999999999"),
            Key::Str("99999999999999999999".into())
        );
        assert_eq!(string_key(b"a/b.php"), Key::Str("a/b.php".into()));
    }

    #[test]
    fn truthiness_follows_php() {
        assert!(!truthy(&Value::Str("0".into())));
        assert!(truthy(&Value::Str("0.0".into())));
        assert!(!truthy(&Value::Array(Vec::new())));
        assert!(truthy(&Value::Int(-1)));
    }

    #[test]
    fn identity_compares_types_keys_and_order() {
        let a = Value::Array(vec![
            (Key::Int(0), Value::Str("A".into())),
            (Key::Int(1), Value::Str("b".into())),
        ]);
        let b = Value::Array(vec![
            (Key::Int(1), Value::Str("b".into())),
            (Key::Int(0), Value::Str("A".into())),
        ]);
        assert!(identical(&a, &a.clone()));
        assert!(!identical(&a, &b));
        assert!(!identical(&Value::Int(1), &Value::Str("1".into())));
        assert!(identical(
            &Value::Str("x".into()),
            &Value::Bytes(b"x".to_vec())
        ));
    }
}
