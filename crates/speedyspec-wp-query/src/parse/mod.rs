//! `WP_Query`'s parse side (class-wp-query.php, WordPress 7.2-RC2) as the
//! [`QueryParser`](speedyspec_wp_query_contracts::QueryParser) operations over a plain
//! [`QueryState`](speedyspec_wp_query_contracts::QueryState).
//!
//! [`QueryParserApi`]'s `*_with` methods are WordPress's method bodies, each calling every method WordPress calls
//! as `$this->method()` through a [`QueryThis`] (Template Method), as phase 1's meta and date queries do. The
//! state holds what the object holds: `None` for a property `init()` unset, and every value as PHP holds it.
//!
//! `parse_query()` is a Composed Method over `query` (the arguments, the casts, the request flags, the home page),
//! `flags` (the singular or archive flags), `tax` (`parse_tax_query()`) and `front` (the front, posts and privacy
//! pages); `vars` reads and writes the query vars as PHP reads and writes an offset. `search` is
//! `parse_search()`, its terms, stopwords and order, `orderby` is `parse_orderby()` and `parse_order()`, and
//! `queried` is `get_queried_object()` and `get_queried_object_id()`, each one method body to one function, byte
//! for byte.
//!
//! The parser reaches everything outside it through [`ParserPorts`] (Ports and Adapters): the hooks, wpdb and
//! options contracts, the query contracts' `TaxQuery`, `Terms` and `Users` (code not ported yet), and its
//! `PostObjects`, `Request`, `Formatting`, `Translator`, `ObjectValues` and `ObjectStrings`. [`neutral`] holds the
//! Rust Null Objects for each.

mod flags;
mod front;
mod hash;
pub(crate) mod neutral;
mod orderby;
mod queried;
mod query;
mod search;
mod tax;
mod this;
pub(crate) mod vars;

use std::rc::Rc;

use speedyspec_php_serialize::PhpValue;
use speedyspec_wp_db_contracts::Wpdb;
use speedyspec_wp_hooks_contracts::{Count, HookApi, HookName, HookValue};
use speedyspec_wp_options_contracts::Options;
use speedyspec_wp_query_contracts::{
    Formatting, ObjectStrings, ObjectValues, PostObjects, QueryError, QueryFlags, QueryParser,
    QueryState, Request, TaxQuery, Terms, Translator, Users,
};

pub use hash::query_vars_hash;
pub use queried::QUERIED_OBJECT_FIELDS;
pub use this::{NativeQuery, QueryExposure, QueryThis, VarsRef};
pub(crate) use this::{across, any_hooked, hooked_call, option_hooks};

use crate::hooks::hook_error;
use crate::php::value_name;

/// The ports the parser calls out through, one per seam or piece of PHP it reaches.
#[derive(Clone)]
pub struct ParserPorts {
    /// The hooks: the `parse_query`, `parse_tax_query` and `set_404` actions and the parse filters.
    pub hooks: Rc<dyn HookApi>,
    /// wpdb: `esc_like()`, `prepare()` and the table names of the search and order SQL.
    pub wpdb: Rc<dyn Wpdb>,
    /// The options: `show_on_front`, `page_on_front`, `page_for_posts`, `wp_page_for_privacy_policy` and
    /// `permalink_structure`.
    pub options: Rc<dyn Options>,
    /// The taxonomy API: the query var taxonomies and `new WP_Tax_Query()`.
    pub tax_query: Rc<dyn TaxQuery>,
    /// The term functions.
    pub terms: Rc<dyn Terms>,
    /// The user functions.
    pub users: Rc<dyn Users>,
    /// The post objects the parser stores.
    pub posts: Rc<dyn PostObjects>,
    /// The request around the query: `is_admin()`, the REST API, `$_GET` and the main query.
    pub request: Rc<dyn Request>,
    /// The functions.php and formatting.php helpers.
    pub formatting: Rc<dyn Formatting>,
    /// `_x()`.
    pub translator: Rc<dyn Translator>,
    /// Property reads, `instanceof` and `serialize()` of values holding objects.
    pub objects: Rc<dyn ObjectValues>,
    /// `(string)` of an object.
    pub strings: Rc<dyn ObjectStrings>,
}

