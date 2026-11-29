//! The query vars as `WP_Query` reads and writes them: `fill_query_vars()` (L600), and the offset read of `get()`
//! (L1895) and write of `set()` (L1907), over whatever value `$this->query_vars` holds.

use speedyspec_php_serialize::semantics::{get, set, to_array_key};
use speedyspec_php_serialize::{PhpKey, PhpValue};
use speedyspec_wp_query_contracts::{ObjectStrings, QueryError, Slot};

use crate::php::value_name;
use crate::walk::interpolate;

/// The public query vars `fill_query_vars()` fills with `''` when missing (L601-L638), in its order.
pub(crate) const FILLED_KEYS: [&str; 36] = [
    "error",
    "m",
    "p",
    "post_parent",
    "subpost",
    "subpost_id",
    "attachment",
    "attachment_id",
    "name",
    "pagename",
    "page_id",
    "second",
    "minute",
    "hour",
    "day",
    "monthnum",
    "year",
    "w",
    "category_name",
    "tag",
    "cat",
    "tag_id",
    "author",
    "author_name",
    "feed",
    "tb",
    "paged",
    "meta_key",
    "meta_value",
    "preview",
    "s",
    "sentence",
    "title",
    "fields",
    "menu_order",
    "embed",
];

/// The array query vars `fill_query_vars()` fills with `array()` when missing (L644-L661), in its order.
pub(crate) const ARRAY_KEYS: [&str; 16] = [
    "category__in",
    "category__not_in",
    "category__and",
    "post__in",
    "post__not_in",
    "post_name__in",
    "tag__in",
    "tag__not_in",
    "tag__and",
    "tag_slug__in",
    "tag_slug__and",
    "post_parent__in",
    "post_parent__not_in",
    "author__in",
    "author__not_in",
    "search_columns",
];

/// PHP's `Error` with `message`.
fn error(message: String) -> QueryError {
    QueryError::Thrown {
        class: "Error".into(),
        message,
    }
}

/// The `Error` PHP raises for an offset write on a scalar or an object.
fn not_an_array(value: &PhpValue) -> QueryError {
    match value {
        PhpValue::Object { class, .. }
        | PhpValue::Custom { class, .. }
        | PhpValue::Enum { class, .. } => {
            error(format!("Cannot use object of type {class} as array"))
        }
        _ => error("Cannot use a scalar value as an array".into()),
    }
}

/// The `TypeError` for an offset of a type the container does not take.
fn bad_offset(offset: &PhpValue, container: &str) -> QueryError {
    QueryError::Type(format!(
        "Cannot access offset of type {} on {container}",
        value_name(offset)
    ))
}

/// `fill_query_vars( $query_vars )` (L600): each of [`FILLED_KEYS`] that is missing or null set to `''` and each
/// of [`ARRAY_KEYS`] to `array()` (`??=`: in place when the key holds null, appended when it is missing). Null and
/// `false` become an array (PHP only deprecates `false`); a string is PHP's `TypeError`, any other scalar or an
/// object its `Error`.
pub(crate) fn fill_query_vars(query_vars: &PhpValue) -> Result<PhpValue, QueryError> {
    let mut items = match query_vars {
        PhpValue::Null | PhpValue::Bool(false) => Vec::new(),
        PhpValue::Array(items) => items.clone(),
        PhpValue::Str(_) => {
            return Err(QueryError::Type(
                "Cannot access offset of type string on string".into(),
            ));
        }
        other => return Err(not_an_array(other)),
    };
    let fill = |items: &mut Vec<(PhpKey, PhpValue)>, key: &str, value: PhpValue| {
        if get(items, key).is_none_or(|v| matches!(v, PhpValue::Null)) {
            set(items, key, value);
        }
    };
    for key in FILLED_KEYS {
        fill(&mut items, key, PhpValue::Str(Vec::new()));
    }
    for key in ARRAY_KEYS {
        fill(&mut items, key, PhpValue::Array(Vec::new()));
    }
    Ok(PhpValue::Array(items))
}

