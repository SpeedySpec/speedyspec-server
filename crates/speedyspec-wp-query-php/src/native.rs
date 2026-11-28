//! The native functions the classes' methods call, one per method, each given the object as its first argument.
//!
//! Each reads the object's properties into the Rust state ([`crate::state`]), runs WordPress's method body
//! ([`MetaQueryApi`]'s and [`DateQueryApi`]'s `*_with` methods), and writes back what changed. When the object is
//! exactly `WP_Meta_Query` or `WP_Date_Query`, every step runs in Rust ([`NativeMeta`], [`NativeDate`]); for a
//! subclass each `$this->method()` step calls the object's method ([`PhpMeta`], [`PhpDate`]), so an override runs
//! where WordPress runs it.
//!
//! Errors reach PHP as WordPress raises them: a PHP exception a callback or port threw is rethrown as the same
//! object; [`QueryError::Type`] is a `TypeError` with PHP's message, [`QueryError::Thrown`] its class with its
//! message, and [`QueryError::Recursion`] an `Error` (`compat/date-query/breaks.json`).

use std::rc::Rc;

use speedyspec_php::ext_php_rs::builders::FunctionBuilder;
use speedyspec_php::native::{self, NativeError};
use speedyspec_php_ext::{Key, Value};
use speedyspec_php_serialize::semantics::{to_php_int, to_php_string};
use speedyspec_php_serialize::{PhpKey, PhpValue};
use speedyspec_wp_query::{DateQueryApi, DateQueryThis, MetaQueryApi, MetaQueryThis};
use speedyspec_wp_query_contracts::{
    ClauseSql, DateQueries, DateQueryState, MetaQueryState, MetaSql, QueryError,
};

use crate::adapters::take_parked;
use crate::codec::{Thrown, entered, from_php, string, to_php};
use crate::state::{
    DATE_CLASS, META_CLASS, date_state, date_writes, meta_state, meta_writes, read,
};
use crate::this::{PhpDate, PhpMeta, Synced};

/// The namespace of the native functions.
pub const NATIVE: &str = "SpeedySpec\\WpQuery\\Native\\";

type R = Result<Value, NativeError>;

/// A native function's body.
type Native = fn(&[Value]) -> R;

/// Every native function, registered under [`NATIVE`].
pub(crate) fn functions() -> Vec<FunctionBuilder<'static>> {
    let natives: [(&str, Native); 26] = [
        ("meta_construct", meta_construct),
        ("meta_sanitize_query", meta_sanitize_query),
        ("meta_sanitize_relation", meta_sanitize_relation),
        ("meta_is_first_order_clause", meta_is_first_order_clause),
        ("meta_parse_query_vars", meta_parse_query_vars),
        ("meta_get_cast_for_type", meta_get_cast_for_type),
        ("meta_get_sql", meta_get_sql),
        ("meta_get_sql_clauses", meta_get_sql_clauses),
        ("meta_get_sql_for_query", meta_get_sql_for_query),
        ("meta_get_sql_for_clause", meta_get_sql_for_clause),
        (
            "meta_find_compatible_table_alias",
            meta_find_compatible_table_alias,
        ),
        ("date_construct", date_construct),
        ("date_sanitize_query", date_sanitize_query),
        ("date_is_first_order_clause", date_is_first_order_clause),
        ("date_get_compare", date_get_compare),
        ("date_validate_date_values", date_validate_date_values),
        ("date_validate_column", date_validate_column),
        ("date_get_sql", date_get_sql),
        ("date_get_sql_clauses", date_get_sql_clauses),
        ("date_get_sql_for_query", date_get_sql_for_query),
        ("date_get_sql_for_subquery", date_get_sql_for_subquery),
        ("date_get_sql_for_clause", date_get_sql_for_clause),
        ("date_build_value", date_build_value),
        ("date_build_mysql_datetime", date_build_mysql_datetime),
        ("date_build_time_query", date_build_time_query),
        ("date_sanitize_relation", date_sanitize_relation),
    ];
    natives
        .into_iter()
        .map(|(name, body)| {
            native::function(&format!("{NATIVE}{name}"), move |x| {
                entered(|| {
                    let out = body(x);
                    // An exception a port kept while the work went on is what WordPress would have thrown, whatever
                    // the native made of it.
                    match take_parked() {
                        Some(exception) => Err(NativeError::Rethrow(exception)),
                        None => out,
                    }
                })
            })
        })
        .collect()
}

