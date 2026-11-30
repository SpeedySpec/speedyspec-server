//! `$this` of a `WP_Query` object as the parse rules call it ([`QueryThis`]).
//!
//! - [`ExactQuery`], for an object whose class is exactly `WP_Query`: every step is WordPress's own body, in Rust.
//!   It decorates [`NativeQuery`] (which hands the state to the object around a hook given `$this`, through
//!   [`QuerySync`]) and dispatches each step to the rules with itself as `$this`, so the steps nested in a step keep
//!   it; `$this->meta_query->get_clauses()` and the tax query's properties are asked of the held objects through
//!   PHP, so a plugin's subclass of those answers.
//! - [`PhpQueryThis`], for a subclass's object: each step WordPress takes as `$this->method()` calls the object's
//!   method (the subclass's override where it has one), with the state written to the object first and read back
//!   after (Adapter). `$this->parse_tax_query( $query_vars )` passes `$this->query_vars` itself by reference, as
//!   `parse_query()` does.
//!
//! [`QuerySync`] is the object as the state's home while PHP runs: it writes what the rules changed before a hook
//! or an override and reads the object back after (both through [`crate::query_state`]). A by-reference native's
//! query vars are two-way through its accessor (`$vars( $value )` assigns the caller's variable, `$vars()` reads
//! it): before each hook given `$this` the changed vars are assigned, and after it they are read back, so a callback
//! that changes them through the property they alias (`get_posts()`'s `$query_vars = &$this->query_vars`) changes
//! what the rest of the method reads, as WordPress's reference does.
//!
//! Three of WordPress's statements move references between arrays, which the state's values cannot say, so
//! [`QuerySync`] runs them on the object, in `WP_Query`'s scope, and reads the object back:
//! - `$this->query = $this->query_vars` (L833, [`QueryThis::copied`]): the copy shares the vars' references;
//! - `$this->query = wp_parse_args( $query ); $this->query_vars = $this->query;` (L830-L831) for an array or
//!   object, and `$this->query_vars[ $query_var ] = $value` (`set()`) for an array value: PHP copies from the
//!   caller's own value, which the native took unconverted or reaches through the caller's accessor
//!   ([`Argument`], [`QueryThis::kept_argument`], [`QueryThis::kept_value`]);
//! - `$this->query_vars = $this->fill_query_vars( $this->query_vars )` (L836) where a subclass overrides
//!   `fill_query_vars()` ([`QueryThis::refilled`]): PHP keeps the references the override's answer still holds.
//!   Whether a class overrides it is asked once a request ([`forget_overrides`]).

use std::cell::{Cell, RefCell};
use std::collections::HashMap;

use speedyspec_php_ext::Value;
use speedyspec_php_serialize::PhpValue;
use speedyspec_php_serialize::semantics::is_empty;
use speedyspec_wp_hooks_contracts::HookValue;
use speedyspec_wp_query::{NativeQuery, QueryExposure, QueryParserApi, QueryThis, VarsRef};
use speedyspec_wp_query_contracts::{QueryError, QueryState};

use crate::adapters::thrown_error;
use crate::codec::{call, helper, string};
use crate::query_adapters::{arg, list, ran};
use crate::query_state::{self, QUERY_CLASS};

/// The caller's by-value argument (`parse_query()`'s `$query`, `set()`'s `$value`) as PHP holds it, for the
/// assignment PHP makes from it.
pub(crate) enum Argument {
    /// The argument itself, unconverted: the very value PHP passed.
    Passed(Value),
    /// A callable that returns the caller's own variable.
    Accessor(Value),
}

impl Argument {
    /// The two arguments the helpers take: the value or the accessor, and whether it is the accessor.
    fn values(&self) -> [Value; 2] {
        match self {
            Argument::Passed(value) => [value.clone(), Value::Bool(false)],
            Argument::Accessor(accessor) => [accessor.clone(), Value::Bool(true)],
        }
    }
}

thread_local! {
    /// Whether a class overrides `fill_query_vars()`, by class name, as asked in this request.
    static FILL_OVERRIDES: RefCell<HashMap<String, bool>> = RefCell::new(HashMap::new());
}

/// Forgets which classes override `fill_query_vars()`: the request that declared them is over.
pub(crate) fn forget_overrides() {
    FILL_OVERRIDES.with(|known| known.borrow_mut().clear());
}

