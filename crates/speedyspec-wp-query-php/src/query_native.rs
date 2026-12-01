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
//! **References inside by-value arguments and answers.** A converted value holds no PHP references, so where
//! WordPress assigns or returns an array as it is, the native keeps PHP's own value and lets PHP copy it (a copy
//! shares the references inside). [`UNTOUCHED_NATIVES`] take their arguments unconverted for that:
//! - `query_parse_query( $q, $query )` and `query_set( $q, $query_var, $value )` hand the caller's array itself to
//!   the PHP assignment ([`crate::query_this`]). Each also takes, last, an accessor of the caller's variable
//!   (`static function &() use ( &$query ) { return $query; }`), which is used in place of the argument when given;
//! - `query_get( $q, $query_var, $default_value )` answers an array entry as PHP read it from the property, and
//!   `$default_value` as it was passed;
//! - `query_fill_query_vars( $q, $query_vars )` answers the caller's own array with the missing vars written into
//!   it (and, given the by-reference accessor above, fills the caller's variable in place too);
//! - `query_get_search_stopwords( $q )` answers the property as PHP holds it.
//!
//! So the declared class's bodies are one call each: `N\query_parse_query( $this, $query );`,
//! `N\query_set( $this, $query_var, $value );`, `return N\query_get( $this, $query_var, $default_value );` and
//! `return N\query_fill_query_vars( $this, $query_vars );`.
//!
//! The declared `WP_Query` (`wp-query-class.php`) has exactly these bodies; the stock-object tests call the natives on
//! objects of stock WordPress's class.

use speedyspec_php::native::{Args, NativeError};
use speedyspec_php_ext::Value;
use speedyspec_php_serialize::PhpValue;
use speedyspec_wp_query::{QueryLoopApi, QueryParserApi, QueryRunnerApi, QueryThis, VarsRef};
use speedyspec_wp_query_contracts::{QueryError, QueryState};

use crate::codec::{Thrown, from_php, helper_untouched, string, to_php};
use crate::field_mask::FieldMask;
use crate::native::{Native, R, a, fail, object, shared, thrown};
use crate::query_state::{self, QUERY_CLASS};
use crate::query_this::{Argument, ExactQuery, PhpQueryThis, QuerySync};

/// The parse-side natives, by name under the namespace.
pub(crate) const NATIVES: [(&str, Native); 14] = [
    ("query_init", query_init),
    ("query_init_query_flags", query_init_query_flags),
    ("query_parse_query_vars", query_parse_query_vars),
    ("query_parse_tax_query", query_parse_tax_query),
    ("query_parse_search", query_parse_search),
    ("query_parse_search_terms", query_parse_search_terms),
    ("query_get_search_stopwords", query_get_search_stopwords),
    ("query_parse_search_order", query_parse_search_order),
    ("query_parse_orderby", query_parse_orderby),
    ("query_parse_order", query_parse_order),
    ("query_set_404", query_set_404),
    ("query_get_queried_object", query_get_queried_object),
    ("query_get_queried_object_id", query_get_queried_object_id),
    ("query_is_main_query", query_is_main_query),
];

