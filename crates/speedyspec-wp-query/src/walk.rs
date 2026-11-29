//! What both query classes do with the SQL their steps answer (`get_sql_for_query()` at class-wp-meta-query.php
//! L477-L547 and class-wp-date-query.php L622-L702), over the answers as PHP values, since an override may answer
//! anything: PHP's offset reads, `count()`, `array_merge()`, `array_filter()`, `array_unique()`, `implode()` and
//! string interpolation, with PHP's errors where PHP raises them.

use speedyspec_php_serialize::semantics::{is_empty, to_php_string};
use speedyspec_php_serialize::{PhpKey, PhpValue};
use speedyspec_wp_query_contracts::{ObjectStrings, QueryError};

use crate::php::{key, string, truthy, type_error};

/// The [`ObjectStrings`] of a caller without PHP: no object can be converted, so every one is PHP's `Error`.
pub struct NoObjectStrings;

impl ObjectStrings for NoObjectStrings {
    fn to_string(&self, object: &PhpValue) -> Result<Vec<u8>, QueryError> {
        Err(not_a_string(object))
    }
}

/// PHP's `Error` for an object without `__toString()`.
pub(crate) fn not_a_string(object: &PhpValue) -> QueryError {
    let class = match object {
        PhpValue::Object { class, .. }
        | PhpValue::Custom { class, .. }
        | PhpValue::Enum { class, .. } => class.clone(),
        _ => "stdClass".into(),
    };
    QueryError::Thrown {
        class: "Error".into(),
        message: format!("Object of class {class} could not be converted to string"),
    }
}

/// `"$value"`: a value as string interpolation and `implode()` make it. An object goes through `strings`
/// (`__toString()`, or PHP's `Error`); an array is `Array`, as PHP makes it (with only a warning).
pub(crate) fn interpolate(
    strings: &dyn ObjectStrings,
    value: &PhpValue,
) -> Result<Vec<u8>, QueryError> {
    match value {
        PhpValue::Object { .. } | PhpValue::Custom { .. } | PhpValue::Enum { .. } => {
            strings.to_string(value)
        }
        PhpValue::Array(_) => Ok(b"Array".to_vec()),
        other => Ok(to_php_string(other)),
    }
}

/// [`interpolate`] as text, the way the SQL strings carry it.
pub(crate) fn text(strings: &dyn ObjectStrings, value: &PhpValue) -> Result<String, QueryError> {
    Ok(String::from_utf8_lossy(&interpolate(strings, value)?).into_owned())
}

/// A `string` parameter of an internal function in a file without `strict_types`: an array is its `TypeError`,
/// an object its `__toString()` or the `TypeError`, null `""` (a deprecation PHP only reports).
pub(crate) fn string_param(
    strings: &dyn ObjectStrings,
    function: &str,
    position: u8,
    parameter: &str,
    value: &PhpValue,
) -> Result<Vec<u8>, QueryError> {
    match value {
        PhpValue::Array(_) => Err(type_error(function, position, parameter, "string", value)),
        PhpValue::Object { .. } | PhpValue::Custom { .. } | PhpValue::Enum { .. } => strings
            .to_string(value)
            .map_err(|_| type_error(function, position, parameter, "string", value)),
        other => Ok(to_php_string(other)),
    }
}

/// `$value[ $name ]` read as PHP reads it: an array's entry (null when missing), null on null and the other
/// scalars (PHP only warns), PHP's `TypeError` on a string and its `Error` on an object.
pub(crate) fn offset(value: &PhpValue, name: &PhpKey) -> Result<PhpValue, QueryError> {
    match value {
        PhpValue::Array(items) => Ok(items
            .iter()
            .find(|(k, _)| k == name)
            .map_or(PhpValue::Null, |(_, v)| v.clone())),
        // A string's int offset is its byte there (`""` past its end, which PHP only warns of).
        PhpValue::Str(bytes) => match name {
            PhpKey::Int(i) => Ok(PhpValue::Str(
                usize::try_from(*i)
                    .ok()
                    .and_then(|i| bytes.get(i))
                    .map_or(Vec::new(), |b| vec![*b]),
            )),
            PhpKey::Str(_) => Err(QueryError::Type(
                "Cannot access offset of type string on string".into(),
            )),
        },
        PhpValue::Object { class, .. } | PhpValue::Custom { class, .. } => {
            Err(QueryError::Thrown {
                class: "Error".into(),
                message: format!("Cannot use object of type {class} as array"),
            })
        }
        _ => Ok(PhpValue::Null),
    }
}