/// A query error as PHP sees it (see the module's docs).
fn fail(error: QueryError) -> NativeError {
    if let Some(exception) = take_parked() {
        return NativeError::Rethrow(exception);
    }
    match error {
        QueryError::Type(message) => NativeError::throw("TypeError", message),
        QueryError::Thrown { class, message } => NativeError::throw(&class, message),
        QueryError::Recursion(message) => NativeError::throw("Error", message),
        other => NativeError::throw("Error", other.to_string()),
    }
}

/// A conversion PHP failed: its exception, or nothing to throw while PHP unwinds.
fn thrown(t: Thrown) -> NativeError {
    if let Some(exception) = take_parked() {
        return NativeError::Rethrow(exception);
    }
    match t.0 {
        Some(exception) => NativeError::Rethrow(exception),
        None => NativeError::Silent,
    }
}

fn a(x: &[Value], i: usize) -> Value {
    x.get(i).cloned().unwrap_or(Value::Null)
}

/// The object the method was called on.
fn object(x: &[Value]) -> Result<Value, NativeError> {
    let this = a(x, 0);
    if speedyspec_php::object_id(&this.read()).is_none() {
        return Err(NativeError::throw(
            "Error",
            "the native query functions are called by the query classes, with the object",
        ));
    }
    Ok(this)
}

fn php_in(value: &Value) -> Result<PhpValue, NativeError> {
    from_php(value).map_err(thrown)
}

fn php_out(value: &PhpValue) -> R {
    to_php(value).map_err(thrown)
}

/// PHP's string of an argument.
fn text(value: &Value) -> Result<String, NativeError> {
    Ok(String::from_utf8_lossy(&to_php_string(&php_in(value)?)).into_owned())
}

/// PHP's truth of an argument.
fn truthy(value: &Value) -> Result<bool, NativeError> {
    Ok(!speedyspec_php_serialize::semantics::is_empty(&php_in(
        value,
    )?))
}

/// A depth argument: `$i < $depth` counts to it.
fn depth(value: &Value) -> Result<usize, NativeError> {
    Ok(usize::try_from(to_php_int(&php_in(value)?)).unwrap_or(0))
}

fn word(text: &str) -> Value {
    string(text.as_bytes())
}

fn list(items: &[String]) -> Value {
    Value::Array(
        items
            .iter()
            .enumerate()
            .map(|(i, s)| (Key::Int(i as i64), word(s)))
            .collect(),
    )
}

/// `array( 'join' => …, 'where' => … )`, as `get_sql()`, `get_sql_clauses()` and `get_sql_for_query()` return it.
fn sql_value(sql: MetaSql) -> Value {
    Value::Array(vec![
        (Key::Str("join".into()), word(&sql.join)),
        (Key::Str("where".into()), word(&sql.where_)),
    ])
}

/// `array( 'where' => array( … ), 'join' => array( … ) )`, as `get_sql_for_clause()` returns it.
fn clause_value(sql: ClauseSql) -> Value {
    Value::Array(vec![
        (Key::Str("where".into()), list(&sql.where_)),
        (Key::Str("join".into()), list(&sql.join)),
    ])
}

fn pair(values: Vec<Value>) -> Value {
    Value::Array(
        values
            .into_iter()
            .enumerate()
            .map(|(i, v)| (Key::Int(i as i64), v))
            .collect(),
    )
}

/// A `false`-or-value answer.
fn or_false(value: Option<Value>) -> Value {
    value.unwrap_or(Value::Bool(false))
}

fn shared() -> Result<Rc<crate::Shared>, NativeError> {
    crate::SHARED
        .with(|s| s.borrow().clone())
        .ok_or_else(|| NativeError::throw("Error", "the query classes are not available"))
}

