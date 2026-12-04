//! Calling PHP from the native functions, and PHP's value semantics they need: string conversion, array keys,
//! nested array writes, output.

use std::rc::Rc;

use speedyspec_hooks::{Key, Value};
use speedyspec_php::native::NativeError;
use speedyspec_php::{CallFailure, PhpError};
use speedyspec_wp_hooks_contracts::HookError;
pub(crate) use speedyspec_wp_settings::{php_key, truthy};

/// Marks a [`HookError`] raised while PHP unwinds (`exit()`, a fatal error): nothing is thrown for it.
pub(crate) struct Unwinding;

/// A failed PHP call as a native error: an exception rethrown as the same object, PHP unwinding left alone.
pub(crate) fn native_failure(failure: CallFailure) -> NativeError {
    match (failure.exception, failure.error) {
        (Some(exception), _) => NativeError::Rethrow(exception),
        (None, PhpError::Exit(_) | PhpError::Fatal { .. }) => NativeError::Silent,
        (None, error) => NativeError::throw("Error", error.to_string()),
    }
}

/// A failed PHP call as a hook error that keeps what [`native_error`] needs to rethrow it.
pub(crate) fn hook_failure(failure: CallFailure) -> HookError {
    let message = failure.error.to_string();
    let payload: Rc<dyn std::any::Any> = match (failure.exception, failure.error) {
        (Some(exception), _) => Rc::new(exception),
        (None, PhpError::Exit(_) | PhpError::Fatal { .. }) => Rc::new(Unwinding),
        (None, _) => {
            return HookError::message(message);
        }
    };
    HookError {
        message,
        payload: Some(payload),
    }
}

/// A hook error as PHP sees it: a PHP exception rethrown, PHP unwinding left alone (any other carried payload is a
/// bridge's unwinding mark), anything else an `Error`.
pub(crate) fn native_error(err: HookError) -> NativeError {
    let Some(payload) = err.payload else {
        return NativeError::throw("Error", err.message);
    };
    match payload.downcast_ref::<Value>() {
        Some(exception) => NativeError::Rethrow(exception.clone()),
        None => NativeError::Silent,
    }
}

/// `$callable(...$args)` in PHP.
pub(crate) fn call_value(callable: &Value, args: &[Value]) -> Result<Value, NativeError> {
    speedyspec_php::call_catching(callable, args).map_err(native_failure)
}

/// `name(...$args)` in PHP.
pub(crate) fn call(name: &str, args: &[Value]) -> Result<Value, NativeError> {
    call_value(&Value::Str(name.to_owned()), args)
}

/// `name(...$args)` in PHP, failing as a hook error.
pub(crate) fn call_hook(name: &str, args: &[Value]) -> Result<Value, HookError> {
    speedyspec_php::call_catching(&Value::Str(name.to_owned()), args).map_err(hook_failure)
}

/// `function_exists( $name )`.
pub(crate) fn exists(name: &str) -> bool {
    call("function_exists", &[Value::Str(name.to_owned())]).is_ok_and(|v| truthy(&v))
}

/// `__( $text )`, or `text` when WordPress's translation functions are not loaded.
pub(crate) fn translate(text: &str) -> Result<Value, NativeError> {
    if !exists("__") {
        return Ok(Value::Str(text.to_owned()));
    }
    call("__", &[Value::Str(text.to_owned())])
}

/// Prints `bytes` (`echo`).
pub(crate) fn echo(bytes: Vec<u8>) -> Result<(), NativeError> {
    if bytes.is_empty() {
        return Ok(());
    }
    call("printf", &[Value::Str("%s".into()), string_value(bytes)]).map(|_| ())
}

/// A PHP string of `bytes`.
pub(crate) fn string_value(bytes: Vec<u8>) -> Value {
    match String::from_utf8(bytes) {
        Ok(s) => Value::Str(s),
        Err(e) => Value::Bytes(e.into_bytes()),
    }
}

/// PHP's `(string)`: scalars in Rust, floats and objects through PHP's `strval()` (so `__toString()` runs and a
/// float prints as PHP prints it), an array as `Array`.
pub(crate) fn string_of(value: &Value) -> Result<Vec<u8>, NativeError> {
    Ok(match value {
        Value::Null | Value::Bool(false) => Vec::new(),
        Value::Bool(true) => b"1".to_vec(),
        Value::Int(i) => i.to_string().into_bytes(),
        Value::Str(s) => s.as_bytes().to_vec(),
        Value::Bytes(b) => b.clone(),
        Value::Array(_) => b"Array".to_vec(),
        Value::Float(_) | Value::Opaque(_) => {
            bytes_of(&call("strval", std::slice::from_ref(value))?)
        }
    })
}

/// The bytes of a string value; anything else is empty.
pub(crate) fn bytes_of(value: &Value) -> Vec<u8> {
    match value {
        Value::Str(s) => s.as_bytes().to_vec(),
        Value::Bytes(b) => b.clone(),
        _ => Vec::new(),
    }
}

