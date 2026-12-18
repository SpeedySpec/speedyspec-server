//! WordPress's `WP_Query`, query.php's functions, post.php's `get_posts()` family, `WP_Meta_Query` and
//! `WP_Date_Query` in PHP, native over the Rust query rules (`speedyspec-wp-query`), with SQL byte for byte
//! WordPress 7.2-RC2's. The meta and date query classes come first below; `WP_Query` and the functions follow.
//!
//! [`QueryArea`] declares both classes at the start of every request, from `query-classes.php`, with WordPress's
//! properties, visibility, defaults and `#[AllowDynamicProperties]`. Each method is one line calling a native
//! function under `SpeedySpec\WpQuery\Native\` with `$this` first. The native reads the object's properties (the
//! protected ones too) into the Rust state, runs WordPress's method body, and writes back what changed
//! (a Data Mapper), so a property a plugin assigns between construction and `get_sql()` is the one used,
//! and a property a plugin adds stays.
//!
//! Four method bodies are not that one line:
//!
//! - `WP_Meta_Query::get_sql_for_clause( &$clause, … )` is three lines: a native function cannot take a reference,
//!   so it hands the changed clause back with the key it was stored under, and the shim stores the clause by
//!   reference (`$this->clauses[ $stored ] =& $clause`), as WordPress does: changing `$clause` after the call
//!   changes `get_clauses()` too.
//! - `WP_Meta_Query::get_sql_for_query( &$query, $depth )` is two lines, for the same reason: the native hands the
//!   changed query back, and the shim assigns it to `$query`.
//! - `WP_Meta_Query::get_clauses()` and `has_or_relation()` are WordPress's own one-line bodies,
//!   `return $this->clauses;` and `return $this->has_or_relation;`: they only read a property, and a native would
//!   copy `clauses` and lose the references `get_sql_for_clause()` keeps in it.
//!
//! (The constructors and `parse_query_vars()` call their native without `return`, as WordPress's return nothing.)
//!
//! **Overrides.** When the object is exactly `WP_Meta_Query` or `WP_Date_Query`, the whole method runs in Rust. For
//! a subclass, every step WordPress takes as `$this->method()` (`get_sql_clauses`, `get_sql_for_query`,
//! `get_sql_for_clause`, `find_compatible_table_alias`, `sanitize_query`, `sanitize_relation`,
//! `is_first_order_clause`, `get_cast_for_type`, `__construct` for the meta query; for the date query
//! `get_sql_clauses`, `get_sql_for_query`, `get_sql_for_clause`, `build_value`, `build_mysql_datetime`,
//! `build_time_query`, `validate_column`, `validate_date_values`, `get_compare`, `sanitize_query`,
//! `sanitize_relation` and `is_first_order_clause`) calls the object's method, with the state written to the object
//! first and read back after, so the override runs where WordPress runs it. Each such step reads and writes the
//! object's whole state through PHP, so a subclass's query costs more than the class's own; the exact class runs
//! in Rust and touches the object only at the start, at the end, and around a filter that is given `$this`
//! (`meta_query_find_compatible_table_alias`, `get_date_sql`), which sees the properties as WordPress has set them.
//!
//! Every property is carried as PHP holds it (a `PhpValue`), so what an override answers and a plugin assigns keeps
//! its type. The differences Rust cannot avoid are documented breaks in `compat/meta-query/breaks.json` and
//! `compat/date-query/breaks.json`.
//!
//! The area depends on contracts only: the Hook API, `wpdb` and the options API come in as `Rc<dyn …>`. The query
//! rules' ports are PHP adapters bound in the container ([`PhpDateParser`], [`PhpNotices`], [`PhpEscaper`],
//! [`PhpMetaTables`], [`PhpObjectStrings`]); [`QueryArea::new`] binds the rules themselves at
//! [`speedyspec_wp_query_contracts::META_QUERIES`] and [`speedyspec_wp_query_contracts::DATE_QUERIES`] for Rust
//! callers, guarded ([`GuardedMeta`], [`GuardedDate`]): a PHP exception one of their calls meets is its
//! `QueryError::Thrown`, and nothing is left kept for what runs after. The PHP classes run on the
//! area's own `MetaQueryApi` and `DateQueryApi`, whose steps are what a subclass overrides.
//!
//! **`WP_Query`'s parse side** (`parse_query()` and everything it calls, `get()`, `set()`, `get_queried_object()`)
//! is exposed as natives under the same namespace with the `query_` prefix (`query_native`), each given a `WP_Query`
//! object first; the declared `WP_Query`'s methods call them (see **The declared `WP_Query`** below). The object's
//! properties are mapped to the
//! contract's `QueryState` in `WP_Query`'s scope, private and unset ones included; an array property is written back
//! entry by entry so the references inside it stay, unless the rules replaced it whole, as PHP's assignment drops
//! them (`query_state`). The statements that move references between arrays (`$this->query = $this->query_vars`,
//! the assignments from `parse_query()`'s and `set()`'s array arguments, an overridden `fill_query_vars()`'s answer)
//! are made on the object in PHP, from the caller's own value, which the native takes unconverted (`query_this`,
//! `query_native`). An array `get()`, `fill_query_vars()` or `get_search_stopwords()` answers goes back as PHP holds
//! it, so the references inside it are in the caller's copy too. An exact `WP_Query` runs every step in Rust and a
//! subclass's object has each `$this->` step called on it (`query_this`).
//! The parser's ports are PHP adapters bound in the container ([`PhpTaxQuery`], [`PhpTerms`], [`PhpUsers`],
//! [`PhpPostObjects`], [`PhpRequest`], [`PhpFormatting`], [`PhpTranslator`], [`PhpObjectValues`]), each giving its
//! contract's neutral answer where its PHP target is not declared; [`QueryArea::ports`] lets a PHP object bound at
//! [`TAX_QUERY`], [`TERMS`] or [`USERS`] replace the first three ([`TaxQueryTwin`], [`TermsTwin`], [`UsersTwin`]),
//! and one bound at [`COMMENTS`] the run side's [`PhpComments`] ([`CommentsTwin`]).
//! The parser itself is bound at [`speedyspec_wp_query_contracts::QUERY_PARSER`] for Rust callers, guarded
//! ([`GuardedParser`]).
//!
//! **`WP_Query`'s run side** (`get_posts()`, `query()`, `set_found_posts()`, `generate_cache_key()` and the two
//! deprecated lazy-load methods) is exposed the same way (`run_native`), over the Rust rules' `QueryRunnerApi`, which
//! [`QueryArea::new`] also binds at [`speedyspec_wp_query_contracts::QUERY_RUNNER`] for Rust callers, guarded
//! ([`GuardedRunner`]). Its ports are PHP adapters bound in the container ([`PhpComments`], [`PhpMenuItems`],
//! [`PhpPostMimeTypes`], [`PhpSqlText`], [`PhpMicrotime`], [`PhpHookRegistry`], [`PhpPostTypes`],
//! [`PhpPostStatuses`], [`PhpClock`], [`PhpLocaleStrings`], and the `wp_cache_*()` functions under
//! [`PhpValueCache`]), each replaceable by a Rust implementation bound at its key. The sticky posts' nested query is
//! the area's own [`NativePostQuery`] at [`STICKY_POSTS`] ([`PhpStickyPosts`], WordPress's own `get_posts()` and
//! `new WP_Query()` in PHP, stays for a worker that binds it there, as `Boundary::new(Rc::new(PhpStickyPosts))`). The `$this->meta_query`,
//! `$this->date_query` and `$this->tax_query` steps call the objects the query holds, in PHP, on both paths.
//!
//! **Decision 4's boundaries.** A callback that is not given `$this` but reads `$GLOBALS['wp_query']` sees the state
//! as WordPress has set it, and its writes are kept: where such a hook has a callback (`sanitize_key`,
//! `wp_checkdate`, every hook `get_option()` can reach, `wp_search_stopwords`, `wp_cache_set_last_changed`, wpdb's
//! `query`, …) the rules write the state to the object before it and read it back after. A check through
//! `has_filter()` skips a boundary only where it covers every hook the call can reach; otherwise the call always
//! crosses: each PHP adapter whose calls can run a callback (`get_post()` included, which reads through wpdb) is
//! decorated by [`Boundary`], and the held meta and date query objects' calls cross too, over the state the running
//! native lends. A natively bound port and an unhooked hook are no boundary. [`PhpObjectStrings`],
//! [`PhpObjectValues`] (a live object's own `__toString()`, `count()` or `__get()`) and [`PhpValueCache`] (an object
//! cache drop-in's own filters) are deliberately not decorated; see [`Boundary`].
//!
//! **`WP_Query`'s loop, postdata, conditionals, constructor and magic methods** (phase 4) are natives the same way
//! (`loop_native`): `query_next_post`, `query_the_post`, `query_have_posts`, `query_rewind_posts`, the comment
//! loop's four, `query_setup_postdata`, `query_generate_postdata`, `query_reset_postdata`, `query_construct`,
//! `query_magic_get`, `query_magic_isset`, `query_magic_call`, and one `query_<name>` for each of the 13
//! conditionals that take arguments or read options, over the rules' `QueryLoopApi`. Each maps only the properties
//! its body reads and writes, as the rules list them beside each body (`speedyspec_wp_query::fields`), a
//! field-masked Data Mapper (`field_mask`): the rest stay unset to the rules and are never written back, which a
//! debug build asserts. The phase-2 and phase-3 natives keep their whole read. Decision 2's 18 conditionals that
//! only read a flag (`is_archive()`, `is_date()`, `is_day()`, `is_comment_feed()`, `is_home()`, `is_month()`,
//! `is_paged()`, `is_preview()`, `is_robots()`, `is_favicon()`, `is_sitemap()`, `is_random()`, `is_search()`,
//! `is_time()`, `is_trackback()`, `is_year()`, `is_404()`, `is_embed()`) have no method native: the class keeps
//! WordPress's one-line body, since a native would map the object to read one property.
//! [`QueryArea::new`] binds the same rules at [`speedyspec_wp_query_contracts::QUERY_LOOP`] and
//! [`speedyspec_wp_query_contracts::QUERY_CONDITIONALS`] for Rust callers, guarded ([`GuardedLoop`],
//! [`GuardedConditionals`]).
//!
//! **query.php's 62 functions** are natives under their own names (`function_native`, a Proxy over
//! `$GLOBALS['wp_query']` and `$GLOBALS['wp_the_query']`): the unset-global notice through `__()` and
//! `_doing_it_wrong()`, an exact `WP_Query`'s body in Rust over the method's mask, a subclass's through its `$this`,
//! and anything else through PHP's own dispatch. **post.php's `get_posts()` family** (`get_posts()`,
//! `get_children()`, `get_pages()`, `wp_get_recent_posts()`) are natives over the rules' `PostFamilyApi`
//! (`family_native`), whose `WP_Query` runs through [`NativePostQuery`], posts-contracts' `PostQuery` over a native
//! query; a PHP exception met inside it is kept, so the outer native rethrows the same object.
//!
//! Phase 4's ports are PHP adapters bound in the container ([`PhpGlobals`] at [`GLOBALS`], [`PhpLinks`] at
//! [`LINKS`], [`PhpRewriteRules`] at [`REWRITE_RULES`], [`PhpResponses`] at [`RESPONSES`], [`PhpRandom`] at
//! [`RANDOM`]), each decorated by [`Boundary`] where a call can run a callback or a destructor (a global write, the
//! link filters, `get_random_base()`'s `_x()`, the flush, `nocache_headers`, a pluggable `wp_rand()`). The crossings
//! of one lend share one read of the object, after the last of them.
//!
//! **The declared `WP_Query`, query.php and the `get_posts()` family.** At the start of every request, after
//! `query-classes.php`, the area evaluates `wp-query-class.php` (`speedyspec://wp-query-class`), `query-functions.php`
//! (`speedyspec://wp-query-functions`) and `post-query-functions.php` (`speedyspec://wp-post-query-functions`), so
//! every worker runs the native `WP_Query`. The class has RC2's properties verbatim (names, visibility, types,
//! defaults, `#[AllowDynamicProperties]`) and its 70 method signatures (by-reference parameters, defaults,
//! `is_sitemap(): bool` and `is_random(): bool`); the functions have RC2's signatures and return types. Each body is
//! one line over its native, but for these (decisions 2 and 3):
//!
//! - the 18 conditionals that only read a flag keep WordPress's own line (`return (bool) $this->is_home;`,
//!   `return $this->is_sitemap;`): a native would map the object to read one property, and themes call them many
//!   times per page. Their query.php functions are native, since the unset-global check is not a property read;
//! - `parse_tax_query( &$query_vars )`, `parse_search( &$query_vars )` and `parse_search_order( &$query_vars )` are
//!   one statement each with the by-reference accessor closure `query_native`'s docs give, as a native cannot take a
//!   reference;
//! - `wp_old_slug_redirect()` and `wp_random_content_redirect()` are `if ( N\<name>() ) { exit; }`: a native cannot
//!   end the request, so it answers whether it called `wp_redirect()`.
//!
//! The typed parameters do RC2's own checks: `wp_is_random_content_query( WP_Query $query )` and its kin raise PHP's
//! `TypeError` (with its `called in … on line …` suffix) before the native runs, so the native's own check is reached
//! only through `wp_random_content_pre_get_posts( $query )`, which is untyped, or by a direct call of the native.
//!
//! Then the area does what wp-settings.php (L680-L690) and default-filters.php (L490, L499-L500) do for them
//! (decision 6): `$GLOBALS['wp_the_query'] = new WP_Query(); $GLOBALS['wp_query'] = $GLOBALS['wp_the_query'];`, and
//! `wp_old_slug_redirect` on `template_redirect` and `wp_random_content_flush_rewrite_rules_for_post` on
//! `wp_after_insert_post` (10, 4) and `after_delete_post` (10, 2), registered by name as default-filters.php
//! registers them, as posts-php's callbacks are (its PHP functions under WordPress's names), so default-filters.php's
//! own `add_action()` of the same callback and priority, where it runs, leaves one registration. The prepared release
//! ([`prepare_release`]) stubs `class-wp-query.php` and `query.php` and strips the four functions from `post.php`.
//!
//! `QueryArea::without_wp_query()` (`test-hooks` only) declares none of this, for the differential tests that run
//! stock WordPress's class beside the natives (decision 8).
//!
//! Patterns: Facade (the PHP classes), Adapter (the ports over PHP, [`PhpBoundQuery`] over a PHP twin of a port, the
//! subclass `$this`, [`NativePostQuery`] behind posts-contracts' `PostQuery`), Template Method (the method bodies and
//! their `$this->` steps), Data Mapper with a field mask (the object's properties and the Rust state), Proxy (the
//! query.php functions over the globals), Decorator ([`PhpValueHooks`], [`ParkingOptions`], the guarded rules, the
//! exact `WP_Query`'s `$this` over `NativeQuery`, [`Boundary`], [`PhpValueCache`]).