/// Runs `body` over a `WP_Meta_Query`'s state with its `$this`, then writes back what changed, also when `body`
/// failed: WordPress leaves the object as the throw found it.
fn with_meta<T>(
    object: &Value,
    body: impl FnOnce(&MetaQueryApi, &dyn MetaQueryThis, &mut MetaQueryState) -> Result<T, QueryError>,
) -> Result<T, NativeError> {
    let shared = shared()?;
    let (class, vars) = read(object, META_CLASS).map_err(thrown)?;
    let initial = meta_state(&vars).map_err(thrown)?;
    let mut state = initial.clone();
    let (out, last) = if class == META_CLASS {
        // Every step in Rust; the state is written to the object only around a filter given `$this`.
        let synced = Synced::meta(object, &initial);
        let this = shared.meta.native(object.clone()).exposed(&synced);
        let out = body(&shared.meta, &this, &mut state);
        (out, synced.last())
    } else {
        let this = PhpMeta::new(object, &initial);
        let out = body(&shared.meta, &this, &mut state);
        (out, this.last())
    };
    let written = meta_writes(&last, &state).and_then(|w| w.apply(object, META_CLASS));
    let out = out.map_err(fail)?;
    written.map_err(thrown)?;
    Ok(out)
}

/// As [`with_meta`], for a `WP_Date_Query`.
fn with_date<T>(
    object: &Value,
    body: impl FnOnce(&DateQueryApi, &dyn DateQueryThis, &mut DateQueryState) -> Result<T, QueryError>,
) -> Result<T, NativeError> {
    let shared = shared()?;
    let api = shared.date();
    let (class, vars) = read(object, DATE_CLASS).map_err(thrown)?;
    let initial = date_state(&vars).map_err(thrown)?;
    let mut state = initial.clone();
    let (out, last) = if class == DATE_CLASS {
        let synced = Synced::date(object, &initial);
        let this = api.native(object.clone()).exposed(&synced);
        let out = body(&api, &this, &mut state);
        (out, synced.last())
    } else {
        let this = PhpDate::new(object, &initial);
        let out = body(&api, &this, &mut state);
        (out, this.last())
    };
    let written = date_writes(&last, &state).and_then(|w| w.apply(object, DATE_CLASS));
    let out = out.map_err(fail)?;
    written.map_err(thrown)?;
    Ok(out)
}

/// A parent query's items; anything but an array has none.
fn items(value: &PhpValue) -> &[(PhpKey, PhpValue)] {
    match value {
        PhpValue::Array(items) => items,
        _ => &[],
    }
}

/// The key `get_sql_for_clause()` stored the clause under: the one it added, or the one it filled where an entry
/// was null (`isset()` passes over it).
fn stored_key(before: &PhpValue, after: &PhpValue) -> Value {
    let (before, after) = (items(before), items(after));
    let key = after
        .iter()
        .find(|(k, v)| match before.iter().find(|(b, _)| b == k) {
            None => true,
            Some((_, old)) => matches!(old, PhpValue::Null) && !matches!(v, PhpValue::Null),
        })
        .or_else(|| after.last())
        .map(|(k, _)| k.clone());
    match key {
        Some(PhpKey::Int(i)) => Value::Int(i),
        Some(PhpKey::Str(s)) => string(&s),
        None => Value::Str(String::new()),
    }
}

fn meta_construct(x: &[Value]) -> R {
    let object = object(x)?;
    let meta_query = php_in(&a(x, 1))?;
    with_meta(&object, |api, this, state| {
        api.construct_with(this, state, &meta_query)
    })?;
    Ok(Value::Null)
}

fn meta_sanitize_query(x: &[Value]) -> R {
    let object = object(x)?;
    let queries = php_in(&a(x, 1))?;
    let clean = with_meta(&object, |api, this, state| {
        api.sanitize_query_with(this, state, &queries)
    })?;
    php_out(&clean)
}

