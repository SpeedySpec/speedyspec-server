//! `$this` of a subclass: each step the Rust rules take as `$this->method()` calls the method on the PHP object, so
//! the subclass's override runs where WordPress runs it (Adapter over [`MetaQueryThis`] and [`DateQueryThis`]).
//!
//! The object is the state's home while PHP runs: before each call the state the rules have changed is written to
//! it, and after the call it is read back, so the override sees the properties as WordPress would have set them,
//! and what it changes is what the rules go on with.

use std::cell::RefCell;

use speedyspec_php_ext::{Key, Value};
use speedyspec_php_serialize::semantics::to_php_string;
use speedyspec_php_serialize::{PhpKey, PhpValue};
use speedyspec_wp_hooks_contracts::HookValue;
use speedyspec_wp_query::{DateQueryThis, Exposure, MetaQueryThis};
use speedyspec_wp_query_contracts::{
    ClauseSql, DateQueryState, MetaQueryState, MetaSql, QueryError,
};

use crate::adapters::thrown_error;
use crate::codec::{Thrown, from_php, helper, string, to_php};
use crate::state::{
    DATE_CLASS, META_CLASS, date_state, date_writes, meta_state, meta_writes, read,
};

fn args(values: Vec<Value>) -> Value {
    Value::Array(
        values
            .into_iter()
            .enumerate()
            .map(|(i, v)| (Key::Int(i as i64), v))
            .collect(),
    )
}

fn php_in(value: &PhpValue) -> Result<Value, QueryError> {
    to_php(value).map_err(thrown_error)
}

fn php_out(value: &Value) -> Result<PhpValue, QueryError> {
    from_php(value).map_err(thrown_error)
}

fn text(value: &PhpValue) -> String {
    String::from_utf8_lossy(&to_php_string(value)).into_owned()
}

fn truthy(value: &PhpValue) -> bool {
    !speedyspec_php_serialize::semantics::is_empty(value)
}

/// `$answer` as WordPress reads `false`-or-a-value.
fn unless_false(value: PhpValue) -> Option<PhpValue> {
    match value {
        PhpValue::Bool(false) => None,
        other => Some(other),
    }
}

/// How PHP names a value's type in a `TypeError` (`zend_zval_value_name()`).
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

/// `$value['name']` read as PHP reads it: an array's entry (null when missing), null on null and the other
/// scalars (PHP only warns), PHP's `TypeError` on a string and its `Error` on an object.
fn offset(value: &PhpValue, name: &str) -> Result<PhpValue, QueryError> {
    match value {
        PhpValue::Array(items) => Ok(items
            .iter()
            .find(|(k, _)| *k == PhpKey::Str(name.as_bytes().to_vec()))
            .map(|(_, v)| v.clone())
            .unwrap_or(PhpValue::Null)),
        PhpValue::Str(_) => Err(QueryError::Type(
            "Cannot access offset of type string on string".into(),
        )),
        PhpValue::Object { class, .. } | PhpValue::Custom { class, .. } => {
            Err(QueryError::Thrown {
                class: "Error".into(),
                message: format!("Cannot use object of type {class} as array"),
            })
        }
        _ => Ok(PhpValue::Null),
    }
}

/// An answer's `$sql['join']` and `$sql['where']`, as `get_sql()` and `get_sql_for_query()` read a
/// `get_sql_clauses()` or `get_sql_for_query()` answer: each read as PHP reads an offset, then used as a string.
fn sql_of(value: &PhpValue) -> Result<MetaSql, QueryError> {
    Ok(MetaSql {
        join: text(&offset(value, "join")?),
        where_: text(&offset(value, "where")?),
    })
}

/// A `get_sql_for_clause()` answer as `get_sql_for_query()` reads it (class-wp-meta-query.php L501-L512,
/// class-wp-date-query.php L645-L656): `count( $clause_sql['where'] )`, which is `count()`'s `TypeError` for
/// anything but an array; its first entry (`$clause_sql['where'][0]`) when there is one, all of them otherwise; then
/// `array_merge( $sql_chunks['join'], $clause_sql['join'] )`, `array_merge()`'s `TypeError` for anything but an array.
fn clause_sql_of(value: &PhpValue) -> Result<ClauseSql, QueryError> {
    let where_ = offset(value, "where")?;
    let PhpValue::Array(wheres) = &where_ else {
        return Err(QueryError::Type(format!(
            "count(): Argument #1 ($value) must be of type Countable|array, {} given",
            value_name(&where_)
        )));
    };
    let where_ = if wheres.len() == 1 {
        let first = wheres
            .iter()
            .find(|(k, _)| *k == PhpKey::Int(0))
            .map_or(PhpValue::Null, |(_, v)| v.clone());
        vec![text(&first)]
    } else {
        wheres.iter().map(|(_, v)| text(v)).collect()
    };
    let join = offset(value, "join")?;
    let PhpValue::Array(joins) = &join else {
        return Err(QueryError::Type(format!(
            "array_merge(): Argument #2 must be of type array, {} given",
            value_name(&join)
        )));
    };
    Ok(ClauseSql {
        join: joins.iter().map(|(_, v)| text(v)).collect(),
        where_,
    })
}