/// The int a string offset is: a string is one when it starts (after white space) with an integer that no fraction
/// or exponent follows (`" 1"`, `"+1"`, `"01"`, and `"1x"`, which PHP only warns of); null is 0, a bool 0 or 1, a
/// float truncated. `None` for any other string (`"1.0"`, `"x"`), which is not an offset a string has.
fn string_offset(offset: &PhpValue) -> Option<i64> {
    match offset {
        PhpValue::Null => Some(0),
        PhpValue::Bool(b) => Some(i64::from(*b)),
        PhpValue::Int(i) => Some(*i),
        PhpValue::Float(f) => Some(speedyspec_php_serialize::semantics::to_php_int(
            &PhpValue::Float(*f),
        )),
        PhpValue::Str(s) => {
            let space = |b: &u8| matches!(b, b' ' | b'\t' | b'\n' | b'\r' | 0x0B | 0x0C);
            let start = s.iter().position(|b| !space(b)).unwrap_or(s.len());
            let body = &s[start..];
            let sign = usize::from(matches!(body.first(), Some(b'+' | b'-')));
            let digits = body[sign..]
                .iter()
                .take_while(|b| b.is_ascii_digit())
                .count();
            if digits == 0 || matches!(body.get(sign + digits), Some(b'.' | b'e' | b'E')) {
                return None;
            }
            std::str::from_utf8(&body[..sign + digits])
                .ok()?
                .parse()
                .ok()
        }
        _ => None,
    }
}

/// The byte index a string offset reads or writes, counting a negative one from the end; `None` before the start.
fn byte_index(len: usize, offset: i64) -> Option<usize> {
    if offset >= 0 {
        usize::try_from(offset).ok()
    } else {
        let back = usize::try_from(offset.unsigned_abs()).ok()?;
        len.checked_sub(back)
    }
}

/// `$query_vars[ $query_var ] ?? $default_value` (`get()`, L1895), as PHP reads it from whatever the property holds:
/// an array's entry (the key converted as PHP converts one, an array or object key PHP's `TypeError`), a string's
/// byte at an int offset, PHP's `Error` for an object; `default` where the entry is missing or null, and for an
/// unset property, null or any other scalar.
pub(crate) fn offset_get(
    query_vars: &Slot,
    query_var: &PhpValue,
    default: &PhpValue,
) -> Result<PhpValue, QueryError> {
    let Some(vars) = query_vars else {
        return Ok(default.clone());
    };
    match vars {
        PhpValue::Array(items) => {
            let key = to_array_key(query_var).ok_or_else(|| bad_offset(query_var, "array"))?;
            Ok(items
                .iter()
                .find(|(k, _)| *k == key)
                .map(|(_, v)| v)
                .filter(|v| !matches!(v, PhpValue::Null))
                .cloned()
                .unwrap_or_else(|| default.clone()))
        }
        PhpValue::Str(bytes) => {
            if matches!(
                query_var,
                PhpValue::Array(_)
                    | PhpValue::Object { .. }
                    | PhpValue::Custom { .. }
                    | PhpValue::Enum { .. }
            ) {
                return Err(bad_offset(query_var, "string"));
            }
            Ok(string_offset(query_var)
                .and_then(|offset| byte_index(bytes.len(), offset))
                .and_then(|i| bytes.get(i))
                .map_or_else(|| default.clone(), |b| PhpValue::Str(vec![*b])))
        }
        PhpValue::Object { class, .. }
        | PhpValue::Custom { class, .. }
        | PhpValue::Enum { class, .. } => {
            Err(error(format!("Cannot use object of type {class} as array")))
        }
        _ => Ok(default.clone()),
    }
}

