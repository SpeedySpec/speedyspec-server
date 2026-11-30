//! `WP_Query`'s run side (class-wp-query.php, WordPress 7.2-RC2) as the
//! [`QueryRunner`](speedyspec_wp_query_contracts::QueryRunner) operations over a plain
//! [`QueryState`](speedyspec_wp_query_contracts::QueryState): `query()`, `get_posts()`, `set_found_posts()`,
//! `generate_cache_key()` and the deprecated lazy-load methods.
//!
//! [`QueryRunnerApi`]'s `*_with` methods are WordPress's method bodies, each calling every method WordPress calls as
//! `$this->method()` through a [`QueryThis`] (Template Method), as the parser's do; [`NativeQuery::with_runner`] is
//! the `$this` that runs both sides in Rust.
//!
//! The run side reaches everything outside it through [`RunnerPorts`] (Parameter Object; Ports and Adapters): the
//! parser's ports, the object cache (the query cache, [`cache`], a Gateway over it), posts-contracts' post types,
//! statuses, clock and nested query, i18n-contracts' `__()`, and the query contracts' run-side ports. [`neutral`]
//! holds the Rust Null Objects for each port that has no adapter here.
//!
//! `key` is `generate_cache_key()`, `this` the meta, date and tax query steps on the objects the query holds, and
//! `ports` the reused contracts' errors and `get_post_types()`/`get_post_stati()`. From the `WHERE` on, `clauses`
//! builds [`Clauses`](speedyspec_wp_query_contracts::Clauses) (the filters, paging and `posts_clauses`),
//! `feed` the comment feeds, and `request` `$old_request` and `posts_request`. From `posts_pre_query` on, `execute`
//! runs the query (the cacheability, the salt, the cache read, the split or single request), `fields` holds the
//! `fields` branches (the cache hits, `ids` and `id=>parent`; `if`/`else` in RC2's order, not Strategies), `found`
//! is `set_found_posts()`, `checks` the singular status checks and `the_preview`, `stickies` the sticky posts, and
//! `finish` the rest to the answer. The whole is one Composed Method over [`Build`], `get_posts()`'s locals.

mod author;
mod build;
pub(crate) mod cache;
mod checks;
pub(crate) mod clauses;
mod execute;
mod feed;
mod fields;
mod finish;
mod found;
mod key;
mod matching;
pub(crate) mod neutral;
mod order;
mod ports;
mod request;
mod singular;
mod status;
mod stickies;
mod this;
mod vars;

use std::rc::Rc;

use speedyspec_php_serialize::PhpValue;
use speedyspec_wp_hooks_contracts::HookValue;
use speedyspec_wp_i18n_contracts::LocaleStrings;
use speedyspec_wp_object_cache_contracts::ObjectCache;
use speedyspec_wp_posts_contracts::{Clock, PostQuery, PostStatuses, PostTypes};
use speedyspec_wp_query_contracts::{
    Comments, HookRegistry, MenuItems, Notices, PostMimeTypes, QueryClock, QueryError, QueryRunner,
    QueryState, SqlText,
};

pub use build::Build;
pub use cache::QueryCache;
pub use ports::SurfacePorts;
pub(crate) use ports::post_error;

use crate::date::DateQueryApi;
use crate::meta::MetaQueryApi;
use crate::parse::{NativeQuery, ParserPorts, QueryParserApi, QueryThis, across};

/// Everything `get_posts()` reaches (Parameter Object): the parser's ports, and the run side's.
pub struct RunnerPorts {
    /// The parser's ports: the hooks, wpdb, the options, the taxonomy, term and user functions, the post objects,
    /// the request, the formatting helpers, `_x()`, and the object and string ports.
    pub parser: ParserPorts,
    /// `wp_cache_*()`: the query cache, the `last_changed` salts and the `id=>parent` entries.
    pub cache: Rc<dyn ObjectCache>,
    /// The comment feed's comments.
    pub comments: Rc<dyn Comments>,
    /// `get_post_types()` and `get_post_type_object()`'s registry (posts-contracts).
    pub post_types: Rc<dyn PostTypes>,
    /// `get_post_stati()`'s registry (posts-contracts).
    pub post_statuses: Rc<dyn PostStatuses>,
    /// `current_time( 'mysql' )` (posts-contracts).
    pub clock: Rc<dyn Clock>,
    /// The sticky posts' nested `get_posts()` (posts-contracts).
    pub stickies: Rc<dyn PostQuery>,
    /// `__()` (i18n-contracts).
    pub l10n: Rc<dyn LocaleStrings>,
    /// `wp_post_mime_type_where()`.
    pub mime_types: Rc<dyn PostMimeTypes>,
    /// `$wpdb->placeholder_escape()`, `remove_placeholder_escape()` and `esc_sql()`.
    pub sql: Rc<dyn SqlText>,
    /// `microtime()`, the `last_changed` value.
    pub microtime: Rc<dyn QueryClock>,
    /// `update_menu_item_cache()`.
    pub menus: Rc<dyn MenuItems>,
    /// `remove_all_filters()`.
    pub registry_hooks: Rc<dyn HookRegistry>,
    /// `_deprecated_argument()`, `_deprecated_function()` and `_doing_it_wrong()`.
    pub notices: Rc<dyn Notices>,
    /// `WP_Meta_Query`'s operations, for `$this->meta_query`.
    pub meta: Rc<MetaQueryApi>,
    /// A new `WP_Date_Query`'s operations, for each `new WP_Date_Query()`.
    pub date: Rc<dyn Fn() -> DateQueryApi>,
}

