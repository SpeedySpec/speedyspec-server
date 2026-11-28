//! The query rules as Rust callers resolve them from the container (Decorator): each call is a scope of its own.
//!
//! The PHP adapters and decorators keep a PHP exception they meet so a native function can rethrow it; a Rust caller
//! has no native function around it, so each call here takes what was kept and answers it as
//! [`QueryError::Thrown`] with the exception's class and message, and nothing is left kept for the hooks, ports or
//! PHP queries that run after it. The live objects a call's answer carries stay until the request ends.

use std::rc::Rc;

use speedyspec_php_serialize::PhpValue;
use speedyspec_wp_hooks_contracts::HookValue;
use speedyspec_wp_query::DateQueryApi;
use speedyspec_wp_query::MetaQueryApi;
use speedyspec_wp_query_contracts::{
    ClauseSql, DateQueries, DateQueryState, MetaQueries, MetaQueryState, MetaSql, QueryError,
};

use crate::adapters::{describe, take_parked};
use crate::codec::kept;

/// Runs one Rust caller's call; a kept exception is its answer.
fn guarded<T>(call: impl FnOnce() -> Result<T, QueryError>) -> Result<T, QueryError> {
    let out = kept(call);
    match take_parked() {
        Some(exception) => {
            let (class, message) = describe(&exception);
            Err(QueryError::Thrown { class, message })
        }
        None => out,
    }
}

/// [`MetaQueryApi`] for Rust callers.
pub struct GuardedMeta(pub(crate) Rc<MetaQueryApi>);

impl MetaQueries for GuardedMeta {
    fn construct(&self, meta_query: &PhpValue) -> Result<MetaQueryState, QueryError> {
        guarded(|| self.0.construct(meta_query))
    }

    fn sanitize_query(
        &self,
        state: &mut MetaQueryState,
        queries: &PhpValue,
    ) -> Result<PhpValue, QueryError> {
        guarded(|| self.0.sanitize_query(state, queries))
    }

    fn sanitize_relation(&self, relation: &PhpValue) -> String {
        self.0.sanitize_relation(relation)
    }

    fn parse_query_vars(
        &self,
        state: &mut MetaQueryState,
        qv: &PhpValue,
    ) -> Result<(), QueryError> {
        guarded(|| self.0.parse_query_vars(state, qv))
    }

    fn get_cast_for_type(&self, ty: &PhpValue) -> Result<String, QueryError> {
        guarded(|| self.0.get_cast_for_type(ty))
    }

    fn get_sql(
        &self,
        state: &mut MetaQueryState,
        owner: &HookValue,
        ty: &str,
        primary_table: &str,
        primary_id_column: &str,
        context: &HookValue,
    ) -> Result<Option<MetaSql>, QueryError> {
        guarded(|| {
            self.0
                .get_sql(state, owner, ty, primary_table, primary_id_column, context)
        })
    }

    fn get_sql_for_clause(
        &self,
        state: &mut MetaQueryState,
        owner: &HookValue,
        clause: &mut PhpValue,
        parent_query: &PhpValue,
        clause_key: &str,
    ) -> Result<ClauseSql, QueryError> {
        guarded(|| {
            self.0
                .get_sql_for_clause(state, owner, clause, parent_query, clause_key)
        })
    }

    fn find_compatible_table_alias(
        &self,
        state: &MetaQueryState,
        owner: &HookValue,
        clause: &PhpValue,
        parent_query: &PhpValue,
    ) -> Result<Option<String>, QueryError> {
        guarded(|| {
            self.0
                .find_compatible_table_alias(state, owner, clause, parent_query)
        })
    }
}

/// [`DateQueryApi`] for Rust callers.
pub struct GuardedDate(pub(crate) DateQueryApi);

impl DateQueries for GuardedDate {
    fn construct(
        &self,
        date_query: &PhpValue,
        default_column: &str,
    ) -> Result<DateQueryState, QueryError> {
        guarded(|| self.0.construct(date_query, default_column))
    }

    fn sanitize_query(
        &self,
        state: &DateQueryState,
        queries: &PhpValue,
        parent_query: Option<&PhpValue>,
    ) -> Result<PhpValue, QueryError> {
        guarded(|| self.0.sanitize_query(state, queries, parent_query))
    }

    fn get_compare(&self, state: &DateQueryState, query: &PhpValue) -> String {
        self.0.get_compare(state, query)
    }

    fn validate_date_values(&self, date_query: &PhpValue) -> Result<bool, QueryError> {
        guarded(|| self.0.validate_date_values(date_query))
    }

    fn validate_column(&self, column: &str) -> Result<String, QueryError> {
        guarded(|| self.0.validate_column(column))
    }

    fn get_sql(&self, state: &DateQueryState, owner: &HookValue) -> Result<String, QueryError> {
        guarded(|| self.0.get_sql(state, owner))
    }

    fn build_value(&self, compare: &str, value: &PhpValue) -> Option<PhpValue> {
        self.0.build_value(compare, value)
    }

    fn build_mysql_datetime(
        &self,
        datetime: &PhpValue,
        default_to_max: bool,
    ) -> Result<Option<String>, QueryError> {
        guarded(|| self.0.build_mysql_datetime(datetime, default_to_max))
    }

    fn build_time_query(
        &self,
        column: &str,
        compare: &str,
        hour: &PhpValue,
        minute: &PhpValue,
        second: &PhpValue,
    ) -> Option<String> {
        guarded(|| {
            Ok(self
                .0
                .build_time_query(column, compare, hour, minute, second))
        })
        .ok()
        .flatten()
    }

    fn sanitize_relation(&self, relation: &PhpValue) -> Result<String, QueryError> {
        guarded(|| self.0.sanitize_relation(relation))
    }
}
