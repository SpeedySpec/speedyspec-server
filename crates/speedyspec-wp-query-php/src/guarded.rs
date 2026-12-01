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
use speedyspec_wp_query::QueryLoopApi;
use speedyspec_wp_query::QueryParserApi;
use speedyspec_wp_query::QueryRunnerApi;
use speedyspec_wp_query_contracts::{
    ClauseSql, DateQueries, DateQueryState, MetaQueries, MetaQueryState, PostData,
    QueryConditionals, QueryError, QueryLoop, QueryParser, QueryRunner, QueryState,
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
        ty: &[u8],
        primary_table: &[u8],
        primary_id_column: &[u8],
        context: &HookValue,
    ) -> Result<PhpValue, QueryError> {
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
        clause_key: &[u8],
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
    ) -> Result<Option<Vec<u8>>, QueryError> {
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
        default_column: &[u8],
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

    fn get_compare(&self, state: &DateQueryState, query: &PhpValue) -> Result<Vec<u8>, QueryError> {
        guarded(|| self.0.get_compare(state, query))
    }

    fn validate_date_values(&self, date_query: &PhpValue) -> Result<bool, QueryError> {
        guarded(|| self.0.validate_date_values(date_query))
    }

    fn validate_column(&self, column: &[u8]) -> Result<String, QueryError> {
        guarded(|| self.0.validate_column(column))
    }

    fn get_sql(&self, state: &DateQueryState, owner: &HookValue) -> Result<PhpValue, QueryError> {
        guarded(|| self.0.get_sql(state, owner))
    }

    fn build_value(&self, compare: &[u8], value: &PhpValue) -> Option<PhpValue> {
        // It casts a live object through PHP: an exception kept meanwhile is drained, and the answer is `false`.
        guarded(|| Ok(self.0.build_value(compare, value))).unwrap_or(None)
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
        column: &[u8],
        compare: &[u8],
        hour: &PhpValue,
        minute: &PhpValue,
        second: &PhpValue,
    ) -> Result<Option<Vec<u8>>, QueryError> {
        guarded(|| {
            self.0
                .build_time_query(column, compare, hour, minute, second)
        })
    }

    fn sanitize_relation(&self, relation: &PhpValue) -> Result<String, QueryError> {
        guarded(|| self.0.sanitize_relation(relation))
    }
}

/// [`QueryParserApi`] for Rust callers.
pub struct GuardedParser(pub(crate) Rc<QueryParserApi>);

impl QueryParser for GuardedParser {
    fn init(&self, state: &mut QueryState) {
        self.0.init(state)
    }

    fn init_query_flags(&self, state: &mut QueryState) {
        self.0.init_query_flags(state)
    }

    fn fill_query_vars(&self, query_vars: &PhpValue) -> Result<PhpValue, QueryError> {
        guarded(|| self.0.fill_query_vars(query_vars))
    }

    fn parse_query(
        &self,
        state: &mut QueryState,
        owner: &HookValue,
        query: &PhpValue,
    ) -> Result<(), QueryError> {
        guarded(|| self.0.parse_query(state, owner, query))
    }

    fn parse_tax_query(
        &self,
        state: &mut QueryState,
        owner: &HookValue,
        query_vars: &mut PhpValue,
    ) -> Result<(), QueryError> {
        guarded(|| self.0.parse_tax_query(state, owner, query_vars))
    }

    fn parse_search(
        &self,
        state: &mut QueryState,
        owner: &HookValue,
        query_vars: &mut PhpValue,
    ) -> Result<Vec<u8>, QueryError> {
        guarded(|| self.0.parse_search(state, owner, query_vars))
    }

    fn parse_search_terms(
        &self,
        state: &mut QueryState,
        terms: &PhpValue,
    ) -> Result<PhpValue, QueryError> {
        guarded(|| self.0.parse_search_terms(state, terms))
    }

    fn get_search_stopwords(&self, state: &mut QueryState) -> Result<PhpValue, QueryError> {
        guarded(|| self.0.get_search_stopwords(state))
    }