/// `WP_Query`'s parse side, over [`ParserPorts`].
pub struct QueryParserApi {
    ports: ParserPorts,
}

impl QueryParserApi {
    /// The parser over `ports`.
    pub fn new(ports: ParserPorts) -> Self {
        QueryParserApi { ports }
    }

    /// The ports it calls out through.
    pub fn ports(&self) -> &ParserPorts {
        &self.ports
    }

    /// The `$this` that runs every step here, in Rust, with `owner` as `$this` for the hooks.
    pub fn native(&self, owner: HookValue) -> NativeQuery<'_> {
        NativeQuery::new(self, owner)
    }

    /// `do_action_ref_array( $hook, array( $this ) )`, skipped when nothing is hooked (`all` included): `this`
    /// writes the state to the object first, with `given` (the by-reference vars the running method holds), and
    /// reads both back after, also when a callback throws, since PHP's object and variable keep what the callback
    /// changed.
    pub(crate) fn action(
        &self,
        this: &dyn QueryThis,
        state: &mut QueryState,
        hook: &str,
        given: Option<&mut PhpValue>,
    ) -> Result<(), QueryError> {
        let name = HookName::from(hook);
        if self
            .ports
            .hooks
            .skip_if_empty(&name, Count::Actions)
            .map_err(hook_error)?
        {
            return Ok(());
        }
        this.before_hook(state, given.as_deref())?;
        let fired = self
            .ports
            .hooks
            .do_action_ref_array(&name, vec![this.owner()])
            .map_err(hook_error);
        let read = this.after_hook(state, given);
        fired.and(read)
    }

    /// `init_query_flags()` (L521), private, so no subclass overrides it: 30 flags `false`; `is_embed` as it is.
    pub fn init_query_flags_with(&self, _this: &dyn QueryThis, state: &mut QueryState) {
        let is_embed = state.flags.is_embed.take();
        state.flags = QueryFlags {
            is_embed,
            ..QueryFlags::default()
        };
    }

    /// `init()` (L559): `posts`, `query`, `queried_object`, `queried_object_id`, `request`, `post`, `comments` and
    /// `comment` unset; `query_vars` `array()`; the loop and count properties their defaults; then
    /// `init_query_flags()`. It calls nothing a subclass can override.
    pub fn init_with(&self, this: &dyn QueryThis, state: &mut QueryState) {
        let int = |n: i64| Some(PhpValue::Int(n));
        state.posts = None;
        state.query = None;
        state.query_vars = Some(PhpValue::Array(Vec::new()));
        this.replaced("query_vars");
        state.queried_object = None;
        state.queried_object_id = None;
        state.post_count = int(0);
        state.current_post = int(-1);
        state.in_the_loop = Some(PhpValue::Bool(false));
        state.before_loop = Some(PhpValue::Bool(true));
        state.request = None;
        state.post = None;
        state.comments = None;
        state.comment = None;
        state.comment_count = int(0);
        state.current_comment = int(-1);
        state.found_posts = int(0);
        state.max_num_pages = int(0);
        state.max_num_comment_pages = int(0);
        self.init_query_flags_with(this, state);
    }

    /// `fill_query_vars( $query_vars )` (L600): every public query var WordPress knows that is missing or null
    /// filled with `''`, the array ones with `array()`. It calls nothing a subclass can override.
    pub fn fill_query_vars_with(
        &self,
        _this: &dyn QueryThis,
        query_vars: &PhpValue,
    ) -> Result<PhpValue, QueryError> {
        vars::fill_query_vars(&*self.ports.objects, query_vars)
    }

    /// `parse_query( $query )` (L827): `query` parsed (or, when it is empty and `state.query` is not set, the vars
    /// re-parsed) into `query_vars` and the flags, then the `parse_query` action with `$this`. Every
    /// `$this->method()` WordPress calls goes through `this`: `init()`, `fill_query_vars()`, `parse_tax_query()`,
    /// `is_main_query()` (only while serving a REST request) and `set_404()`.
    pub fn parse_query_with(
        &self,
        this: &dyn QueryThis,
        state: &mut QueryState,
        query: &PhpValue,
    ) -> Result<(), QueryError> {
        self.parse_query_body(this, state, query)
    }

    /// `parse_tax_query( &$query_vars )` (L1201): the tax query's clauses from the taxonomy vars (changed by
    /// reference), `state.tax_query` from the [`TaxQuery`] port (null where it builds none), then the
    /// `parse_tax_query` action with `$this`.
    pub fn parse_tax_query_with(
        &self,
        this: &dyn QueryThis,
        state: &mut QueryState,
        vars: VarsRef<'_>,
    ) -> Result<(), QueryError> {
        self.parse_tax_query_body(this, state, vars)
    }

    /// `parse_search( &$query_vars )` (L1456): the search `WHERE` clause, `vars` changed by reference (`s`,
    /// `search_terms_count`, `search_terms`, `search_orderby_title`). It calls `$this->is_main_query()` only where
    /// `$_GET['s']` is empty, and `$this->parse_search_terms()`; the `post_search_columns` filter gets `$this`.
    ///
    /// With [`VarsRef::Property`] (`get_posts()`'s `$query_vars = &$this->query_vars`, L1947) the vars are
    /// `state.query_vars` itself: the body writes them there before every hook and `$this->` step and reads them back
    /// after, so a callback that changes `$q->query_vars` changes what the rest of the body reads.
    pub fn parse_search_with(
        &self,
        this: &dyn QueryThis,
        state: &mut QueryState,
        vars: VarsRef<'_>,
    ) -> Result<Vec<u8>, QueryError> {
        self.parse_search_body(this, state, vars)
    }

    /// `parse_search_terms( $terms )` (L1579): the terms that are not one letter, a dash or one of
    /// `$this->get_search_stopwords()`, trimmed of their quotes.
    pub fn parse_search_terms_with(
        &self,
        this: &dyn QueryThis,
        state: &mut QueryState,
        terms: &PhpValue,
    ) -> Result<PhpValue, QueryError> {
        self.parse_search_terms_body(this, state, terms)
    }

    /// `get_search_stopwords()` (L1615): `state.stopwords` when set, else the translated, filtered list, stored
    /// there as the `wp_search_stopwords` filter answers it.
    pub fn get_search_stopwords_with(
        &self,
        this: &dyn QueryThis,
        state: &mut QueryState,
    ) -> Result<PhpValue, QueryError> {
        self.get_search_stopwords_body(this, state)
    }

    /// `parse_search_order( &$query_vars )` (L1662): the search `ORDER BY` clause, from `vars` (the state's own
    /// `query_vars` for [`VarsRef::Property`]). It calls nothing a subclass can override and changes nothing.
    pub fn parse_search_order_with(
        &self,
        _this: &dyn QueryThis,
        state: &QueryState,
        vars: VarsRef<'_>,
    ) -> Result<Vec<u8>, QueryError> {
        match vars {
            VarsRef::Property => {
                self.parse_search_order_body(state.query_vars.as_ref().unwrap_or(&PhpValue::Null))
            }
            VarsRef::Given(query_vars) => self.parse_search_order_body(query_vars),
        }
    }

    /// `parse_orderby( $orderby )` (L1721): the `ORDER BY` value, `None` for WordPress's `false`. It reads
    /// `$this->meta_query->get_clauses()` through `this`.
    pub fn parse_orderby_with(
        &self,
        this: &dyn QueryThis,
        state: &mut QueryState,
        orderby: &PhpValue,
    ) -> Result<Option<Vec<u8>>, QueryError> {
        self.parse_orderby_body(this, state, orderby)
    }

    /// `parse_order( $order )` (L1849): `ASC` or `DESC`.
    pub fn parse_order_with(&self, _this: &dyn QueryThis, order: &PhpValue) -> &'static str {
        self.parse_order_body(order)
    }

    /// `set_404()` (L1866): `is_feed` kept across `init_query_flags()`, `is_404` set, then the `set_404` action with
    /// `$this`. An unset `is_feed` reads as null (PHP warns), so it comes back as null.
    pub fn set_404_with(
        &self,
        this: &dyn QueryThis,
        state: &mut QueryState,
    ) -> Result<(), QueryError> {
        let is_feed = state.flags.is_feed.clone().unwrap_or(PhpValue::Null);
        self.init_query_flags_with(this, state);
        state.flags.is_404 = Some(PhpValue::Bool(true));
        state.flags.is_feed = Some(is_feed);
        self.action(this, state, "set_404", None)
    }

    /// `get( $query_var, $default_value )` (L1895): `$this->query_vars[ $query_var ] ?? $default_value`, read as PHP
    /// reads an offset of whatever the property holds (an array or object key on an array is PHP's `TypeError`).
    pub fn get_with(
        &self,
        _this: &dyn QueryThis,
        state: &QueryState,
        query_var: &PhpValue,
        default_value: &PhpValue,
    ) -> Result<PhpValue, QueryError> {
        vars::offset_get(
            &*self.ports.objects,
            &state.query_vars,
            query_var,
            default_value,
        )
    }

    /// `set( $query_var, $value )` (L1907): `$this->query_vars[ $query_var ] = $value`, written as PHP writes an
    /// offset of whatever the property holds. An array value is first offered to `this`
    /// ([`QueryThis::kept_value`]), which keeps the references inside the caller's own array.
    pub fn set_with(
        &self,
        this: &dyn QueryThis,
        state: &mut QueryState,
        query_var: &PhpValue,
        value: PhpValue,
    ) -> Result<(), QueryError> {
        if matches!(value, PhpValue::Array(_)) && this.kept_value(state, query_var)? {
            return Ok(());
        }
        vars::offset_set(
            &*self.ports.objects,
            &*self.ports.strings,
            &mut state.query_vars,
            query_var,
            value,
        )
    }

    /// `get_queried_object()` (L4021): `state.queried_object` while `isset()` holds for it (an explicit null
    /// recomputes), else the term, post type, posts page, post or user the query is for, from the ports, with
    /// `queried_object_id` set beside it. Each `$this->get()` and the read of `$this->tax_query->queried_terms` go
    /// through `this`.
    ///
    /// Its fields, the properties it reads and writes: [`QUERIED_OBJECT_FIELDS`].
    pub fn get_queried_object_with(
        &self,
        this: &dyn QueryThis,
        state: &mut QueryState,
    ) -> Result<PhpValue, QueryError> {
        self.get_queried_object_body(this, state)
    }

    /// `get_queried_object_id()` (L4119): `$this->get_queried_object()` through `this`, then
    /// `state.queried_object_id ?? 0`.
    pub fn get_queried_object_id_with(
        &self,
        this: &dyn QueryThis,
        state: &mut QueryState,
    ) -> Result<PhpValue, QueryError> {
        self.get_queried_object_id_body(this, state)
    }

    /// `is_main_query()` (L4877): `$GLOBALS['wp_the_query'] === $this`, for `this`'s owner.
    pub fn is_main_query_with(&self, this: &dyn QueryThis, _state: &QueryState) -> bool {
        self.ports.request.is_main_query(&this.owner())
    }

    /// `$object->$name` of a property holding an object, as PHP reads it from outside: null (PHP warns) where the
    /// property is unset or holds anything but an object with that property set.
    pub(crate) fn object_property(
        &self,
        object: &Option<PhpValue>,
        name: &[u8],
    ) -> Result<PhpValue, QueryError> {
        match object {
            Some(value @ (PhpValue::Object { .. } | PhpValue::Custom { .. })) => {
                self.property_of(value, name)
            }
            _ => Ok(PhpValue::Null),
        }
    }

    /// `$this->meta_query->get_clauses()` in Rust: the meta query object's `clauses` as
    /// [`ObjectValues`](speedyspec_wp_query_contracts::ObjectValues) reads them, or PHP's `Error` where
    /// `meta_query` holds no object (`Call to a member function get_clauses() on false`).
    pub(crate) fn meta_clauses_of(&self, state: &QueryState) -> Result<PhpValue, QueryError> {
        match &state.meta_query {
            Some(PhpValue::Object { .. } | PhpValue::Custom { .. }) => {
                self.object_property(&state.meta_query, b"clauses")
            }
            other => Err(QueryError::Thrown {
                class: "Error".into(),
                message: format!(
                    "Call to a member function get_clauses() on {}",
                    value_name(other.as_ref().unwrap_or(&PhpValue::Null))
                ),
            }),
        }
    }

    /// `$this->tax_query->queries` in Rust.
    pub(crate) fn tax_queries_of(&self, state: &QueryState) -> Result<PhpValue, QueryError> {
        self.object_property(&state.tax_query, b"queries")
    }

    /// `$this->tax_query->queried_terms` in Rust.
    pub(crate) fn tax_queried_terms_of(&self, state: &QueryState) -> Result<PhpValue, QueryError> {
        self.object_property(&state.tax_query, b"queried_terms")
    }
}

