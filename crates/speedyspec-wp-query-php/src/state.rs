//! A query object's properties as the Rust state, and back (Data Mapper).
//!
//! The natives read an object's properties through a helper bound to its declaring class
//! (`SpeedySpec\WpQuery\Php\read`), so the protected ones are read too, and write back only what changed
//! (`…\write`): a property the rules left alone keeps whatever value and type a plugin gave it, a property a plugin
//! added stays, and an array property the rules grew (`clauses`) gains its new entries one by one, so the entries
//! WordPress stored by reference stay references.

use speedyspec_php_ext::{Key, Value};
use speedyspec_php_serialize::semantics::{bytes_truthy, to_php_string};
use speedyspec_php_serialize::{PhpKey, PhpValue};
use speedyspec_wp_query_contracts::{DateQueryState, MetaQueryState};

use crate::codec::{Thrown, from_php, helper, string, to_php};

/// The class that declares `WP_Meta_Query`'s properties, whose scope reads and writes them.
pub(crate) const META_CLASS: &str = "WP_Meta_Query";
/// The class that declares `WP_Date_Query`'s properties.
pub(crate) const DATE_CLASS: &str = "WP_Date_Query";

/// A query object's class and properties, as `get_object_vars()` gives them in its declaring class's scope.
pub(crate) fn read(object: &Value, scope: &str) -> Result<(String, Vec<(Key, Value)>), Thrown> {
    let answer = helper("read", &[object.clone(), Value::Str(scope.into())])?;
    let Value::Array(pair) = answer.read().into_owned() else {
        return Err(Thrown(None));
    };
    let mut pair = pair.into_iter().map(|(_, v)| v);
    let class = match pair.next().map(|v| v.read().into_owned()) {
        Some(Value::Str(s)) => s,
        _ => String::new(),
    };
    let vars = match pair.next().map(|v| v.read().into_owned()) {
        Some(Value::Array(items)) => items,
        _ => Vec::new(),
    };
    Ok((class, vars))
}

/// What a write changes: whole properties, and single entries of array properties.
#[derive(Default)]
pub(crate) struct Writes {
    properties: Vec<(Key, Value)>,
    entries: Vec<(Key, Value)>,
}

impl Writes {
    fn property(&mut self, name: &str, value: Value) {
        self.properties.push((Key::Str(name.into()), value));
    }

    fn entry(&mut self, name: &str, key: &PhpKey, value: Value) {
        let key = match key {
            PhpKey::Int(i) => Value::Int(*i),
            PhpKey::Str(s) => string(s),
        };
        let index = Key::Int(self.entries.len() as i64);
        self.entries.push((
            index,
            Value::Array(vec![
                (Key::Int(0), Value::Str(name.into())),
                (Key::Int(1), key),
                (Key::Int(2), value),
            ]),
        ));
    }

    /// Writes them to `object` in `scope`; nothing when nothing changed.
    pub(crate) fn apply(self, object: &Value, scope: &str) -> Result<(), Thrown> {
        if self.properties.is_empty() && self.entries.is_empty() {
            return Ok(());
        }
        helper(
            "write",
            &[
                object.clone(),
                Value::Str(scope.into()),
                Value::Array(self.properties),
                Value::Array(self.entries),
            ],
        )
        .map(|_| ())
    }
}

fn property<'a>(vars: &'a [(Key, Value)], name: &str) -> Option<&'a Value> {
    vars.iter()
        .find(|(k, _)| matches!(k, Key::Str(s) if s == name))
        .map(|(_, v)| v)
}

/// A property as the rules read it; an unset one is null.
fn value(vars: &[(Key, Value)], name: &str) -> Result<PhpValue, Thrown> {
    property(vars, name).map_or(Ok(PhpValue::Null), from_php)
}

fn lossy(value: &PhpValue) -> String {
    String::from_utf8_lossy(&to_php_string(value)).into_owned()
}

/// A string property that may be unset: null reads as `None`, any other value as PHP's string of it.
fn optional_text(vars: &[(Key, Value)], name: &str) -> Result<Option<String>, Thrown> {
    Ok(match value(vars, name)? {
        PhpValue::Null => None,
        other => Some(lossy(&other)),
    })
}

/// A list of strings; anything but an array reads as empty.
fn texts(vars: &[(Key, Value)], name: &str) -> Result<Vec<String>, Thrown> {
    Ok(match value(vars, name)? {
        PhpValue::Array(items) => items.iter().map(|(_, v)| lossy(v)).collect(),
        _ => Vec::new(),
    })
}