/// `empty( $value[ $name ] )`: no error for a missing offset or a scalar, PHP's `Error` for an object.
pub(crate) fn empty_offset(value: &PhpValue, name: &str) -> Result<bool, QueryError> {
    match value {
        PhpValue::Array(items) => Ok(items
            .iter()
            .find(|(k, _)| *k == key(name))
            .is_none_or(|(_, v)| is_empty(v))),
        PhpValue::Object { class, .. } | PhpValue::Custom { class, .. } => {
            Err(QueryError::Thrown {
                class: "Error".into(),
                message: format!("Cannot use object of type {class} as array"),
            })
        }
        _ => Ok(true),
    }
}

/// `$value[ $name ] = $entry` on an array (the only kind the callers write to).
pub(crate) fn set_offset(value: &mut PhpValue, name: &str, entry: PhpValue) {
    if let PhpValue::Array(items) = value {
        match items.iter_mut().find(|(k, _)| *k == key(name)) {
            Some(slot) => slot.1 = entry,
            None => items.push((key(name), entry)),
        }
    }
}

/// One level's `$sql_chunks`: the `join` and `where` values its clauses and subqueries gave, as they gave them.
#[derive(Default)]
pub(crate) struct Chunks {
    join: Vec<PhpValue>,
    where_: Vec<PhpValue>,
}

impl Chunks {
    /// A first-order clause's answer (L501-L512): `count( $clause_sql['where'] )`, the first entry when there is
    /// one or the entries joined in parentheses, then `array_merge()` of its `join`.
    pub(crate) fn clause(
        &mut self,
        strings: &dyn ObjectStrings,
        answer: &PhpValue,
    ) -> Result<(), QueryError> {
        let wheres = offset(answer, &key("where"))?;
        let PhpValue::Array(items) = &wheres else {
            return Err(type_error("count", 1, "value", "Countable|array", &wheres));
        };
        self.where_.push(match items.len() {
            0 => string(""),
            1 => offset(&wheres, &PhpKey::Int(0))?,
            _ => {
                let parts = items
                    .iter()
                    .map(|(_, v)| interpolate(strings, v))
                    .collect::<Result<Vec<_>, _>>()?;
                let mut text = b"( ".to_vec();
                text.extend(parts.join(b" AND ".as_slice()));
                text.extend_from_slice(b" )");
                PhpValue::Str(text)
            }
        });
        let joins = offset(answer, &key("join"))?;
        let PhpValue::Array(items) = &joins else {
            return Err(QueryError::Type(format!(
                "array_merge(): Argument #2 must be of type array, {} given",
                crate::php::value_name(&joins)
            )));
        };
        self.join.extend(items.iter().map(|(_, v)| v.clone()));
        Ok(())
    }

    /// A subquery's answer (L514-L518): its `where` and `join`, as they are.
    pub(crate) fn subquery(&mut self, answer: &PhpValue) -> Result<(), QueryError> {
        self.where_.push(offset(answer, &key("where"))?);
        self.join.push(offset(answer, &key("join"))?);
        Ok(())
    }

    /// The level's `array( 'join' => …, 'where' => … )` (L521-L545): the empty chunks dropped (`array_filter()`),
    /// the joins kept once each (`array_unique()`, which compares them as strings), and the conditions joined by
    /// `relation` with WordPress's line breaks and indentation.
    pub(crate) fn finish(
        self,
        strings: &dyn ObjectStrings,
        relation: &str,
        depth: usize,
    ) -> Result<PhpValue, QueryError> {
        let indent = "  ".repeat(depth);
        let mut joins: Vec<Vec<u8>> = Vec::new();
        for join in self.join.iter().filter(|j| truthy(j)) {
            let join = interpolate(strings, join)?;
            if !joins.contains(&join) {
                joins.push(join);
            }
        }
        let wheres = self
            .where_
            .iter()
            .filter(|w| truthy(w))
            .map(|w| interpolate(strings, w))
            .collect::<Result<Vec<_>, _>>()?;
        let join = joins.join(b" ".as_slice());
        let where_ = if wheres.is_empty() {
            Vec::new()
        } else {
            let glue = format!(" \n  {indent}{relation} \n  {indent}");
            let mut text = format!("( \n  {indent}").into_bytes();
            text.extend(wheres.join(glue.as_bytes()));
            text.extend(format!("\n{indent})").into_bytes());
            text
        };
        Ok(PhpValue::Array(vec![
            (key("join"), PhpValue::Str(join)),
            (key("where"), PhpValue::Str(where_)),
        ]))
    }
}

/// `get_sql_clauses()` (meta L444, date L594) after its walk: ` AND ` before a non-empty `where`, the answer
/// otherwise as it is.
pub(crate) fn and_where(
    strings: &dyn ObjectStrings,
    mut sql: PhpValue,
) -> Result<PhpValue, QueryError> {
    if !empty_offset(&sql, "where")? {
        let mut text = b" AND ".to_vec();
        text.extend(interpolate(strings, &offset(&sql, &key("where"))?)?);
        set_offset(&mut sql, "where", PhpValue::Str(text));
    }
    Ok(sql)
}
