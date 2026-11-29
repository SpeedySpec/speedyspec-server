//! `$this` as `WP_Date_Query`'s own methods call it ([`DateQueryThis`]), and [`NativeDate`], the `$this` that
//! runs every method in Rust.

use speedyspec_php_serialize::PhpValue;
use speedyspec_wp_hooks_contracts::HookValue;
use speedyspec_wp_query_contracts::{DateQueryState, QueryError};

use super::DateQueryApi;
use crate::meta::Exposure;

/// `$this` as `WP_Date_Query`'s methods see it (Template Method): every method WordPress calls as `$this->method()`,
/// so a subclass's override runs where WordPress would run it.
///
/// [`DateQueryApi`]'s `*_with` methods are WordPress's method bodies; each calls the overridable steps through
/// `this`. [`NativeDate`] answers each step with the body itself, so the whole query runs in Rust; a PHP binding
/// answers each by calling the method on the PHP object, which is the subclass's override when there is one.
///
/// Each step gets the state, so an implementation that hands the object to other code first writes the state to it,
/// and reads it back after. `get_sql_clauses()`, `get_sql_for_query()` and `get_sql_for_clause()` answer with the
/// `join`/`where` arrays WordPress's do, as PHP values (a date query's `join` is empty unless an override adds one).
pub trait DateQueryThis {
    /// `$this`, as the `get_date_sql` filter receives it.
    fn owner(&self) -> HookValue;

    /// `$this->sanitize_relation( $relation )` (L1067), its answer as given: WordPress stores it as it is.
    fn sanitize_relation(
        &self,
        state: &mut DateQueryState,
        relation: &PhpValue,
    ) -> Result<PhpValue, QueryError>;

    /// `$this->validate_column( $column )` (L479), its answer as given (the constructor stores it).
    fn validate_column(
        &self,
        state: &mut DateQueryState,
        column: &PhpValue,
    ) -> Result<PhpValue, QueryError>;

    /// `$this->get_compare( $query )` (L261), its answer as given (the constructor stores it).
    fn get_compare(
        &self,
        state: &mut DateQueryState,
        query: &PhpValue,
    ) -> Result<PhpValue, QueryError>;

    /// `$this->sanitize_query( $queries, $parent_query )` (L189).
    fn sanitize_query(
        &self,
        state: &mut DateQueryState,
        queries: &PhpValue,
        parent: Option<&PhpValue>,
    ) -> Result<PhpValue, QueryError>;

    /// `$this->is_first_order_clause( $query )` (L246).
    fn is_first_order_clause(
        &self,
        state: &mut DateQueryState,
        query: &PhpValue,
    ) -> Result<bool, QueryError>;

    /// `$this->validate_date_values( $date_query )` (L283).
    fn validate_date_values(
        &self,
        state: &mut DateQueryState,
        date_query: &PhpValue,
    ) -> Result<bool, QueryError>;

    /// `$this->get_sql_clauses()` (L594).
    fn get_sql_clauses(&self, state: &mut DateQueryState) -> Result<PhpValue, QueryError>;

    /// `$this->get_sql_for_query( $query, $depth )` (L622).
    fn get_sql_for_query(
        &self,
        state: &mut DateQueryState,
        query: &PhpValue,
        depth: usize,
    ) -> Result<PhpValue, QueryError>;

    /// `$this->get_sql_for_clause( $query, $parent_query )` (L724).
    fn get_sql_for_clause(
        &self,
        state: &mut DateQueryState,
        query: &PhpValue,
        parent: &PhpValue,
    ) -> Result<PhpValue, QueryError>;

    /// `$this->build_mysql_datetime( $datetime, $default_to_max )` (L896), its answer as given.
    fn build_mysql_datetime(
        &self,
        state: &mut DateQueryState,
        datetime: &PhpValue,
        default_to_max: bool,
    ) -> Result<PhpValue, QueryError>;

    /// `$this->build_value( $compare, $value )` (L823), `compare` as `get_compare()` answered it; `None` for
    /// `false`.
    fn build_value(
        &self,
        state: &mut DateQueryState,
        compare: &PhpValue,
        value: &PhpValue,
    ) -> Result<Option<PhpValue>, QueryError>;

    /// `$this->build_time_query( $column, $compare, $hour, $minute, $second )` (L982), `column` and `compare` as
    /// `validate_column()` and `get_compare()` answered them; its answer as given.
    fn build_time_query(
        &self,
        state: &mut DateQueryState,
        column: &PhpValue,
        compare: &PhpValue,
        hour: &PhpValue,
        minute: &PhpValue,
        second: &PhpValue,
    ) -> Result<PhpValue, QueryError>;

