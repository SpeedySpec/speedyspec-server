//! `$this` as `WP_Meta_Query`'s own methods call it ([`MetaQueryThis`]), and [`NativeMeta`], the `$this` that
//! runs every method in Rust.

use speedyspec_php_serialize::{PhpKey, PhpValue};
use speedyspec_wp_hooks_contracts::HookValue;
use speedyspec_wp_query_contracts::{MetaQueryState, QueryError};

use super::{MetaQueryApi, sanitize};

/// `$this` as `WP_Meta_Query`'s methods see it (Template Method): every method WordPress calls as `$this->method()`,
/// so a subclass's override runs where WordPress would run it.
///
/// [`MetaQueryApi`]'s `*_with` methods are WordPress's method bodies; each calls the overridable steps through
/// `this`. [`NativeMeta`] answers each step with the body itself, so the whole query runs in Rust; a PHP binding
/// answers each by calling the method on the PHP object, which is the subclass's override when there is one.
///
/// Each step gets the state, so an implementation that hands the object to other code first writes the state to it,
/// and reads it back after.
pub trait MetaQueryThis {
    /// `$this`, as the `meta_query_find_compatible_table_alias` filter receives it.
    fn owner(&self) -> HookValue;

    /// `$this->sanitize_relation( $relation )` (L272), its answer as given: WordPress stores it as it is.
    fn sanitize_relation(
        &self,
        state: &mut MetaQueryState,
        relation: &PhpValue,
    ) -> Result<PhpValue, QueryError>;

    /// `$this->is_first_order_clause( $query )` (L291).
    fn is_first_order_clause(
        &self,
        state: &mut MetaQueryState,
        query: &PhpValue,
    ) -> Result<bool, QueryError>;

    /// `$this->sanitize_query( $queries )` (L193).
    fn sanitize_query(
        &self,
        state: &mut MetaQueryState,
        queries: &PhpValue,
    ) -> Result<PhpValue, QueryError>;

    /// `$this->__construct( $meta_query )`, as `parse_query_vars()` calls it (L339).
    fn construct(
        &self,
        state: &mut MetaQueryState,
        meta_query: &PhpValue,
    ) -> Result<(), QueryError>;

    /// `$this->get_sql_clauses()` (L444), its answer as given.
    fn get_sql_clauses(&self, state: &mut MetaQueryState) -> Result<PhpValue, QueryError>;

    /// `$this->get_sql_for_query( $query, $depth )` (L477), which changes `query` by reference.
    fn get_sql_for_query(
        &self,
        state: &mut MetaQueryState,
        query: &mut PhpValue,
        depth: usize,
    ) -> Result<PhpValue, QueryError>;

    /// `$this->get_sql_for_clause( $clause, $parent_query, $clause_key )` (L565), which changes `clause` by
    /// reference. `own` is the slot of `parent` that holds this very clause when `get_sql_for_query()` walks its
    /// query by reference (L493): WordPress's parent shows the clause as it changes, so `parent[own]` reads as
    /// `clause`.
    fn get_sql_for_clause(
        &self,
        state: &mut MetaQueryState,
        clause: &mut PhpValue,
        parent: &[(PhpKey, PhpValue)],
        own: Option<usize>,
        clause_key: &PhpValue,
    ) -> Result<PhpValue, QueryError>;

    /// `$this->find_compatible_table_alias( $clause, $parent_query )` (L862); `own` as for
    /// [`get_sql_for_clause`](MetaQueryThis::get_sql_for_clause). `None` for `false`, else the answer as given.
    fn find_compatible_table_alias(
        &self,
        state: &mut MetaQueryState,
        clause: &PhpValue,
        parent: &[(PhpKey, PhpValue)],
        own: Option<usize>,
    ) -> Result<Option<PhpValue>, QueryError>;

    /// `$this->get_cast_for_type( $type )` (L350), its answer as given (stored as the clause's `cast`).
    fn get_cast_for_type(
        &self,
        state: &mut MetaQueryState,
        ty: &PhpValue,
    ) -> Result<PhpValue, QueryError>;

    /// Hands `$this` to a filter (`meta_query_find_compatible_table_alias`): `fire` runs it. A `$this` whose state
    /// lives apart from the object writes the state to the object first and reads it back after, so the callback
    /// sees the properties as WordPress has set them by then.
    fn expose(
        &self,
        state: &mut MetaQueryState,
        fire: &mut dyn FnMut() -> Result<HookValue, QueryError>,
    ) -> Result<HookValue, QueryError>;
}

