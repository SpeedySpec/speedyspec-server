//! Decision 4's boundary at a port call: a call to a port whose bound adapter runs PHP code (a plugin's callback,
//! WordPress's own filters) lets that code see the running query's state on its object, and keeps what it changed.
//!
//! The rules lend the state for each such call ([`QueryThis::lend_state`], `speedyspec_wp_query`'s `across`): the
//! running native's [`QuerySync`](crate::query_this::QuerySync) moves the state, with the state last written to or
//! read from the object, onto this module's stack ([`lend`]), and takes it back after ([`reclaim`]). [`Boundary`]
//! decorates each PHP adapter (Decorator): around a call that may run a callback it writes the lent state to the
//! object, only what changed since the object last held it and nothing when nothing did, and reads the object back
//! after ([`crossing`]). A port bound natively (a Rust implementation at the port's key) is not decorated, so its
//! calls are no boundary. A call made with nothing lent by its own caller (a Rust caller, a native that lends
//! nothing) crosses the state lent last, if any: an outer native's, whose object already holds it, so the cost is
//! one read. The decorated adapters' methods that can reach no hook at all (`get_post_type_object()`,
//! `wp_basename()`, the search lowercasing, the attachment and object taxonomies, the taxonomy registry) pass
//! straight through.
//!
//! Two adapters are deliberately not decorated, though PHP code can run behind them:
//! - [`PhpObjectStrings`](crate::PhpObjectStrings) and [`PhpObjectValues`](crate::PhpObjectValues), whose reads of
//!   a live object may run its class's own `__toString()`, `count()` or `__get()`. Those are the object's methods,
//!   not WordPress hooks, and decorating them would cost a write and a read of the state per property read.
//! - [`PhpValueCache`](crate::PhpValueCache) over the `wp_cache_*()` functions, where an object cache drop-in may
//!   fire filters of its own. The stock and native caches fire none; a drop-in's are its own contract, not
//!   WP_Query's.
//!
//! A callback in either place that reads `$GLOBALS['wp_query']` sees the state as the object last held it.
//!
//! The stack is taken and given back strictly in order; no borrow of it is held while PHP runs, so a native PHP
//! calls meanwhile lends and reclaims above it.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use speedyspec_php_ext::Value;
use speedyspec_php_serialize::PhpValue;
use speedyspec_wp_hooks_contracts::HookValue;
use speedyspec_wp_i18n_contracts::{LocaleStrings, PortError};
use speedyspec_wp_posts_contracts::{Clock, PostError, PostQuery};
use speedyspec_wp_query_contracts::{
    Comments, Formatting, MenuItems, Notices, ParsedTaxQuery, PostObjects, QueryError, QueryState,
    QueryVarTaxonomy, Request, TaxQuery, Terms, Translator, Users,
};

use crate::adapters::thrown_error;
use crate::field_mask::FieldMask;
use crate::query_state;

/// A state lent for one port call.
pub(crate) struct Lent {
    /// The `WP_Query` object the state belongs to.
    pub(crate) object: Value,
    /// The state as the rules hold it.
    pub(crate) state: QueryState,
    /// The state as the object last held it.
    pub(crate) last: QueryState,
    /// The properties the rules assigned whole since the object last held the state.
    pub(crate) whole: Vec<&'static str>,
    /// The properties the running native maps; all of them where `None`.
    pub(crate) mask: Option<FieldMask>,
    /// Whether the object holds `state` now.
    synced: bool,
    /// Whether PHP ran on the object since it was last read: the object holds the truth, read back when the state is
    /// reclaimed ([`Lent::settle`]).
    dirty: bool,
}

impl Lent {
    pub(crate) fn new(
        object: Value,
        state: QueryState,
        last: QueryState,
        whole: Vec<&'static str>,
        mask: Option<FieldMask>,
    ) -> Lent {
        Lent {
            object,
            state,
            last,
            whole,
            mask,
            synced: false,
            dirty: false,
        }
    }