    /// Hands `$this` to a filter (`get_date_sql`): `fire` runs it. A `$this` whose state lives apart from the
    /// object writes the state to the object first and reads it back after.
    fn expose(
        &self,
        state: &mut DateQueryState,
        fire: &mut dyn FnMut() -> Result<HookValue, QueryError>,
    ) -> Result<HookValue, QueryError>;
}

/// The `$this` of a `WP_Date_Query` no subclass changes: each step is WordPress's own body, in Rust.
pub struct NativeDate<'a> {
    api: &'a DateQueryApi,
    owner: HookValue,
    exposure: Option<&'a dyn Exposure<DateQueryState>>,
}

impl<'a> NativeDate<'a> {
    /// `api`'s steps, with `owner` as `$this` for the filters.
    pub fn new(api: &'a DateQueryApi, owner: HookValue) -> Self {
        NativeDate {
            api,
            owner,
            exposure: None,
        }
    }

    /// The same, with `exposure` handing the state to the object around each filter given `$this`.
    pub fn exposed(mut self, exposure: &'a dyn Exposure<DateQueryState>) -> Self {
        self.exposure = Some(exposure);
        self
    }
}

impl DateQueryThis for NativeDate<'_> {
    fn owner(&self) -> HookValue {
        self.owner.clone()
    }

    fn sanitize_relation(
        &self,
        _state: &mut DateQueryState,
        relation: &PhpValue,
    ) -> Result<PhpValue, QueryError> {
        Ok(PhpValue::Str(
            self.api.sanitize_relation_value(relation)?.into_bytes(),
        ))
    }

    fn validate_column(
        &self,
        _state: &mut DateQueryState,
        column: &PhpValue,
    ) -> Result<PhpValue, QueryError> {
        Ok(PhpValue::Str(
            self.api.validate_column_value(column)?.into_bytes(),
        ))
    }

    fn get_compare(
        &self,
        state: &mut DateQueryState,
        query: &PhpValue,
    ) -> Result<PhpValue, QueryError> {
        Ok(self.api.compare_or(query, &state.compare))
    }

    fn sanitize_query(
        &self,
        state: &mut DateQueryState,
        queries: &PhpValue,
        parent: Option<&PhpValue>,
    ) -> Result<PhpValue, QueryError> {
        self.api.sanitize_query_with(self, state, queries, parent)
    }

    fn is_first_order_clause(
        &self,
        state: &mut DateQueryState,
        query: &PhpValue,
    ) -> Result<bool, QueryError> {
        DateQueryApi::is_first_order_clause_value(state, query)
    }

    fn validate_date_values(
        &self,
        state: &mut DateQueryState,
        date_query: &PhpValue,
    ) -> Result<bool, QueryError> {
        self.api.validate_date_values_with(self, state, date_query)
    }

    fn get_sql_clauses(&self, state: &mut DateQueryState) -> Result<PhpValue, QueryError> {
        self.api.get_sql_clauses_with(self, state)
    }

    fn get_sql_for_query(
        &self,
        state: &mut DateQueryState,
        query: &PhpValue,
        depth: usize,
    ) -> Result<PhpValue, QueryError> {
        self.api.get_sql_for_query_with(self, state, query, depth)
    }

    fn get_sql_for_clause(
        &self,
        state: &mut DateQueryState,
        query: &PhpValue,
        parent: &PhpValue,
    ) -> Result<PhpValue, QueryError> {
        self.api.get_sql_for_clause_with(self, state, query, parent)
    }

    fn build_mysql_datetime(
        &self,
        _state: &mut DateQueryState,
        datetime: &PhpValue,
        default_to_max: bool,
    ) -> Result<PhpValue, QueryError> {
        self.api
            .mysql_datetime(datetime, default_to_max)
            .map(|d| PhpValue::Str(d.into_bytes()))
    }

    fn build_value(
        &self,
        _state: &mut DateQueryState,
        compare: &PhpValue,
        value: &PhpValue,
    ) -> Result<Option<PhpValue>, QueryError> {
        self.api.build_value_of(compare, value)
    }

    fn build_time_query(
        &self,
        state: &mut DateQueryState,
        column: &PhpValue,
        compare: &PhpValue,
        hour: &PhpValue,
        minute: &PhpValue,
        second: &PhpValue,
    ) -> Result<PhpValue, QueryError> {
        self.api
            .build_time_query_with(self, state, column, compare, hour, minute, second)
    }

    fn expose(
        &self,
        state: &mut DateQueryState,
        fire: &mut dyn FnMut() -> Result<HookValue, QueryError>,
    ) -> Result<HookValue, QueryError> {
        match self.exposure {
            Some(exposure) => exposure.expose(state, fire),
            None => fire(),
        }
    }
}