/// `WP_Query`'s run side, over the parser and [`RunnerPorts`].
pub struct QueryRunnerApi {
    parser: Rc<QueryParserApi>,
    ports: RunnerPorts,
}

impl QueryRunnerApi {
    /// The run side over `parser` (for the parse steps `get_posts()` calls) and `ports`.
    pub fn new(parser: Rc<QueryParserApi>, ports: RunnerPorts) -> Self {
        QueryRunnerApi { parser, ports }
    }

    /// The parser it runs the parse steps with.
    pub fn parser(&self) -> &QueryParserApi {
        &self.parser
    }

    /// The ports it calls out through.
    pub fn ports(&self) -> &RunnerPorts {
        &self.ports
    }

    /// The `$this` that runs every step here and in the parser, in Rust, with `owner` as `$this` for the hooks.
    pub fn native(&self, owner: HookValue) -> NativeQuery<'_> {
        self.parser.native(owner).with_runner(self)
    }

    /// The query cache over the object cache, the hooks and the clock.
    pub(crate) fn query_cache(&self) -> QueryCache<'_> {
        QueryCache::new(
            &*self.ports.cache,
            &*self.ports.parser.hooks,
            &*self.ports.microtime,
        )
    }

    /// `query( $query )` (L4003): `$this->init()`, `$this->query = wp_parse_args( $query )` (the formatting port's
    /// `wp_parse_args()`; an array it hands on as it is, or an object, kept by `this` with its references where it
    /// can), `$this->query_vars = $this->query` (a copy sharing those references), then `$this->get_posts()`'s answer.
    pub fn query_with(
        &self,
        this: &dyn QueryThis,
        state: &mut QueryState,
        query: &PhpValue,
    ) -> Result<PhpValue, QueryError> {
        this.init(state)?;
        let parsed = across(this, state, || {
            self.ports.parser.formatting.parse_args(query)
        })?;
        let as_it_is = match query {
            PhpValue::Array(_) => parsed == *query,
            PhpValue::Object { .. } | PhpValue::Custom { .. } | PhpValue::Enum { .. } => true,
            _ => false,
        };
        if !(as_it_is && this.kept_argument(state)?) {
            state.query = Some(parsed);
            this.replaced("query");
            this.copied(state, "query_vars", "query")?;
            state.query_vars = state.query.clone();
        }
        this.get_posts(state)
    }

    /// `get_posts()` (L1928-L3700): its steps through the `posts_request` filter, then the run from `posts_pre_query`
    /// to the answer.
    pub fn get_posts_with(
        &self,
        this: &dyn QueryThis,
        state: &mut QueryState,
    ) -> Result<PhpValue, QueryError> {
        let mut build = self.get_posts_to_request(this, state)?;
        self.execute(this, state, &mut build)
    }

    /// `get_posts()` from its start through the `posts_request` filter (L1928-L3236): [`get_posts_to_where`]'s
    /// steps, then the `posts_where` and `posts_join` filters, paging, the comment feed of a query that is not
    /// singular, the post-paging filters and `posts_clauses`, `posts_selection`, the caching plugins' filters and
    /// `posts_clauses_request`, and the request. Its answer is the locals the rest of the body goes on with;
    /// `state.request` holds the filtered request.
    ///
    /// [`get_posts_to_where`]: Self::get_posts_to_where
    pub(crate) fn get_posts_to_request(
        &self,
        this: &dyn QueryThis,
        state: &mut QueryState,
    ) -> Result<Build, QueryError> {
        let mut build = self.get_posts_to_where(this, state)?;
        self.where_and_join(this, state, &mut build)?;
        self.paging(state, &mut build)?;
        self.comment_feed(this, state, &mut build)?;
        self.paged_clauses(this, state, &mut build)?;
        self.selection(this, state, &build)?;
        self.request_clauses(this, state, &mut build)?;
        self.request(this, state, &mut build)?;
        Ok(build)
    }

    /// `get_posts()` from its start to just before the `posts_where` filter (L1928-L2780), as a Composed Method in
    /// RC2's order: `$this->parse_query()`, `pre_get_posts`, the refill, the attachment filename filter, the meta
    /// query and the hash; `caller_get_posts`; the defaults and paging vars; `fields`; the date and title
    /// conditions; the singular vars; the search; the taxonomies; `GROUP BY`; the authors; `comment_count`; the MIME
    /// type and meta conditions; the order; the post type and capabilities; the statuses. Its answer is the locals
    /// the rest of the body goes on with.
    pub(crate) fn get_posts_to_where(
        &self,
        this: &dyn QueryThis,
        state: &mut QueryState,
    ) -> Result<Build, QueryError> {
        let mut build = Build::default();
        self.start(this, state)?;
        self.caller_get_posts(this, state)?;
        self.defaults(this, state, &mut build)?;
        self.fields(state, &mut build)?;
        self.dates_and_title(this, state, &mut build)?;
        self.singular(this, state, &mut build)?;
        self.search(this, state, &mut build)?;
        self.taxonomies(this, state, &mut build)?;
        self.queried_term_vars(this, state)?;
        self.groupby(this, state, &mut build)?;
        self.authors(this, state, &mut build)?;
        self.comment_count(state, &mut build)?;
        self.mime_and_meta(this, state, &mut build)?;
        self.order(this, state, &mut build)?;
        self.post_type_and_caps(this, state, &mut build)?;
        self.statuses(this, state, &mut build)?;
        Ok(build)
    }

    /// `set_found_posts( $query_vars, $limits )` (L3713), private, so it always runs WP_Query's own body.
    pub fn set_found_posts_with(
        &self,
        this: &dyn QueryThis,
        state: &mut QueryState,
        query_vars: &PhpValue,
        limits: &PhpValue,
    ) -> Result<(), QueryError> {
        self.set_found_posts_body(this, state, query_vars, limits)
    }

    /// `generate_cache_key( $args, $sql )` (L5055): writes `state.query_cache_key` and answers it. It calls nothing
    /// a subclass can override.
    pub fn generate_cache_key_with(
        &self,
        this: &dyn QueryThis,
        state: &mut QueryState,
        args: &PhpValue,
        sql: &[u8],
    ) -> Result<Vec<u8>, QueryError> {
        self.generate_cache_key_body(this, state, args, sql)
    }

    /// `lazyload_term_meta( $check, $term_id )` (L5172): `_deprecated_function( __METHOD__, '4.5.0' )`, then `check`.
    pub fn lazyload_term_meta_with(
        &self,
        _this: &dyn QueryThis,
        check: PhpValue,
        _term_id: &PhpValue,
    ) -> Result<PhpValue, QueryError> {
        self.ports.notices.query_deprecated_function(
            "WP_Query::lazyload_term_meta",
            "4.5.0",
            b"",
        )?;
        Ok(check)
    }

    /// `lazyload_comment_meta( $check, $comment_id )` (L5187): `_deprecated_function( __METHOD__, '4.5.0' )`, then
    /// `check`.
    pub fn lazyload_comment_meta_with(
        &self,
        _this: &dyn QueryThis,
        check: PhpValue,
        _comment_id: &PhpValue,
    ) -> Result<PhpValue, QueryError> {
        self.ports.notices.query_deprecated_function(
            "WP_Query::lazyload_comment_meta",
            "4.5.0",
            b"",
        )?;
        Ok(check)
    }
}