mod adapters;
mod boundary;
mod codec;
mod family_native;
mod field_mask;
mod function_native;
mod guarded;
mod hooks;
mod loop_adapters;
mod loop_native;
mod mime_native;
mod native;
mod query_adapters;
mod query_native;
mod query_state;
mod query_this;
mod query_twins;
mod release;
mod run_adapters;
mod run_native;
mod state;
mod this;

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use speedyspec_container::Container;
use speedyspec_container_php::ContainerArea;
use speedyspec_php::NativeArea;
use speedyspec_php::ext_php_rs::builders::FunctionBuilder;
use speedyspec_wp_db_contracts::Wpdb;
use speedyspec_wp_hooks_contracts::HookApi;
use speedyspec_wp_i18n_contracts::LocaleStrings;
use speedyspec_wp_object_cache_contracts::ObjectCache;
use speedyspec_wp_options_contracts::Options;
use speedyspec_wp_posts_contracts::{Clock, PostQuery, PostStatuses, PostTypes};
use speedyspec_wp_query::{
    DateQueryApi, MetaQueryApi, ParserPorts, PostFamilyApi, QueryLoopApi, QueryParserApi,
    QueryRunnerApi, RandomContentApi, RedirectApi, RunnerPorts, SurfacePorts,
};
use speedyspec_wp_query_contracts::{
    Comments, DATE_QUERIES, DateParser, DateQueries, Escaper, Formatting, Globals, HookRegistry,
    Links, META_QUERIES, MenuItems, MetaQueries, MetaTables, Notices, ObjectStrings, ObjectValues,
    PostMimeTypes, PostObjects, QUERY_CONDITIONALS, QUERY_LOOP, QUERY_PARSER, QUERY_RUNNER,
    QueryClock, QueryConditionals, QueryLoop, QueryParser, QueryRunner, Random, Request, Responses,
    RewriteRules, SqlText, TaxQuery, Terms, Translator, Users,
};