/// A `WP_Query` object, the state last written to it or read from it, and a by-reference native's accessor.
pub(crate) struct QuerySync<'a> {
    object: &'a Value,
    last: RefCell<QueryState>,
    setter: Option<Value>,
    /// The caller's query vars as last assigned or read through the accessor (at first, the ones it passed).
    sent: RefCell<Option<PhpValue>>,
    /// Whether the accessor returns the caller's variable by reference, so changes can be written into it entry by
    /// entry; asked once.
    by_reference: Cell<Option<bool>>,
    /// The properties the rules assigned whole since the state was last written ([`QueryThis::replaced`]).
    whole: RefCell<Vec<&'static str>>,
    /// The caller's by-value argument (`parse_query()`'s `$query`, `set()`'s `$value`), references inside it
    /// included.
    argument: Option<Argument>,
    /// The object's class.
    class: String,
}

impl<'a> QuerySync<'a> {
    /// `object`, whose properties `state` holds; `setter` is the accessor of a native given `given` by reference.
    pub(crate) fn new(
        object: &'a Value,
        state: &QueryState,
        setter: Option<Value>,
        given: Option<&PhpValue>,
    ) -> Self {
        QuerySync {
            object,
            last: RefCell::new(state.clone()),
            setter,
            sent: RefCell::new(given.cloned()),
            by_reference: Cell::new(None),
            whole: RefCell::new(Vec::new()),
            argument: None,
            class: String::new(),
        }
    }

    /// The same, with the caller's by-value argument (see the module's docs).
    pub(crate) fn with_argument(mut self, argument: Option<Argument>) -> Self {
        self.argument = argument;
        self
    }

    /// The same, for an object of `class`.
    pub(crate) fn of_class(mut self, class: &str) -> Self {
        self.class = class.to_owned();
        self
    }

    /// Notes that the rules assigned `property` whole: it is written whole next time.
    pub(crate) fn mark(&self, property: &'static str) {
        let mut whole = self.whole.borrow_mut();
        if !whole.contains(&property) {
            whole.push(property);
        }
    }

    /// Writes what `state` changed since the state was last written or read, the marked properties whole.
    pub(crate) fn write_back(&self, state: &QueryState) -> Result<(), crate::codec::Thrown> {
        query_state::write(
            self.object,
            &self.last.borrow(),
            state,
            &self.whole.borrow(),
        )?;
        self.whole.borrow_mut().clear();
        *self.last.borrow_mut() = state.clone();
        Ok(())
    }

    pub(crate) fn object(&self) -> &Value {
        self.object
    }

    /// Writes what `state` changed to the object.
    fn push(&self, state: &QueryState) -> Result<(), QueryError> {
        self.write_back(state).map_err(thrown_error)
    }

    /// Reads the object back into `state`.
    fn pull(&self, state: &mut QueryState) -> Result<(), QueryError> {
        let now = query_state::read(self.object).map_err(thrown_error)?;
        *state = now.clone();
        *self.last.borrow_mut() = now;
        Ok(())
    }

    /// Writes `given` into the caller's variable through the accessor, when there is one and the vars changed since
    /// the variable was last assigned or read: it then holds what the running method holds. The rules change the
    /// vars in place, so where the accessor returns the variable by reference the changes are written entry by
    /// entry ([`query_state::entry_changes`]), keeping the references inside it as WordPress's in-place writes do;
    /// otherwise, or where the order cannot be reached that way, the vars are assigned whole.
    ///
    /// The entry-wise changes are the ones from the vars as last assigned or read (`sent`) to `given`, not from the
    /// variable as it is now: the variable is not read here. So where PHP code changed the variable since, and no
    /// [`adopt`](Self::adopt) read it back, those changes are written over only in the entries the method changed,
    /// and the rest of them stay (a whole assignment would replace them). Every PHP step that runs while the vars
    /// are lent is followed by an `adopt` (the hooks given `$this`, and `parse_search()`'s `$this->` steps through
    /// [`QueryThis::reclaim_vars`]), so the variable and `sent` agree whenever this runs.
    pub(crate) fn publish(&self, given: Option<&PhpValue>) -> Result<(), QueryError> {
        let (Some(setter), Some(given)) = (&self.setter, given) else {
            return Ok(());
        };
        let sent = self.sent.borrow().clone();
        if sent.as_ref() == Some(given) {
            return Ok(());
        }
        let changes = match (&sent, given) {
            (Some(PhpValue::Array(was)), PhpValue::Array(now)) if self.returns_reference()? => {
                query_state::entry_changes(was, now)
            }
            _ => None,
        };
        match changes {
            Some(changes) => {
                let entries = query_state::entry_values("", changes).map_err(thrown_error)?;
                ran(|| {
                    helper(
                        "query_write_through",
                        &[setter.clone(), query_state::list(entries)],
                    )
                })?;
            }
            None => {
                let value = arg(given)?;
                call(setter, &[value]).map_err(thrown_error)?;
            }
        }
        *self.sent.borrow_mut() = Some(given.clone());
        Ok(())
    }