/// `$query_vars[ $query_var ] = $value` (`set()`, L1907), as PHP writes it to whatever the property holds: an
/// unset property, null or `false` becomes an array (PHP only deprecates `false`); an array's entry replaced in
/// place or appended (the key converted as PHP converts one, an array or object key PHP's `TypeError`); a string's
/// byte at an int offset (padded with spaces past its end, the value's first byte, an empty value PHP's `Error`, a
/// string offset without a leading integer its `TypeError`, as for a read); PHP's `Error` for any other scalar or an object.
pub(crate) fn offset_set(
    strings: &dyn ObjectStrings,
    query_vars: &mut Slot,
    query_var: &PhpValue,
    value: PhpValue,
) -> Result<(), QueryError> {
    let vars = query_vars.get_or_insert(PhpValue::Null);
    if matches!(vars, PhpValue::Null | PhpValue::Bool(false)) {
        *vars = PhpValue::Array(Vec::new());
    }
    match vars {
        PhpValue::Array(items) => {
            let key = to_array_key(query_var).ok_or_else(|| bad_offset(query_var, "array"))?;
            match items.iter_mut().find(|(k, _)| *k == key) {
                Some(slot) => slot.1 = value,
                None => items.push((key, value)),
            }
            Ok(())
        }
        PhpValue::Str(bytes) => {
            // A write takes the offsets a read takes: a leading integer (`"1x"` with only a warning), not `"1.5"`.
            let offset = match query_var {
                PhpValue::Array(_)
                | PhpValue::Object { .. }
                | PhpValue::Custom { .. }
                | PhpValue::Enum { .. } => None,
                other => string_offset(other),
            }
            .ok_or_else(|| bad_offset(query_var, "string"))?;
            let text = interpolate(strings, &value)?;
            let Some(&first) = text.first() else {
                return Err(error(
                    "Cannot assign an empty string to a string offset".into(),
                ));
            };
            // A negative offset before the start leaves the string as it is (PHP only warns).
            if let Some(i) = byte_index(bytes.len(), offset) {
                if i >= bytes.len() {
                    bytes.resize(i, b' ');
                    bytes.push(first);
                } else {
                    bytes[i] = first;
                }
            }
            Ok(())
        }
        other => Err(not_an_array(other)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::php::{list, string};
    use crate::walk::NoObjectStrings;

    #[test]
    fn offsets_read_and_write_as_php_does() {
        let vars = Some(string("abc"));
        let read = |key: PhpValue| offset_get(&vars, &key, &string("d")).unwrap();
        assert_eq!(read(string("1")), string("b"));
        assert_eq!(read(string(" 1")), string("b"));
        assert_eq!(read(string("1x")), string("b"));
        assert_eq!(read(string("1.0")), string("d"));
        assert_eq!(read(PhpValue::Int(-1)), string("c"));
        assert_eq!(read(PhpValue::Null), string("a"));
        assert_eq!(read(string("cat")), string("d"));
        assert!(matches!(
            offset_get(&Some(PhpValue::Array(Vec::new())), &list(vec![]), &PhpValue::Null),
            Err(QueryError::Type(m)) if m == "Cannot access offset of type array on array"
        ));

        let mut vars = Some(string("abc"));
        offset_set(&NoObjectStrings, &mut vars, &PhpValue::Int(5), string("ZY")).unwrap();
        assert_eq!(vars, Some(string("abc  Z")));
        assert!(matches!(
            offset_set(&NoObjectStrings, &mut vars, &string("k"), string("v")),
            Err(QueryError::Type(m)) if m == "Cannot access offset of type string on string"
        ));
        // PHP 8.5.12: `$s = "abc"; $s[ $offset ] = "Z";`.
        for (offset, written) in [
            ("1x", Some("aZc")),
            ("0x1", Some("Zbc")),
            (" 1", Some("aZc")),
            ("-1", Some("abZ")),
            ("-1x", Some("abZ")),
            ("-5", Some("abc")),
            ("5", Some("abc  Z")),
            ("5x", Some("abc  Z")),
            ("1.5", None),
            ("x1", None),
            ("1e2", None),
            ("99999999999999999999", None),
            ("", None),
        ] {
            let mut vars = Some(string("abc"));
            let outcome = offset_set(&NoObjectStrings, &mut vars, &string(offset), string("Z"));
            match written {
                Some(text) => {
                    assert!(outcome.is_ok(), "{offset:?}");
                    assert_eq!(vars, Some(string(text)), "{offset:?}");
                }
                None => assert!(
                    matches!(&outcome, Err(QueryError::Type(m)) if m == "Cannot access offset of type string on string"),
                    "{offset:?}: {outcome:?}"
                ),
            }
        }
        let mut vars = Some(PhpValue::Int(5));
        assert!(matches!(
            offset_set(&NoObjectStrings, &mut vars, &string("k"), string("v")),
            Err(QueryError::Thrown { message, .. }) if message == "Cannot use a scalar value as an array"
        ));
        let mut vars = None;
        offset_set(&NoObjectStrings, &mut vars, &string("7"), string("v")).unwrap();
        assert_eq!(
            vars,
            Some(PhpValue::Array(vec![(PhpKey::Int(7), string("v"))]))
        );
    }
}