pub use adapters::{
    DATE_PARSER, ESCAPER, META_TABLES, NOTICES, OBJECT_STRINGS, PhpDateParser, PhpEscaper,
    PhpMetaTables, PhpNotices, PhpObjectStrings, Resolved,
};
pub use boundary::Boundary;
pub use codec::{Thrown, from_php, to_php};
pub use family_native::NativePostQuery;
use family_native::StickyPosts;
pub use guarded::{
    GuardedConditionals, GuardedDate, GuardedLoop, GuardedMeta, GuardedParser, GuardedRunner,
};
pub use hooks::{ParkingOptions, PhpValueHooks};
pub use loop_adapters::{
    GLOBALS, LINKS, PhpGlobals, PhpLinks, PhpRandom, PhpResponses, PhpRewriteRules, RANDOM,
    RESPONSES, REWRITE_RULES,
};
pub use native::NATIVE;
pub use query_adapters::{
    FORMATTING, OBJECT_VALUES, POST_OBJECTS, PhpFormatting, PhpObjectValues, PhpPostObjects,
    PhpRequest, PhpTaxQuery, PhpTerms, PhpTranslator, PhpUsers, REQUEST, TAX_QUERY, TERMS,
    TRANSLATOR, USERS,
};
pub use query_twins::{CommentsTwin, PhpBoundQuery, TaxQueryTwin, TermsTwin, UsersTwin};
pub use run_adapters::{
    CLOCK, COMMENTS, HOOK_REGISTRY, LOCALE_STRINGS, MENU_ITEMS, OBJECT_CACHE, POST_MIME_TYPES,
    POST_STATUSES, POST_TYPES, PhpClock, PhpComments, PhpHookRegistry, PhpLocaleStrings,
    PhpMenuItems, PhpMicrotime, PhpObjectCache, PhpPostMimeTypes, PhpPostStatuses, PhpPostTypes,
    PhpSqlText, PhpStickyPosts, PhpValueCache, QUERY_CLOCK, SQL_TEXT, STICKY_POSTS,
};