    /// Whether the accessor returns the caller's variable by reference (`static function &( ...$v )`).
    fn returns_reference(&self) -> Result<bool, QueryError> {
        if let Some(known) = self.by_reference.get() {
            return Ok(known);
        }
        let Some(setter) = &self.setter else {
            return Ok(false);
        };
        let answer = ran(|| helper("query_returns_reference", std::slice::from_ref(setter)))?;
        let known = matches!(answer, PhpValue::Bool(true));
        self.by_reference.set(Some(known));
        Ok(known)
    }

    /// Reads the caller's variable back through the accessor into `given`, when a callback changed it since it was
    /// last assigned (only a variable that aliases what the callback reaches can change).
    pub(crate) fn adopt(&self, given: Option<&mut PhpValue>) -> Result<(), QueryError> {
        let (Some(setter), Some(given)) = (&self.setter, given) else {
            return Ok(());
        };
        let now = ran(|| call(setter, &[]))?;
        if self.sent.borrow().as_ref() != Some(&now) {
            *given = now.clone();
            *self.sent.borrow_mut() = Some(now);
        }
        Ok(())
    }

    /// `$this->$method( ...$args )` from `WP_Query`'s scope, the state written first and read back after (also when
    /// the method throws: the object keeps what it changed).
    fn call(
        &self,
        state: &mut QueryState,
        method: &str,
        args: Vec<Value>,
    ) -> Result<PhpValue, QueryError> {
        let args = vec![
            self.object.clone(),
            Value::Str(QUERY_CLASS.into()),
            Value::Str(method.into()),
            list(args),
        ];
        self.on_object(state, "call", &args)
    }

    /// Runs one of the helpers that work on the object, the state written first and read back after (also when it
    /// throws: the object keeps what it changed).
    fn on_object(
        &self,
        state: &mut QueryState,
        name: &str,
        args: &[Value],
    ) -> Result<PhpValue, QueryError> {
        self.push(state)?;
        let ran = ran(|| helper(name, args));
        let pulled = self.pull(state);
        let answer = ran?;
        pulled?;
        Ok(answer)
    }

    /// `$this->$to = $this->$from` made on the object ([`QueryThis::copied`]): PHP's copy shares `$from`'s
    /// references. The state read back holds the copy, so the mapper does not then assign `$to` whole.
    fn copied(&self, state: &mut QueryState, to: &str, from: &str) -> Result<(), QueryError> {
        let args = [
            self.object.clone(),
            Value::Str(to.into()),
            Value::Str(from.into()),
        ];
        self.on_object(state, "query_copy_property", &args)
            .map(|_| ())
    }

    /// `$this->query = wp_parse_args( $query ); $this->query_vars = $this->query;` made on the object from the
    /// caller's own array or object, when the native kept it ([`QueryThis::kept_argument`]).
    fn kept_argument(&self, state: &mut QueryState) -> Result<bool, QueryError> {
        let Some(argument) = &self.argument else {
            return Ok(false);
        };
        let [value, accessor] = argument.values();
        let args = [self.object.clone(), value, accessor];
        self.on_object(state, "query_keep_argument", &args)?;
        Ok(true)
    }

