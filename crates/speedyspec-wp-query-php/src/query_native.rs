//! The native functions of `WP_Query`'s parse side, under [`NATIVE`](crate::NATIVE) with the `query_` prefix, each
//! given the `WP_Query` object first.
//!
//! Each reads the object's properties into the [`QueryState`] in `WP_Query`'s scope ([`crate::query_state`]), runs
//! WordPress's method body ([`QueryParserApi`]'s `*_with`), and writes back what changed, also when the body failed
//! (WordPress leaves the object as the throw found it). An object whose class is exactly `WP_Query` runs every step in
//! Rust ([`ExactQuery`]); a subclass's object has each `$this->method()` step called on it ([`PhpQueryThis`]).
//!
//! WordPress's by-reference `&$query_vars` (`parse_tax_query()`, `parse_search()`) is an accessor: the native takes
//! the vars and a callable that assigns the caller's variable when given a value, and returns it, by reference, when
//! given none. Before each hook given `$this` (and each overridden `$this->` step `parse_search()` calls on a
//! subclass's object) the native writes the vars into the variable when they changed, and after it reads them back
//! (a callback reaches them when they are the property itself, as in `get_posts()`); at return it writes them again
//! when the method changed them. The writes go entry by entry into the variable the accessor returns by reference, so
//! the references inside it stay as WordPress's in-place writes keep them; an accessor that does not return by
//! reference is assigned the vars whole. `WP_Query::parse_tax_query()` in phase 4 is the one statement
//! `N\query_parse_tax_query( $this, $query_vars, static function &( ...$v ) use ( &$query_vars ) { if ( $v ) {
//! $query_vars = $v[0]; } return $query_vars; } );`.
//!
//! A by-value argument whose references WordPress keeps is an accessor too: a native's arguments reach it
//! dereferenced (`speedyspec_hooks::Value` has no reference variant), so the caller passes, after the argument, a
//! callable that returns its own variable, and the assignment WordPress makes from the argument is made in PHP from
//! that ([`crate::query_this`]). In phase 4:
//! - `parse_query( $query = '' )` is `N\query_parse_query( $this, $query, static function &() use ( &$query ) {
//!   return $query; } );`;
//! - `set( $query_var, $value )` is `N\query_set( $this, $query_var, $value, static function &() use ( &$value ) {
//!   return $value; } );`;
//! - `fill_query_vars( $query_vars )` is `N\query_fill_query_vars( $this, $query_vars, <the by-reference accessor
//!   above> ); return $query_vars;`: the missing vars are written into the method's own copy, whose references PHP
//!   kept.
//!
//! Without the accessor each works on the value alone, and the references inside the argument are not kept.
//!
//! `WP_Query` itself is not declared by the worker yet: these are called on objects of stock WordPress's class.

use speedyspec_php::native::NativeError;
use speedyspec_php_ext::Value;
use speedyspec_php_serialize::PhpValue;
use speedyspec_wp_query::{QueryParserApi, QueryThis, VarsRef};
use speedyspec_wp_query_contracts::{QueryError, QueryState};

use crate::codec::{from_php, string, to_php};
use crate::native::{Native, R, a, fail, object, shared, thrown};
use crate::query_state::{self, QUERY_CLASS};
use crate::query_this::{ExactQuery, PhpQueryThis, QuerySync};

/// The parse-side natives, by name under the namespace.
pub(crate) const NATIVES: [(&str, Native); 18] = [
    ("query_init", query_init),
    ("query_init_query_flags", query_init_query_flags),
    ("query_fill_query_vars", query_fill_query_vars),
    ("query_parse_query_vars", query_parse_query_vars),
    ("query_parse_query", query_parse_query),
    ("query_parse_tax_query", query_parse_tax_query),
    ("query_parse_search", query_parse_search),
    ("query_parse_search_terms", query_parse_search_terms),
    ("query_get_search_stopwords", query_get_search_stopwords),
    ("query_parse_search_order", query_parse_search_order),
    ("query_parse_orderby", query_parse_orderby),
    ("query_parse_order", query_parse_order),
    ("query_set_404", query_set_404),
    ("query_get", query_get),
    ("query_set", query_set),
    ("query_get_queried_object", query_get_queried_object),
    ("query_get_queried_object_id", query_get_queried_object_id),
    ("query_is_main_query", query_is_main_query),
];