impl QueryParser for QueryParserApi {
    fn init(&self, state: &mut QueryState) {
        self.init_with(&self.native(HookValue::Null), state);
    }

    fn init_query_flags(&self, state: &mut QueryState) {
        self.init_query_flags_with(&self.native(HookValue::Null), state);
    }

    fn fill_query_vars(&self, query_vars: &PhpValue) -> Result<PhpValue, QueryError> {
        self.fill_query_vars_with(&self.native(HookValue::Null), query_vars)
    }

    fn parse_query(
        &self,
        state: &mut QueryState,
        owner: &HookValue,
        query: &PhpValue,
    ) -> Result<(), QueryError> {
        self.parse_query_with(&self.native(owner.clone()), state, query)
    }

    fn parse_tax_query(
        &self,
        state: &mut QueryState,
        owner: &HookValue,
        query_vars: &mut PhpValue,
    ) -> Result<(), QueryError> {
        self.parse_tax_query_with(
            &self.native(owner.clone()),
            state,
            VarsRef::Given(query_vars),
        )
    }

    fn parse_search(
        &self,
        state: &mut QueryState,
        owner: &HookValue,
        query_vars: &mut PhpValue,
    ) -> Result<Vec<u8>, QueryError> {
        self.parse_search_with(
            &self.native(owner.clone()),
            state,
            VarsRef::Given(query_vars),
        )
    }

