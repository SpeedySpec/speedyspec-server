//! What both query classes do with the SQL their steps answer (`get_sql_for_query()` at class-wp-meta-query.php
//! L477-L547 and class-wp-date-query.php L622-L702), over the answers as PHP values, since an override may answer
//! anything: PHP's offset reads, `count()`, `array_merge()`, `array_filter()`, `array_unique()`, `implode()` and
//! string interpolation, with PHP's errors where PHP raises them.

use speedyspec_php_serialize::semantics::{is_empty, to_php_string};
use speedyspec_php_serialize::{PhpKey, PhpValue};
use speedyspec_wp_query_contracts::{ObjectStrings, QueryError};

use crate::php::{key, string, truthy, type_error};

/// The [`ObjectStrings`] of a caller without PHP: no object has a `__toString()` it can run.
pub struct NoObjectStrings;

impl ObjectStrings for NoObjectStrings {
    fn to_string(&self, _object: &PhpValue) -> Result<Option<Vec<u8>>, QueryError> {
        Ok(None)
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

/// `"$value"`: a value as string interpolation, concatenation and `implode()` make it. A `Stringable` object is its
/// `__toString()` (through `strings`) and any other object PHP's `Error`; an array is `Array`, as PHP makes it
/// (with only a warning).
pub(crate) fn interpolate(
    strings: &dyn ObjectStrings,
    value: &PhpValue,
) -> Result<Vec<u8>, QueryError> {
    match value {
        PhpValue::Enum { .. } => Err(not_a_string(value)),
        PhpValue::Object { .. } | PhpValue::Custom { .. } => {
            strings.to_string(value)?.ok_or_else(|| not_a_string(value))
        }
        PhpValue::Array(_) => Ok(b"Array".to_vec()),
        other => Ok(to_php_string(other)),
    }
}

/// Byte strings joined end to end, as PHP's `.` joins them.
pub(crate) fn concat(parts: &[&[u8]]) -> Vec<u8> {
    parts.concat()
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

/// One level's `$sql_chunks`: the `join` and `where` values its clauses and subqueries gave, as they gave them, under
/// the keys PHP gives them (`array_merge()` keeps a clause's string keys, so an equal one replaces the earlier entry).
#[derive(Default)]
pub(crate) struct Chunks {
    join: Vec<(PhpKey, PhpValue)>,
    where_: Vec<PhpValue>,
}

impl Chunks {
    /// `$sql_chunks['join'][] = $join`: the next int key, one past the largest (`array_merge()` keeps the int keys
    /// `0, 1, …` in order, so that is how many there are).
    fn push_join(&mut self, join: PhpValue) {
        let next = self
            .join
            .iter()
            .filter_map(|(k, _)| match k {
                PhpKey::Int(i) => Some(*i + 1),
                PhpKey::Str(_) => None,
            })
            .max()
            .unwrap_or(0);
        self.join.push((PhpKey::Int(next), join));
    }

    /// A first-order clause's answer (L501-L512): `count( $clause_sql['where'] )`, the first entry when there is
    /// one or the entries joined in parentheses, then `array_merge()` of its `join`: int keys appended in order,
    /// a string key replacing the entry already under it (in its place) or appended.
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
        for (k, v) in items {
            match k {
                PhpKey::Int(_) => self.push_join(v.clone()),
                PhpKey::Str(_) => match self.join.iter_mut().find(|(existing, _)| existing == k) {
                    Some(slot) => slot.1 = v.clone(),
                    None => self.join.push((k.clone(), v.clone())),
                },
            }
        }
        Ok(())
    }

    /// A subquery's answer (L514-L518): its `where` and `join`, as they are.
    pub(crate) fn subquery(&mut self, answer: &PhpValue) -> Result<(), QueryError> {
        self.where_.push(offset(answer, &key("where"))?);
        let join = offset(answer, &key("join"))?;
        self.push_join(join);
        Ok(())
    }

    /// The level's `array( 'join' => …, 'where' => … )` (L521-L545): the empty chunks dropped (`array_filter()`),
    /// the joins kept once each (`array_unique()`, which compares them as strings), and the conditions joined by
    /// `relation` with WordPress's line breaks and indentation. `relation` is interpolated only when there is a
    /// condition to join, after the joins, as WordPress interpolates it.
    pub(crate) fn finish(
        self,
        strings: &dyn ObjectStrings,
        relation: &PhpValue,
        depth: usize,
    ) -> Result<PhpValue, QueryError> {
        let indent = "  ".repeat(depth);
        let mut joins: Vec<Vec<u8>> = Vec::new();
        for (_, join) in self.join.iter().filter(|(_, j)| truthy(j)) {
            let join = interpolate(strings, join)?;
            if !joins.contains(&join) {
                joins.push(join);
            }
        }
        let join = joins.join(b" ".as_slice());
        let kept: Vec<&PhpValue> = self.where_.iter().filter(|w| truthy(w)).collect();
        let where_ = if kept.is_empty() {
            Vec::new()
        } else {
            let relation = interpolate(strings, relation)?;
            let wheres = kept
                .into_iter()
                .map(|w| interpolate(strings, w))
                .collect::<Result<Vec<_>, _>>()?;
            let glue = concat(&[
                format!(" \n  {indent}").as_bytes(),
                &relation,
                format!(" \n  {indent}").as_bytes(),
            ]);
            let mut text = format!("( \n  {indent}").into_bytes();
            text.extend(wheres.join(glue.as_slice()));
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