/// A clause's parent as WordPress shows it to the clause: its own slot (`own`) holds the clause.
fn parent_value(parent: &[(PhpKey, PhpValue)], own: Option<usize>, clause: &PhpValue) -> PhpValue {
    let mut items = parent.to_vec();
    if let Some(i) = own
        && let Some(entry) = items.get_mut(i)
    {
        entry.1 = clause.clone();
    }
    PhpValue::Array(items)
}

/// How a state is read from an object's properties.
type StateOf<S> = fn(&[(Key, Value)]) -> Result<S, Thrown>;

/// How the changes between two states are written to an object.
type WritesOf<S> = fn(&S, &S) -> Result<crate::state::Writes, Thrown>;

/// A query object and the state last written to it or read from it.
pub(crate) struct Synced<'a, S> {
    object: &'a Value,
    scope: &'static str,
    last: RefCell<S>,
    state_of: StateOf<S>,
    writes_of: WritesOf<S>,
}

impl<'a> Synced<'a, MetaQueryState> {
    /// A `WP_Meta_Query` whose properties `state` holds.
    pub(crate) fn meta(object: &'a Value, state: &MetaQueryState) -> Self {
        Synced {
            object,
            scope: META_CLASS,
            last: RefCell::new(state.clone()),
            state_of: meta_state,
            writes_of: meta_writes,
        }
    }
}

impl<'a> Synced<'a, DateQueryState> {
    /// A `WP_Date_Query` whose properties `state` holds.
    pub(crate) fn date(object: &'a Value, state: &DateQueryState) -> Self {
        Synced {
            object,
            scope: DATE_CLASS,
            last: RefCell::new(state.clone()),
            state_of: date_state,
            writes_of: date_writes,
        }
    }
}

impl<S: Clone> Exposure<S> for Synced<'_, S> {
    fn expose(
        &self,
        state: &mut S,
        fire: &mut dyn FnMut() -> Result<HookValue, QueryError>,
    ) -> Result<HookValue, QueryError> {
        self.push(state)?;
        let answer = fire()?;
        self.pull(state)?;
        Ok(answer)
    }
}

impl<S: Clone> Synced<'_, S> {
    /// The state last written to the object or read from it.
    pub(crate) fn last(&self) -> S {
        self.last.borrow().clone()
    }

    /// Writes what `state` changed to the object.
    fn push(&self, state: &S) -> Result<(), QueryError> {
        (self.writes_of)(&self.last.borrow(), state)
            .and_then(|w| w.apply(self.object, self.scope))
            .map_err(thrown_error)?;
        *self.last.borrow_mut() = state.clone();
        Ok(())
    }

    /// Reads the object back into `state`.
    fn pull(&self, state: &mut S) -> Result<(), QueryError> {
        let (_, vars) = read(self.object, self.scope).map_err(thrown_error)?;
        let now = (self.state_of)(&vars).map_err(thrown_error)?;
        *state = now.clone();
        *self.last.borrow_mut() = now;
        Ok(())
    }

    /// Runs `call` on the object with `state` written to it first, and read back after.
    fn around(
        &self,
        state: &mut S,
        call: impl FnOnce() -> Result<Value, Thrown>,
    ) -> Result<Value, QueryError> {
        self.push(state)?;
        let answer = call().map_err(thrown_error)?;
        self.pull(state)?;
        Ok(answer)
    }

    /// `$this->$method( ...$args )`, called from the declaring class.
    fn call(
        &self,
        state: &mut S,
        method: &str,
        values: Vec<Value>,
    ) -> Result<PhpValue, QueryError> {
        let answer = self.around(state, || {
            helper(
                "call",
                &[
                    self.object.clone(),
                    Value::Str(self.scope.into()),
                    Value::Str(method.into()),
                    args(values),
                ],
            )
        })?;
        php_out(&answer)
    }

    /// `$this->$method( $first, ...$rest )` for a method that takes `$first` by reference: the answer, and `$first`
    /// as the method left it.
    fn call_by_reference(
        &self,
        state: &mut S,
        method: &str,
        first: Value,
        rest: Vec<Value>,
    ) -> Result<(PhpValue, PhpValue), QueryError> {
        let answer = self.around(state, || {
            helper(
                "call_by_reference",
                &[
                    self.object.clone(),
                    Value::Str(self.scope.into()),
                    Value::Str(method.into()),
                    first,
                    args(rest),
                ],
            )
        })?;
        match php_out(&answer)? {
            PhpValue::Array(mut pair) if pair.len() == 2 => {
                let first = pair.pop().map(|(_, v)| v).unwrap_or(PhpValue::Null);
                let answer = pair.pop().map(|(_, v)| v).unwrap_or(PhpValue::Null);
                Ok((answer, first))
            }
            _ => Ok((PhpValue::Null, PhpValue::Null)),
        }
    }
}