fn meta_sanitize_relation(x: &[Value]) -> R {
    let relation = php_in(&a(x, 1))?;
    Ok(word(&shared()?.meta.sanitize_relation_value(&relation)))
}

fn meta_is_first_order_clause(x: &[Value]) -> R {
    let query = php_in(&a(x, 1))?;
    Ok(Value::Bool(
        shared()?.meta.is_first_order_clause_value(&query),
    ))
}

fn meta_parse_query_vars(x: &[Value]) -> R {
    let object = object(x)?;
    let qv = php_in(&a(x, 1))?;
    with_meta(&object, |api, this, state| {
        api.parse_query_vars_with(this, state, &qv)
    })?;
    Ok(Value::Null)
}

fn meta_get_cast_for_type(x: &[Value]) -> R {
    let ty = php_in(&a(x, 1))?;
    let cast = shared()?.meta.get_cast_for_type_value(&ty).map_err(fail)?;
    Ok(word(&cast))
}

fn meta_get_sql(x: &[Value]) -> R {
    let object = object(x)?;
    let (ty, primary_table, primary_id_column) =
        (text(&a(x, 1))?, text(&a(x, 2))?, text(&a(x, 3))?);
    let context = a(x, 4);
    let sql = with_meta(&object, |api, this, state| {
        api.get_sql_with(
            this,
            state,
            &ty,
            &primary_table,
            &primary_id_column,
            &context,
        )
    })?;
    Ok(or_false(sql.map(sql_value)))
}

fn meta_get_sql_clauses(x: &[Value]) -> R {
    let object = object(x)?;
    let sql = with_meta(&object, |api, this, state| {
        api.get_sql_clauses_with(this, state)
    })?;
    Ok(sql_value(sql))
}

fn meta_get_sql_for_query(x: &[Value]) -> R {
    let object = object(x)?;
    let mut query = php_in(&a(x, 1))?;
    let depth = depth(&a(x, 2))?;
    let sql = with_meta(&object, |api, this, state| {
        api.get_sql_for_query_with(this, state, &mut query, depth)
    })?;
    Ok(pair(vec![sql_value(sql), php_out(&query)?]))
}

fn meta_get_sql_for_clause(x: &[Value]) -> R {
    let object = object(x)?;
    let mut clause = php_in(&a(x, 1))?;
    let parent = php_in(&a(x, 2))?;
    let clause_key = php_in(&a(x, 3))?;
    let (sql, stored) = with_meta(&object, |api, this, state| {
        let before = state.clauses.clone();
        let sql = api.get_sql_for_clause_with(
            this,
            state,
            &mut clause,
            items(&parent),
            None,
            &clause_key,
        )?;
        Ok((sql, stored_key(&before, &state.clauses)))
    })?;
    Ok(pair(vec![clause_value(sql), php_out(&clause)?, stored]))
}

fn meta_find_compatible_table_alias(x: &[Value]) -> R {
    let object = object(x)?;
    let clause = php_in(&a(x, 1))?;
    let parent = php_in(&a(x, 2))?;
    let alias = with_meta(&object, |api, this, state| {
        api.find_compatible_table_alias_with(this, state, &clause, items(&parent), None)
    })?;
    match alias {
        Some(alias) => php_out(&alias),
        None => Ok(Value::Bool(false)),
    }
}

fn date_construct(x: &[Value]) -> R {
    let object = object(x)?;
    let date_query = php_in(&a(x, 1))?;
    let default_column = text(&a(x, 2))?;
    with_date(&object, |api, this, state| {
        api.construct_with(this, state, &date_query, &default_column)
    })?;
    Ok(Value::Null)
}

fn date_sanitize_query(x: &[Value]) -> R {
    let object = object(x)?;
    let queries = php_in(&a(x, 1))?;
    let parent = match php_in(&a(x, 2))? {
        PhpValue::Null => None,
        parent => Some(parent),
    };
    let clean = with_date(&object, |api, this, state| {
        api.sanitize_query_with(this, state, &queries, parent.as_ref())
    })?;
    php_out(&clean)
}