    /// Reads the object back where PHP ran on it while the state was lent (once, however many crossings there
    /// were: the rules cannot read or change a lent state, so the crossings of one lend need one read after the
    /// last of them).
    pub(crate) fn settle(&mut self) -> Result<(), QueryError> {
        if !self.dirty {
            return Ok(());
        }
        self.dirty = false;
        let now = query_state::read_with(&self.object, self.mask.as_ref()).map_err(thrown_error)?;
        self.state = now.clone();
        self.last = now;
        self.whole = Vec::new();
        Ok(())
    }
}

thread_local! {
    static LENT: RefCell<Vec<Lent>> = const { RefCell::new(Vec::new()) };
    static CROSSINGS: Cell<u64> = const { Cell::new(0) };
}

/// Lends a state for one port call.
pub(crate) fn lend(lent: Lent) {
    LENT.with(|l| l.borrow_mut().push(lent));
}

/// The state lent last, back.
pub(crate) fn reclaim() -> Option<Lent> {
    LENT.with(|l| l.borrow_mut().pop())
}

/// Forgets every lent state: the request that lent them is over.
pub(crate) fn clear() {
    LENT.with(|l| l.borrow_mut().clear());
}

/// How many boundaries have been crossed with a state lent (for the tests).
#[cfg(feature = "test-hooks")]
pub(crate) fn crossings() -> u64 {
    CROSSINGS.with(Cell::get)
}

/// Before a crossing: writes the lent state to its object, when one is lent and the object does not hold it yet.
fn before() -> Result<(), QueryError> {
    let job = LENT.with(|l| {
        let mut l = l.borrow_mut();
        let top = l.last_mut()?;
        Some((
            top.object.clone(),
            std::mem::take(&mut top.state),
            std::mem::take(&mut top.last),
            std::mem::take(&mut top.whole),
            top.synced,
        ))
    });
    let Some((object, state, last, whole, synced)) = job else {
        return Ok(());
    };
    CROSSINGS.with(|c| c.set(c.get() + 1));
    let written = if synced {
        Ok(())
    } else {
        query_state::write(&object, &last, &state, &whole)
    };
    LENT.with(|l| {
        if let Some(top) = l.borrow_mut().last_mut() {
            match &written {
                Ok(()) => {
                    top.last = state.clone();
                    top.whole = Vec::new();
                    top.synced = true;
                }
                Err(_) => {
                    top.last = last;
                    top.whole = whole;
                }
            }
            top.state = state;
        }
    });
    written.map_err(thrown_error)
}

/// After a crossing: the lent state is marked as the object's to read back, which happens once, when the state is
/// reclaimed ([`Lent::settle`]); a crossing that follows within the same lend writes nothing, as the object holds
/// the truth.
fn after() -> Result<(), QueryError> {
    LENT.with(|l| {
        if let Some(top) = l.borrow_mut().last_mut() {
            top.synced = true;
            top.dirty = true;
        }
    });
    Ok(())
}

/// `call` as a boundary: the lent state written to its object first (unless the object holds it already, from an
/// earlier crossing of the same lend), and the state marked as the object's, also when `call` fails, so it is read
/// back once, when the lend is reclaimed ([`Lent::settle`]), not after each crossing.
pub(crate) fn crossing<T>(call: impl FnOnce() -> Result<T, QueryError>) -> Result<T, QueryError> {
    before()?;
    let out = call();
    let read = after();
    let out = out?;
    read?;
    Ok(out)
}

/// As [`crossing`], for a port whose errors are posts-contracts'.
pub(crate) fn crossing_post<T>(
    call: impl FnOnce() -> Result<T, PostError>,
) -> Result<T, PostError> {
    let mut failed = None;
    let out = crossing(|| {
        call().map_err(|e| {
            failed = Some(e);
            QueryError::Hook(String::new())
        })
    });
    match (out, failed) {
        (Ok(value), _) => Ok(value),
        (Err(_), Some(e)) => Err(e),
        (Err(e), None) => Err(PostError::Hook(
            speedyspec_wp_hooks_contracts::HookError::message(e.to_string()),
        )),
    }
}