/// A `WP_Meta_Query` subclass's `$this`.
pub(crate) struct PhpMeta<'a> {
    synced: Synced<'a, MetaQueryState>,
}

impl<'a> PhpMeta<'a> {
    /// The object, whose properties `state` holds.
    pub(crate) fn new(object: &'a Value, state: &MetaQueryState) -> Self {
        PhpMeta {
            synced: Synced::meta(object, state),
        }
    }

    /// The state last written to the object or read from it.
    pub(crate) fn last(&self) -> MetaQueryState {
        self.synced.last()
    }
}

impl MetaQueryThis for PhpMeta<'_> {
    fn owner(&self) -> HookValue {
        self.synced.object.clone()
    }

    fn sanitize_relation(
        &self,
        state: &mut MetaQueryState,
        relation: &PhpValue,
    ) -> Result<PhpValue, QueryError> {
        self.synced
            .call(state, "sanitize_relation", vec![php_in(relation)?])
    }

    fn is_first_order_clause(
        &self,
        state: &mut MetaQueryState,
        query: &PhpValue,
    ) -> Result<bool, QueryError> {
        let answer = self
            .synced
            .call(state, "is_first_order_clause", vec![php_in(query)?])?;
        Ok(truthy(&answer))
    }

    fn sanitize_query(
        &self,
        state: &mut MetaQueryState,
        queries: &PhpValue,
    ) -> Result<PhpValue, QueryError> {
        self.synced
            .call(state, "sanitize_query", vec![php_in(queries)?])
    }

    fn construct(
        &self,
        state: &mut MetaQueryState,
        meta_query: &PhpValue,
    ) -> Result<(), QueryError> {
        self.synced
            .call(state, "__construct", vec![php_in(meta_query)?])
            .map(|_| ())
    }

    fn get_sql_clauses(&self, state: &mut MetaQueryState) -> Result<MetaSql, QueryError> {
        sql_of(&self.synced.call(state, "get_sql_clauses", Vec::new())?)
    }

    fn get_sql_for_query(
        &self,
        state: &mut MetaQueryState,
        query: &mut PhpValue,
        depth: usize,
    ) -> Result<MetaSql, QueryError> {
        let (answer, changed) = self.synced.call_by_reference(
            state,
            "get_sql_for_query",
            php_in(query)?,
            vec![Value::Int(depth as i64)],
        )?;
        *query = changed;
        sql_of(&answer)
    }

    fn get_sql_for_clause(
        &self,
        state: &mut MetaQueryState,
        clause: &mut PhpValue,
        parent: &[(PhpKey, PhpValue)],
        own: Option<usize>,
        clause_key: &PhpValue,
    ) -> Result<ClauseSql, QueryError> {
        let parent = parent_value(parent, own, clause);
        let (answer, changed) = self.synced.call_by_reference(
            state,
            "get_sql_for_clause",
            php_in(clause)?,
            vec![php_in(&parent)?, php_in(clause_key)?],
        )?;
        *clause = changed;
        clause_sql_of(&answer)
    }

    fn find_compatible_table_alias(
        &self,
        state: &mut MetaQueryState,
        clause: &PhpValue,
        parent: &[(PhpKey, PhpValue)],
        own: Option<usize>,
    ) -> Result<Option<PhpValue>, QueryError> {
        let parent = parent_value(parent, own, clause);
        let answer = self.synced.call(
            state,
            "find_compatible_table_alias",
            vec![php_in(clause)?, php_in(&parent)?],
        )?;
        Ok(unless_false(answer))
    }

    fn get_cast_for_type(
        &self,
        state: &mut MetaQueryState,
        ty: &PhpValue,
    ) -> Result<PhpValue, QueryError> {
        self.synced
            .call(state, "get_cast_for_type", vec![php_in(ty)?])
    }

    fn expose(
        &self,
        state: &mut MetaQueryState,
        fire: &mut dyn FnMut() -> Result<HookValue, QueryError>,
    ) -> Result<HookValue, QueryError> {
        self.synced.expose(state, fire)
    }
}

/// A `WP_Date_Query` subclass's `$this`.
pub(crate) struct PhpDate<'a> {
    synced: Synced<'a, DateQueryState>,
}