fn php_in(value: &Value) -> Result<PhpValue, NativeError> {
    from_php(value).map_err(thrown)
}

fn php_out(value: &PhpValue) -> R {
    to_php(value).map_err(thrown)
}

/// Argument `i`, or `default` where the caller left it out (a PHP parameter's default value).
fn optional(x: &[Value], i: usize, default: PhpValue) -> Result<PhpValue, NativeError> {
    match x.get(i) {
        Some(value) => php_in(value),
        None => Ok(default),
    }
}

/// Runs `body` over the object's state with its `$this`, then writes back what changed, also when `body` failed.
/// `vars` are a by-reference native's query vars, and `setter` the caller's accessor of them (see the module's docs);
/// it is given them at return when the method changed them since the caller's variable was last assigned or read.
/// `argument` is the accessor of a by-value argument whose references are kept.
fn with_query<T>(
    object: &Value,
    vars: &mut PhpValue,
    setter: Option<Value>,
    argument: Option<Value>,
    body: impl FnOnce(
        &QueryParserApi,
        &dyn QueryThis,
        &mut QueryState,
        &mut PhpValue,
    ) -> Result<T, QueryError>,
) -> Result<T, NativeError> {
    let shared = shared()?;
    let api = &*shared.query;
    let (class, initial) = query_state::read_classed(object).map_err(thrown)?;
    let given = setter.as_ref().map(|_| vars.clone());
    let sync = QuerySync::new(object, &initial, setter, given.as_ref()).with_argument(argument);
    let mut state = initial;
    let out = if class == QUERY_CLASS {
        let this = ExactQuery::new(api, &sync);
        body(api, &this, &mut state, vars)
    } else {
        let this = PhpQueryThis::new(&sync);
        body(api, &this, &mut state, vars)
    };
    let written = sync.write_back(&state);
    let published = sync.publish(given.as_ref().map(|_| &*vars));
    let out = out.map_err(fail)?;
    written.map_err(thrown)?;
    published.map_err(fail)?;
    Ok(out)
}

/// As [`with_query`], for a native that takes nothing by reference.
fn on_query<T>(
    object: &Value,
    body: impl FnOnce(&QueryParserApi, &dyn QueryThis, &mut QueryState) -> Result<T, QueryError>,
) -> Result<T, NativeError> {
    with_argument(object, None, body)
}

/// As [`on_query`], with the accessor of a by-value argument whose references are kept.
fn with_argument<T>(
    object: &Value,
    argument: Option<Value>,
    body: impl FnOnce(&QueryParserApi, &dyn QueryThis, &mut QueryState) -> Result<T, QueryError>,
) -> Result<T, NativeError> {
    with_query(
        object,
        &mut PhpValue::Null,
        None,
        argument,
        |api, this, state, _| body(api, this, state),
    )
}

/// The accessor a native is given: a callable, or none.
fn setter(x: &[Value], i: usize) -> Option<Value> {
    let value = a(x, i);
    let none = matches!(&*value.read(), Value::Null);
    (!none).then_some(value)
}

fn bytes_out(sql: &[u8]) -> Value {
    string(sql)
}

fn query_init(x: &[Value]) -> R {
    let object = object(x)?;
    on_query(&object, |api, this, state| {
        api.init_with(this, state);
        Ok(())
    })?;
    Ok(Value::Null)
}

fn query_init_query_flags(x: &[Value]) -> R {
    let object = object(x)?;
    on_query(&object, |api, this, state| {
        api.init_query_flags_with(this, state);
        Ok(())
    })?;
    Ok(Value::Null)
}

/// `fill_query_vars( $query_vars )` (L600): the filled vars; with an accessor, the caller's variable is filled in
/// place too, so the references inside it stay.
fn query_fill_query_vars(x: &[Value]) -> R {
    let object = object(x)?;
    let mut vars = php_in(&a(x, 1))?;
    with_query(
        &object,
        &mut vars,
        setter(x, 2),
        None,
        |api, this, _, vars| {
            *vars = api.fill_query_vars_with(this, vars)?;
            Ok(())
        },
    )?;
    php_out(&vars)
}

/// `parse_query_vars()` (L587): `$this->parse_query()`, through `$this`, so a subclass's override runs once.
fn query_parse_query_vars(x: &[Value]) -> R {
    let object = object(x)?;
    on_query(&object, |_, this, state| this.parse_query(state, None))?;
    Ok(Value::Null)
}