/// How many times this thread has read and written a `WP_Query` object's state, `(reads, writes)`: for the tests
/// that count them. Under the `test-hooks` feature only; not an API.
#[cfg(feature = "test-hooks")]
pub fn sync_counts() -> (u64, u64) {
    query_state::counts()
}

/// How many `$this->method()` calls this thread has dispatched to a `WP_Query` object in PHP: for the tests. Under
/// the `test-hooks` feature only; not an API.
#[cfg(feature = "test-hooks")]
pub fn dispatch_count() -> u64 {
    query_this::dispatches()
}

/// How many decision-4 boundaries this thread has crossed with a state lent: for the tests. Under the `test-hooks`
/// feature only; not an API.
#[cfg(feature = "test-hooks")]
pub fn crossing_count() -> u64 {
    boundary::crossings()
}
/// The `WP_Query` property names this thread has read and written since the last call, `(read, written)`, each in
/// order with repeats: for the tests that check a native maps only its mask. Under the `test-hooks` feature only;
/// not an API.
#[cfg(feature = "test-hooks")]
pub fn field_names() -> (Vec<String>, Vec<String>) {
    query_state::take_fields()
}

/// Turns this thread's logs of the names read, written and called ([`field_names`], [`php_calls`]) on or off: on by
/// default; a bench turns them off so they do not grow inside a timed run. Under the `test-hooks` feature only; not
/// an API.
#[cfg(feature = "test-hooks")]
pub fn log_names(on: bool) {
    query_state::log_names(on);
}

/// The calls this thread has made from Rust into PHP since the last call, by function or helper name, in order: for
/// the tests that list a native's crossings. Under the `test-hooks` feature only; not an API.
#[cfg(feature = "test-hooks")]
pub fn php_calls() -> Vec<String> {
    codec::take_calls()
}