impl<'a> PhpDate<'a> {
    /// The object, whose properties `state` holds.
    pub(crate) fn new(object: &'a Value, state: &DateQueryState) -> Self {
        PhpDate {
            synced: Synced::date(object, state),
        }
    }

    /// The state last written to the object or read from it.
    pub(crate) fn last(&self) -> DateQueryState {
        self.synced.last()
    }
}

fn word(text: &str) -> Value {
    string(text.as_bytes())
}

impl DateQueryThis for PhpDate<'_> {
    fn owner(&self) -> HookValue {
        self.synced.object.clone()
    }

    fn sanitize_relation(
        &self,
        state: &mut DateQueryState,
        relation: &PhpValue,
    ) -> Result<PhpValue, QueryError> {
        self.synced
            .call(state, "sanitize_relation", vec![php_in(relation)?])
    }

    fn validate_column(
        &self,
        state: &mut DateQueryState,
        column: &PhpValue,
    ) -> Result<PhpValue, QueryError> {
        self.synced
            .call(state, "validate_column", vec![php_in(column)?])
    }

    fn get_compare(
        &self,
        state: &mut DateQueryState,
        query: &PhpValue,
    ) -> Result<PhpValue, QueryError> {
        self.synced.call(state, "get_compare", vec![php_in(query)?])
    }

    fn sanitize_query(
        &self,
        state: &mut DateQueryState,
        queries: &PhpValue,
        parent: Option<&PhpValue>,
    ) -> Result<PhpValue, QueryError> {
        let parent = match parent {
            Some(parent) => php_in(parent)?,
            None => Value::Null,
        };
        self.synced
            .call(state, "sanitize_query", vec![php_in(queries)?, parent])
    }

    fn is_first_order_clause(
        &self,
        state: &mut DateQueryState,
        query: &PhpValue,
    ) -> Result<bool, QueryError> {
        let answer = self
            .synced
            .call(state, "is_first_order_clause", vec![php_in(query)?])?;
        Ok(truthy(&answer))
    }

    fn validate_date_values(
        &self,
        state: &mut DateQueryState,
        date_query: &PhpValue,
    ) -> Result<bool, QueryError> {
        let answer = self
            .synced
            .call(state, "validate_date_values", vec![php_in(date_query)?])?;
        Ok(truthy(&answer))
    }

    fn get_sql_clauses(&self, state: &mut DateQueryState) -> Result<MetaSql, QueryError> {
        sql_of(&self.synced.call(state, "get_sql_clauses", Vec::new())?)
    }

    fn get_sql_for_query(
        &self,
        state: &mut DateQueryState,
        query: &PhpValue,
        depth: usize,
    ) -> Result<MetaSql, QueryError> {
        let answer = self.synced.call(
            state,
            "get_sql_for_query",
            vec![php_in(query)?, Value::Int(depth as i64)],
        )?;
        sql_of(&answer)
    }

    fn get_sql_for_clause(
        &self,
        state: &mut DateQueryState,
        query: &PhpValue,
        parent: &PhpValue,
    ) -> Result<ClauseSql, QueryError> {
        let answer = self.synced.call(
            state,
            "get_sql_for_clause",
            vec![php_in(query)?, php_in(parent)?],
        )?;
        clause_sql_of(&answer)
    }

    fn build_mysql_datetime(
        &self,
        state: &mut DateQueryState,
        datetime: &PhpValue,
        default_to_max: bool,
    ) -> Result<Option<String>, QueryError> {
        let answer = self.synced.call(
            state,
            "build_mysql_datetime",
            vec![php_in(datetime)?, Value::Bool(default_to_max)],
        )?;
        Ok(unless_false(answer).map(|d| text(&d)))
    }

    fn build_value(
        &self,
        state: &mut DateQueryState,
        compare: &str,
        value: &PhpValue,
    ) -> Result<Option<PhpValue>, QueryError> {
        let answer = self
            .synced
            .call(state, "build_value", vec![word(compare), php_in(value)?])?;
        Ok(unless_false(answer))
    }

    fn build_time_query(
        &self,
        state: &mut DateQueryState,
        column: &str,
        compare: &str,
        hour: &PhpValue,
        minute: &PhpValue,
        second: &PhpValue,
    ) -> Result<Option<String>, QueryError> {
        let answer = self.synced.call(
            state,
            "build_time_query",
            vec![
                word(column),
                word(compare),
                php_in(hour)?,
                php_in(minute)?,
                php_in(second)?,
            ],
        )?;
        Ok(unless_false(answer).map(|t| text(&t)))
    }

    fn expose(
        &self,
        state: &mut DateQueryState,
        fire: &mut dyn FnMut() -> Result<HookValue, QueryError>,
    ) -> Result<HookValue, QueryError> {
        self.synced.expose(state, fire)
    }
}