/// As [`crossing`], for a port whose errors are i18n-contracts'.
fn crossing_port<T>(call: impl FnOnce() -> Result<T, PortError>) -> Result<T, PortError> {
    let mut failed = None;
    let out = crossing(|| {
        call().map_err(|e| {
            failed = Some(e);
            QueryError::Hook(String::new())
        })
    });
    match (out, failed) {
        (Ok(value), _) => Ok(value),
        (Err(_), Some(e)) => Err(e),
        (Err(e), None) => Err(PortError::message(e.to_string())),
    }
}

/// A PHP adapter whose calls are decision-4 boundaries (Decorator): around a call that may run a callback, the
/// state lent by the running native is written to its object, and the object read back when the lend ends.
///
/// Not every PHP adapter is decorated. [`PhpObjectStrings`](crate::PhpObjectStrings) and
/// [`PhpObjectValues`](crate::PhpObjectValues) may run a live object's own `__toString()`, `count()` or `__get()`,
/// and [`PhpValueCache`](crate::PhpValueCache) an object cache drop-in's own filters; these are deliberate
/// exemptions, so a callback there that reads `$GLOBALS['wp_query']` sees the state as the object last held it.
pub struct Boundary<P: ?Sized> {
    inner: Rc<P>,
}

impl<P: ?Sized> Boundary<P> {
    /// `inner`, its calls made boundaries.
    pub fn new(inner: Rc<P>) -> Boundary<P> {
        Boundary { inner }
    }

    /// The adapter it decorates.
    pub(crate) fn inner(&self) -> &P {
        &self.inner
    }
}

impl<P: TaxQuery + ?Sized> TaxQuery for Boundary<P> {
    fn query_var_taxonomies(&self) -> Result<Vec<QueryVarTaxonomy>, QueryError> {
        self.inner.query_var_taxonomies()
    }

    fn build(&self, tax_query: &PhpValue) -> Result<Option<ParsedTaxQuery>, QueryError> {
        crossing(|| self.inner.build(tax_query))
    }

    fn get_sql(
        &self,
        tax_query: &PhpValue,
        primary_table: &[u8],
        primary_id_column: &[u8],
    ) -> Result<PhpValue, QueryError> {
        crossing(|| {
            self.inner
                .get_sql(tax_query, primary_table, primary_id_column)
        })
    }
}

impl<P: Terms + ?Sized> Terms for Boundary<P> {
    fn get_term(&self, term: &PhpValue, taxonomy: &[u8]) -> Result<PhpValue, QueryError> {
        crossing(|| self.inner.get_term(term, taxonomy))
    }

    fn get_term_by(
        &self,
        field: &PhpValue,
        value: &PhpValue,
        taxonomy: &[u8],
    ) -> Result<PhpValue, QueryError> {
        crossing(|| self.inner.get_term_by(field, value, taxonomy))
    }

    fn sanitize_term_slug(
        &self,
        value: &PhpValue,
        taxonomy: &[u8],
    ) -> Result<PhpValue, QueryError> {
        crossing(|| self.inner.sanitize_term_slug(value, taxonomy))
    }

    fn make_cat_compat(&self, term: &PhpValue) -> Result<PhpValue, QueryError> {
        crossing(|| self.inner.make_cat_compat(term))
    }

    fn taxonomies_for_attachments(&self) -> Result<PhpValue, QueryError> {
        self.inner.taxonomies_for_attachments()
    }

    fn object_taxonomies(&self, object_type: &PhpValue) -> Result<PhpValue, QueryError> {
        self.inner.object_taxonomies(object_type)
    }

    /// It reads the registry only.
    fn taxonomy_names(&self) -> Result<Vec<PhpValue>, QueryError> {
        self.inner.taxonomy_names()
    }
}

impl<P: Users + ?Sized> Users for Boundary<P> {
    fn is_user_logged_in(&self) -> Result<bool, QueryError> {
        crossing(|| self.inner.is_user_logged_in())
    }

    fn get_current_user_id(&self) -> Result<u64, QueryError> {
        crossing(|| self.inner.get_current_user_id())
    }

    fn current_user_can(
        &self,
        capability: &PhpValue,
        args: &[PhpValue],
    ) -> Result<bool, QueryError> {
        crossing(|| self.inner.current_user_can(capability, args))
    }

