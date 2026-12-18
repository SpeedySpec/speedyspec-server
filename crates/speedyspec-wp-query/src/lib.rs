//! WordPress's query classes in Rust, over the query contracts ([`speedyspec_wp_query_contracts`]).
//!
//! [`MetaQueryApi`] is `WP_Meta_Query` (class-wp-meta-query.php, WordPress 7.2-RC2) as the
//! [`MetaQueries`](speedyspec_wp_query_contracts::MetaQueries) operations over a plain
//! [`MetaQueryState`](speedyspec_wp_query_contracts::MetaQueryState); [`WpdbMetaTables`] is `_get_meta_table()`
//! (meta.php) over wpdb, the Rust default of the [`MetaTables`](speedyspec_wp_query_contracts::MetaTables) port.
//! [`QueryParserApi`] is `WP_Query`'s parse side (class-wp-query.php) as the
//! [`QueryParser`](speedyspec_wp_query_contracts::QueryParser) operations over a plain
//! [`QueryState`](speedyspec_wp_query_contracts::QueryState), reaching everything around it through [`ParserPorts`];
//! the `No*` and `Plain*` adapters are those ports' neutral answers (Null Object).
//! [`QueryRunnerApi`] is its run side (`query()`, `get_posts()`, `set_found_posts()`, `generate_cache_key()` and the
//! deprecated lazy-load methods) as the [`QueryRunner`](speedyspec_wp_query_contracts::QueryRunner) operations over
//! the same state, reaching everything around it through [`RunnerPorts`]; [`NativeQuery::with_runner`] is the `$this`
//! that runs both sides in Rust. Its query cache is a Gateway over the object-cache contract, and its post types,
//! statuses, clock, nested query and `__()` come from posts-contracts and i18n-contracts.
//! [`QueryLoopApi`] is its loop, comment loop, postdata and the `is_*()` methods that take arguments or read options
//! (L3774-L3983, L4204-L4864, L4901-L5160) as the [`QueryLoop`](speedyspec_wp_query_contracts::QueryLoop) and
//! [`QueryConditionals`](speedyspec_wp_query_contracts::QueryConditionals) operations over the same state, reaching
//! the PHP globals, links, rewrite rules, response headers and random numbers through [`SurfacePorts`]; its
//! [`native`](QueryLoopApi::native) `$this` ([`NativeQuery::with_loop`]) runs every step in Rust. The 18
//! conditionals that only read a flag (`is_archive()`, `is_date()`, `is_day()`, `is_comment_feed()`, `is_home()`,
//! `is_month()`, `is_paged()`, `is_preview()`, `is_robots()`, `is_favicon()`, `is_sitemap()`, `is_random()`,
//! `is_search()`, `is_time()`, `is_trackback()`, `is_year()`, `is_404()`, `is_embed()`) keep WordPress's one-line
//! bodies in the declared class (decision 2): a native would map the object to read one property, and themes call
//! them many times a page. `$this`'s `conditional()` answers them in Rust for query.php's functions.
//! [`RedirectApi`] is query.php's old-slug redirect (`wp_old_slug_redirect()`, `_find_post_by_old_slug()` and
//! `_find_post_by_old_date()`, L1104-L1270) over `$wp_query` as a [`QueryThis`] with its state ([`GlobalQuery`]): the
//! lookups' statements through wpdb, their answers through the salted query cache, and the link and `wp_redirect()`
//! through the [`Links`](speedyspec_wp_query_contracts::Links) port. A native cannot `exit`, so
//! [`RedirectApi::old_slug_redirect`] answers whether it called `wp_redirect()` and the PHP shim exits (decision 3).
//! [`RandomContentApi`] is query.php's 13 random-content functions (L1274-L1930): the check and the post types,
//! `pre_get_posts`, the sample, the four clause filters, `posts_pre_query`'s pool in the `random-content` cache group,
//! the redirect and the rewrite flush, each `$query->…()` through the query's [`QueryThis`], `wp_rand()` and
//! `shuffle()` through the [`Random`](speedyspec_wp_query_contracts::Random) port. `php_builtins::Mt19937` is PHP 8.5's
//! MT19937 with its `shuffle()` and `mt_rand()`, for a Rust world that must draw as PHP's seeded state draws.
//! [`PostFamilyApi`] is post.php's four `WP_Query` callers (`get_posts()`, `get_children()`, `get_pages()` and
//! `wp_get_recent_posts()`): their arguments shaped as RC2 shapes them, and each query run through posts-contracts'
//! `PostQuery`, which the worker binds to the native `WP_Query` (decision 1).
//! [`DateQueryApi`] is `WP_Date_Query` (class-wp-date-query.php) as the
//! [`DateQueries`](speedyspec_wp_query_contracts::DateQueries) operations over a plain
//! [`DateQueryState`](speedyspec_wp_query_contracts::DateQueryState), and [`wp_timezone_string`] is
//! functions.php's, over the options contract.
//!
//! The SQL is WordPress's, byte for byte: the same joins, aliases, indentation and `wpdb::prepare()`
//! calls, replayed against the recordings in `compat/meta-query`, `compat/date-query` and `compat/query-parse` (the
//! search `WHERE` and `ORDER BY` clauses and the orderby values included). It is bytes throughout, as
//! PHP's strings are, so a value that is not UTF-8 (a latin1 site's `é`) reaches the SQL unchanged. Each property,
//! step answer and value is converted to a string where WordPress converts it, not before: a `Stringable` object is
//! its `__toString()` there (through the [`ObjectStrings`](speedyspec_wp_query_contracts::ObjectStrings) port), and
//! any other object the error PHP raises at that call site.
//!
//! The meta query follows WordPress 7.2-RC2 (7.1.5's `sanitize_relation()`): a relation is `OR` only for a string
//! that upper-cases to `OR`, at every level, in a first-order clause and in the walk.
//!
//! One difference Rust cannot avoid: WordPress keeps a reference to each compiled clause in `$this->clauses`
//! (`=& $clause`), so a caller who changes a clause after calling `get_sql_for_clause()` directly changes
//! `get_clauses()` too. Here `state.clauses` holds a copy; the PHP binding keeps WordPress's reference semantics.
//!
//! A live PHP object (the PHP binding's marker) is walked by PHP alone: `foreach` over one, `reset()` of one and the
//! `(array)` cast of one ask the [`ObjectValues`](speedyspec_wp_query_contracts::ObjectValues) port
//! (`public_properties()`, `first_property()` and `array_cast()`). [`PlainObjects`] answers their neutral `foreach`
//! of nothing, `reset()` of `false` and cast to `array()`; the PHP binding's adapter answers them from the object
//! itself.
//!
//! ## Patterns
//!
//! - **Query Object**: a meta query is data ([`MetaQueryState`](speedyspec_wp_query_contracts::MetaQueryState))
//!   that [`MetaQueryApi`] turns into SQL fragments, and a date query
//!   ([`DateQueryState`](speedyspec_wp_query_contracts::DateQueryState)) one that [`DateQueryApi`] turns into a
//!   `WHERE` fragment; nothing here runs a query.
//! - **Composite**: the clause tree is the sanitized `queries` array itself (a `PhpValue`), first-order clauses as
//!   leaves and nested queries with their `relation` as branches, walked recursively by `get_sql()`. (The date
//!   query is a plain recursive walk over its sanitized array.)
//! - **Interpreter**: each first-order clause is compiled by its compare family, one function per family for the
//!   `meta_key` condition (`compare_key`) and one for the `meta_value` condition (`compare`).
//! - **Template Method**: each `*_with` method is a WordPress method's body, and calls every method WordPress calls
//!   as `$this->method()` through a [`MetaQueryThis`], [`DateQueryThis`] or [`QueryThis`]. [`NativeMeta`],
//!   [`NativeDate`] and [`NativeQuery`] answer each with the body itself, so a query runs whole in Rust; the PHP
//!   binding answers each with the PHP object's method, so a subclass's override runs where WordPress runs it.
//! - **Composed Method**: [`QueryParserApi::parse_query_with`] is `parse_query()` as a sequence of named steps in
//!   WordPress's order (the arguments, the casts, the singular or archive flags with `parse_tax_query()` in the
//!   middle, the request flags, the home and front page, `post_type` and `post_status`, the 404, the hash and the
//!   action), each a function over `$this` and the state.
//! - **Null Object**: [`NoTaxonomies`], [`NoTerms`], [`NobodyLoggedIn`], [`NoPostObjects`], [`NoRequest`],
//!   [`PlainFormatting`], [`NoTranslations`] and [`PlainObjects`] answer each parser port as its contract documents
//!   for code that is not there; [`NoComments`], [`NoMenuItems`], [`NoMimeTypes`], [`PlainSqlText`],
//!   [`SystemMicrotime`], [`NoHookRegistry`], [`NoPostTypes`], [`NoPostStatuses`], [`NoStickies`], [`UtcClock`] and
//!   [`PlainStrings`] each run-side port. `PlainFormatting`'s `sanitize_title_for_query()` fails closed
//!   ([`sanitize_title_for_query_neutral`]).
//! - **Parameter Object**: [`ParserPorts`], [`RunnerPorts`] and [`SurfacePorts`].
//! - **Gateway**: the query cache over the object-cache contract.
//! - **Iterator**: [`QueryLoopApi`]'s loop and comment loop over the posts and comments the query holds, the cursor
//!   (`current_post`, `current_comment`) being the object's own properties.
//! - **Proxy**: `generate_postdata()` reaches the global `get_queried_object_id()` through a crate-private
//!   `GlobalQuery` over `$GLOBALS['wp_query']`: `$this` where the global holds it, else a dispatch on that object
//!   ([`QueryThis::global_queried_object_id`]).
//! - **Composed Method** (phase 4): [`RedirectApi`]'s functions in RC2's order (the guess of the post type, the
//!   hierarchical check, the old-slug then old-date lookup, the two filters, the link, the redirect).
//! - **Gateway** (phase 4): the old-slug and old-date answers in `post-queries`, salted with the `posts`
//!   `last_changed`, and the random-content pool, its lock and `max_post_id` in `random-content` with RC2's expiries,
//!   over the same query cache.
//! - **Composed Method** (phase 4): [`RandomContentApi::posts_pre_query`] as the lookup, the cached pool (fresh,
//!   stale or empty), the three sampled attempts and the new pool under its lock, in RC2's order.
//! - **Composed Method** (phase 4): [`PostFamilyApi`]'s functions as the defaults under the arguments
//!   (`wp_parse_args()`), then each of RC2's rules in order, then the query; `get_pages()` as the checks, the
//!   arguments (`include`, `authors`, `parent`, the sort columns), the filter, the query and the page tree.
//! - **Ports and Adapters** (phase 4): the family reaches `new WP_Query()` only through posts-contracts' `PostQuery`
//!   port, so the worker (the Composition Root) decides which `WP_Query` runs.
//! - **Null Object** (phase 4): [`MemoryGlobals`], [`NoLinks`], [`NoRewriteRules`], [`NoResponses`] and
//!   [`SeededRandom`] answer each [`SurfacePorts`] port as its contract documents.
//!
//! The crate depends on contracts only: the hooks contract for the filters WordPress fires, the wpdb contract for
//! `prepare()` and the table names, the options contract for the date query's `start_of_week` and time zone, and
//! the query contracts it implements and whose `MetaTables`, `DateParser`, `Escaper` and `Notices` ports it calls
//! out through (Ports and Adapters: the clock and PHP's date parser stay behind `DateParser`, `esc_html()` behind
//! `Escaper`).