    fn parse_search_order(
        &self,
        state: &QueryState,
        query_vars: &PhpValue,
    ) -> Result<Vec<u8>, QueryError> {
        guarded(|| self.0.parse_search_order(state, query_vars))
    }

    fn parse_orderby(
        &self,
        state: &mut QueryState,
        orderby: &PhpValue,
    ) -> Result<Option<Vec<u8>>, QueryError> {
        guarded(|| self.0.parse_orderby(state, orderby))
    }

    fn parse_order(&self, order: &PhpValue) -> &'static str {
        self.0.parse_order(order)
    }

    fn set_404(&self, state: &mut QueryState, owner: &HookValue) -> Result<(), QueryError> {
        guarded(|| self.0.set_404(state, owner))
    }

    fn get(
        &self,
        state: &QueryState,
        query_var: &PhpValue,
        default_value: &PhpValue,
    ) -> Result<PhpValue, QueryError> {
        guarded(|| self.0.get(state, query_var, default_value))
    }

    fn set(
        &self,
        state: &mut QueryState,
        query_var: &PhpValue,
        value: PhpValue,
    ) -> Result<(), QueryError> {
        guarded(|| self.0.set(state, query_var, value))
    }

    fn get_queried_object(&self, state: &mut QueryState) -> Result<PhpValue, QueryError> {
        guarded(|| self.0.get_queried_object(state))
    }

    fn get_queried_object_id(&self, state: &mut QueryState) -> Result<PhpValue, QueryError> {
        guarded(|| self.0.get_queried_object_id(state))
    }

    fn is_main_query(&self, owner: &HookValue) -> bool {
        // It runs PHP (`$GLOBALS['wp_the_query']`) but cannot fail; a kept exception is not its answer.
        let main = kept(|| self.0.is_main_query(owner));
        let _ = take_parked();
        main
    }
}

/// [`QueryRunnerApi`] for Rust callers.
pub struct GuardedRunner(pub(crate) Rc<QueryRunnerApi>);

impl QueryRunner for GuardedRunner {
    fn query(
        &self,
        state: &mut QueryState,
        owner: &HookValue,
        query: &PhpValue,
    ) -> Result<PhpValue, QueryError> {
        guarded(|| self.0.query(state, owner, query))
    }

    fn get_posts(&self, state: &mut QueryState, owner: &HookValue) -> Result<PhpValue, QueryError> {
        guarded(|| self.0.get_posts(state, owner))
    }

    fn set_found_posts(
        &self,
        state: &mut QueryState,
        owner: &HookValue,
        query_vars: &PhpValue,
        limits: &PhpValue,
    ) -> Result<(), QueryError> {
        guarded(|| self.0.set_found_posts(state, owner, query_vars, limits))
    }

    fn generate_cache_key(
        &self,
        state: &mut QueryState,
        args: &PhpValue,
        sql: &[u8],
    ) -> Result<Vec<u8>, QueryError> {
        guarded(|| self.0.generate_cache_key(state, args, sql))
    }

    fn lazyload_term_meta(
        &self,
        check: PhpValue,
        term_id: &PhpValue,
    ) -> Result<PhpValue, QueryError> {
        guarded(|| self.0.lazyload_term_meta(check, term_id))
    }

    fn lazyload_comment_meta(
        &self,
        check: PhpValue,
        comment_id: &PhpValue,
    ) -> Result<PhpValue, QueryError> {
        guarded(|| self.0.lazyload_comment_meta(check, comment_id))
    }
}

/// [`QueryLoopApi`]'s loop and postdata methods for Rust callers.
pub struct GuardedLoop(pub(crate) Rc<QueryLoopApi>);

impl QueryLoop for GuardedLoop {
    fn next_post(&self, state: &mut QueryState) -> Result<PhpValue, QueryError> {
        guarded(|| self.0.next_post(state))
    }

    fn the_post(&self, state: &mut QueryState, owner: &HookValue) -> Result<(), QueryError> {
        guarded(|| self.0.the_post(state, owner))
    }

    fn have_posts(&self, state: &mut QueryState, owner: &HookValue) -> Result<bool, QueryError> {
        guarded(|| self.0.have_posts(state, owner))
    }