    fn get_user_by(&self, field: &[u8], value: &PhpValue) -> Result<PhpValue, QueryError> {
        crossing(|| self.inner.get_user_by(field, value))
    }

    fn get_userdata(&self, user_id: &PhpValue) -> Result<PhpValue, QueryError> {
        crossing(|| self.inner.get_userdata(user_id))
    }
}

impl<P: PostObjects + ?Sized> PostObjects for Boundary<P> {
    fn page_by_path(&self, path: &PhpValue, post_type: &[u8]) -> Result<PhpValue, QueryError> {
        crossing(|| self.inner.page_by_path(path, post_type))
    }

    /// A post not cached is read through wpdb, whose `query` filter runs callbacks.
    fn get_post(&self, post: &PhpValue) -> Result<PhpValue, QueryError> {
        crossing(|| self.inner.get_post(post))
    }

    fn post_type_object(&self, post_type: &PhpValue) -> Result<PhpValue, QueryError> {
        self.inner.post_type_object(post_type)
    }

    fn posts_from(&self, posts: &[PhpValue]) -> Result<Vec<PhpValue>, QueryError> {
        crossing(|| self.inner.posts_from(posts))
    }

    fn post_status(&self, post: &PhpValue) -> Result<PhpValue, QueryError> {
        crossing(|| self.inner.post_status(post))
    }

    fn prime_post_caches(
        &self,
        ids: &[PhpValue],
        terms: bool,
        meta: bool,
    ) -> Result<(), QueryError> {
        crossing(|| self.inner.prime_post_caches(ids, terms, meta))
    }

    fn prime_parent_id_caches(&self, ids: &[PhpValue]) -> Result<(), QueryError> {
        crossing(|| self.inner.prime_parent_id_caches(ids))
    }

    fn update_post_caches(
        &self,
        posts: &PhpValue,
        post_type: &PhpValue,
        terms: bool,
        meta: bool,
    ) -> Result<(), QueryError> {
        crossing(|| self.inner.update_post_caches(posts, post_type, terms, meta))
    }

    fn queue_term_meta_lazyload(&self, posts: &PhpValue) -> Result<(), QueryError> {
        crossing(|| self.inner.queue_term_meta_lazyload(posts))
    }

    /// `cache_users()` reads the users not cached through wpdb, whose `query` filter runs callbacks.
    fn update_post_author_caches(&self, posts: &PhpValue) -> Result<(), QueryError> {
        crossing(|| self.inner.update_post_author_caches(posts))
    }

    /// It walks the pages given, running no hook.
    fn page_children(&self, page_id: &PhpValue, pages: &PhpValue) -> Result<PhpValue, QueryError> {
        self.inner.page_children(page_id, pages)
    }

    /// It writes the object cache only (whose drop-in's own filters are exempt, see [`Boundary`]).
    fn update_post_cache(&self, posts: &PhpValue) -> Result<(), QueryError> {
        self.inner.update_post_cache(posts)
    }
}

impl<P: Request + ?Sized> Request for Boundary<P> {
    fn is_admin(&self) -> Result<bool, QueryError> {
        self.inner.is_admin()
    }

    fn is_serving_rest_request(&self) -> Result<bool, QueryError> {
        self.inner.is_serving_rest_request()
    }

    fn get_param_is_empty(&self, name: &[u8]) -> bool {
        self.inner.get_param_is_empty(name)
    }

    fn using_ext_object_cache(&self) -> Result<bool, QueryError> {
        self.inner.using_ext_object_cache()
    }

    fn is_main_query(&self, query: &HookValue) -> bool {
        self.inner.is_main_query(query)
    }

    fn request_method(&self) -> Option<Vec<u8>> {
        self.inner.request_method()
    }

    /// Its `default_feed` filter runs callbacks.
    fn default_feed(&self) -> Result<PhpValue, QueryError> {
        crossing(|| self.inner.default_feed())
    }
}

