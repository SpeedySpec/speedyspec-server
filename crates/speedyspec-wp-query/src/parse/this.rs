//! `$this` as `WP_Query`'s parse methods call it ([`QueryThis`]), and [`NativeQuery`], the `$this` that runs every
//! method in Rust.

use speedyspec_php_serialize::PhpValue;
use speedyspec_wp_hooks_contracts::HookValue;
use speedyspec_wp_query_contracts::{QueryError, QueryState};

use super::QueryParserApi;

/// WordPress's `&$query_vars` (`parse_tax_query()`, L1201): the vars it is given by reference, or, where WordPress
/// passes the property itself (`parse_query()`'s `$this->parse_tax_query( $query_vars )` at L987, on
/// `$query_vars = &$this->query_vars`), the state's own `query_vars`.
pub enum VarsRef<'a> {
    /// `$this->query_vars`, the state's own.
    Property,
    /// A value of the caller's, changed in place.
    Given(&'a mut PhpValue),
}

/// `$this` as `WP_Query`'s methods see it (Template Method): every method WordPress calls as `$this->method()`, so a
/// subclass's override runs where WordPress runs it, and not where PHP's short-circuit skips it.
///
/// [`QueryParserApi`]'s `*_with` methods are WordPress's method bodies; each calls the overridable steps through
/// `this`. [`NativeQuery`] answers each step with the body itself, so a query runs whole in Rust; the PHP binding
/// answers each by calling the method on the PHP object, which is the subclass's override when there is one.
///
/// Each step gets the state. A `$this` whose state lives apart from the object writes the state to the object before
/// handing it to PHP code ([`before_hook`](QueryThis::before_hook)) and reads it back after
/// ([`after_hook`](QueryThis::after_hook)), so a hook or override sees the properties as WordPress has set them by
/// then, and its changes reach the rest of the body.
pub trait QueryThis {
    /// `$this`, as the hooks WordPress fires with it receive it and as `is_main_query()` compares it.
    fn owner(&self) -> HookValue;

    /// Before a hook given `$this` runs: writes `state` to the object and publishes `given`, the by-reference
    /// query vars the running method holds (`None` where it holds none apart from the property).
    fn before_hook(&self, state: &QueryState, given: Option<&PhpValue>) -> Result<(), QueryError>;

    /// After that hook: reads the object back into `state`, and `given` back from the caller's variable, which a
    /// callback changes when it is the property itself (`get_posts()`'s `$query_vars = &$this->query_vars`).
    fn after_hook(
        &self,
        state: &mut QueryState,
        given: Option<&mut PhpValue>,
    ) -> Result<(), QueryError>;

    /// The body assigned `property` a new value whole (`$this->query_vars = array()` in `init()`, or `= $this->query`
    /// in `parse_query()`, L829-L831) rather than changing it in place: PHP then keeps none of the references the old
    /// value held, so a `$this` that writes the state back writes this property whole. Nothing by default.
    fn replaced(&self, property: &'static str) {
        let _ = property;
    }

    /// `$this->$to = $this->$from` (`parse_query()`'s `$this->query = $this->query_vars`, L833), called just before
    /// the body makes that assignment in `state`: PHP's copy shares the references `$from` holds, both ways, which
    /// the state cannot say. A `$this` whose state lives apart from a PHP object makes the copy on the object and
    /// reads it back, so the entries a plugin referenced stay shared between the two properties. Nothing by default.
    fn copied(
        &self,
        state: &mut QueryState,
        to: &'static str,
        from: &'static str,
    ) -> Result<(), QueryError> {
        let _ = (state, to, from);
        Ok(())
    }

    /// `$this->query = wp_parse_args( $query ); $this->query_vars = $this->query;` (L830-L831) where `$query` is an
    /// array, which `wp_parse_args()` hands on as it is, or an object, whose properties it hands on: whether this
    /// `$this` made the two assignments itself, from the caller's own value, so the references inside it are kept as
    /// PHP's copies keep them. `state` then holds what they left. `false` by default: the body assigns the parsed
    /// value.
    ///
    /// The body asks the formatting port first either way. For an array it offers this only where the port handed
    /// the array on unchanged. For an object the port's answer is not used when this answers `true`: the properties
    /// are then `get_object_vars()` of the caller's object, as `wp_parse_args()` reads them, whatever a port bound in
    /// the adapter's place would have answered.
    fn kept_argument(&self, state: &mut QueryState) -> Result<bool, QueryError> {
        let _ = state;
        Ok(false)
    }

    /// `$this->query_vars[ $query_var ] = $value` (`set()`, L1907) where `$value` is an array: whether this `$this`
    /// made the assignment itself, from the caller's own array, so the references inside it are kept. `false` by
    /// default: the body assigns the value it was given.
    fn kept_value(&self, state: &mut QueryState, query_var: &PhpValue) -> Result<bool, QueryError> {
        let _ = (state, query_var);
        Ok(false)
    }

    /// `$this->query_vars = $this->fill_query_vars( $this->query_vars )` (L836): whether this `$this` ran the whole
    /// statement itself. One does where a subclass overrides `fill_query_vars()`: PHP then keeps exactly the
    /// references the override's answer still holds (none, when it built a new array), which the answer's value
    /// cannot say. `false` by default: the body calls [`fill_query_vars`](QueryThis::fill_query_vars) and changes the
    /// vars in place.
    fn refilled(&self, state: &mut QueryState) -> Result<bool, QueryError> {
        let _ = state;
        Ok(false)
    }