    /// `$this->query_vars[ $query_var ] = $value` made on the object from the caller's own array, when the native
    /// kept it ([`QueryThis::kept_value`]).
    fn kept_value(&self, state: &mut QueryState, query_var: &PhpValue) -> Result<bool, QueryError> {
        let Some(argument) = &self.argument else {
            return Ok(false);
        };
        let [value, accessor] = argument.values();
        let args = [self.object.clone(), arg(query_var)?, value, accessor];
        self.on_object(state, "query_keep_value", &args)?;
        Ok(true)
    }

    /// `$this->query_vars = $this->fill_query_vars( $this->query_vars )` made on the object, where its class
    /// overrides `fill_query_vars()` ([`QueryThis::refilled`]).
    /// Where it is `WP_Query`'s own, nothing is written, called or read.
    fn refilled(&self, state: &mut QueryState) -> Result<bool, QueryError> {
        if !self.overrides_fill()? {
            return Ok(false);
        }
        self.on_object(state, "query_refill", std::slice::from_ref(self.object))?;
        Ok(true)
    }

    /// Whether the object's class overrides `fill_query_vars()`; asked of PHP once a request for each class.
    fn overrides_fill(&self) -> Result<bool, QueryError> {
        if let Some(known) = FILL_OVERRIDES.with(|known| known.borrow().get(&self.class).copied()) {
            return Ok(known);
        }
        let answer = ran(|| helper("query_overrides_fill", std::slice::from_ref(self.object)))?;
        let overrides = matches!(answer, PhpValue::Bool(true));
        FILL_OVERRIDES.with(|known| known.borrow_mut().insert(self.class.clone(), overrides));
        Ok(overrides)
    }
}

impl QueryExposure for QuerySync<'_> {
    fn write(&self, state: &QueryState, given: Option<&PhpValue>) -> Result<(), QueryError> {
        self.push(state)?;
        self.publish(given)
    }

    fn read(&self, state: &mut QueryState, given: Option<&mut PhpValue>) -> Result<(), QueryError> {
        let pulled = self.pull(state);
        let adopted = self.adopt(given);
        pulled.and(adopted)
    }
}

/// Whether the rules carry an object here (live, or by value).
fn is_object(value: &PhpValue) -> bool {
    matches!(
        value,
        PhpValue::Object { .. } | PhpValue::Custom { .. } | PhpValue::Enum { .. }
    )
}

/// `$this->meta_query->get_clauses()`, called on what the state holds (PHP's own `Error` where it is no object).
fn meta_clauses_of(state: &QueryState) -> Result<PhpValue, QueryError> {
    let meta_query = arg(state.meta_query.as_ref().unwrap_or(&PhpValue::Null))?;
    ran(|| helper("query_meta_clauses", &[meta_query]))
}

/// `$this->tax_query->$name` in `WP_Query`'s scope; null where the state holds no object (PHP warns).
fn tax_property_of(state: &QueryState, name: &str) -> Result<PhpValue, QueryError> {
    match &state.tax_query {
        Some(tax_query) if is_object(tax_query) => {
            let object = arg(tax_query)?;
            ran(|| helper("query_property_of", &[object, string(name.as_bytes())]))
        }
        _ => Ok(PhpValue::Null),
    }
}

/// The `$this` of an object whose class is exactly `WP_Query` (see the module's docs).
pub(crate) struct ExactQuery<'a> {
    api: &'a QueryParserApi,
    native: NativeQuery<'a>,
    sync: &'a QuerySync<'a>,
}

impl<'a> ExactQuery<'a> {
    /// The rules over `sync`'s object.
    pub(crate) fn new(api: &'a QueryParserApi, sync: &'a QuerySync<'a>) -> Self {
        ExactQuery {
            api,
            native: api.native(sync.object().clone()).exposed(sync),
            sync,
        }
    }
}

