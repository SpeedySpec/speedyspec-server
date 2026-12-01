//! The query vars as `WP_Query` reads and writes them: `fill_query_vars()` (L600), and the offset read of `get()`
//! (L1895) and write of `set()` (L1907), over whatever value `$this->query_vars` holds. A live `ArrayAccess` object
//! (an `ArrayObject`) there is read and written through [`ObjectValues`]' offsets, as PHP asks its `offsetExists()`,
//! `offsetGet()` and `offsetSet()`.

use speedyspec_php_serialize::semantics::{get, is_empty, set, to_array_key};
use speedyspec_php_serialize::{PhpKey, PhpValue};
use speedyspec_wp_query_contracts::{ObjectStrings, ObjectValues, QueryError, QueryState, Slot};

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
/// `false` become an array (PHP only deprecates `false`); a live object is filled in place through its offsets
/// ([`coalesce_assign`]) and answered as itself; a string is PHP's `TypeError`, any other scalar or a plain object
/// its `Error`.
pub(crate) fn fill_query_vars(
    objects: &dyn ObjectValues,
    query_vars: &PhpValue,
) -> Result<PhpValue, QueryError> {
    if let PhpValue::Custom { .. } = query_vars {
        let mut object = query_vars.clone();
        for key in FILLED_KEYS {
            coalesce_assign(objects, &mut object, key, PhpValue::Str(Vec::new()))?;
        }
        for key in ARRAY_KEYS {
            coalesce_assign(objects, &mut object, key, PhpValue::Array(Vec::new()))?;
        }
        return Ok(object);
    }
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

/// `$object[ $key ] ?? null` of a live `ArrayAccess` object, as PHP reads it: `offsetExists()`, then `offsetGet()`
/// only where that holds; `None` where the entry is missing or null.
fn offset_coalesce(
    objects: &dyn ObjectValues,
    object: &PhpValue,
    key: &PhpValue,
) -> Result<Option<PhpValue>, QueryError> {
    if !objects.offset_exists(object, key)? {
        return Ok(None);
    }
    Ok(Some(objects.offset_get(object, key)?).filter(|v| !matches!(v, PhpValue::Null)))
}

/// `$object[ $key ] ??= $value` of a live `ArrayAccess` object: read as [`offset_coalesce`] reads it, then
/// `offsetSet()` where the entry is missing or null.
fn coalesce_assign(
    objects: &dyn ObjectValues,
    object: &mut PhpValue,
    key: &str,
    value: PhpValue,
) -> Result<(), QueryError> {
    let key = PhpValue::Str(key.as_bytes().to_vec());
    if offset_coalesce(objects, object, &key)?.is_none() {
        objects.offset_set(object, &key, value)?;
    }
    Ok(())
}

/// The int a string offset is: a string is one when it starts (after white space) with an integer that no fraction
/// or exponent follows (`" 1"`, `"+1"`, `"01"`, and `"1x"`, which PHP only warns of); null is 0, a bool 0 or 1, a
/// float truncated. `None` for any other string (`"1.0"`, `"1."`, `"1e2"`, `"x"`), which is not an offset a string
/// has. An `e` is an exponent only with a digit after it (and an optional sign): `"1e"`, `"1E"`, `"1ex"` and `"1e+"`
/// are offset 1, as PHP 8.5 reads them (with only a warning).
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
            let rest = &body[sign + digits..];
            let exponent = || {
                let after = rest.get(1..).unwrap_or_default();
                let after = after
                    .strip_prefix(b"+")
                    .or(after.strip_prefix(b"-"))
                    .unwrap_or(after);
                after.first().is_some_and(u8::is_ascii_digit)
            };
            if digits == 0
                || matches!(rest.first(), Some(b'.'))
                || (matches!(rest.first(), Some(b'e' | b'E')) && exponent())
            {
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
/// byte at an int offset, a live object's through its offsets ([`offset_coalesce`]), PHP's `Error` for a plain
/// object; `default` where the entry is missing or null, and for an unset property, null or any other scalar.
pub(crate) fn offset_get(
    objects: &dyn ObjectValues,
    query_vars: &Slot,
    query_var: &PhpValue,
    default: &PhpValue,
) -> Result<PhpValue, QueryError> {
    let Some(vars) = query_vars else {
        return Ok(default.clone());
    };
    match vars {
        PhpValue::Custom { .. } => {
            Ok(offset_coalesce(objects, vars, query_var)?.unwrap_or_else(|| default.clone()))
        }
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
        PhpValue::Object { class, .. } | PhpValue::Enum { class, .. } => {
            Err(error(format!("Cannot use object of type {class} as array")))
        }
        _ => Ok(default.clone()),
    }
}

/// `$query_vars[ $query_var ] = $value` (`set()`, L1907), as PHP writes it to whatever the property holds: an
/// unset property, null or `false` becomes an array (PHP only deprecates `false`); an array's entry replaced in
/// place or appended (the key converted as PHP converts one, an array or object key PHP's `TypeError`); a string's
/// byte at an int offset (padded with spaces past its end, the value's first byte, an empty value PHP's `Error`, a
/// string offset without a leading integer its `TypeError`, as for a read); a live object's `offsetSet()`; PHP's
/// `Error` for any other scalar or a plain object.
pub(crate) fn offset_set(
    objects: &dyn ObjectValues,
    strings: &dyn ObjectStrings,
    query_vars: &mut Slot,
    query_var: &PhpValue,
    value: PhpValue,
) -> Result<(), QueryError> {
    if let Some(object @ PhpValue::Custom { .. }) = query_vars {
        return objects.offset_set(object, query_var, value);
    }
    write(
        strings,
        query_vars.get_or_insert(PhpValue::Null),
        query_var,
        value,
    )
}

/// `$vars[ $name ] = $value` on whatever `vars` holds, as [`offset_set`] writes it.
pub(crate) fn write(
    strings: &dyn ObjectStrings,
    vars: &mut PhpValue,
    query_var: &PhpValue,
    value: PhpValue,
) -> Result<(), QueryError> {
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

/// Whether `vars` is an object, which no offset of reaches (`Cannot use object of type Foo as array`).
fn object_container(vars: &PhpValue) -> Option<QueryError> {
    match vars {
        PhpValue::Object { class, .. }
        | PhpValue::Custom { class, .. }
        | PhpValue::Enum { class, .. } => {
            Some(error(format!("Cannot use object of type {class} as array")))
        }
        _ => None,
    }
}

/// The byte of `bytes` at `offset`, `None` out of range.
fn byte_at(bytes: &[u8], offset: Option<i64>) -> Option<u8> {
    offset
        .and_then(|offset| byte_index(bytes.len(), offset))
        .and_then(|i| bytes.get(i).copied())
}

/// The byte of `bytes` a string offset `name` reads, `None` where it reads none (out of range, or not an offset).
fn string_byte(bytes: &[u8], name: &PhpValue) -> Option<u8> {
    byte_at(bytes, string_offset(name))
}

/// The int offset `isset()` and `empty()` take on a string: a string only when it is an integer numeric string
/// (white space around it allowed: `"1 "`, `" -1"`, `"+1"`; not `"1x"`, `"1e"`, `"0x"`, `"1e0"` or `"1.0"`, for
/// which `isset()` is false), any other scalar or null as a read takes it.
fn isset_offset(name: &PhpValue) -> Option<i64> {
    match name {
        PhpValue::Str(s) => match crate::php::numeric_string(s) {
            Some(crate::php::Number::Int(i)) => Some(i),
            _ => None,
        },
        PhpValue::Array(_) => None,
        other => string_offset(other),
    }
}

/// `$this->query_vars[ $name ]`, read as [`read`] reads it: null where the property is unset or the key missing.
pub(crate) fn query_var(state: &QueryState, name: &str) -> Result<PhpValue, QueryError> {
    read(
        state.query_vars.as_ref().unwrap_or(&PhpValue::Null),
        &PhpValue::Str(name.as_bytes().to_vec()),
    )
}

/// `$vars[ $name ]` read as PHP reads it: an array's entry (null when missing, which PHP only warns of; an array or
/// object key PHP's `TypeError`), a string's byte at an int offset (`""` past its end; any other offset PHP's
/// `TypeError`), PHP's `Error` for an object, and null for null and the other scalars (PHP only warns).
pub(crate) fn read(vars: &PhpValue, name: &PhpValue) -> Result<PhpValue, QueryError> {
    if let Some(e) = object_container(vars) {
        return Err(e);
    }
    match vars {
        PhpValue::Array(items) => {
            let key = to_array_key(name).ok_or_else(|| bad_offset(name, "array"))?;
            Ok(items
                .iter()
                .find(|(k, _)| *k == key)
                .map_or(PhpValue::Null, |(_, v)| v.clone()))
        }
        PhpValue::Str(bytes) => {
            if string_offset(name).is_none() || matches!(name, PhpValue::Array(_)) {
                return Err(bad_offset(name, "string"));
            }
            Ok(PhpValue::Str(
                string_byte(bytes, name).into_iter().collect(),
            ))
        }
        _ => Ok(PhpValue::Null),
    }
}

/// `isset( $vars[ $name ] )`: an array's entry that is not null, a string's byte at an int offset; PHP's `Error`
/// for an object; false for anything else.
pub(crate) fn isset(vars: &PhpValue, name: &PhpValue) -> Result<bool, QueryError> {
    if let Some(e) = object_container(vars) {
        return Err(e);
    }
    Ok(match vars {
        PhpValue::Array(items) => to_array_key(name).is_some_and(|key| {
            items
                .iter()
                .any(|(k, v)| *k == key && !matches!(v, PhpValue::Null))
        }),
        PhpValue::Str(bytes) => byte_at(bytes, isset_offset(name)).is_some(),
        _ => false,
    })
}

/// `empty( $vars[ $name ] )`: no error for a missing offset or a scalar, PHP's `Error` for an object.
pub(crate) fn empty(vars: &PhpValue, name: &PhpValue) -> Result<bool, QueryError> {
    if let Some(e) = object_container(vars) {
        return Err(e);
    }
    Ok(match vars {
        PhpValue::Array(items) => to_array_key(name).is_none_or(|key| {
            items
                .iter()
                .find(|(k, _)| *k == key)
                .is_none_or(|(_, v)| is_empty(v))
        }),
        PhpValue::Str(bytes) => byte_at(bytes, isset_offset(name)).is_none_or(|b| b == b'0'),
        _ => true,
    })
}

/// `unset( $vars[ $name ] )`: an array's entry removed; PHP's `Error` for a string (`Cannot unset string offsets`)
/// and an object; nothing for null and the other scalars.
pub(crate) fn unset(vars: &mut PhpValue, name: &PhpValue) -> Result<(), QueryError> {
    if let Some(e) = object_container(vars) {
        return Err(e);
    }
    match vars {
        PhpValue::Array(items) => {
            let key = to_array_key(name).ok_or_else(|| bad_offset(name, "array"))?;
            items.retain(|(k, _)| *k != key);
            Ok(())
        }
        PhpValue::Str(_) => Err(error("Cannot unset string offsets".into())),
        _ => Ok(()),
    }
}

/// `$vars[ $name ]` as the target of a nested write (`$vars[ $name ][] = $value`): null and `false` become an
/// array, a missing entry is added as null; on a string PHP's `TypeError` for an offset that is not an int one, else
/// its `Error`, as for any other scalar or an object.
pub(crate) fn entry_mut<'a>(
    vars: &'a mut PhpValue,
    name: &PhpValue,
) -> Result<&'a mut PhpValue, QueryError> {
    if matches!(vars, PhpValue::Null | PhpValue::Bool(false)) {
        *vars = PhpValue::Array(Vec::new());
    }
    match vars {
        PhpValue::Array(items) => {
            let key = to_array_key(name).ok_or_else(|| bad_offset(name, "array"))?;
            let at = match items.iter().position(|(k, _)| *k == key) {
                Some(at) => at,
                None => {
                    items.push((key, PhpValue::Null));
                    items.len() - 1
                }
            };
            Ok(&mut items[at].1)
        }
        PhpValue::Str(_) if string_offset(name).is_none() || matches!(name, PhpValue::Array(_)) => {
            Err(bad_offset(name, "string"))
        }
        PhpValue::Str(_) => Err(error("Cannot use string offset as an array".into())),
        other => Err(not_an_array(other)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::parse::neutral::PlainObjects;
    use crate::php::{list, string};
    use crate::walk::NoObjectStrings;

    /// A live `ArrayAccess` object's offsets, as a double: its entries, and each call made of them.
    #[derive(Default)]
    struct LiveOffsets {
        entries: std::cell::RefCell<Vec<(PhpKey, PhpValue)>>,
        log: std::cell::RefCell<Vec<String>>,
    }

    impl LiveOffsets {
        fn with(entries: Vec<(PhpKey, PhpValue)>) -> Self {
            Self {
                entries: std::cell::RefCell::new(entries),
                ..Self::default()
            }
        }

        fn entry(&self, key: &PhpKey) -> Option<PhpValue> {
            let entries = self.entries.borrow();
            entries
                .iter()
                .find(|(k, _)| k == key)
                .map(|(_, v)| v.clone())
        }

        fn key(&self, call: &str, key: &PhpValue) -> PhpKey {
            let key = to_array_key(key).unwrap();
            let name = match &key {
                PhpKey::Int(i) => i.to_string(),
                PhpKey::Str(s) => String::from_utf8_lossy(s).into_owned(),
            };
            self.log.borrow_mut().push(format!("{call}({name})"));
            key
        }
    }

    impl ObjectValues for LiveOffsets {
        fn property(&self, _: &PhpValue, _: &[u8]) -> Result<Option<PhpValue>, QueryError> {
            Ok(None)
        }

        fn instance_of(&self, _: &PhpValue, _: &str) -> bool {
            false
        }

        fn serialize(&self, _: &PhpValue) -> Result<Vec<u8>, QueryError> {
            Ok(Vec::new())
        }

        fn offset_get(&self, _: &PhpValue, key: &PhpValue) -> Result<PhpValue, QueryError> {
            let key = self.key("offsetGet", key);
            Ok(self.entry(&key).unwrap_or(PhpValue::Null))
        }

        fn offset_exists(&self, _: &PhpValue, key: &PhpValue) -> Result<bool, QueryError> {
            let key = self.key("offsetExists", key);
            Ok(self
                .entry(&key)
                .is_some_and(|v| !matches!(v, PhpValue::Null)))
        }

        fn offset_set(
            &self,
            _: &mut PhpValue,
            key: &PhpValue,
            value: PhpValue,
        ) -> Result<(), QueryError> {
            let key = self.key("offsetSet", key);
            let mut entries = self.entries.borrow_mut();
            match entries.iter_mut().find(|(k, _)| *k == key) {
                Some(slot) => slot.1 = value,
                None => entries.push((key, value)),
            }
            Ok(())
        }
    }

    fn live() -> PhpValue {
        PhpValue::Custom {
            class: "ArrayObject".into(),
            data: b"live".to_vec(),
        }
    }

    #[test]
    fn a_live_query_is_read_and_written_through_its_offsets() {
        let key = |k: &str| PhpKey::Str(k.as_bytes().to_vec());
        // `fill_query_vars()`: `??=` asks offsetExists(), offsetGet() where it holds, offsetSet() where the entry is
        // missing or null, and answers the object itself.
        let objects = LiveOffsets::with(vec![
            (key("p"), PhpValue::Int(3)),
            (key("m"), PhpValue::Null),
        ]);
        assert_eq!(fill_query_vars(&objects, &live()).unwrap(), live());
        let log = objects.log.borrow();
        assert_eq!(
            log[..5],
            [
                "offsetExists(error)",
                "offsetSet(error)",
                "offsetExists(m)",
                "offsetSet(m)",
                "offsetExists(p)",
            ]
        );
        assert_eq!(log[5], "offsetGet(p)");
        assert_eq!(log.len(), 2 * (FILLED_KEYS.len() + ARRAY_KEYS.len()));
        let entries = objects.entries.borrow();
        assert_eq!(entries.len(), FILLED_KEYS.len() + ARRAY_KEYS.len());
        assert_eq!(get(&entries, "p"), Some(&PhpValue::Int(3)));
        assert_eq!(get(&entries, "m"), Some(&string("")));
        assert_eq!(
            get(&entries, "post__in"),
            Some(&PhpValue::Array(Vec::new()))
        );
        drop((log, entries));

        // `get()`: the default where offsetExists() says no or offsetGet() answers null.
        let objects = LiveOffsets::with(vec![
            (key("p"), PhpValue::Int(3)),
            (PhpKey::Int(7), PhpValue::Int(0)),
        ]);
        let vars = Some(live());
        let read = |k: PhpValue| offset_get(&objects, &vars, &k, &string("d")).unwrap();
        assert_eq!(read(string("p")), PhpValue::Int(3));
        assert_eq!(read(string("7")), PhpValue::Int(0));
        assert_eq!(read(string("x")), string("d"));
        assert_eq!(
            *objects.log.borrow(),
            [
                "offsetExists(p)",
                "offsetGet(p)",
                "offsetExists(7)",
                "offsetGet(7)",
                "offsetExists(x)",
            ]
        );

        // `set()`: offsetSet(), the object kept.
        let mut vars = Some(live());
        offset_set(
            &objects,
            &NoObjectStrings,
            &mut vars,
            &string("x"),
            string("v"),
        )
        .unwrap();
        assert_eq!(vars, Some(live()));
        assert_eq!(get(&objects.entries.borrow(), "x"), Some(&string("v")));
        assert_eq!(objects.log.borrow().last().unwrap(), "offsetSet(x)");
    }

    #[test]
    fn offsets_read_and_write_as_php_does() {
        let vars = Some(string("abc"));
        let read = |key: PhpValue| offset_get(&PlainObjects, &vars, &key, &string("d")).unwrap();
        assert_eq!(read(string("1")), string("b"));
        assert_eq!(read(string(" 1")), string("b"));
        assert_eq!(read(string("1x")), string("b"));
        assert_eq!(read(string("1.0")), string("d"));
        assert_eq!(read(PhpValue::Int(-1)), string("c"));
        assert_eq!(read(PhpValue::Null), string("a"));
        assert_eq!(read(string("cat")), string("d"));
        assert!(matches!(
            offset_get(&PlainObjects, &Some(PhpValue::Array(Vec::new())), &list(vec![]), &PhpValue::Null),
            Err(QueryError::Type(m)) if m == "Cannot access offset of type array on array"
        ));

        let mut vars = Some(string("abc"));
        offset_set(
            &PlainObjects,
            &NoObjectStrings,
            &mut vars,
            &PhpValue::Int(5),
            string("ZY"),
        )
        .unwrap();
        assert_eq!(vars, Some(string("abc  Z")));
        assert!(matches!(
            offset_set(&PlainObjects, &NoObjectStrings, &mut vars, &string("k"), string("v")),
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
            let outcome = offset_set(
                &PlainObjects,
                &NoObjectStrings,
                &mut vars,
                &string(offset),
                string("Z"),
            );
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
            offset_set(&PlainObjects, &NoObjectStrings, &mut vars, &string("k"), string("v")),
            Err(QueryError::Thrown { message, .. }) if message == "Cannot use a scalar value as an array"
        ));
        let mut vars = None;
        offset_set(
            &PlainObjects,
            &NoObjectStrings,
            &mut vars,
            &string("7"),
            string("v"),
        )
        .unwrap();
        assert_eq!(
            vars,
            Some(PhpValue::Array(vec![(PhpKey::Int(7), string("v"))]))
        );
    }

    #[test]
    fn exponent_offsets_read_and_write_as_php_does() {
        // PHP 8.5.12: `$s = "abc"; var_dump( $s[ $offset ] ); $s[ $offset ] = "Z";`. An `e` with no digit after it
        // (and an optional sign) is no exponent, so the leading integer is the offset (PHP only warns); a fraction or
        // a real exponent makes the offset a float string, PHP's `TypeError`.
        for (offset, read, written) in [
            ("1e", Some("b"), Some("aZc")),
            ("1E", Some("b"), Some("aZc")),
            ("1ex", Some("b"), Some("aZc")),
            ("1ee", Some("b"), Some("aZc")),
            ("1e+", Some("b"), Some("aZc")),
            ("1e-", Some("b"), Some("aZc")),
            ("1e ", Some("b"), Some("aZc")),
            (" 1e", Some("b"), Some("aZc")),
            ("-1e", Some("c"), Some("abZ")),
            ("0x", Some("a"), Some("Zbc")),
            ("1 ", Some("b"), Some("aZc")),
            ("1e2", None, None),
            ("1e+1", None, None),
            ("1E5x", None, None),
            ("1e2x", None, None),
            ("1.", None, None),
            ("1.x", None, None),
            ("1.5", None, None),
        ] {
            let vars = string("abc");
            match read {
                Some(byte) => assert_eq!(
                    super::read(&vars, &string(offset)).unwrap(),
                    string(byte),
                    "read {offset:?}"
                ),
                None => assert!(
                    matches!(super::read(&vars, &string(offset)), Err(QueryError::Type(m)) if m == "Cannot access offset of type string on string"),
                    "read {offset:?}"
                ),
            }
            let fallback = offset_get(
                &PlainObjects,
                &Some(string("abc")),
                &string(offset),
                &string("d"),
            )
            .unwrap();
            assert_eq!(fallback, string(read.unwrap_or("d")), "?? {offset:?}");
            let mut vars = Some(string("abc"));
            let outcome = offset_set(
                &PlainObjects,
                &NoObjectStrings,
                &mut vars,
                &string(offset),
                string("Z"),
            );
            match written {
                Some(text) => {
                    assert!(outcome.is_ok(), "write {offset:?}");
                    assert_eq!(vars, Some(string(text)), "write {offset:?}");
                }
                None => assert!(
                    matches!(&outcome, Err(QueryError::Type(m)) if m == "Cannot access offset of type string on string"),
                    "write {offset:?}: {outcome:?}"
                ),
            }
        }
    }

    #[test]
    fn isset_and_empty_of_string_offsets_as_php_does() {
        // PHP 8.5.12: `$s = "a0c"; isset( $s[ $offset ] ); empty( $s[ $offset ] );`. Only an integer numeric string
        // is an offset here; a leading-int string that a read takes (with a warning) is not.
        let vars = string("a0c");
        for (offset, set, is_empty) in [
            (string("1"), true, true),
            (string(" 1"), true, true),
            (string("1 "), true, true),
            (string("01"), true, true),
            (string("+1"), true, true),
            (string("-1"), true, false),
            (string(" -1"), true, false),
            (string("-3"), true, false),
            (string("-4"), false, true),
            (string("9"), false, true),
            (string("1e"), false, true),
            (string("1x"), false, true),
            (string("0x"), false, true),
            (string("1e0"), false, true),
            (string("1.0"), false, true),
            (string("1.5"), false, true),
            (string("x"), false, true),
            (string(""), false, true),
            (PhpValue::Int(1), true, true),
            (PhpValue::Int(-1), true, false),
            (PhpValue::Int(9), false, true),
            (PhpValue::Float(1.7), true, true),
            (PhpValue::Bool(true), true, true),
            (PhpValue::Bool(false), true, false),
            (PhpValue::Null, true, false),
        ] {
            assert_eq!(isset(&vars, &offset).unwrap(), set, "isset {offset:?}");
            assert_eq!(empty(&vars, &offset).unwrap(), is_empty, "empty {offset:?}");
        }
    }
}