impl QueryRunner for QueryRunnerApi {
    fn query(
        &self,
        state: &mut QueryState,
        owner: &HookValue,
        query: &PhpValue,
    ) -> Result<PhpValue, QueryError> {
        self.query_with(&self.native(owner.clone()), state, query)
    }

    fn get_posts(&self, state: &mut QueryState, owner: &HookValue) -> Result<PhpValue, QueryError> {
        self.get_posts_with(&self.native(owner.clone()), state)
    }

    fn set_found_posts(
        &self,
        state: &mut QueryState,
        owner: &HookValue,
        query_vars: &PhpValue,
        limits: &PhpValue,
    ) -> Result<(), QueryError> {
        self.set_found_posts_with(&self.native(owner.clone()), state, query_vars, limits)
    }

    fn generate_cache_key(
        &self,
        state: &mut QueryState,
        args: &PhpValue,
        sql: &[u8],
    ) -> Result<Vec<u8>, QueryError> {
        self.generate_cache_key_with(&self.native(HookValue::Null), state, args, sql)
    }

    fn lazyload_term_meta(
        &self,
        check: PhpValue,
        term_id: &PhpValue,
    ) -> Result<PhpValue, QueryError> {
        self.lazyload_term_meta_with(&self.native(HookValue::Null), check, term_id)
    }

    fn lazyload_comment_meta(
        &self,
        check: PhpValue,
        comment_id: &PhpValue,
    ) -> Result<PhpValue, QueryError> {
        self.lazyload_comment_meta_with(&self.native(HookValue::Null), check, comment_id)
    }
}