fn truthy(value: &PhpValue) -> bool {
    match value {
        PhpValue::Null => false,
        PhpValue::Bool(b) => *b,
        PhpValue::Int(i) => *i != 0,
        PhpValue::Float(f) => *f != 0.0,
        PhpValue::Str(s) => bytes_truthy(s),
        PhpValue::Array(items) => !items.is_empty(),
        _ => true,
    }
}

fn optional(value: &Option<String>) -> Value {
    value
        .as_ref()
        .map_or(Value::Null, |s| Value::Str(s.clone()))
}

fn list(values: &[String]) -> Value {
    Value::Array(
        values
            .iter()
            .enumerate()
            .map(|(i, v)| (Key::Int(i as i64), Value::Str(v.clone())))
            .collect(),
    )
}

/// The changes from `old` to `new` of an array property WordPress only grows (`clauses`): entry by entry when `new`
/// keeps `old`'s keys in order and adds or changes entries, else the whole property.
fn array_writes(
    writes: &mut Writes,
    name: &str,
    old: &PhpValue,
    new: &PhpValue,
) -> Result<(), Thrown> {
    if old == new {
        return Ok(());
    }
    if let (PhpValue::Array(before), PhpValue::Array(after)) = (old, new)
        && before
            .iter()
            .all(|(k, _)| after.iter().any(|(key, _)| key == k))
        && before
            .iter()
            .zip(after.iter())
            .all(|((a, _), (b, _))| a == b)
    {
        for (key, entry) in after {
            if before.iter().find(|(k, _)| k == key).map(|(_, v)| v) != Some(entry) {
                writes.entry(name, key, to_php(entry)?);
            }
        }
        return Ok(());
    }
    writes.property(name, to_php(new)?);
    Ok(())
}

/// `WP_Meta_Query`'s properties as the Rust state.
pub(crate) fn meta_state(vars: &[(Key, Value)]) -> Result<MetaQueryState, Thrown> {
    Ok(MetaQueryState {
        queries: value(vars, "queries")?,
        relation: optional_text(vars, "relation")?,
        meta_table: optional_text(vars, "meta_table")?,
        meta_id_column: optional_text(vars, "meta_id_column")?,
        primary_table: optional_text(vars, "primary_table")?,
        primary_id_column: optional_text(vars, "primary_id_column")?,
        table_aliases: texts(vars, "table_aliases")?,
        clauses: value(vars, "clauses")?,
        has_or_relation: truthy(&value(vars, "has_or_relation")?),
    })
}

/// What changed from `old` to `new`, as writes to a `WP_Meta_Query`.
pub(crate) fn meta_writes(old: &MetaQueryState, new: &MetaQueryState) -> Result<Writes, Thrown> {
    let mut writes = Writes::default();
    if old.queries != new.queries {
        writes.property("queries", to_php(&new.queries)?);
    }
    for (name, before, after) in [
        ("relation", &old.relation, &new.relation),
        ("meta_table", &old.meta_table, &new.meta_table),
        ("meta_id_column", &old.meta_id_column, &new.meta_id_column),
        ("primary_table", &old.primary_table, &new.primary_table),
        (
            "primary_id_column",
            &old.primary_id_column,
            &new.primary_id_column,
        ),
    ] {
        if before != after {
            writes.property(name, optional(after));
        }
    }
    if old.table_aliases != new.table_aliases {
        writes.property("table_aliases", list(&new.table_aliases));
    }
    array_writes(&mut writes, "clauses", &old.clauses, &new.clauses)?;
    if old.has_or_relation != new.has_or_relation {
        writes.property("has_or_relation", Value::Bool(new.has_or_relation));
    }
    Ok(writes)
}

/// `WP_Date_Query`'s properties as the Rust state.
pub(crate) fn date_state(vars: &[(Key, Value)]) -> Result<DateQueryState, Thrown> {
    let text = |name: &str| value(vars, name).map(|v| lossy(&v));
    Ok(DateQueryState {
        queries: value(vars, "queries")?,
        relation: text("relation")?,
        column: text("column")?,
        compare: text("compare")?,
        time_keys: texts(vars, "time_keys")?,
    })
}

/// What changed from `old` to `new`, as writes to a `WP_Date_Query`.
pub(crate) fn date_writes(old: &DateQueryState, new: &DateQueryState) -> Result<Writes, Thrown> {
    let mut writes = Writes::default();
    if old.queries != new.queries {
        writes.property("queries", to_php(&new.queries)?);
    }
    for (name, before, after) in [
        ("relation", &old.relation, &new.relation),
        ("column", &old.column, &new.column),
        ("compare", &old.compare, &new.compare),
    ] {
        if before != after {
            writes.property(name, Value::Str(after.clone()));
        }
    }
    if old.time_keys != new.time_keys {
        writes.property("time_keys", list(&new.time_keys));
    }
    Ok(writes)
}