mod conditionals;
mod cursor;
mod date;
mod family;
pub mod fields;
mod hooks;
mod meta;
mod mime;
mod parse;
mod php;
mod random;
mod redirect;
mod run;
mod walk;

pub use cursor::QueryLoopApi;
pub use date::{DateQueryApi, DateQueryThis, NativeDate, wp_timezone_string};
pub use family::PostFamilyApi;
pub use meta::{Exposure, MetaQueryApi, MetaQueryThis, NativeMeta, WpdbMetaTables};
pub use mime::{match_mime_types, post_mime_type_where};
pub use parse::neutral::{
    NoPostObjects, NoRequest, NoTaxonomies, NoTerms, NoTranslations, NobodyLoggedIn,
    PlainFormatting, PlainObjects, sanitize_title_for_query_neutral,
};
pub use parse::{
    NativeQuery, ParserPorts, QueryExposure, QueryParserApi, QueryThis, VarsRef, query_vars_hash,
};
pub use random::RandomContentApi;
pub use redirect::{GlobalQuery, RedirectApi, conditional_notice};
pub use run::neutral::{
    MemoryGlobals, NoComments, NoHookRegistry, NoLinks, NoMenuItems, NoMimeTypes, NoPostStatuses,
    NoPostTypes, NoResponses, NoRewriteRules, NoStickies, PlainSqlText, PlainStrings, SeededRandom,
    SystemMicrotime, UtcClock,
};
pub use run::{QueryRunnerApi, RunnerPorts, SurfacePorts};
pub use walk::NoObjectStrings;