/// A native that takes its arguments unconverted (see the module's docs).
pub(crate) type UntouchedNative = fn(&Args<'_>) -> R;

/// The parse-side natives that keep an argument or an answer as PHP holds it.
pub(crate) const UNTOUCHED_NATIVES: [(&str, UntouchedNative); 4] = [
    ("query_fill_query_vars", query_fill_query_vars),
    ("query_parse_query", query_parse_query),
    ("query_get", query_get),
    ("query_set", query_set),
];

/// The first `count` arguments converted, for the rules to read.
pub(crate) fn converted(args: &Args<'_>, count: usize) -> Result<Vec<Value>, NativeError> {
    (0..count.min(args.len())).map(|i| args.value(i)).collect()
}

/// A helper's answer as PHP returned it, unconverted.
fn untouched(name: &str, args: &[Value]) -> R {
    helper_untouched(name, args).map_err(thrown)
}

/// The caller's by-value argument `i` for the PHP assignment: through its accessor (argument `accessor`) when one is
/// given, else the argument itself as PHP passed it; none when it was not passed.
pub(crate) fn argument(
    args: &Args<'_>,
    x: &[Value],
    i: usize,
    accessor: usize,
) -> Option<Argument> {
    match setter(x, accessor) {
        Some(accessor) => Some(Argument::Accessor(accessor)),
        None => (i < args.len()).then(|| Argument::Passed(args.pass(i))),
    }
}

pub(crate) fn php_in(value: &Value) -> Result<PhpValue, NativeError> {
    from_php(value).map_err(thrown)
}

pub(crate) fn php_out(value: &PhpValue) -> R {
    to_php(value).map_err(thrown)
}

/// Argument `i`, or `default` where the caller left it out (a PHP parameter's default value).
pub(crate) fn optional(x: &[Value], i: usize, default: PhpValue) -> Result<PhpValue, NativeError> {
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
    argument: Option<Argument>,
    body: impl FnOnce(
        &QueryParserApi,
        &dyn QueryThis,
        &mut QueryState,
        &mut PhpValue,
    ) -> Result<T, QueryError>,
) -> Result<T, NativeError> {
    with_runner(
        object,
        vars,
        setter,
        argument,
        |runner, this, state, vars| body(runner.parser(), this, state, vars),
    )
}

/// As [`with_query`], with the run side: the body is given the area's [`QueryRunnerApi`], whose parser is the
/// parse side's.
pub(crate) fn with_runner<T>(
    object: &Value,
    vars: &mut PhpValue,
    setter: Option<Value>,
    argument: Option<Argument>,
    body: impl FnOnce(
        &QueryRunnerApi,
        &dyn QueryThis,
        &mut QueryState,
        &mut PhpValue,
    ) -> Result<T, QueryError>,
) -> Result<T, NativeError> {
    let shared = shared()?;
    let ran = run_on(
        &shared.surface,
        object,
        None,
        vars,
        setter,
        argument,
        |surface, this, state, vars| body(surface.runner(), this, state, vars),
    )
    .map_err(thrown)?;
    ran.settle()
}

/// What [`run_on`] ran: the body's answer, the write back of the state, and the caller's variable published.
pub(crate) struct Ran<T> {
    pub(crate) out: Result<T, QueryError>,
    pub(crate) written: Result<(), Thrown>,
    pub(crate) published: Result<(), QueryError>,
}

impl<T> Ran<T> {
    /// The answer as a native gives it to PHP: the body's error first, then the write's, then the publication's.
    pub(crate) fn settle(self) -> Result<T, NativeError> {
        let out = self.out.map_err(fail)?;
        self.written.map_err(thrown)?;
        self.published.map_err(fail)?;
        Ok(out)
    }

    /// The answer as a Rust caller takes it: each failure a query error, its exception kept for the native that
    /// called the Rust caller to rethrow.
    pub(crate) fn into_result(self) -> Result<T, QueryError> {
        let out = self.out?;
        self.written.map_err(crate::adapters::thrown_error)?;
        self.published?;
        Ok(out)
    }
}

/// Runs `body` over the object's state with its `$this` (an exact `WP_Query`'s [`ExactQuery`], a subclass's
/// [`PhpQueryThis`]), the properties `mask` maps read (all of them where `None`), then writes back what changed,
/// also when `body` failed. `vars`, `setter` and `argument` are as [`with_query`] takes them.
pub(crate) fn run_on<T>(
    surface: &QueryLoopApi,
    object: &Value,
    mask: Option<FieldMask>,
    vars: &mut PhpValue,
    setter: Option<Value>,
    argument: Option<Argument>,
    body: impl FnOnce(
        &QueryLoopApi,
        &dyn QueryThis,
        &mut QueryState,
        &mut PhpValue,
    ) -> Result<T, QueryError>,
) -> Result<Ran<T>, Thrown> {
    let (class, initial) = match &mask {
        Some(mask) => query_state::read_masked(object, mask)?,
        None => query_state::read_classed(object)?,
    };
    let given = setter.as_ref().map(|_| vars.clone());
    let sync = QuerySync::new(object, &initial, setter, given.as_ref())
        .with_argument(argument)
        .of_class(&class)
        .masked(mask);
    let mut state = initial;
    let out = if class == QUERY_CLASS {
        let this = ExactQuery::new(surface, &sync);
        body(surface, &this, &mut state, vars)
    } else {
        let this = PhpQueryThis::new(surface.runner(), &sync);
        body(surface, &this, &mut state, vars)
    };
    let written = sync.write_back(&state);
    let published = sync.publish(given.as_ref().map(|_| &*vars));
    Ok(Ran {
        out,
        written,
        published,
    })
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
    argument: Option<Argument>,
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

/// `fill_query_vars( $query_vars )` (L600): the caller's own array with the missing vars written into it, so the
/// references inside it stay; with an accessor, the caller's variable is filled in place too.
fn query_fill_query_vars(args: &Args<'_>) -> R {
    let x = converted(args, 3)?;
    let object = object(&x)?;
    let given = php_in(&a(&x, 1))?;
    let mut vars = given.clone();
    with_query(
        &object,
        &mut vars,
        setter(&x, 2),
        None,
        |api, this, _, vars| {
            *vars = api.fill_query_vars_with(this, vars)?;
            Ok(())
        },
    )?;
    if let (PhpValue::Array(was), PhpValue::Array(now)) = (&given, &vars)
        && let Some(changes) = query_state::entry_changes(was, now)
    {
        let entries = query_state::entry_values("", changes).map_err(thrown)?;
        return untouched("query_filled", &[args.pass(1), query_state::list(entries)]);
    }
    php_out(&vars)
}

/// `parse_query_vars()` (L587): `$this->parse_query()`, through `$this`, so a subclass's override runs once.
fn query_parse_query_vars(x: &[Value]) -> R {
    let object = object(x)?;
    on_query(&object, |_, this, state| this.parse_query(state, None))?;
    Ok(Value::Null)
}

fn query_parse_query(args: &Args<'_>) -> R {
    let x = converted(args, 3)?;
    let object = object(&x)?;
    let query = optional(&x, 1, PhpValue::Str(Vec::new()))?;
    with_argument(&object, argument(args, &x, 1, 2), |api, this, state| {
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
        |api, this, state, vars| api.parse_search_with(this, state, VarsRef::Given(vars)),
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
    // `return $this->stopwords;`: an array is answered as the property holds it.
    match stopwords {
        PhpValue::Array(_) => untouched(
            "query_property_of",
            &[object, Value::Str("stopwords".into())],
        ),
        other => php_out(&other),
    }
}

/// `parse_search_order( &$query_vars )`: it changes nothing, so a setter, when given, is never called.
fn query_parse_search_order(x: &[Value]) -> R {
    let object = object(x)?;
    let mut vars = php_in(&a(x, 1))?;
    let sql = on_query(&object, |api, this, state| {
        api.parse_search_order_with(this, state, VarsRef::Given(&mut vars))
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

/// `get( $query_var, $default_value = '' )` (L1895). The rules decide what PHP reads; an array entry is then
/// answered as PHP read it from the property, and the default as it was passed, so the references inside either are
/// in the caller's copy, as in stock's.
fn query_get(args: &Args<'_>) -> R {
    let x = converted(args, 2)?;
    let object = object(&x)?;
    let query_var = php_in(&a(&x, 1))?;
    // An entry that is there is never null (`??`), so null is the miss.
    let (found, live) = on_query(&object, |api, this, state| {
        let live = matches!(state.query_vars, Some(PhpValue::Custom { .. }));
        Ok((
            api.get_with(this, state, &query_var, &PhpValue::Null)?,
            live,
        ))
    })?;
    match found {
        PhpValue::Null if args.len() > 2 => Ok(args.pass(2)),
        PhpValue::Null => Ok(Value::Str(String::new())),
        // An `ArrayAccess` object's `offsetGet()` answered it, once: it is not read again.
        PhpValue::Array(_) if !live => untouched("query_var_of", &[object, args.pass(1)]),
        other => php_out(&other),
    }
}

fn query_set(args: &Args<'_>) -> R {
    let x = converted(args, 4)?;
    let object = object(&x)?;
    let query_var = php_in(&a(&x, 1))?;
    let value = php_in(&a(&x, 2))?;
    with_argument(&object, argument(args, &x, 2, 3), |api, this, state| {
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
