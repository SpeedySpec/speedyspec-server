//! [`PhpQueryThis`]: `$this` of a `WP_Query` subclass's object (see the parent module's docs).

use super::*;

/// The `$this` of a `WP_Query` subclass's object (see the module's docs).
pub(crate) struct PhpQueryThis<'a> {
    runner: &'a QueryRunnerApi,
    sync: &'a QuerySync<'a>,
}

impl<'a> PhpQueryThis<'a> {
    pub(crate) fn new(runner: &'a QueryRunnerApi, sync: &'a QuerySync<'a>) -> Self {
        PhpQueryThis { runner, sync }
    }

    fn held(&self) -> Held<'_> {
        Held {
            runner: self.runner,
            sync: self.sync,
        }
    }

    /// `$this->$method( $this->query_vars )` (the property itself, by reference, as `get_posts()`'s alias passes
    /// it) or `$this->$method( $vars )` by reference, the state written first and read back after; its answer.
    fn by_reference(
        &self,
        state: &mut QueryState,
        method: &str,
        vars: VarsRef<'_>,
    ) -> Result<PhpValue, QueryError> {
        dispatched();
        let object = self.sync.object().clone();
        self.sync.push(state)?;
        let called = match vars {
            VarsRef::Property => ran(|| {
                helper(
                    "query_call_with_property",
                    &[object, Value::Str(method.into())],
                )
            }),
            VarsRef::Given(given) => {
                let first = arg(given)?;
                ran(|| {
                    helper(
                        "call_by_reference",
                        &[
                            object,
                            Value::Str(QUERY_CLASS.into()),
                            Value::Str(method.into()),
                            first,
                            list(Vec::new()),
                        ],
                    )
                })
                .map(|pair| {
                    let PhpValue::Array(mut pair) = pair else {
                        return PhpValue::Null;
                    };
                    if let Some((_, changed)) = pair.pop() {
                        *given = changed;
                    }
                    pair.pop().map_or(PhpValue::Null, |(_, answer)| answer)
                })
            }
        };
        let pulled = self.sync.pull(state);
        let answer = called?;
        pulled?;
        Ok(answer)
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
        dispatched();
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

    fn lend_state(&self, state: &mut QueryState) {
        self.sync.lend(state);
    }

    fn reclaim_state(&self, state: &mut QueryState) -> Result<(), QueryError> {
        self.sync.reclaim(state)
    }

    fn get_posts(&self, state: &mut QueryState) -> Result<PhpValue, QueryError> {
        self.sync.call(state, "get_posts", Vec::new())
    }

    fn parse_search(
        &self,
        state: &mut QueryState,
        vars: VarsRef<'_>,
    ) -> Result<Vec<u8>, QueryError> {
        bytes_or_text(&self.by_reference(state, "parse_search", vars)?)
    }

    fn parse_search_order(
        &self,
        state: &mut QueryState,
        vars: VarsRef<'_>,
    ) -> Result<Vec<u8>, QueryError> {
        bytes_or_text(&self.by_reference(state, "parse_search_order", vars)?)
    }

    fn parse_orderby(
        &self,
        state: &mut QueryState,
        orderby: &PhpValue,
    ) -> Result<Option<Vec<u8>>, QueryError> {
        let answer = self
            .sync
            .call(state, "parse_orderby", vec![arg(orderby)?])?;
        // `if ( ! $parsed ) continue;`: a falsy answer is WordPress's `false`.
        if is_empty(&answer) {
            return Ok(None);
        }
        bytes_or_text(&answer).map(Some)
    }

    fn parse_order(
        &self,
        state: &mut QueryState,
        order: &PhpValue,
    ) -> Result<PhpValue, QueryError> {
        self.sync.call(state, "parse_order", vec![arg(order)?])
    }

    fn set(
        &self,
        state: &mut QueryState,
        query_var: &PhpValue,
        value: PhpValue,
    ) -> Result<(), QueryError> {
        self.sync
            .call(state, "set", vec![arg(query_var)?, arg(&value)?])
            .map(|_| ())
    }

    fn generate_cache_key(
        &self,
        state: &mut QueryState,
        args: &PhpValue,
        sql: &[u8],
    ) -> Result<Vec<u8>, QueryError> {
        let key = self
            .sync
            .call(state, "generate_cache_key", vec![arg(args)?, string(sql)])?;
        bytes_or_text(&key)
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
        self.sync.call(state, "next_post", Vec::new())
    }

    fn next_comment(&self, state: &mut QueryState) -> Result<PhpValue, QueryError> {
        self.sync.call(state, "next_comment", Vec::new())
    }

    fn rewind_posts(&self, state: &mut QueryState) -> Result<(), QueryError> {
        self.sync
            .call(state, "rewind_posts", Vec::new())
            .map(|_| ())
    }

    fn rewind_comments(&self, state: &mut QueryState) -> Result<(), QueryError> {
        self.sync
            .call(state, "rewind_comments", Vec::new())
            .map(|_| ())
    }

    fn setup_postdata(&self, state: &mut QueryState, post: &PhpValue) -> Result<bool, QueryError> {
        let answer = self.sync.call(state, "setup_postdata", vec![arg(post)?])?;
        Ok(!is_empty(&answer))
    }

    fn generate_postdata(
        &self,
        state: &mut QueryState,
        post: &PhpValue,
    ) -> Result<PhpValue, QueryError> {
        self.sync.call(state, "generate_postdata", vec![arg(post)?])
    }

    /// `$this->query( $query )` with the caller's own argument where the native kept it, so the references inside
    /// it reach the override.
    fn query(&self, state: &mut QueryState, query: &PhpValue) -> Result<PhpValue, QueryError> {
        let given = match self.sync.passed() {
            Some(value) => value,
            None => arg(query)?,
        };
        self.sync.call(state, "query", vec![given])
    }

    fn conditional(
        &self,
        state: &mut QueryState,
        name: &str,
        args: &[PhpValue],
    ) -> Result<PhpValue, QueryError> {
        let args = args.iter().map(arg).collect::<Result<Vec<_>, _>>()?;
        self.sync.call(state, name, args)
    }

    fn is_home(&self, state: &mut QueryState) -> Result<bool, QueryError> {
        self.ask(state, "is_home", &[])
    }

    fn is_page(&self, state: &mut QueryState, page: Option<&PhpValue>) -> Result<bool, QueryError> {
        self.ask(state, "is_page", page.as_slice())
    }

    fn is_single(
        &self,
        state: &mut QueryState,
        post: Option<&PhpValue>,
    ) -> Result<bool, QueryError> {
        self.ask(state, "is_single", post.as_slice())
    }

    fn is_feed(
        &self,
        state: &mut QueryState,
        feeds: Option<&PhpValue>,
    ) -> Result<bool, QueryError> {
        self.ask(state, "is_feed", feeds.as_slice())
    }

    fn is_random(&self, state: &mut QueryState) -> Result<bool, QueryError> {
        self.ask(state, "is_random", &[])
    }

    fn is_tax(&self, state: &mut QueryState, args: &[PhpValue]) -> Result<bool, QueryError> {
        let given: Vec<&PhpValue> = args.iter().collect();
        self.ask(state, "is_tax", &given)
    }

    fn is_search(&self, state: &mut QueryState) -> Result<bool, QueryError> {
        self.ask(state, "is_search", &[])
    }

    fn is_404(&self, state: &mut QueryState) -> Result<bool, QueryError> {
        self.ask(state, "is_404", &[])
    }

    fn is_embed(&self, state: &mut QueryState) -> Result<bool, QueryError> {
        self.ask(state, "is_embed", &[])
    }

    fn get_queried_object_id(&self, state: &mut QueryState) -> Result<PhpValue, QueryError> {
        self.sync.call(state, "get_queried_object_id", Vec::new())
    }

    fn global_queried_object_id(&self, query: &PhpValue) -> Result<PhpValue, QueryError> {
        other_queried_object_id(query)
    }

    fn is_this(&self, value: &PhpValue) -> bool {
        is_object_of(self.sync.object(), value)
    }
}

impl PhpQueryThis<'_> {
    /// `$this->$method( ...$args )`, its answer read as a bool.
    fn ask(
        &self,
        state: &mut QueryState,
        method: &str,
        args: &[&PhpValue],
    ) -> Result<bool, QueryError> {
        let args = args.iter().map(|v| arg(v)).collect::<Result<Vec<_>, _>>()?;
        let answer = self.sync.call(state, method, args)?;
        Ok(!is_empty(&answer))
    }
}