impl QueryThis for ExactQuery<'_> {
    fn owner(&self) -> HookValue {
        self.native.owner()
    }

    fn replaced(&self, property: &'static str) {
        self.sync.mark(property);
    }

    fn copied(
        &self,
        state: &mut QueryState,
        to: &'static str,
        from: &'static str,
    ) -> Result<(), QueryError> {
        self.sync.copied(state, to, from)
    }

    fn kept_argument(&self, state: &mut QueryState) -> Result<bool, QueryError> {
        self.sync.kept_argument(state)
    }

    fn kept_value(&self, state: &mut QueryState, query_var: &PhpValue) -> Result<bool, QueryError> {
        self.sync.kept_value(state, query_var)
    }

    fn before_hook(&self, state: &QueryState, given: Option<&PhpValue>) -> Result<(), QueryError> {
        self.native.before_hook(state, given)
    }

    fn after_hook(
        &self,
        state: &mut QueryState,
        given: Option<&mut PhpValue>,
    ) -> Result<(), QueryError> {
        self.native.after_hook(state, given)
    }

    fn init(&self, state: &mut QueryState) -> Result<(), QueryError> {
        self.api.init_with(self, state);
        Ok(())
    }

    fn fill_query_vars(
        &self,
        _state: &mut QueryState,
        query_vars: &PhpValue,
    ) -> Result<PhpValue, QueryError> {
        self.api.fill_query_vars_with(self, query_vars)
    }

    fn parse_tax_query(&self, state: &mut QueryState, vars: VarsRef<'_>) -> Result<(), QueryError> {
        self.api.parse_tax_query_with(self, state, vars)
    }

    fn is_main_query(&self, state: &mut QueryState) -> Result<bool, QueryError> {
        Ok(self.api.is_main_query_with(self, state))
    }

    fn set_404(&self, state: &mut QueryState) -> Result<(), QueryError> {
        self.api.set_404_with(self, state)
    }

    fn get(
        &self,
        state: &mut QueryState,
        query_var: &PhpValue,
        default_value: Option<&PhpValue>,
    ) -> Result<PhpValue, QueryError> {
        let blank = PhpValue::Str(Vec::new());
        self.api
            .get_with(self, state, query_var, default_value.unwrap_or(&blank))
    }

    fn parse_search_terms(
        &self,
        state: &mut QueryState,
        terms: &PhpValue,
    ) -> Result<PhpValue, QueryError> {
        self.api.parse_search_terms_with(self, state, terms)
    }

    fn get_search_stopwords(&self, state: &mut QueryState) -> Result<PhpValue, QueryError> {
        self.api.get_search_stopwords_with(self, state)
    }

    fn parse_query(
        &self,
        state: &mut QueryState,
        query: Option<&PhpValue>,
    ) -> Result<(), QueryError> {
        let blank = PhpValue::Str(Vec::new());
        self.api
            .parse_query_with(self, state, query.unwrap_or(&blank))
    }

    fn get_queried_object(&self, state: &mut QueryState) -> Result<PhpValue, QueryError> {
        self.api.get_queried_object_with(self, state)
    }

    fn meta_clauses(&self, state: &mut QueryState) -> Result<PhpValue, QueryError> {
        meta_clauses_of(state)
    }

    fn tax_queries(&self, state: &mut QueryState) -> Result<PhpValue, QueryError> {
        tax_property_of(state, "queries")
    }

    fn tax_queried_terms(&self, state: &mut QueryState) -> Result<PhpValue, QueryError> {
        tax_property_of(state, "queried_terms")
    }
}

/// The `$this` of a `WP_Query` subclass's object (see the module's docs).
pub(crate) struct PhpQueryThis<'a> {
    sync: &'a QuerySync<'a>,
}

impl<'a> PhpQueryThis<'a> {
    pub(crate) fn new(sync: &'a QuerySync<'a>) -> Self {
        PhpQueryThis { sync }
    }
}