/// Whether a PHP exception is kept that no native function or guarded call has taken yet: for the tests. Under the
/// `test-hooks` feature only; not an API.
#[cfg(feature = "test-hooks")]
pub fn is_parked() -> bool {
    adapters::is_parked()
}
pub use release::{
    DATE_QUERY_FILE, DATE_QUERY_STUB, META_QUERY_FILE, META_QUERY_STUB, POST_FILE,
    POST_QUERY_FUNCTIONS, QUERY_CLASS_FILE, QUERY_CLASS_STUB, QUERY_FUNCTIONS_FILE,
    QUERY_FUNCTIONS_STUB, check_prepared_release, prepare_release, prepare_stock_release,
    strip_post_query_functions,
};

const CLASSES: &str = include_str!("query-classes.php");

/// `WP_Query`, declared over the natives (decisions 2 and 3).
const QUERY_CLASS: &str = include_str!("wp-query-class.php");

/// query.php's 62 functions, declared over their natives.
const QUERY_FUNCTIONS: &str = include_str!("query-functions.php");

/// post.php's `get_posts()` family, declared over its natives (decision 1).
const POST_QUERY_FUNCTIONS_SOURCE: &str = include_str!("post-query-functions.php");

/// What wp-settings.php (L680-L690) and default-filters.php (L490, L499-L500) do for `WP_Query` and query.php, which
/// the area does at the start of every request (decision 6): the two query globals, then the three default callbacks,
/// registered by name as default-filters.php registers them (so its own later `add_action()` of the same name and
/// priority leaves one registration).
const REQUEST_DEFAULTS: &str = "$GLOBALS['wp_the_query'] = new WP_Query();\n\
$GLOBALS['wp_query'] = $GLOBALS['wp_the_query'];\n\
if ( function_exists( 'add_action' ) ) {\n\
\tadd_action( 'template_redirect', 'wp_old_slug_redirect' );\n\
\tadd_action( 'wp_after_insert_post', 'wp_random_content_flush_rewrite_rules_for_post', 10, 4 );\n\
\tadd_action( 'after_delete_post', 'wp_random_content_flush_rewrite_rules_for_post', 10, 2 );\n\
}\n\
return true;";

/// What the date query is built over; it is built per call, with the request's `is_multisite()`.
#[derive(Clone)]
struct DateParts {
    hooks: Rc<dyn HookApi>,
    wpdb: Rc<dyn Wpdb>,
    options: Rc<dyn Options>,
    dates: Rc<dyn DateParser>,
    escaper: Rc<dyn Escaper>,
    notices: Rc<dyn Notices>,
    strings: Rc<dyn ObjectStrings>,
    objects: Rc<dyn ObjectValues>,
}

impl DateParts {
    fn api(&self, multisite: bool) -> DateQueryApi {
        DateQueryApi::new(
            self.hooks.clone(),
            self.wpdb.clone(),
            self.options.clone(),
            self.dates.clone(),
            self.escaper.clone(),
            self.notices.clone(),
            multisite,
        )
        .with_strings(self.strings.clone())
        .with_objects(self.objects.clone())
    }
}

/// What the native functions share for the life of the worker.
pub(crate) struct Shared {
    pub(crate) meta: Rc<MetaQueryApi>,
    /// `WP_Query`'s parse side, over the PHP adapters of its ports.
    pub(crate) query: Rc<QueryParserApi>,
    /// `WP_Query`'s run side, over the parse side and the PHP adapters of its ports.
    pub(crate) runner: Rc<QueryRunnerApi>,
    /// `WP_Query`'s loop, postdata and conditionals, over the run side and phase 4's ports.
    pub(crate) surface: Rc<QueryLoopApi>,
    /// query.php's old-slug redirect.
    pub(crate) redirect: Rc<RedirectApi>,
    /// query.php's random-content functions.
    pub(crate) random: Rc<RandomContentApi>,
    /// post.php's `get_posts()` family.
    pub(crate) family: Rc<PostFamilyApi>,
    date: DateParts,
    /// The request's `is_multisite()`, read once the first date query needs it.
    multisite: Cell<Option<bool>>,
}

impl Shared {
    /// The date query, as the request's `is_multisite()` makes it (`wp_blogs`' columns are valid on multisite).
    pub(crate) fn date(&self) -> DateQueryApi {
        let multisite = match self.multisite.get() {
            Some(known) => known,
            None => {
                let known = adapters::is_multisite();
                // An answer read while an exception is kept (no PHP runs then) is not the request's.
                if !adapters::is_parked() {
                    self.multisite.set(Some(known));
                }
                known
            }
        };
        self.date.api(multisite)
    }
}

thread_local! {
    pub(crate) static SHARED: RefCell<Option<Rc<Shared>>> = const { RefCell::new(None) };
}

