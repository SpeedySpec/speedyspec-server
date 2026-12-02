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

/// `sprintf()` for the `%s`, `%1$s` and `%2$s` the capability messages use.
pub(crate) fn sprintf(format: &str, args: &[&str]) -> String {
    let mut out = String::with_capacity(format.len());
    let mut next = 0;
    let mut rest = format;
    while let Some(at) = rest.find('%') {
        out.push_str(&rest[..at]);
        let tail = &rest[at + 1..];
        if let Some(after) = tail.strip_prefix('s') {
            out.push_str(args.get(next).copied().unwrap_or(""));
            next += 1;
            rest = after;
        } else if let Some((n, after)) = tail.split_once("$s")
            && let Ok(n) = n.parse::<usize>()
        {
            out.push_str(args.get(n - 1).copied().unwrap_or(""));
            rest = after;
        } else if let Some(after) = tail.strip_prefix('%') {
            out.push('%');
            rest = after;
        } else {
            out.push('%');
            rest = tail;
        }
    }
    out.push_str(rest);
    out
}

/// `in_array( $value, $array, true )` for a string value.
pub(crate) fn contains_str(array: &PhpValue, value: &[u8]) -> bool {
    matches!(array, PhpValue::Array(items) if items.iter().any(|(_, v)| matches!(v, PhpValue::Str(s) if s == value)))
}

/// A string key.
pub(crate) fn skey(name: &[u8]) -> PhpKey {
    PhpKey::Str(name.to_vec())
}