impl QueryThis for PhpQueryThis<'_> {
    fn owner(&self) -> HookValue {
        self.sync.object().clone()
    }

    fn replaced(&self, property: &'static str) {
        self.sync.mark(property);
    }

    fn copied(
        &self,
        state: &mut QueryState,
        to: &'static str,
        from: &'static str,
    ) -> Result<(), QueryError> {
        self.sync.copied(state, to, from)
    }

    fn kept_argument(&self, state: &mut QueryState) -> Result<bool, QueryError> {
        self.sync.kept_argument(state)
    }

    fn kept_value(&self, state: &mut QueryState, query_var: &PhpValue) -> Result<bool, QueryError> {
        self.sync.kept_value(state, query_var)
    }

    fn refilled(&self, state: &mut QueryState) -> Result<bool, QueryError> {
        self.sync.refilled(state)
    }

    /// The caller's variable gets the vars before an override runs, as WordPress's reference would hold them.
    fn lend_vars(&self, given: &PhpValue) -> Result<(), QueryError> {
        self.sync.publish(Some(given))
    }

    /// What an override changed through the caller's variable is what the method goes on with.
    fn reclaim_vars(&self, given: &mut PhpValue) -> Result<(), QueryError> {
        self.sync.adopt(Some(given))
    }

    fn before_hook(&self, state: &QueryState, given: Option<&PhpValue>) -> Result<(), QueryError> {
        self.sync.write(state, given)
    }

    fn after_hook(
        &self,
        state: &mut QueryState,
        given: Option<&mut PhpValue>,
    ) -> Result<(), QueryError> {
        self.sync.read(state, given)
    }

    fn init(&self, state: &mut QueryState) -> Result<(), QueryError> {
        self.sync.call(state, "init", Vec::new()).map(|_| ())
    }

    fn fill_query_vars(
        &self,
        state: &mut QueryState,
        query_vars: &PhpValue,
    ) -> Result<PhpValue, QueryError> {
        self.sync
            .call(state, "fill_query_vars", vec![arg(query_vars)?])
    }

    fn parse_tax_query(&self, state: &mut QueryState, vars: VarsRef<'_>) -> Result<(), QueryError> {
        let object = self.sync.object().clone();
        self.sync.push(state)?;
        let called = match vars {
            VarsRef::Property => {
                ran(|| helper("query_parse_tax_query_of_property", &[object])).map(|_| ())
            }
            VarsRef::Given(given) => {
                let first = arg(given)?;
                ran(|| {
                    helper(
                        "call_by_reference",
                        &[
                            object,
                            Value::Str(QUERY_CLASS.into()),
                            Value::Str("parse_tax_query".into()),
                            first,
                            list(Vec::new()),
                        ],
                    )
                })
                .map(|pair| {
                    if let PhpValue::Array(mut pair) = pair
                        && let Some((_, changed)) = pair.pop()
                    {
                        *given = changed;
                    }
                })
            }
        };
        let pulled = self.sync.pull(state);
        called?;
        pulled
    }

    fn is_main_query(&self, state: &mut QueryState) -> Result<bool, QueryError> {
        let answer = self.sync.call(state, "is_main_query", Vec::new())?;
        Ok(!is_empty(&answer))
    }

    fn set_404(&self, state: &mut QueryState) -> Result<(), QueryError> {
        self.sync.call(state, "set_404", Vec::new()).map(|_| ())
    }

    fn get(
        &self,
        state: &mut QueryState,
        query_var: &PhpValue,
        default_value: Option<&PhpValue>,
    ) -> Result<PhpValue, QueryError> {
        // Only the arguments WordPress passes, so an override's own default applies.
        let mut args = vec![arg(query_var)?];
        if let Some(default_value) = default_value {
            args.push(arg(default_value)?);
        }
        self.sync.call(state, "get", args)
    }

    fn parse_search_terms(
        &self,
        state: &mut QueryState,
        terms: &PhpValue,
    ) -> Result<PhpValue, QueryError> {
        self.sync
            .call(state, "parse_search_terms", vec![arg(terms)?])
    }

    fn get_search_stopwords(&self, state: &mut QueryState) -> Result<PhpValue, QueryError> {
        self.sync.call(state, "get_search_stopwords", Vec::new())
    }

    fn parse_query(
        &self,
        state: &mut QueryState,
        query: Option<&PhpValue>,
    ) -> Result<(), QueryError> {
        let args = query.map(arg).transpose()?.into_iter().collect();
        self.sync.call(state, "parse_query", args).map(|_| ())
    }

    fn get_queried_object(&self, state: &mut QueryState) -> Result<PhpValue, QueryError> {
        self.sync.call(state, "get_queried_object", Vec::new())
    }

    fn meta_clauses(&self, state: &mut QueryState) -> Result<PhpValue, QueryError> {
        meta_clauses_of(state)
    }

    fn tax_queries(&self, state: &mut QueryState) -> Result<PhpValue, QueryError> {
        tax_property_of(state, "queries")
    }

    fn tax_queried_terms(&self, state: &mut QueryState) -> Result<PhpValue, QueryError> {
        tax_property_of(state, "queried_terms")
    }
}