/// The parser's ports: the PHP adapters, each bound in `container` as its port's default.
fn parser_ports(
    container: &Rc<Container>,
    hooks: Rc<dyn HookApi>,
    wpdb: Rc<dyn Wpdb>,
    options: Rc<dyn Options>,
    strings: Rc<dyn ObjectStrings>,
    objects: Rc<dyn ObjectValues>,
) -> ParserPorts {
    ParserPorts {
        hooks,
        wpdb,
        options,
        tax_query: Rc::new(Resolved::<dyn TaxQuery>::bind(
            container,
            TAX_QUERY,
            Rc::new(Boundary::new(Rc::new(PhpTaxQuery))),
        )),
        terms: Rc::new(Resolved::<dyn Terms>::bind(
            container,
            TERMS,
            Rc::new(Boundary::new(Rc::new(PhpTerms))),
        )),
        users: Rc::new(Resolved::<dyn Users>::bind(
            container,
            USERS,
            Rc::new(Boundary::new(Rc::new(PhpUsers))),
        )),
        posts: Rc::new(Resolved::<dyn PostObjects>::bind(
            container,
            POST_OBJECTS,
            Rc::new(Boundary::new(Rc::new(PhpPostObjects))),
        )),
        request: Rc::new(Resolved::<dyn Request>::bind(
            container,
            REQUEST,
            Rc::new(Boundary::new(Rc::new(PhpRequest))),
        )),
        formatting: Rc::new(Resolved::<dyn Formatting>::bind(
            container,
            FORMATTING,
            Rc::new(Boundary::new(Rc::new(PhpFormatting))),
        )),
        translator: Rc::new(Resolved::<dyn Translator>::bind(
            container,
            TRANSLATOR,
            Rc::new(Boundary::new(Rc::new(PhpTranslator))),
        )),
        objects,
        strings,
    }
}

/// The run side's ports: the parser's, then each run-side port's PHP adapter bound in `container` as its default
/// (the ones that may run a callback decorated as decision-4 boundaries), so a Rust implementation bound at the key
/// replaces it.
fn runner_ports(
    container: &Rc<Container>,
    parser: ParserPorts,
    date: DateParts,
    meta: Rc<MetaQueryApi>,
    post_query: &Rc<NativePostQuery>,
) -> RunnerPorts {
    let cache: Rc<dyn ObjectCache> = Rc::new(PhpValueCache::new(Rc::new(PhpObjectCache)));
    let notices = date.notices.clone();
    RunnerPorts {
        parser,
        cache: Rc::new(Resolved::<dyn ObjectCache>::bind(
            container,
            OBJECT_CACHE,
            cache,
        )),
        comments: Rc::new(Resolved::<dyn Comments>::bind(
            container,
            COMMENTS,
            Rc::new(Boundary::new(Rc::new(PhpComments))),
        )),
        post_types: Rc::new(Resolved::<dyn PostTypes>::bind(
            container,
            POST_TYPES,
            Rc::new(PhpPostTypes),
        )),
        post_statuses: Rc::new(Resolved::<dyn PostStatuses>::bind(
            container,
            POST_STATUSES,
            Rc::new(PhpPostStatuses),
        )),
        clock: Rc::new(Resolved::<dyn Clock>::bind(
            container,
            CLOCK,
            Rc::new(Boundary::new(Rc::new(PhpClock))),
        )),
        // The sticky posts' nested query: the area's own `NativePostQuery`, bound at the key as its default, run as
        // a boundary (the outer query's state is lent).
        stickies: Rc::new(StickyPosts::new(
            Resolved::<dyn PostQuery>::bind(
                container,
                STICKY_POSTS,
                post_query.clone() as Rc<dyn PostQuery>,
            ),
            post_query.clone(),
            true,
        )),
        l10n: Rc::new(Resolved::<dyn LocaleStrings>::bind(
            container,
            LOCALE_STRINGS,
            Rc::new(Boundary::new(Rc::new(PhpLocaleStrings))),
        )),
        mime_types: Rc::new(Resolved::<dyn PostMimeTypes>::bind(
            container,
            POST_MIME_TYPES,
            Rc::new(PhpPostMimeTypes),
        )),
        sql: Rc::new(Resolved::<dyn SqlText>::bind(
            container,
            SQL_TEXT,
            Rc::new(PhpSqlText),
        )),
        microtime: Rc::new(Resolved::<dyn QueryClock>::bind(
            container,
            QUERY_CLOCK,
            Rc::new(PhpMicrotime),
        )),
        menus: Rc::new(Resolved::<dyn MenuItems>::bind(
            container,
            MENU_ITEMS,
            Rc::new(Boundary::new(Rc::new(PhpMenuItems))),
        )),
        registry_hooks: Rc::new(Resolved::<dyn HookRegistry>::bind(
            container,
            HOOK_REGISTRY,
            Rc::new(PhpHookRegistry),
        )),
        notices,
        meta,
        date: Rc::new(move || date.api(adapters::is_multisite())),
    }
}

