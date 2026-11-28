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
use speedyspec_wp_query::{DateQueryThis, MetaQueryThis};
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

/// `$sql['join']` and `$sql['where']` of an answer, as strings.
fn sql_of(value: &PhpValue) -> MetaSql {
    let part = |name: &str| match value {
        PhpValue::Array(items) => items
            .iter()
            .find(|(k, _)| *k == PhpKey::Str(name.as_bytes().to_vec()))
            .map(|(_, v)| text(v))
            .unwrap_or_default(),
        _ => String::new(),
    };
    MetaSql {
        join: part("join"),
        where_: part("where"),
    }
}

/// `$sql['join']` and `$sql['where']` of an answer, as lists of strings.
fn clause_sql_of(value: &PhpValue) -> ClauseSql {
    let part = |name: &str| match value {
        PhpValue::Array(items) => match items
            .iter()
            .find(|(k, _)| *k == PhpKey::Str(name.as_bytes().to_vec()))
        {
            Some((_, PhpValue::Array(list))) => list.iter().map(|(_, v)| text(v)).collect(),
            _ => Vec::new(),
        },
        _ => Vec::new(),
    };
    ClauseSql {
        join: part("join"),
        where_: part("where"),
    }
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
struct Synced<'a, S> {
    object: &'a Value,
    scope: &'static str,
    last: RefCell<S>,
    state_of: StateOf<S>,
    writes_of: WritesOf<S>,
}

impl<S: Clone> Synced<'_, S> {
    /// Runs `call` on the object with `state` written to it first, and read back after.
    fn around(
        &self,
        state: &mut S,
        call: impl FnOnce() -> Result<Value, Thrown>,
    ) -> Result<Value, QueryError> {
        (self.writes_of)(&self.last.borrow(), state)
            .and_then(|w| w.apply(self.object, self.scope))
            .map_err(thrown_error)?;
        *self.last.borrow_mut() = state.clone();
        let answer = call().map_err(thrown_error)?;
        let (_, vars) = read(self.object, self.scope).map_err(thrown_error)?;
        let now = (self.state_of)(&vars).map_err(thrown_error)?;
        *state = now.clone();
        *self.last.borrow_mut() = now;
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
            synced: Synced {
                object,
                scope: META_CLASS,
                last: RefCell::new(state.clone()),
                state_of: meta_state,
                writes_of: meta_writes,
            },
        }
    }

    /// The state last written to the object or read from it.
    pub(crate) fn last(&self) -> MetaQueryState {
        self.synced.last.borrow().clone()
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
    ) -> Result<String, QueryError> {
        let answer = self
            .synced
            .call(state, "sanitize_relation", vec![php_in(relation)?])?;
        Ok(text(&answer))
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
        Ok(sql_of(&self.synced.call(
            state,
            "get_sql_clauses",
            Vec::new(),
        )?))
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
        Ok(sql_of(&answer))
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
        Ok(clause_sql_of(&answer))
    }

    fn find_compatible_table_alias(
        &self,
        state: &mut MetaQueryState,
        clause: &PhpValue,
        parent: &[(PhpKey, PhpValue)],
        own: Option<usize>,
    ) -> Result<Option<String>, QueryError> {
        let parent = parent_value(parent, own, clause);
        let answer = self.synced.call(
            state,
            "find_compatible_table_alias",
            vec![php_in(clause)?, php_in(&parent)?],
        )?;
        Ok(unless_false(answer).map(|alias| text(&alias)))
    }

    fn get_cast_for_type(
        &self,
        state: &mut MetaQueryState,
        ty: &PhpValue,
    ) -> Result<String, QueryError> {
        let answer = self
            .synced
            .call(state, "get_cast_for_type", vec![php_in(ty)?])?;
        Ok(text(&answer))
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
            synced: Synced {
                object,
                scope: DATE_CLASS,
                last: RefCell::new(state.clone()),
                state_of: date_state,
                writes_of: date_writes,
            },
        }
    }

    /// The state last written to the object or read from it.
    pub(crate) fn last(&self) -> DateQueryState {
        self.synced.last.borrow().clone()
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
    ) -> Result<String, QueryError> {
        let answer = self
            .synced
            .call(state, "sanitize_relation", vec![php_in(relation)?])?;
        Ok(text(&answer))
    }

    fn validate_column(
        &self,
        state: &mut DateQueryState,
        column: &PhpValue,
    ) -> Result<String, QueryError> {
        let answer = self
            .synced
            .call(state, "validate_column", vec![php_in(column)?])?;
        Ok(text(&answer))
    }

    fn get_compare(
        &self,
        state: &mut DateQueryState,
        query: &PhpValue,
    ) -> Result<String, QueryError> {
        let answer = self
            .synced
            .call(state, "get_compare", vec![php_in(query)?])?;
        Ok(text(&answer))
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
        Ok(sql_of(&self.synced.call(
            state,
            "get_sql_clauses",
            Vec::new(),
        )?))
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
        Ok(sql_of(&answer))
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
        Ok(clause_sql_of(&answer))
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
}
