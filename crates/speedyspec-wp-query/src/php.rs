//! The PHP built-ins `WP_Meta_Query` calls, over [`PhpValue`], with PHP 8's coercions for a non-strict file
//! (class-wp-meta-query.php declares no `strict_types`) and the `TypeError`s PHP raises where it cannot coerce.

use speedyspec_php_serialize::semantics::{is_empty, to_php_string};
use speedyspec_php_serialize::{PhpKey, PhpValue};
use speedyspec_wp_query_contracts::QueryError;

/// `zend_zval_value_name()`: how a `TypeError` names the value it was given.
fn value_name(value: &PhpValue) -> String {
    match value {
        PhpValue::Null | PhpValue::Ref(_) | PhpValue::ObjectRef(_) => "null".into(),
        PhpValue::Bool(true) => "true".into(),
        PhpValue::Bool(false) => "false".into(),
        PhpValue::Int(_) => "int".into(),
        PhpValue::Float(_) => "float".into(),
        PhpValue::Str(_) => "string".into(),
        PhpValue::Array(_) => "array".into(),
        PhpValue::Object { class, .. }
        | PhpValue::Custom { class, .. }
        | PhpValue::Enum { class, .. } => class.clone(),
    }
}

/// The `TypeError` PHP raises for an internal function's argument: `trim(): Argument #1 ($string) must be of type
/// string, array given`.
pub(crate) fn type_error(
    function: &str,
    position: u8,
    parameter: &str,
    expected: &str,
    value: &PhpValue,
) -> QueryError {
    QueryError::Type(format!(
        "{function}(): Argument #{position} (${parameter}) must be of type {expected}, {} given",
        value_name(value)
    ))
}

/// A `string` parameter of an internal function: scalars and null coerce as `(string)` does (null with a
/// deprecation PHP only reports), arrays and objects are a `TypeError`.
pub(crate) fn string_arg(
    function: &str,
    position: u8,
    parameter: &str,
    value: &PhpValue,
) -> Result<Vec<u8>, QueryError> {
    match value {
        PhpValue::Array(_)
        | PhpValue::Object { .. }
        | PhpValue::Custom { .. }
        | PhpValue::Enum { .. } => Err(type_error(function, position, parameter, "string", value)),
        other => Ok(to_php_string(other)),
    }
}

/// `strtoupper( $string )`: ASCII only, as PHP 8.2+ is.
pub(crate) fn strtoupper(value: &PhpValue) -> Result<Vec<u8>, QueryError> {
    Ok(string_arg("strtoupper", 1, "string", value)?.to_ascii_uppercase())
}

/// `trim( $string )` with its default characters, `" \t\n\r\0\x0B"`.
pub(crate) fn trim(value: &PhpValue) -> Result<Vec<u8>, QueryError> {
    let bytes = string_arg("trim", 1, "string", value)?;
    let strip = |b: &u8| b" \t\n\r\0\x0B".contains(b);
    let start = bytes.iter().position(|b| !strip(b)).unwrap_or(bytes.len());
    let end = bytes
        .iter()
        .rposition(|b| !strip(b))
        .map_or(start, |e| e + 1);
    Ok(bytes[start..end].to_vec())
}

/// `wpdb::esc_like( $text )`: `addcslashes( $text, '_%\\' )`.
pub(crate) fn esc_like(value: &PhpValue) -> Result<Vec<u8>, QueryError> {
    let bytes = string_arg("addcslashes", 1, "string", value)?;
    let mut out = Vec::with_capacity(bytes.len() + 4);
    for b in bytes {
        if matches!(b, b'_' | b'%' | b'\\') {
            out.push(b'\\');
        }
        out.push(b);
    }
    Ok(out)
}

/// `count( $value )`: an array's length; anything else is a `TypeError` in PHP 8.
pub(crate) fn count(value: &PhpValue) -> Result<usize, QueryError> {
    match value {
        PhpValue::Array(items) => Ok(items.len()),
        other => Err(type_error("count", 1, "value", "Countable|array", other)),
    }
}

/// `preg_split( '/[,\s]+/', $subject )`: split at runs of commas and ASCII white space (`\s` is space, `\t`, `\n`,
/// `\v`, `\f` and `\r` in PCRE2), keeping the empty pieces at either end, as a list.
pub(crate) fn split_list(value: &PhpValue) -> Result<PhpValue, QueryError> {
    let subject = string_arg("preg_split", 2, "subject", value)?;
    let separator = |b: u8| matches!(b, b',' | b' ' | b'\t' | b'\n' | 0x0B | 0x0C | b'\r');
    let mut pieces = Vec::new();
    let mut piece = Vec::new();
    let mut i = 0;
    while i < subject.len() {
        if separator(subject[i]) {
            while i < subject.len() && separator(subject[i]) {
                i += 1;
            }
            pieces.push(std::mem::take(&mut piece));
        } else {
            piece.push(subject[i]);
            i += 1;
        }
    }
    pieces.push(piece);
    Ok(list(pieces.into_iter().map(PhpValue::Str).collect()))
}

/// `preg_replace( '/\W/', '_', $subject )`: every byte but `[A-Za-z0-9_]` becomes `_` (no `u` flag, C locale).
pub(crate) fn non_word_to_underscore(subject: &[u8]) -> Vec<u8> {
    subject
        .iter()
        .map(|&b| {
            if b.is_ascii_alphanumeric() || b == b'_' {
                b
            } else {
                b'_'
            }
        })
        .collect()
}

/// PHP's truth of a value: the opposite of `empty()`.
pub(crate) fn truthy(value: &PhpValue) -> bool {
    !is_empty(value)
}

/// A PHP list: `array( $a, $b, … )`.
pub(crate) fn list(values: Vec<PhpValue>) -> PhpValue {
    PhpValue::Array(
        values
            .into_iter()
            .enumerate()
            .map(|(i, v)| (PhpKey::Int(i as i64), v))
            .collect(),
    )
}

/// A string key.
pub(crate) fn key(name: &str) -> PhpKey {
    PhpKey::Str(name.as_bytes().to_vec())
}

/// A string value.
pub(crate) fn string(text: impl AsRef<[u8]>) -> PhpValue {
    PhpValue::Str(text.as_ref().to_vec())
}

/// PHP's `===`: same type and value; arrays with the same pairs in the same order. Floats compare numerically
/// (`NAN !== NAN`, `0.0 === -0.0`), unlike [`PhpValue`]'s bitwise `==`.
pub(crate) fn identical(a: &PhpValue, b: &PhpValue) -> bool {
    match (a, b) {
        (PhpValue::Float(x), PhpValue::Float(y)) => x == y,
        (PhpValue::Array(x), PhpValue::Array(y)) => {
            x.len() == y.len()
                && x.iter()
                    .zip(y)
                    .all(|((kx, vx), (ky, vy))| kx == ky && identical(vx, vy))
        }
        _ => a == b,
    }
}