fn date_is_first_order_clause(x: &[Value]) -> R {
    let object = object(x)?;
    let query = php_in(&a(x, 1))?;
    let first = with_date(&object, |_, _, state| {
        DateQueryApi::is_first_order_clause_value(state, &query)
    })?;
    Ok(Value::Bool(first))
}

fn date_get_compare(x: &[Value]) -> R {
    let object = object(x)?;
    let query = php_in(&a(x, 1))?;
    let compare = with_date(&object, |api, _, state| {
        Ok(api.compare_or(&query, &state.compare))
    })?;
    php_out(&compare)
}

fn date_validate_date_values(x: &[Value]) -> R {
    let object = object(x)?;
    let date_query = php_in(&a(x, 1))?;
    let valid = with_date(&object, |api, this, state| {
        api.validate_date_values_with(this, state, &date_query)
    })?;
    Ok(Value::Bool(valid))
}

fn date_validate_column(x: &[Value]) -> R {
    let column = php_in(&a(x, 1))?;
    let valid = shared()?
        .date()
        .validate_column_value(&column)
        .map_err(fail)?;
    Ok(word(&valid))
}

fn date_get_sql(x: &[Value]) -> R {
    let object = object(x)?;
    let sql = with_date(&object, |api, this, state| api.get_sql_with(this, state))?;
    Ok(word(&sql))
}

fn date_get_sql_clauses(x: &[Value]) -> R {
    let object = object(x)?;
    let sql = with_date(&object, |api, this, state| {
        api.get_sql_clauses_with(this, state)
    })?;
    Ok(sql_value(sql))
}

fn date_get_sql_for_query(x: &[Value]) -> R {
    let object = object(x)?;
    let query = php_in(&a(x, 1))?;
    let depth = depth(&a(x, 2))?;
    let sql = with_date(&object, |api, this, state| {
        api.get_sql_for_query_with(this, state, &query, depth)
    })?;
    Ok(sql_value(sql))
}

fn date_get_sql_for_subquery(x: &[Value]) -> R {
    let object = object(x)?;
    let query = php_in(&a(x, 1))?;
    let sql = with_date(&object, |api, this, state| {
        api.get_sql_for_subquery_with(this, state, &query)
    })?;
    Ok(clause_value(sql))
}

fn date_get_sql_for_clause(x: &[Value]) -> R {
    let object = object(x)?;
    let query = php_in(&a(x, 1))?;
    let parent = php_in(&a(x, 2))?;
    let sql = with_date(&object, |api, this, state| {
        api.get_sql_for_clause_with(this, state, &query, &parent)
    })?;
    Ok(clause_value(sql))
}

fn date_build_value(x: &[Value]) -> R {
    let compare = text(&a(x, 1))?;
    let value = php_in(&a(x, 2))?;
    match shared()?.date().build_value(&compare, &value) {
        Some(value) => php_out(&value),
        None => Ok(Value::Bool(false)),
    }
}

fn date_build_mysql_datetime(x: &[Value]) -> R {
    let datetime = php_in(&a(x, 1))?;
    let default_to_max = truthy(&a(x, 2))?;
    let built = shared()?
        .date()
        .build_mysql_datetime(&datetime, default_to_max)
        .map_err(fail)?;
    Ok(or_false(built.map(|d| word(&d))))
}

fn date_build_time_query(x: &[Value]) -> R {
    let object = object(x)?;
    let (column, compare) = (text(&a(x, 1))?, text(&a(x, 2))?);
    let (hour, minute, second) = (php_in(&a(x, 3))?, php_in(&a(x, 4))?, php_in(&a(x, 5))?);
    let time = with_date(&object, |api, this, state| {
        api.build_time_query_with(this, state, &column, &compare, &hour, &minute, &second)
    })?;
    Ok(or_false(time.map(|t| word(&t))))
}

fn date_sanitize_relation(x: &[Value]) -> R {
    let relation = php_in(&a(x, 1))?;
    let relation = shared()?
        .date()
        .sanitize_relation_value(&relation)
        .map_err(fail)?;
    Ok(word(&relation))
}