/// Phase 4's ports: each PHP adapter bound in `container` as its port's default, the ones whose calls can run a
/// callback or a destructor decorated as decision-4 boundaries, so a Rust implementation bound at the key replaces
/// it.
fn surface_ports(container: &Rc<Container>) -> SurfacePorts {
    SurfacePorts {
        globals: Rc::new(Resolved::<dyn Globals>::bind(
            container,
            GLOBALS,
            Rc::new(Boundary::new(Rc::new(PhpGlobals))),
        )),
        links: Rc::new(Resolved::<dyn Links>::bind(
            container,
            LINKS,
            Rc::new(Boundary::new(Rc::new(PhpLinks))),
        )),
        rewrite: Rc::new(Resolved::<dyn RewriteRules>::bind(
            container,
            REWRITE_RULES,
            Rc::new(Boundary::new(Rc::new(PhpRewriteRules))),
        )),
        responses: Rc::new(Resolved::<dyn Responses>::bind(
            container,
            RESPONSES,
            Rc::new(Boundary::new(Rc::new(PhpResponses))),
        )),
        random: Rc::new(Resolved::<dyn Random>::bind(
            container,
            RANDOM,
            Rc::new(Boundary::new(Rc::new(PhpRandom::new()))),
        )),
    }
}

/// The native area of `WP_Query`, query.php's functions, post.php's `get_posts()` family and the meta and date query
/// classes.
pub struct QueryArea {
    shared: Rc<Shared>,
    /// The native `PostQuery`, handed out by [`QueryArea::post_query`].
    post_query: Rc<NativePostQuery>,
    /// Whether each request declares `WP_Query`, query.php and the `get_posts()` family (always, but for
    /// `QueryArea::without_wp_query()`).
    declares_wp_query: bool,
}

impl QueryArea {
    /// The meta and date query rules over `hooks`, `wpdb` and `options`, with the PHP adapters bound in `container`
    /// as their ports' defaults, and the rules bound at `META_QUERIES` and `DATE_QUERIES`.
    pub fn new(
        container: Rc<Container>,
        hooks: Rc<dyn HookApi>,
        wpdb: Rc<dyn Wpdb>,
        options: Rc<dyn Options>,
    ) -> QueryArea {
        let hooks: Rc<dyn HookApi> = Rc::new(PhpValueHooks::new(hooks));
        let options: Rc<dyn Options> = Rc::new(ParkingOptions::new(options));
        let tables: Rc<dyn MetaTables> = Rc::new(Resolved::<dyn MetaTables>::bind(
            &container,
            META_TABLES,
            Rc::new(PhpMetaTables),
        ));
        let strings: Rc<dyn ObjectStrings> = Rc::new(Resolved::<dyn ObjectStrings>::bind(
            &container,
            OBJECT_STRINGS,
            Rc::new(PhpObjectStrings),
        ));
        // One objects port for the date rules and the parser.
        let objects: Rc<dyn ObjectValues> = Rc::new(Resolved::<dyn ObjectValues>::bind(
            &container,
            OBJECT_VALUES,
            Rc::new(PhpObjectValues),
        ));
        let date = DateParts {
            objects: objects.clone(),
            strings: strings.clone(),
            hooks: hooks.clone(),
            wpdb: wpdb.clone(),
            options,
            dates: Rc::new(Resolved::<dyn DateParser>::bind(
                &container,
                DATE_PARSER,
                Rc::new(PhpDateParser),
            )),
            escaper: Rc::new(Resolved::<dyn Escaper>::bind(
                &container,
                ESCAPER,
                Rc::new(PhpEscaper),
            )),
            notices: Rc::new(Resolved::<dyn Notices>::bind(
                &container,
                NOTICES,
                Rc::new(Boundary::new(Rc::new(PhpNotices))),
            )),
        };
        let ports = parser_ports(
            &container,
            hooks.clone(),
            wpdb.clone(),
            date.options.clone(),
            strings.clone(),
            objects,
        );
        let query = Rc::new(QueryParserApi::new(ports.clone()));
        let parser: Rc<dyn QueryParser> = Rc::new(GuardedParser(query.clone()));
        container.bind_port::<dyn QueryParser>(QUERY_PARSER, move |_, _| Ok(parser.clone()));
        let meta = Rc::new(MetaQueryApi::new(hooks, wpdb, tables).with_strings(strings));
        // posts-contracts' `PostQuery` over a native `WP_Query`: one instance, at `STICKY_POSTS` and handed out by
        // `post_query()` for posts-php's `POST_QUERY` (decision 1).
        let post_query = Rc::new(NativePostQuery::new());
        let runner = Rc::new(QueryRunnerApi::new(
            query.clone(),
            runner_ports(&container, ports, date.clone(), meta.clone(), &post_query),
        ));
        let bound: Rc<dyn QueryRunner> = Rc::new(GuardedRunner(runner.clone()));
        container.bind_port::<dyn QueryRunner>(QUERY_RUNNER, move |_, _| Ok(bound.clone()));
        let surface_ports = surface_ports(&container);
        let surface = Rc::new(QueryLoopApi::new(runner.clone(), surface_ports.clone()));
        let bound: Rc<dyn QueryLoop> = Rc::new(GuardedLoop(surface.clone()));
        container.bind_port::<dyn QueryLoop>(QUERY_LOOP, move |_, _| Ok(bound.clone()));
        let bound: Rc<dyn QueryConditionals> = Rc::new(GuardedConditionals(surface.clone()));
        container
            .bind_port::<dyn QueryConditionals>(QUERY_CONDITIONALS, move |_, _| Ok(bound.clone()));
        let redirect = Rc::new(RedirectApi::new(runner.clone(), surface_ports.clone()));
        let random = Rc::new(RandomContentApi::new(runner.clone(), surface_ports.clone()));
        // The family's query is a `Resolved` at `STICKY_POSTS` (P3), not the instance itself, so the two hold no
        // `Rc` cycle.
        let family = Rc::new(PostFamilyApi::new(
            runner.clone(),
            surface_ports,
            Rc::new(StickyPosts::new(
                Resolved::<dyn PostQuery>::at(
                    &container,
                    STICKY_POSTS,
                    post_query.clone() as Rc<dyn PostQuery>,
                ),
                post_query.clone(),
                false,
            )),
        ));
        // Rust callers get the rules guarded: each call drains the exception a PHP adapter kept.
        let bound: Rc<dyn MetaQueries> = Rc::new(GuardedMeta(meta.clone()));
        container.bind_port::<dyn MetaQueries>(META_QUERIES, move |_, _| Ok(bound.clone()));
        let parts = date.clone();
        container.bind_port::<dyn DateQueries>(DATE_QUERIES, move |_, _| {
            Ok(Rc::new(GuardedDate(parts.api(adapters::is_multisite()))))
        });
        let shared = Rc::new(Shared {
            meta,
            query,
            runner,
            surface,
            redirect,
            random,
            family,
            date,
            multisite: Cell::new(None),
        });
        SHARED.with(|s| *s.borrow_mut() = Some(shared.clone()));
        QueryArea {
            shared,
            post_query,
            declares_wp_query: true,
        }
    }