    fn rewind_posts(&self, state: &mut QueryState) -> Result<(), QueryError> {
        guarded(|| self.0.rewind_posts(state))
    }

    fn next_comment(&self, state: &mut QueryState) -> Result<PhpValue, QueryError> {
        guarded(|| self.0.next_comment(state))
    }

    fn the_comment(&self, state: &mut QueryState) -> Result<(), QueryError> {
        guarded(|| self.0.the_comment(state))
    }

    fn have_comments(&self, state: &mut QueryState) -> Result<bool, QueryError> {
        guarded(|| self.0.have_comments(state))
    }

    fn rewind_comments(&self, state: &mut QueryState) -> Result<(), QueryError> {
        guarded(|| self.0.rewind_comments(state))
    }

    fn setup_postdata(
        &self,
        state: &mut QueryState,
        owner: &HookValue,
        post: &PhpValue,
    ) -> Result<bool, QueryError> {
        guarded(|| self.0.setup_postdata(state, owner, post))
    }

    fn generate_postdata(
        &self,
        state: &mut QueryState,
        owner: &HookValue,
        post: &PhpValue,
    ) -> Result<Option<PostData>, QueryError> {
        guarded(|| self.0.generate_postdata(state, owner, post))
    }

    fn reset_postdata(&self, state: &mut QueryState, owner: &HookValue) -> Result<(), QueryError> {
        guarded(|| self.0.reset_postdata(state, owner))
    }
}

/// [`QueryLoopApi`]'s conditionals for Rust callers.
pub struct GuardedConditionals(pub(crate) Rc<QueryLoopApi>);

impl QueryConditionals for GuardedConditionals {
    fn is_post_type_archive(
        &self,
        state: &mut QueryState,
        post_types: &PhpValue,
    ) -> Result<bool, QueryError> {
        guarded(|| self.0.is_post_type_archive(state, post_types))
    }

    fn is_attachment(
        &self,
        state: &mut QueryState,
        attachment: &PhpValue,
    ) -> Result<bool, QueryError> {
        guarded(|| self.0.is_attachment(state, attachment))
    }

    fn is_author(&self, state: &mut QueryState, author: &PhpValue) -> Result<bool, QueryError> {
        guarded(|| self.0.is_author(state, author))
    }

    fn is_category(&self, state: &mut QueryState, category: &PhpValue) -> Result<bool, QueryError> {
        guarded(|| self.0.is_category(state, category))
    }

    fn is_tag(&self, state: &mut QueryState, tag: &PhpValue) -> Result<bool, QueryError> {
        guarded(|| self.0.is_tag(state, tag))
    }

    fn is_tax(
        &self,
        state: &mut QueryState,
        taxonomy: &PhpValue,
        term: &PhpValue,
    ) -> Result<bool, QueryError> {
        guarded(|| self.0.is_tax(state, taxonomy, term))
    }

    fn is_feed(&self, state: &mut QueryState, feeds: &PhpValue) -> Result<bool, QueryError> {
        guarded(|| self.0.is_feed(state, feeds))
    }

    fn is_front_page(&self, state: &mut QueryState) -> Result<bool, QueryError> {
        guarded(|| self.0.is_front_page(state))
    }

    fn is_privacy_policy(&self, state: &mut QueryState) -> Result<bool, QueryError> {
        guarded(|| self.0.is_privacy_policy(state))
    }

    fn is_page(&self, state: &mut QueryState, page: &PhpValue) -> Result<bool, QueryError> {
        guarded(|| self.0.is_page(state, page))
    }

    fn is_single(&self, state: &mut QueryState, post: &PhpValue) -> Result<bool, QueryError> {
        guarded(|| self.0.is_single(state, post))
    }

    fn is_singular(
        &self,
        state: &mut QueryState,
        post_types: &PhpValue,
    ) -> Result<bool, QueryError> {
        guarded(|| self.0.is_singular(state, post_types))
    }

    fn is_comments_popup(&self) -> Result<bool, QueryError> {
        guarded(|| self.0.is_comments_popup())
    }
}