/// The crate's ports of PHP's built-ins and the query cache, for its own tests against PHP's recorded answers. Not
/// an API: hidden from the docs, outside any compatibility promise, and no other crate may depend on it.
#[doc(hidden)]
pub mod php_builtins {
    pub use crate::php::call_builtin as call;
    pub use crate::php::mt::Mt19937;
    pub use crate::run::{Build, QueryCache};

    use speedyspec_php_serialize::PhpValue;
    use speedyspec_wp_query_contracts::QueryError;

    /// The entries of an array of arguments, anything else none.
    fn entries(args: &PhpValue) -> Vec<(speedyspec_php_serialize::PhpKey, PhpValue)> {
        match args {
            PhpValue::Array(items) => items.clone(),
            _ => Vec::new(),
        }
    }

    /// The query cache over `runner`'s object cache, hooks and clock.
    pub fn query_cache(runner: &crate::QueryRunnerApi) -> QueryCache<'_> {
        runner.query_cache()
    }

    /// `$this->tax_query->get_sql( $wpdb->posts, 'ID' )` (L2318) of `tax_query` as the query holds it, through
    /// `runner`'s taxonomy port.
    pub fn tax_sql(
        runner: &crate::QueryRunnerApi,
        tax_query: &PhpValue,
    ) -> Result<PhpValue, QueryError> {
        runner.tax_sql_over(tax_query)
    }

    /// `get_post_types( $args )` over `runner`'s registry, as `get_posts()` and `generate_cache_key()` call it.
    pub fn get_post_types(
        runner: &crate::QueryRunnerApi,
        args: &PhpValue,
    ) -> Result<PhpValue, QueryError> {
        runner.get_post_types(&entries(args)).map(PhpValue::Array)
    }

    /// `get_posts()` from its start to just before `posts_where` (L1928-L2780) over `runner`, with `this` as `$this`:
    /// the locals the rest of the body goes on with.
    pub fn get_posts_to_where(
        runner: &crate::QueryRunnerApi,
        this: &dyn crate::QueryThis,
        state: &mut speedyspec_wp_query_contracts::QueryState,
    ) -> Result<Build, QueryError> {
        runner.get_posts_to_where(this, state)
    }

    /// `get_posts()` from its start through the `posts_request` filter (L1928-L3236) over `runner`, with `this` as
    /// `$this`: the locals the rest of the body goes on with, the clauses among them; `state.request` is the
    /// filtered request.
    pub fn get_posts_to_request(
        runner: &crate::QueryRunnerApi,
        this: &dyn crate::QueryThis,
        state: &mut speedyspec_wp_query_contracts::QueryState,
    ) -> Result<Build, QueryError> {
        runner.get_posts_to_request(this, state)
    }

    /// `get_post_stati( $args )` over `runner`'s registry, as `get_posts()` calls it.
    pub fn get_post_stati(
        runner: &crate::QueryRunnerApi,
        args: &PhpValue,
    ) -> Result<PhpValue, QueryError> {
        runner.get_post_stati(&entries(args)).map(PhpValue::Array)
    }
}