    /// posts-contracts' `PostQuery` over a native `WP_Query` ([`NativePostQuery`]), the instance bound at
    /// [`STICKY_POSTS`]: the Composition Root binds it at posts-php's `POST_QUERY` once both areas are built
    /// (decision 1). Its answers are for a caller outside this crate (posts copied, a PHP exception carried whole as
    /// the `HookError`'s payload).
    ///
    /// The copy is one level deep: a live object at the answer's top level or in its arrays becomes its class and
    /// public properties, but an object a property holds stays this crate's live marker, which the caller cannot
    /// read once the call is over; a marker that is already unreadable (expired, or not an object) passes through
    /// as it is. A `WP_Post`'s properties are scalars, so a list of posts copies whole.
    pub fn post_query(&self) -> Rc<dyn PostQuery> {
        self.post_query.clone()
    }

    /// `self` declaring `WP_Meta_Query`, `WP_Date_Query` and the natives, and nothing of `WP_Query`, query.php or the
    /// `get_posts()` family (no globals and no default callbacks either): for the differential tests that run stock
    /// WordPress's class beside the natives on objects of it (decision 8). Under the `test-hooks` feature only; a
    /// worker never calls it.
    #[cfg(feature = "test-hooks")]
    pub fn without_wp_query(self) -> QueryArea {
        QueryArea {
            declares_wp_query: false,
            ..self
        }
    }

    /// `area` with the ports to unported code registered, so a PHP object implementing the `TaxQueryTwin`,
    /// `TermsTwin`, `UsersTwin` or `CommentsTwin` interface and bound at [`TAX_QUERY`], [`TERMS`], [`USERS`] or
    /// [`COMMENTS`] reaches the parser and the run side. The other query ports have no PHP twins: each default
    /// already is PHP, which plugins change through WordPress's own hooks.
    pub fn ports(area: ContainerArea) -> ContainerArea {
        area.port::<dyn TaxQuery>(TAX_QUERY, query_twins::tax_query)
            .port::<dyn Terms>(TERMS, query_twins::terms)
            .port::<dyn Users>(USERS, query_twins::users)
            .port::<dyn Comments>(COMMENTS, query_twins::comments)
    }
}

impl NativeArea for QueryArea {
    fn functions(&self) -> Vec<FunctionBuilder<'static>> {
        native::functions()
    }

    fn request_start(&self) {
        // A request that ended without its end (a fatal error, an aborted worker) leaves nothing behind.
        boundary::clear();
        codec::clear_live();
        codec::reset_depth();
        query_this::forget_overrides();
        adapters::forget_declared();
        self.shared.multisite.set(None);
        let _ = adapters::take_parked();
        if let Err(err) = speedyspec_php::eval("speedyspec://wp-query-classes", CLASSES) {
            eprintln!("speedyspec_wordpress: installing the query classes failed: {err}");
        }
        if !self.declares_wp_query {
            return;
        }
        for (label, source) in [
            ("speedyspec://wp-query-class", QUERY_CLASS),
            ("speedyspec://wp-query-functions", QUERY_FUNCTIONS),
            (
                "speedyspec://wp-post-query-functions",
                POST_QUERY_FUNCTIONS_SOURCE,
            ),
        ] {
            if let Err(err) = speedyspec_php::eval(label, source) {
                eprintln!("speedyspec_wordpress: installing {label} failed: {err}");
                return;
            }
        }
        if let Err(err) = speedyspec_php::eval("speedyspec://wp-query-defaults", REQUEST_DEFAULTS) {
            eprintln!(
                "speedyspec_wordpress: the query globals and default callbacks failed: {err}"
            );
        }
    }

    fn request_end(&self) {
        boundary::clear();
        codec::clear_live();
        codec::reset_depth();
        query_this::forget_overrides();
        adapters::forget_declared();
        self.shared.multisite.set(None);
        let _ = adapters::take_parked();
    }
}
