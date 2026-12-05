//! The PHP value rules the capability rules lean on: truthiness, casts, appends, comparisons and messages.

use speedyspec_php_serialize::semantics::{is_empty, to_php_int, to_php_string};
use speedyspec_php_serialize::{PhpKey, PhpValue, from_hook_value, to_hook_value};
use speedyspec_wp_hooks_contracts::{HookError, HookName, HookValue, Key};
use speedyspec_wp_users_contracts::UserError;

/// A hook failure as the users API reports it.
pub(crate) fn hook_error(e: HookError) -> UserError {
    UserError::Hook(e.to_string())
}

/// A PHP value as a hook value.
pub(crate) fn hv(value: &PhpValue) -> HookValue {
    to_hook_value(value)
}

/// A hook value as a PHP value, when it has a serialized form (an object passed from PHP may not).
pub(crate) fn pv(value: &HookValue) -> Option<PhpValue> {
    from_hook_value(value).ok()
}

/// A string as a hook value.
pub(crate) fn hs(text: &[u8]) -> HookValue {
    match std::str::from_utf8(text) {
        Ok(s) => HookValue::Str(s.to_owned()),
        Err(_) => HookValue::Bytes(text.to_vec()),
    }
}

/// A hook name from bytes.
pub(crate) fn hook_name(bytes: &[u8]) -> HookName {
    HookName::from(hs(bytes))
}

/// PHP truth of a hook value; an object is true.
pub(crate) fn truthy(value: &HookValue) -> bool {
    pv(value).is_none_or(|v| !is_empty(&v))
}

/// `(int) $value`; an object is `1`, as PHP casts one (with a warning).
pub(crate) fn int_of(value: &HookValue) -> i64 {
    pv(value).map_or(1, |v| to_php_int(&v))
}

/// `(string) $value`; an object without `__toString` (an Error in PHP) is empty here.
pub(crate) fn string_of(value: &PhpValue) -> Vec<u8> {
    to_php_string(value)
}

/// `$user_id === (int) $value`: the strict comparison only an int user id passes.
pub(crate) fn same_user(user_id: &PhpValue, value: &HookValue) -> bool {
    matches!(user_id, PhpValue::Int(id) if *id == int_of(value))
}

/// `$value < 1`, by PHP 8's comparison rules.
pub(crate) fn below_one(value: &PhpValue) -> bool {
    match value {
        PhpValue::Null => true,
        PhpValue::Bool(b) => !b,
        PhpValue::Int(i) => *i < 1,
        PhpValue::Float(f) => *f < 1.0,
        PhpValue::Str(s) => match std::str::from_utf8(s)
            .ok()
            .map(str::trim)
            .and_then(|t| t.parse::<f64>().ok())
        {
            Some(n) => n < 1.0,
            // A non-numeric string is compared with "1" as a string.
            None => s.as_slice() < b"1".as_slice(),
        },
        _ => false,
    }
}

/// `$array[] = $value` on a hook value: an array gains the next int key; `null` becomes `array( $value )`. A
/// scalar is PHP's `Error`.
pub(crate) fn push(array: &mut HookValue, value: HookValue) -> Result<(), UserError> {
    if matches!(array, HookValue::Null) {
        *array = HookValue::Array(Vec::new());
    }
    match array {
        HookValue::Array(items) => {
            let next = items
                .iter()
                .filter_map(|(k, _)| match k {
                    Key::Int(i) => Some(i + 1),
                    Key::Str(_) => None,
                })
                .max()
                .unwrap_or(0)
                .max(0);
            items.push((Key::Int(next), value));
            Ok(())
        }
        HookValue::Str(_) | HookValue::Bytes(_) => Err(UserError::Thrown {
            class: "Error".into(),
            message: "[] operator not supported for strings".into(),
        }),
        _ => Err(UserError::Thrown {
            class: "Error".into(),
            message: "Cannot use a scalar value as an array".into(),
        }),
    }
}