impl<P: Formatting + ?Sized> Formatting for Boundary<P> {
    /// Only a query string reaches a hook (`wp_parse_str`); an array or an object is handed on by
    /// `wp_parse_args()` without one, so it does not cross.
    fn parse_args(&self, args: &PhpValue) -> Result<PhpValue, QueryError> {
        match args {
            PhpValue::Array(_)
            | PhpValue::Object { .. }
            | PhpValue::Custom { .. }
            | PhpValue::Enum { .. } => self.inner.parse_args(args),
            _ => crossing(|| self.inner.parse_args(args)),
        }
    }

    fn sanitize_title_for_query(&self, title: &PhpValue) -> Result<PhpValue, QueryError> {
        crossing(|| self.inner.sanitize_title_for_query(title))
    }

    fn basename(&self, path: &PhpValue) -> Result<PhpValue, QueryError> {
        self.inner.basename(path)
    }

    fn search_lowercase(&self, term: &[u8]) -> Result<Vec<u8>, QueryError> {
        self.inner.search_lowercase(term)
    }
}

impl<P: Translator + ?Sized> Translator for Boundary<P> {
    fn translate_with_context(&self, text: &str, context: &str) -> Result<PhpValue, QueryError> {
        crossing(|| self.inner.translate_with_context(text, context))
    }
}

impl<P: Notices + ?Sized> Notices for Boundary<P> {
    fn doing_it_wrong(&self, function: &str, message: &[u8], version: &str) {
        // It answers nothing: a failed crossing kept its exception for the native function.
        let _ = crossing(|| {
            self.inner.doing_it_wrong(function, message, version);
            Ok(())
        });
    }

    fn query_deprecated_argument(
        &self,
        function: &str,
        version: &str,
        message: &[u8],
    ) -> Result<(), QueryError> {
        crossing(|| {
            self.inner
                .query_deprecated_argument(function, version, message)
        })
    }

    fn query_deprecated_function(
        &self,
        function: &str,
        version: &str,
        replacement: &[u8],
    ) -> Result<(), QueryError> {
        crossing(|| {
            self.inner
                .query_deprecated_function(function, version, replacement)
        })
    }
}

impl<P: Comments + ?Sized> Comments for Boundary<P> {
    fn feed_comments(&self, ids: &[PhpValue]) -> Result<Vec<PhpValue>, QueryError> {
        crossing(|| self.inner.feed_comments(ids))
    }
}

impl<P: MenuItems + ?Sized> MenuItems for Boundary<P> {
    fn update_menu_item_cache(&self, posts: &PhpValue) -> Result<(), QueryError> {
        crossing(|| self.inner.update_menu_item_cache(posts))
    }
}

impl<P: PostQuery + ?Sized> PostQuery for Boundary<P> {
    fn query(&self, args: PhpValue) -> Result<PhpValue, PostError> {
        crossing_post(|| self.inner.query(args))
    }

    fn get_posts(&self, args: PhpValue) -> Result<PhpValue, PostError> {
        crossing_post(|| self.inner.get_posts(args))
    }
}

impl<P: Clock + ?Sized> Clock for Boundary<P> {
    fn now_local(&self) -> Result<String, PostError> {
        crossing_post(|| self.inner.now_local())
    }

    fn now_gmt(&self) -> String {
        self.inner.now_gmt()
    }

    fn date_from_gmt(&self, gmt: &[u8]) -> Result<Vec<u8>, PostError> {
        crossing_post(|| self.inner.date_from_gmt(gmt))
    }

    fn gmt_from_date(&self, local: &[u8]) -> Result<Vec<u8>, PostError> {
        crossing_post(|| self.inner.gmt_from_date(local))
    }

    fn timestamp(&self, datetime: &[u8]) -> Option<i64> {
        self.inner.timestamp(datetime)
    }
}

impl<P: LocaleStrings + ?Sized> LocaleStrings for Boundary<P> {
    fn translate(&self, text: &str) -> Result<HookValue, PortError> {
        crossing_port(|| self.inner.translate(text))
    }

    fn translate_with_context(&self, text: &str, context: &str) -> Result<HookValue, PortError> {
        crossing_port(|| self.inner.translate_with_context(text, context))
    }
}