    fn parse_search_terms(
        &self,
        state: &mut QueryState,
        terms: &PhpValue,
    ) -> Result<PhpValue, QueryError> {
        self.parse_search_terms_with(&self.native(HookValue::Null), state, terms)
    }

    fn get_search_stopwords(&self, state: &mut QueryState) -> Result<PhpValue, QueryError> {
        self.get_search_stopwords_with(&self.native(HookValue::Null), state)
    }

    fn parse_search_order(
        &self,
        state: &QueryState,
        query_vars: &PhpValue,
    ) -> Result<Vec<u8>, QueryError> {
        // `parse_search_order_with()` over `VarsRef::Given`, without the copy a `&mut` would need: the body reads
        // the vars only and calls nothing on `$this`.
        let _ = state;
        self.parse_search_order_body(query_vars)
    }

    fn parse_orderby(
        &self,
        state: &mut QueryState,
        orderby: &PhpValue,
    ) -> Result<Option<Vec<u8>>, QueryError> {
        self.parse_orderby_with(&self.native(HookValue::Null), state, orderby)
    }

    fn parse_order(&self, order: &PhpValue) -> &'static str {
        self.parse_order_with(&self.native(HookValue::Null), order)
    }

    fn set_404(&self, state: &mut QueryState, owner: &HookValue) -> Result<(), QueryError> {
        self.set_404_with(&self.native(owner.clone()), state)
    }

    fn get(
        &self,
        state: &QueryState,
        query_var: &PhpValue,
        default_value: &PhpValue,
    ) -> Result<PhpValue, QueryError> {
        self.get_with(
            &self.native(HookValue::Null),
            state,
            query_var,
            default_value,
        )
    }

    fn set(
        &self,
        state: &mut QueryState,
        query_var: &PhpValue,
        value: PhpValue,
    ) -> Result<(), QueryError> {
        self.set_with(&self.native(HookValue::Null), state, query_var, value)
    }

    fn get_queried_object(&self, state: &mut QueryState) -> Result<PhpValue, QueryError> {
        self.get_queried_object_with(&self.native(HookValue::Null), state)
    }

    fn get_queried_object_id(&self, state: &mut QueryState) -> Result<PhpValue, QueryError> {
        self.get_queried_object_id_with(&self.native(HookValue::Null), state)
    }

    fn is_main_query(&self, owner: &HookValue) -> bool {
        self.ports.request.is_main_query(owner)
    }
}