/// `array_merge( $a, $b )` on hook values; a value that isn't an array is PHP's `TypeError`.
pub(crate) fn merge(a: HookValue, b: HookValue) -> Result<HookValue, UserError> {
    let array = |v: HookValue, n: u8| match pv(&v) {
        Some(PhpValue::Array(items)) => Ok(items),
        other => Err(UserError::Type(format!(
            "array_merge(): Argument #{n} must be of type array, {} given",
            type_name(other.as_ref())
        ))),
    };
    let merged = speedyspec_php_serialize::semantics::array_merge(array(a, 1)?, array(b, 2)?);
    Ok(hv(&PhpValue::Array(merged)))
}

fn type_name(value: Option<&PhpValue>) -> &'static str {
    match value {
        Some(PhpValue::Null) => "null",
        Some(PhpValue::Bool(_)) => "bool",
        Some(PhpValue::Int(_)) => "int",
        Some(PhpValue::Float(_)) => "float",
        Some(PhpValue::Str(_)) => "string",
        Some(PhpValue::Array(_)) => "array",
        _ => "object",
    }
}

/// A list of hook values as a PHP list.
pub(crate) fn list(values: Vec<HookValue>) -> HookValue {
    HookValue::Array(
        values
            .into_iter()
            .enumerate()
            .map(|(i, v)| (Key::Int(i as i64), v))
            .collect(),
    )
}

/// PHP's `sprintf()` for the conversions WordPress's translatable formats use: `%s` takes the next argument in
/// order, `%n$s` the n-th, and `%%` is a literal `%`; any other `%` is kept as written. Too few arguments throw
/// PHP 8's `ArgumentCountError` (after the whole format is read, with its message), and `%0$s` its `ValueError`.
pub fn sprintf(format: &[u8], args: &[&[u8]]) -> Result<Vec<u8>, UserError> {
    let mut out = Vec::with_capacity(format.len());
    let mut next = 0;
    let mut needed = 0;
    let mut take = |n: usize, out: &mut Vec<u8>| {
        needed = needed.max(n + 1);
        if let Some(arg) = args.get(n) {
            out.extend_from_slice(arg);
        }
    };
    let mut i = 0;
    while i < format.len() {
        if format[i] != b'%' {
            out.push(format[i]);
            i += 1;
            continue;
        }
        let tail = &format[i + 1..];
        let digits = tail.iter().take_while(|b| b.is_ascii_digit()).count();
        if tail.first() == Some(&b's') {
            take(next, &mut out);
            next += 1;
            i += 2;
        } else if tail.first() == Some(&b'%') {
            out.push(b'%');
            i += 2;
        } else if digits > 0 && tail[digits..].starts_with(b"$s") {
            let n = std::str::from_utf8(&tail[..digits])
                .ok()
                .and_then(|n| n.parse::<usize>().ok())
                .filter(|n| (1..i32::MAX as usize).contains(n))
                .ok_or_else(|| UserError::Thrown {
                    class: "ValueError".into(),
                    message:
                        "Argument number specifier must be greater than zero and less than 2147483647"
                            .into(),
                })?;
            take(n - 1, &mut out);
            i += 1 + digits + 2;
        } else {
            out.push(b'%');
            i += 1;
        }
    }
    if needed > args.len() {
        return Err(UserError::Thrown {
            class: "ArgumentCountError".into(),
            message: format!(
                "{} arguments are required, {} given",
                needed + 1,
                args.len() + 1
            ),
        });
    }
    Ok(out)
}

/// [`sprintf`] over UTF-8 text, for the capability messages.
pub(crate) fn sprintf_str(format: &str, args: &[&str]) -> Result<String, UserError> {
    let args: Vec<&[u8]> = args.iter().map(|a| a.as_bytes()).collect();
    sprintf(format.as_bytes(), &args).map(|out| String::from_utf8_lossy(&out).into_owned())
}

/// `in_array( $value, $array, true )` for a string value.
pub(crate) fn contains_str(array: &PhpValue, value: &[u8]) -> bool {
    matches!(array, PhpValue::Array(items) if items.iter().any(|(_, v)| matches!(v, PhpValue::Str(s) if s == value)))
}