    /// Before a `$this->` step the running method calls while it holds `given`, its by-reference query vars
    /// (`parse_search()`'s `$this->is_main_query()` and `$this->parse_search_terms()`): a `$this` whose steps run in
    /// PHP hands them to the caller's variable, which an override reaches when it is the property. Nothing by
    /// default.
    fn lend_vars(&self, given: &PhpValue) -> Result<(), QueryError> {
        let _ = given;
        Ok(())
    }

    /// After that step: reads `given` back from the caller's variable. Nothing by default.
    fn reclaim_vars(&self, given: &mut PhpValue) -> Result<(), QueryError> {
        let _ = given;
        Ok(())
    }

    /// `$this->init()` (L559), as `parse_query()` calls it (L829).
    fn init(&self, state: &mut QueryState) -> Result<(), QueryError>;

    /// `$this->fill_query_vars( $query_vars )` (L600), its answer as given.
    fn fill_query_vars(
        &self,
        state: &mut QueryState,
        query_vars: &PhpValue,
    ) -> Result<PhpValue, QueryError>;

    /// `$this->parse_tax_query( $query_vars )` (L1201), which changes `vars` by reference.
    fn parse_tax_query(&self, state: &mut QueryState, vars: VarsRef<'_>) -> Result<(), QueryError>;

    /// `$this->is_main_query()` (L4877), its answer read as a bool.
    fn is_main_query(&self, state: &mut QueryState) -> Result<bool, QueryError>;

    /// `$this->set_404()` (L1866).
    fn set_404(&self, state: &mut QueryState) -> Result<(), QueryError>;

    /// `$this->get( $query_var, $default_value )` (L1895), its answer as given. `default_value` is `None` where
    /// WordPress passes none (every call in `get_queried_object()`), so an override's own default applies.
    fn get(
        &self,
        state: &mut QueryState,
        query_var: &PhpValue,
        default_value: Option<&PhpValue>,
    ) -> Result<PhpValue, QueryError>;

    /// `$this->parse_search_terms( $terms )` (L1579), its answer as given.
    fn parse_search_terms(
        &self,
        state: &mut QueryState,
        terms: &PhpValue,
    ) -> Result<PhpValue, QueryError>;

    /// `$this->get_search_stopwords()` (L1615), its answer as given.
    fn get_search_stopwords(&self, state: &mut QueryState) -> Result<PhpValue, QueryError>;

    /// `$this->parse_query( $query )`; `query` is `None` where WordPress passes none, as `parse_query_vars()` calls
    /// it (L588), so an override's own default applies.
    fn parse_query(
        &self,
        state: &mut QueryState,
        query: Option<&PhpValue>,
    ) -> Result<(), QueryError>;

    /// `$this->get_queried_object()`, as `get_queried_object_id()` calls it (L4120), its answer as given.
    fn get_queried_object(&self, state: &mut QueryState) -> Result<PhpValue, QueryError>;

    /// `$this->meta_query->get_clauses()` (`parse_orderby()`, L1751): the meta query's compiled clauses.
    fn meta_clauses(&self, state: &mut QueryState) -> Result<PhpValue, QueryError>;

    /// `$this->tax_query->queries` (`parse_query()`, L989): the tax query's sanitized queries.
    fn tax_queries(&self, state: &mut QueryState) -> Result<PhpValue, QueryError>;

    /// `$this->tax_query->queried_terms` (`get_queried_object()`, L4050).
    fn tax_queried_terms(&self, state: &mut QueryState) -> Result<PhpValue, QueryError>;
}

/// What hands a query's state to its PHP object around a hook given `$this` ([`NativeQuery::exposed`]).
pub trait QueryExposure {
    /// Writes `state` to the object, and publishes `given`, the by-reference query vars the running method holds.
    fn write(&self, state: &QueryState, given: Option<&PhpValue>) -> Result<(), QueryError>;

    /// Reads the object back into `state`, and `given` back from the caller's variable.
    fn read(&self, state: &mut QueryState, given: Option<&mut PhpValue>) -> Result<(), QueryError>;
}

/// The `$this` of a `WP_Query` no subclass changes: each step is WordPress's own body, in Rust, and a hook given
/// `$this` reads nothing back (unless [`exposed`](NativeQuery::exposed)).
pub struct NativeQuery<'a> {
    api: &'a QueryParserApi,
    owner: HookValue,
    exposure: Option<&'a dyn QueryExposure>,
}

impl<'a> NativeQuery<'a> {
    /// `api`'s steps, with `owner` as `$this` for the hooks and `is_main_query()`.
    pub fn new(api: &'a QueryParserApi, owner: HookValue) -> Self {
        NativeQuery {
            api,
            owner,
            exposure: None,
        }
    }

    /// The same, with `exposure` handing the state to the object around each hook given `$this`.
    pub fn exposed(mut self, exposure: &'a dyn QueryExposure) -> Self {
        self.exposure = Some(exposure);
        self
    }
}

impl QueryThis for NativeQuery<'_> {
    fn owner(&self) -> HookValue {
        self.owner.clone()
    }

    fn before_hook(&self, state: &QueryState, given: Option<&PhpValue>) -> Result<(), QueryError> {
        match self.exposure {
            Some(exposure) => exposure.write(state, given),
            None => Ok(()),
        }
    }

    fn after_hook(
        &self,
        state: &mut QueryState,
        given: Option<&mut PhpValue>,
    ) -> Result<(), QueryError> {
        match self.exposure {
            Some(exposure) => exposure.read(state, given),
            None => Ok(()),
        }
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
        self.api.meta_clauses_of(state)
    }

    fn tax_queries(&self, state: &mut QueryState) -> Result<PhpValue, QueryError> {
        self.api.tax_queries_of(state)
    }

    fn tax_queried_terms(&self, state: &mut QueryState) -> Result<PhpValue, QueryError> {
        self.api.tax_queried_terms_of(state)
    }
}