/// What hands a query object's state to PHP around a filter given `$this` ([`MetaQueryThis::expose`],
/// [`DateQueryThis::expose`](crate::DateQueryThis::expose)).
pub trait Exposure<S> {
    /// Runs `fire` with `state` written to the object, and reads the object back into `state` after.
    fn expose(
        &self,
        state: &mut S,
        fire: &mut dyn FnMut() -> Result<HookValue, QueryError>,
    ) -> Result<HookValue, QueryError>;
}

/// The `$this` of a `WP_Meta_Query` no subclass changes: each step is WordPress's own body, in Rust.
pub struct NativeMeta<'a> {
    api: &'a MetaQueryApi,
    owner: HookValue,
    exposure: Option<&'a dyn Exposure<MetaQueryState>>,
}

impl<'a> NativeMeta<'a> {
    /// `api`'s steps, with `owner` as `$this` for the filters.
    pub fn new(api: &'a MetaQueryApi, owner: HookValue) -> Self {
        NativeMeta {
            api,
            owner,
            exposure: None,
        }
    }

    /// The same, with `exposure` handing the state to the object around each filter given `$this`.
    pub fn exposed(mut self, exposure: &'a dyn Exposure<MetaQueryState>) -> Self {
        self.exposure = Some(exposure);
        self
    }
}

impl MetaQueryThis for NativeMeta<'_> {
    fn owner(&self) -> HookValue {
        self.owner.clone()
    }

    fn sanitize_relation(
        &self,
        _state: &mut MetaQueryState,
        relation: &PhpValue,
    ) -> Result<PhpValue, QueryError> {
        Ok(PhpValue::Str(
            sanitize::sanitize_relation(relation).as_bytes().to_vec(),
        ))
    }

    fn is_first_order_clause(
        &self,
        _state: &mut MetaQueryState,
        query: &PhpValue,
    ) -> Result<bool, QueryError> {
        Ok(sanitize::is_first_order_clause(query))
    }

    fn sanitize_query(
        &self,
        state: &mut MetaQueryState,
        queries: &PhpValue,
    ) -> Result<PhpValue, QueryError> {
        self.api.sanitize_query_with(self, state, queries)
    }

    fn construct(
        &self,
        state: &mut MetaQueryState,
        meta_query: &PhpValue,
    ) -> Result<(), QueryError> {
        self.api.construct_with(self, state, meta_query)
    }

    fn get_sql_clauses(&self, state: &mut MetaQueryState) -> Result<PhpValue, QueryError> {
        self.api.get_sql_clauses_with(self, state)
    }

    fn get_sql_for_query(
        &self,
        state: &mut MetaQueryState,
        query: &mut PhpValue,
        depth: usize,
    ) -> Result<PhpValue, QueryError> {
        self.api.get_sql_for_query_with(self, state, query, depth)
    }

    fn get_sql_for_clause(
        &self,
        state: &mut MetaQueryState,
        clause: &mut PhpValue,
        parent: &[(PhpKey, PhpValue)],
        own: Option<usize>,
        clause_key: &PhpValue,
    ) -> Result<PhpValue, QueryError> {
        self.api
            .get_sql_for_clause_with(self, state, clause, parent, own, clause_key)
    }

    fn find_compatible_table_alias(
        &self,
        state: &mut MetaQueryState,
        clause: &PhpValue,
        parent: &[(PhpKey, PhpValue)],
        own: Option<usize>,
    ) -> Result<Option<PhpValue>, QueryError> {
        self.api
            .find_compatible_table_alias_with(self, state, clause, parent, own)
    }

    fn get_cast_for_type(
        &self,
        _state: &mut MetaQueryState,
        ty: &PhpValue,
    ) -> Result<PhpValue, QueryError> {
        Ok(PhpValue::Str(
            self.api.get_cast_for_type_value(ty)?.into_bytes(),
        ))
    }

    fn expose(
        &self,
        state: &mut MetaQueryState,
        fire: &mut dyn FnMut() -> Result<HookValue, QueryError>,
    ) -> Result<HookValue, QueryError> {
        match self.exposure {
            Some(exposure) => exposure.expose(state, fire),
            None => fire(),
        }
    }
}