/// A string key.
pub(crate) fn skey(name: &[u8]) -> PhpKey {
    PhpKey::Str(name.to_vec())
}

/// PHP 8's `is_numeric()` for a string: optional leading and trailing whitespace, a sign, digits with an optional
/// fraction, and an optional exponent. Hex (`0x1A`) is not numeric.
pub(crate) fn numeric_string(bytes: &[u8]) -> bool {
    let ws = |b: &u8| matches!(b, b' ' | b'\t' | b'\n' | b'\r' | b'\x0b' | b'\x0c');
    let start = bytes.iter().position(|b| !ws(b)).unwrap_or(bytes.len());
    let end = bytes.iter().rposition(|b| !ws(b)).map_or(start, |e| e + 1);
    let s = &bytes[start..end];
    let mut i = 0;
    if matches!(s.first(), Some(b'+' | b'-')) {
        i += 1;
    }
    let int_digits = s[i..].iter().take_while(|b| b.is_ascii_digit()).count();
    i += int_digits;
    let mut frac_digits = 0;
    if s.get(i) == Some(&b'.') {
        frac_digits = s[i + 1..].iter().take_while(|b| b.is_ascii_digit()).count();
        i += 1 + frac_digits;
    }
    if int_digits + frac_digits == 0 {
        return false;
    }
    if matches!(s.get(i), Some(b'e' | b'E')) {
        let mut j = i + 1;
        if matches!(s.get(j), Some(b'+' | b'-')) {
            j += 1;
        }
        let exp = s[j..].iter().take_while(|b| b.is_ascii_digit()).count();
        if exp == 0 {
            return false;
        }
        i = j + exp;
    }
    i == s.len()
}

/// `is_numeric( $value )`.
pub(crate) fn is_numeric(value: &PhpValue) -> bool {
    match value {
        PhpValue::Int(_) | PhpValue::Float(_) => true,
        PhpValue::Str(s) => numeric_string(s),
        _ => false,
    }
}

/// `gettype( $value )`'s name.
pub(crate) fn gettype(value: &PhpValue) -> &'static str {
    match value {
        PhpValue::Null => "NULL",
        PhpValue::Bool(_) => "boolean",
        PhpValue::Int(_) => "integer",
        PhpValue::Float(_) => "double",
        PhpValue::Str(_) => "string",
        PhpValue::Array(_) => "array",
        _ => "object",
    }
}

/// `trim( $value )` without `strict_types`: a scalar is coerced (a `null` passes as `''`, with PHP's deprecation),
/// an array or an object is PHP's `TypeError`.
pub(crate) fn trim(value: &PhpValue) -> Result<Vec<u8>, UserError> {
    let text = match value {
        PhpValue::Array(_) => {
            return Err(UserError::Type(
                "trim(): Argument #1 ($string) must be of type string, array given".into(),
            ));
        }
        PhpValue::Object { class, .. } | PhpValue::Custom { class, .. } => {
            return Err(UserError::Type(format!(
                "trim(): Argument #1 ($string) must be of type string, {class} given"
            )));
        }
        other => to_php_string(other),
    };
    let cut = |b: &u8| matches!(b, b' ' | b'\t' | b'\n' | b'\r' | b'\0' | b'\x0b');
    let start = text.iter().position(|b| !cut(b)).unwrap_or(text.len());
    let end = text.iter().rposition(|b| !cut(b)).map_or(start, |e| e + 1);
    Ok(text[start..end].to_vec())
}

/// A property of a `stdClass` (or any object) held as a PHP value, `None` when it lacks it.
pub(crate) fn prop<'a>(object: &'a PhpValue, name: &str) -> Option<&'a PhpValue> {
    match object {
        PhpValue::Object { properties, .. } => properties
            .iter()
            .find(|(k, _)| matches!(k, PhpKey::Str(s) if s == name.as_bytes()))
            .map(|(_, v)| v),
        _ => None,
    }
}