fn query_parse_query(x: &[Value]) -> R {
    let object = object(x)?;
    let query = optional(x, 1, PhpValue::Str(Vec::new()))?;
    with_argument(&object, setter(x, 2), |api, this, state| {
        api.parse_query_with(this, state, &query)
    })?;
    Ok(Value::Null)
}

fn query_parse_tax_query(x: &[Value]) -> R {
    let object = object(x)?;
    let mut vars = php_in(&a(x, 1))?;
    with_query(
        &object,
        &mut vars,
        setter(x, 2),
        None,
        |api, this, state, vars| api.parse_tax_query_with(this, state, VarsRef::Given(vars)),
    )?;
    Ok(Value::Null)
}

fn query_parse_search(x: &[Value]) -> R {
    let object = object(x)?;
    let mut vars = php_in(&a(x, 1))?;
    let sql = with_query(
        &object,
        &mut vars,
        setter(x, 2),
        None,
        |api, this, state, vars| api.parse_search_with(this, state, vars),
    )?;
    Ok(bytes_out(&sql))
}

fn query_parse_search_terms(x: &[Value]) -> R {
    let object = object(x)?;
    let terms = php_in(&a(x, 1))?;
    let kept = on_query(&object, |api, this, state| {
        api.parse_search_terms_with(this, state, &terms)
    })?;
    php_out(&kept)
}

fn query_get_search_stopwords(x: &[Value]) -> R {
    let object = object(x)?;
    let stopwords = on_query(&object, |api, this, state| {
        api.get_search_stopwords_with(this, state)
    })?;
    php_out(&stopwords)
}

/// `parse_search_order( &$query_vars )`: it changes nothing, so a setter, when given, is never called.
fn query_parse_search_order(x: &[Value]) -> R {
    let object = object(x)?;
    let vars = php_in(&a(x, 1))?;
    let sql = on_query(&object, |api, this, state| {
        api.parse_search_order_with(this, state, &vars)
    })?;
    Ok(bytes_out(&sql))
}

fn query_parse_orderby(x: &[Value]) -> R {
    let object = object(x)?;
    let orderby = php_in(&a(x, 1))?;
    let sql = on_query(&object, |api, this, state| {
        api.parse_orderby_with(this, state, &orderby)
    })?;
    Ok(sql.map_or(Value::Bool(false), |sql| bytes_out(&sql)))
}

fn query_parse_order(x: &[Value]) -> R {
    let object = object(x)?;
    let order = php_in(&a(x, 1))?;
    let order = on_query(&object, |api, this, _| {
        Ok(api.parse_order_with(this, &order))
    })?;
    Ok(Value::Str(order.into()))
}

fn query_set_404(x: &[Value]) -> R {
    let object = object(x)?;
    on_query(&object, |api, this, state| api.set_404_with(this, state))?;
    Ok(Value::Null)
}

fn query_get(x: &[Value]) -> R {
    let object = object(x)?;
    let query_var = php_in(&a(x, 1))?;
    let default_value = optional(x, 2, PhpValue::Str(Vec::new()))?;
    let value = on_query(&object, |api, this, state| {
        api.get_with(this, state, &query_var, &default_value)
    })?;
    php_out(&value)
}

fn query_set(x: &[Value]) -> R {
    let object = object(x)?;
    let query_var = php_in(&a(x, 1))?;
    let value = php_in(&a(x, 2))?;
    with_argument(&object, setter(x, 3), |api, this, state| {
        api.set_with(this, state, &query_var, value)
    })?;
    Ok(Value::Null)
}

fn query_get_queried_object(x: &[Value]) -> R {
    let object = object(x)?;
    let queried = on_query(&object, |api, this, state| {
        api.get_queried_object_with(this, state)
    })?;
    php_out(&queried)
}

fn query_get_queried_object_id(x: &[Value]) -> R {
    let object = object(x)?;
    let id = on_query(&object, |api, this, state| {
        api.get_queried_object_id_with(this, state)
    })?;
    php_out(&id)
}

/// `is_main_query()` (L4877): `$GLOBALS['wp_the_query'] === $this`; it reads no property.
fn query_is_main_query(x: &[Value]) -> R {
    let object = object(x)?;
    let api = &shared()?.query;
    Ok(Value::Bool(api.ports().request.is_main_query(&object)))
}