/// PHP's `(string)` of a scalar, for the typed views (arrays and objects are empty).
pub(crate) fn text_of(value: &Value) -> String {
    match &*value.read() {
        Value::Str(s) => s.clone(),
        Value::Bytes(b) => String::from_utf8_lossy(b).into_owned(),
        Value::Int(i) => i.to_string(),
        Value::Float(f) => f.to_string(),
        Value::Bool(true) => "1".to_owned(),
        _ => String::new(),
    }
}

/// PHP's `empty()` of a value that may be missing.
pub(crate) fn empty(value: Option<&Value>) -> bool {
    value.is_none_or(|v| !truthy(v))
}

/// `$value === ''`.
pub(crate) fn is_empty_string(value: &Value) -> bool {
    match value {
        Value::Str(s) => s.is_empty(),
        Value::Bytes(b) => b.is_empty(),
        _ => false,
    }
}

/// The key `$array[ $value ]` uses; an array or an object is no key.
pub(crate) fn key_of(value: &Value) -> Result<Key, NativeError> {
    Ok(match value {
        Value::Null => Key::Str(String::new()),
        Value::Bool(b) => Key::Int(i64::from(*b)),
        Value::Int(i) => Key::Int(*i),
        Value::Float(f) => Key::Int(f.trunc() as i64),
        Value::Str(s) => php_key(s),
        Value::Bytes(b) => Key::Str(String::from_utf8_lossy(b).into_owned()),
        Value::Array(_) | Value::Opaque(_) => {
            return Err(NativeError::throw("TypeError", "Illegal offset type"));
        }
    })
}

/// `$array[ $key ]` of an array value, when set.
pub(crate) fn get<'a>(value: &'a Value, key: &Key) -> Option<&'a Value> {
    match value {
        Value::Array(items) => items.iter().find(|(k, _)| k == key).map(|(_, v)| v),
        _ => None,
    }
}

/// `isset( $array[ $key ] )`.
pub(crate) fn isset<'a>(value: &'a Value, key: &Key) -> Option<&'a Value> {
    get(value, key).filter(|v| !matches!(v, Value::Null))
}

/// PHP's `(array)`: `null` is empty, an array itself, anything else a one-element list.
pub(crate) fn cast_array(value: Value) -> Vec<(Key, Value)> {
    match value {
        Value::Null => Vec::new(),
        Value::Array(items) => items,
        other => vec![(Key::Int(0), other)],
    }
}

/// `$value[ $path[0] ][ $path[1] ]... = $new`, creating arrays on the way (as PHP does over `null`).
pub(crate) fn set_path(value: Value, path: &[Key], new: Value) -> Value {
    let Some((first, rest)) = path.split_first() else {
        return new;
    };
    let mut items = match value {
        Value::Array(items) => items,
        _ => Vec::new(),
    };
    match items.iter_mut().find(|(k, _)| k == first) {
        Some((_, slot)) => {
            let old = std::mem::replace(slot, Value::Null);
            *slot = set_path(old, rest, new);
        }
        None => items.push((first.clone(), set_path(Value::Null, rest, new))),
    }
    Value::Array(items)
}

/// `$GLOBALS[ $name ]`, `null` when unset. A global PHP holds but Rust cannot read (an array that contains itself)
/// is an error, so it is never overwritten.
pub(crate) fn read_global(name: &str) -> Result<Value, NativeError> {
    match speedyspec_php::global(name) {
        Some(value) => Ok(value),
        None if speedyspec_php::global_array_keys(name).is_some() => Err(NativeError::throw(
            "Error",
            format!("SpeedySpec settings: the global ${name} cannot be read"),
        )),
        None => Ok(Value::Null),
    }
}

/// `$GLOBALS[ $name ] = $value`.
pub(crate) fn write_global(name: &str, value: &Value) -> Result<(), NativeError> {
    speedyspec_php::set_global(name, value).map_err(|e| NativeError::throw("Error", e.to_string()))
}

/// `$GLOBALS[ $name ][] = $value`: in place when it is an array, a new list over `null` or `false`; anything else is
/// left alone.
pub(crate) fn push_global(name: &str, value: &Value) -> Result<(), NativeError> {
    match speedyspec_php::global_push(name, value) {
        Ok(true) => Ok(()),
        Ok(false) => match read_global(name)? {
            Value::Null | Value::Bool(false) => {
                write_global(name, &Value::Array(vec![(Key::Int(0), value.clone())]))
            }
            _ => Ok(()),
        },
        Err(e) => Err(NativeError::throw("Error", e.to_string())),
    }
}

/// The ArgumentCountError PHP throws when an internal function gets fewer than `required` arguments.
pub(crate) fn require_args(
    function: &str,
    args: &[Value],
    required: usize,
    exactly: bool,
) -> Result<(), NativeError> {
    if args.len() >= required {
        return Ok(());
    }
    Err(NativeError::throw(
        "ArgumentCountError",
        format!(
            "Too few arguments to function {function}(), {} passed and {} {required} expected",
            args.len(),
            if exactly { "exactly" } else { "at least" }
        ),
    ))
}

/// The `i`th argument, or `default` when not passed.
pub(crate) fn arg_or(args: &[Value], i: usize, default: Value) -> Value {
    args.get(i).cloned().unwrap_or(default)
}
