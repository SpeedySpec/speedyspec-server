//! [`ExactQuery`]: `$this` of an object whose class is exactly `WP_Query` (see the parent module's docs).

use super::*;

/// The `$this` of an object whose class is exactly `WP_Query` (see the module's docs).
pub(crate) struct ExactQuery<'a> {
    api: &'a QueryParserApi,
    runner: &'a QueryRunnerApi,
    surface: &'a QueryLoopApi,
    native: NativeQuery<'a>,
    sync: &'a QuerySync<'a>,
}

impl<'a> ExactQuery<'a> {
    /// The rules over `sync`'s object: the parse and run sides, and the loop, postdata and conditionals.
    pub(crate) fn new(surface: &'a QueryLoopApi, sync: &'a QuerySync<'a>) -> Self {
        let runner = surface.runner();
        ExactQuery {
            api: runner.parser(),
            runner,
            surface,
            native: surface.native(sync.object().clone()).exposed(sync),
            sync,
        }
    }

    fn held(&self) -> Held<'_> {
        Held {
            runner: self.runner,
            sync: self.sync,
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

    fn lend_state(&self, state: &mut QueryState) {
        self.sync.lend(state);
    }

    fn reclaim_state(&self, state: &mut QueryState) -> Result<(), QueryError> {
        self.sync.reclaim(state)
    }

    fn get_posts(&self, state: &mut QueryState) -> Result<PhpValue, QueryError> {
        self.runner.get_posts_with(self, state)
    }

    fn parse_search(
        &self,
        state: &mut QueryState,
        vars: VarsRef<'_>,
    ) -> Result<Vec<u8>, QueryError> {
        self.api.parse_search_with(self, state, vars)
    }

    fn parse_search_order(
        &self,
        state: &mut QueryState,
        vars: VarsRef<'_>,
    ) -> Result<Vec<u8>, QueryError> {
        self.api.parse_search_order_with(self, state, vars)
    }

    fn parse_orderby(
        &self,
        state: &mut QueryState,
        orderby: &PhpValue,
    ) -> Result<Option<Vec<u8>>, QueryError> {
        self.api.parse_orderby_with(self, state, orderby)
    }

    fn parse_order(
        &self,
        _state: &mut QueryState,
        order: &PhpValue,
    ) -> Result<PhpValue, QueryError> {
        Ok(PhpValue::Str(
            self.api.parse_order_with(self, order).as_bytes().to_vec(),
        ))
    }

    fn set(
        &self,
        state: &mut QueryState,
        query_var: &PhpValue,
        value: PhpValue,
    ) -> Result<(), QueryError> {
        self.api.set_with(self, state, query_var, value)
    }

    fn generate_cache_key(
        &self,
        state: &mut QueryState,
        args: &PhpValue,
        sql: &[u8],
    ) -> Result<Vec<u8>, QueryError> {
        self.runner.generate_cache_key_with(self, state, args, sql)
    }

    fn new_meta_query(&self, state: &mut QueryState, vars: &PhpValue) -> Result<(), QueryError> {
        self.held().new_meta_query(state, vars)
    }

    fn meta_sql(&self, state: &mut QueryState, table: &[u8]) -> Result<PhpValue, QueryError> {
        self.held().meta_sql(state, table)
    }

    fn meta_queries(&self, state: &mut QueryState) -> Result<PhpValue, QueryError> {
        self.held().meta_queries(state)
    }

    fn new_date_query(&self, args: &PhpValue) -> Result<PhpValue, QueryError> {
        self.held().new_date_query(args)
    }

    fn date_sql(&self, date_query: &PhpValue) -> Result<Vec<u8>, QueryError> {
        self.held().date_sql(date_query)
    }

    fn tax_sql(&self, state: &mut QueryState) -> Result<PhpValue, QueryError> {
        self.held().tax_sql(state)
    }

    fn next_post(&self, state: &mut QueryState) -> Result<PhpValue, QueryError> {
        self.surface.next_post_with(self, state)
    }

    fn next_comment(&self, state: &mut QueryState) -> Result<PhpValue, QueryError> {
        self.surface.next_comment_with(self, state)
    }

    fn rewind_posts(&self, state: &mut QueryState) -> Result<(), QueryError> {
        self.surface.rewind_posts_with(self, state)
    }

    fn rewind_comments(&self, state: &mut QueryState) -> Result<(), QueryError> {
        self.surface.rewind_comments_with(self, state)
    }

    fn setup_postdata(&self, state: &mut QueryState, post: &PhpValue) -> Result<bool, QueryError> {
        self.surface.setup_postdata_with(self, state, post)
    }

    fn generate_postdata(
        &self,
        state: &mut QueryState,
        post: &PhpValue,
    ) -> Result<PhpValue, QueryError> {
        Ok(self
            .surface
            .generate_postdata_with(self, state, post)?
            .map_or(PhpValue::Bool(false), |elements| elements.compact()))
    }

    fn query(&self, state: &mut QueryState, query: &PhpValue) -> Result<PhpValue, QueryError> {
        self.runner.query_with(self, state, query)
    }

    fn conditional(
        &self,
        state: &mut QueryState,
        name: &str,
        args: &[PhpValue],
    ) -> Result<PhpValue, QueryError> {
        self.surface.conditional_with(self, state, name, args)
    }

    fn is_home(&self, state: &mut QueryState) -> Result<bool, QueryError> {
        self.native.is_home(state)
    }

    fn is_page(&self, state: &mut QueryState, page: Option<&PhpValue>) -> Result<bool, QueryError> {
        let blank = PhpValue::Str(Vec::new());
        self.surface
            .is_page_with(self, state, page.unwrap_or(&blank))
    }

    fn is_single(
        &self,
        state: &mut QueryState,
        post: Option<&PhpValue>,
    ) -> Result<bool, QueryError> {
        let blank = PhpValue::Str(Vec::new());
        self.surface
            .is_single_with(self, state, post.unwrap_or(&blank))
    }

    fn is_feed(
        &self,
        state: &mut QueryState,
        feeds: Option<&PhpValue>,
    ) -> Result<bool, QueryError> {
        let blank = PhpValue::Str(Vec::new());
        self.surface
            .is_feed_with(self, state, feeds.unwrap_or(&blank))
    }

    fn is_random(&self, state: &mut QueryState) -> Result<bool, QueryError> {
        self.native.is_random(state)
    }

    fn is_tax(&self, state: &mut QueryState, args: &[PhpValue]) -> Result<bool, QueryError> {
        let blank = PhpValue::Str(Vec::new());
        self.surface.is_tax_with(
            self,
            state,
            args.first().unwrap_or(&blank),
            args.get(1).unwrap_or(&blank),
        )
    }

    fn is_search(&self, state: &mut QueryState) -> Result<bool, QueryError> {
        self.native.is_search(state)
    }

    fn is_404(&self, state: &mut QueryState) -> Result<bool, QueryError> {
        self.native.is_404(state)
    }

    fn is_embed(&self, state: &mut QueryState) -> Result<bool, QueryError> {
        self.native.is_embed(state)
    }

    fn get_queried_object_id(&self, state: &mut QueryState) -> Result<PhpValue, QueryError> {
        self.api.get_queried_object_id_with(self, state)
    }

    fn global_queried_object_id(&self, query: &PhpValue) -> Result<PhpValue, QueryError> {
        other_queried_object_id(query)
    }

    fn is_this(&self, value: &PhpValue) -> bool {
        is_object_of(self.sync.object(), value)
    }
}
