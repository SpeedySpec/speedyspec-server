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

use std::cell::RefCell;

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

/// A `WP_Query` object, the state last written to it or read from it, and a by-reference native's accessor.
pub(crate) struct QuerySync<'a> {
    object: &'a Value,
    last: RefCell<QueryState>,
    setter: Option<Value>,
    /// The caller's query vars as last assigned or read through the accessor (at first, the ones it passed).
    sent: RefCell<Option<PhpValue>>,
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
        }
    }

    pub(crate) fn object(&self) -> &Value {
        self.object
    }

    /// The state last written to the object or read from it.
    pub(crate) fn last(&self) -> QueryState {
        self.last.borrow().clone()
    }

    /// Writes what `state` changed to the object.
    fn push(&self, state: &QueryState) -> Result<(), QueryError> {
        query_state::write(self.object, &self.last.borrow(), state).map_err(thrown_error)?;
        *self.last.borrow_mut() = state.clone();
        Ok(())
    }

    /// Reads the object back into `state`.
    fn pull(&self, state: &mut QueryState) -> Result<(), QueryError> {
        let now = query_state::read(self.object).map_err(thrown_error)?;
        *state = now.clone();
        *self.last.borrow_mut() = now;
        Ok(())
    }

    /// Assigns `given` through the accessor, when there is one and the vars changed since the caller's variable was
    /// last assigned or read: it then holds what the running method holds.
    pub(crate) fn publish(&self, given: Option<&PhpValue>) -> Result<(), QueryError> {
        let (Some(setter), Some(given)) = (&self.setter, given) else {
            return Ok(());
        };
        if self.sent.borrow().as_ref() == Some(given) {
            return Ok(());
        }
        let value = arg(given)?;
        call(setter, &[value]).map_err(thrown_error)?;
        *self.sent.borrow_mut() = Some(given.clone());
        Ok(())
    }

    /// Reads the caller's variable back through the accessor into `given`, when a callback changed it since it was
    /// last assigned (only a variable that aliases what the callback reaches can change).
    fn adopt(&self, given: Option<&mut PhpValue>) -> Result<(), QueryError> {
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
        self.push(state)?;
        let called = ran(|| {
            helper(
                "call",
                &[
                    self.object.clone(),
                    Value::Str(QUERY_CLASS.into()),
                    Value::Str(method.into()),
                    list(args),
                ],
            )
        });
        let pulled = self.pull(state);
        let answer = called?;
        pulled?;
        Ok(answer)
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
}

impl<'a> ExactQuery<'a> {
    /// The rules over `sync`'s object.
    pub(crate) fn new(api: &'a QueryParserApi, sync: &'a QuerySync<'a>) -> Self {
        ExactQuery {
            api,
            native: api.native(sync.object().clone()).exposed(sync),
        }
    }
}

impl QueryThis for ExactQuery<'_> {
    fn owner(&self) -> HookValue {
        self.native.owner()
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
