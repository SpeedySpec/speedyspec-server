//! `$this` as `WP_Query`'s parse methods call it ([`QueryThis`]), and [`NativeQuery`], the `$this` that runs every
//! method in Rust.

use speedyspec_php_serialize::{PhpValue, from_hook_value, to_hook_value};
use speedyspec_wp_hooks_contracts::{HasFilterResult, HookApi, HookName, HookValue};
use speedyspec_wp_query_contracts::{QueryError, QueryState};

use super::QueryParserApi;
use crate::cursor::QueryLoopApi;
use crate::run::QueryRunnerApi;

/// The error a run-side step answers on a `$this` that does not implement it: phase 2's implementors (the PHP
/// binding's, the tests' doubles) predate the run side, and the run side's own `$this`
/// ([`NativeQuery::with_runner`]) implements every step.
fn not_bound(method: &str) -> QueryError {
    QueryError::Type(format!(
        "WP_Query::{method}() is not bound on this $this: it needs the run side (NativeQuery::with_runner)"
    ))
}

/// WordPress's `&$query_vars` (`parse_tax_query()`, L1201): the vars it is given by reference, or, where WordPress
/// passes the property itself (`parse_query()`'s `$this->parse_tax_query( $query_vars )` at L987, on
/// `$query_vars = &$this->query_vars`), the state's own `query_vars`.
pub enum VarsRef<'a> {
    /// `$this->query_vars`, the state's own.
    Property,
    /// A value of the caller's, changed in place.
    Given(&'a mut PhpValue),
}

/// `$this` as `WP_Query`'s methods see it (Template Method): every method WordPress calls as `$this->method()`, so a
/// subclass's override runs where WordPress runs it, and not where PHP's short-circuit skips it.
///
/// [`QueryParserApi`]'s `*_with` methods are WordPress's method bodies; each calls the overridable steps through
/// `this`. [`NativeQuery`] answers each step with the body itself, so a query runs whole in Rust; the PHP binding
/// answers each by calling the method on the PHP object, which is the subclass's override when there is one.
///
/// Each step gets the state. A `$this` whose state lives apart from the object writes the state to the object before
/// handing it to PHP code ([`before_hook`](QueryThis::before_hook)) and reads it back after
/// ([`after_hook`](QueryThis::after_hook)), so a hook or override sees the properties as WordPress has set them by
/// then, and its changes reach the rest of the body.
pub trait QueryThis {
    /// `$this`, as the hooks WordPress fires with it receive it and as `is_main_query()` compares it.
    fn owner(&self) -> HookValue;

    /// Before a hook given `$this` runs: writes `state` to the object and publishes `given`, the by-reference
    /// query vars the running method holds (`None` where it holds none apart from the property).
    fn before_hook(&self, state: &QueryState, given: Option<&PhpValue>) -> Result<(), QueryError>;

    /// After that hook: reads the object back into `state`, and `given` back from the caller's variable, which a
    /// callback changes when it is the property itself (`get_posts()`'s `$query_vars = &$this->query_vars`).
    fn after_hook(
        &self,
        state: &mut QueryState,
        given: Option<&mut PhpValue>,
    ) -> Result<(), QueryError>;

    /// The body assigned `property` a new value whole (`$this->query_vars = array()` in `init()`, or `= $this->query`
    /// in `parse_query()`, L829-L831) rather than changing it in place: PHP then keeps none of the references the old
    /// value held, so a `$this` that writes the state back writes this property whole. Nothing by default.
    fn replaced(&self, property: &'static str) {
        let _ = property;
    }

    /// `$this->$to = $this->$from` (`parse_query()`'s `$this->query = $this->query_vars`, L833), called just before
    /// the body makes that assignment in `state`: PHP's copy shares the references `$from` holds, both ways, which
    /// the state cannot say. A `$this` whose state lives apart from a PHP object makes the copy on the object and
    /// reads it back, so the entries a plugin referenced stay shared between the two properties. Nothing by default.
    fn copied(
        &self,
        state: &mut QueryState,
        to: &'static str,
        from: &'static str,
    ) -> Result<(), QueryError> {
        let _ = (state, to, from);
        Ok(())
    }

    /// `$this->query = wp_parse_args( $query ); $this->query_vars = $this->query;` (L830-L831) where `$query` is an
    /// array, which `wp_parse_args()` hands on as it is, or an object, whose properties it hands on: whether this
    /// `$this` made the two assignments itself, from the caller's own value, so the references inside it are kept as
    /// PHP's copies keep them. `state` holds the parsed value in both on entry, and what the assignments left on
    /// return. `false` by default: the body assigns the parsed value.
    ///
    /// The body asks the formatting port first either way. For an array it offers this only where the port handed
    /// the array on unchanged, so the state already holds what the assignments leave. For an object the port's
    /// answer is not used when this answers `true`: `$this` reads the two properties back, `get_object_vars()` of the
    /// caller's object as `wp_parse_args()` reads them, whatever a port bound in the adapter's place would have
    /// answered.
    fn kept_argument(&self, state: &mut QueryState) -> Result<bool, QueryError> {
        let _ = state;
        Ok(false)
    }

    /// `$this->query_vars[ $query_var ] = $value` (`set()`, L1907) where `$value` is an array: whether this `$this`
    /// made the assignment itself, from the caller's own array, so the references inside it are kept. `false` by
    /// default: the body assigns the value it was given.
    fn kept_value(&self, state: &mut QueryState, query_var: &PhpValue) -> Result<bool, QueryError> {
        let _ = (state, query_var);
        Ok(false)
    }

    /// `$this->query_vars = $this->fill_query_vars( $this->query_vars )` (L836): whether this `$this` ran the whole
    /// statement itself. One does where a subclass overrides `fill_query_vars()`: PHP then keeps exactly the
    /// references the override's answer still holds (none, when it built a new array), which the answer's value
    /// cannot say. `false` by default: the body calls [`fill_query_vars`](QueryThis::fill_query_vars) and changes the
    /// vars in place.
    fn refilled(&self, state: &mut QueryState) -> Result<bool, QueryError> {
        let _ = state;
        Ok(false)
    }

    /// Before a `$this->` step the running method calls while it holds `given`, its by-reference query vars
    /// (`parse_search()`'s `$this->is_main_query()` and `$this->parse_search_terms()`): a `$this` whose steps run in
    /// PHP hands them to the caller's variable, which an override reaches when it is the property. Nothing by
    /// default.
    fn lend_vars(&self, given: &PhpValue) -> Result<(), QueryError> {
        let _ = given;
        Ok(())
    }

    /// After that step: reads `given` back from the caller's variable. Nothing by default.
    fn reclaim_vars(&self, given: &mut PhpValue) -> Result<(), QueryError> {
        let _ = given;
        Ok(())
    }

    /// Before a call to a port that may run PHP (decision 4's boundary): lends `state` to this `$this` for the call,
    /// so a port whose bound adapter runs PHP code (a plugin's callback reading `$GLOBALS['wp_query']`) can write
    /// the state to the object before it runs and read the object back after. A `$this` that lends takes the state
    /// and gives it back at [`reclaim_state`](QueryThis::reclaim_state), as the object then holds it. Nothing by
    /// default: a `$this` whose state lives in Rust alone has nothing to lend it to.
    fn lend_state(&self, state: &mut QueryState) {
        let _ = state;
    }

    /// After that call: `state` back, as the call left it. An error where the object could not be read back: the
    /// state is then the one lent, and the call that crossed fails with it.
    fn reclaim_state(&self, state: &mut QueryState) -> Result<(), QueryError> {
        let _ = state;
        Ok(())
    }

    /// `$this->init()` (L559), as `parse_query()` calls it (L829).
    fn init(&self, state: &mut QueryState) -> Result<(), QueryError>;

    /// `$this->fill_query_vars( $query_vars )` (L600), its answer as given.
    fn fill_query_vars(
        &self,
        state: &mut QueryState,
        query_vars: &PhpValue,
    ) -> Result<PhpValue, QueryError>;

    /// `$this->parse_tax_query( $query_vars )` (L1201), which changes `vars` by reference.
    fn parse_tax_query(&self, state: &mut QueryState, vars: VarsRef<'_>) -> Result<(), QueryError>;

    /// `$this->is_main_query()` (L4877), its answer read as a bool.
    fn is_main_query(&self, state: &mut QueryState) -> Result<bool, QueryError>;

    /// `$this->set_404()` (L1866).
    fn set_404(&self, state: &mut QueryState) -> Result<(), QueryError>;

    /// `$this->get( $query_var, $default_value )` (L1895), its answer as given. `default_value` is `None` where
    /// WordPress passes none (every call in `get_queried_object()`), so an override's own default applies.
    fn get(
        &self,
        state: &mut QueryState,
        query_var: &PhpValue,
        default_value: Option<&PhpValue>,
    ) -> Result<PhpValue, QueryError>;

    /// `$this->parse_search_terms( $terms )` (L1579), its answer as given.
    fn parse_search_terms(
        &self,
        state: &mut QueryState,
        terms: &PhpValue,
    ) -> Result<PhpValue, QueryError>;

    /// `$this->get_search_stopwords()` (L1615), its answer as given.
    fn get_search_stopwords(&self, state: &mut QueryState) -> Result<PhpValue, QueryError>;

    /// `$this->parse_query( $query )`; `query` is `None` where WordPress passes none, as `parse_query_vars()` calls
    /// it (L588), so an override's own default applies.
    fn parse_query(
        &self,
        state: &mut QueryState,
        query: Option<&PhpValue>,
    ) -> Result<(), QueryError>;

    /// `$this->get_queried_object()`, as `get_queried_object_id()` calls it (L4120), its answer as given.
    fn get_queried_object(&self, state: &mut QueryState) -> Result<PhpValue, QueryError>;

    /// `$this->meta_query->get_clauses()` (`parse_orderby()`, L1751): the meta query's compiled clauses.
    fn meta_clauses(&self, state: &mut QueryState) -> Result<PhpValue, QueryError>;

    /// `$this->tax_query->queries` (`parse_query()`, L989): the tax query's sanitized queries.
    fn tax_queries(&self, state: &mut QueryState) -> Result<PhpValue, QueryError>;

    /// `$this->tax_query->queried_terms` (`get_queried_object()`, L4050).
    fn tax_queried_terms(&self, state: &mut QueryState) -> Result<PhpValue, QueryError>;

    // The run side's steps (phase 3). Each is provided, failing as not bound, so a `$this` written for the parse
    // side alone still compiles; [`NativeQuery`] answers each with WordPress's body in Rust, and the PHP binding with
    // the PHP object's method.

    /// `$this->get_posts()`, as `query()` calls it (L4007), its answer as given.
    fn get_posts(&self, state: &mut QueryState) -> Result<PhpValue, QueryError> {
        let _ = state;
        Err(not_bound("get_posts"))
    }

    /// `$this->parse_search( $query_vars )` (L2299), which changes `vars` by reference: `get_posts()` passes its
    /// `$query_vars = &$this->query_vars`, so [`VarsRef::Property`].
    fn parse_search(
        &self,
        state: &mut QueryState,
        vars: VarsRef<'_>,
    ) -> Result<Vec<u8>, QueryError> {
        let _ = (state, vars);
        Err(not_bound("parse_search"))
    }

    /// `$this->parse_search_order( $query_vars )` (L2557), its answer as bytes.
    fn parse_search_order(
        &self,
        state: &mut QueryState,
        vars: VarsRef<'_>,
    ) -> Result<Vec<u8>, QueryError> {
        let _ = (state, vars);
        Err(not_bound("parse_search_order"))
    }

    /// `$this->parse_orderby( $orderby )` (L2535, L2546), `None` for its `false`.
    fn parse_orderby(
        &self,
        state: &mut QueryState,
        orderby: &PhpValue,
    ) -> Result<Option<Vec<u8>>, QueryError> {
        let _ = (state, orderby);
        Err(not_bound("parse_orderby"))
    }

    /// `$this->parse_order( $order )` (L2509, L2526), its answer as given.
    fn parse_order(
        &self,
        state: &mut QueryState,
        order: &PhpValue,
    ) -> Result<PhpValue, QueryError> {
        let _ = (state, order);
        Err(not_bound("parse_order"))
    }

    /// `$this->set( $query_var, $value )` (`get_posts()`'s `post_type` and `posts_per_page`).
    fn set(
        &self,
        state: &mut QueryState,
        query_var: &PhpValue,
        value: PhpValue,
    ) -> Result<(), QueryError> {
        let _ = (state, query_var, value);
        Err(not_bound("set"))
    }

    /// `$this->generate_cache_key( $query_vars, $new_request )` (L3287), its answer as bytes.
    fn generate_cache_key(
        &self,
        state: &mut QueryState,
        args: &PhpValue,
        sql: &[u8],
    ) -> Result<Vec<u8>, QueryError> {
        let _ = (state, args, sql);
        Err(not_bound("generate_cache_key"))
    }

    /// `$this->meta_query = new WP_Meta_Query(); $this->meta_query->parse_query_vars( $query_vars );` (L1963-L1964).
    fn new_meta_query(&self, state: &mut QueryState, vars: &PhpValue) -> Result<(), QueryError> {
        let _ = (state, vars);
        Err(not_bound("meta_query->parse_query_vars"))
    }

    /// `$this->meta_query->get_sql( 'post', $wpdb->posts, 'ID', $this )` (L2503), `table` the posts table: its
    /// answer as given.
    fn meta_sql(&self, state: &mut QueryState, table: &[u8]) -> Result<PhpValue, QueryError> {
        let _ = (state, table);
        Err(not_bound("meta_query->get_sql"))
    }

    /// `$this->meta_query->queries` (L2406, L2502).
    fn meta_queries(&self, state: &mut QueryState) -> Result<PhpValue, QueryError> {
        let _ = state;
        Err(not_bound("meta_query->queries"))
    }

    /// `new WP_Date_Query( $args )` (L2155, L2162): the object `get_posts()` stores in `$this->date_query`.
    fn new_date_query(&self, args: &PhpValue) -> Result<PhpValue, QueryError> {
        let _ = args;
        Err(not_bound("new WP_Date_Query"))
    }

    /// `$this->date_query->get_sql()` (L2156, L2163) of `date_query`, the object held, its answer as bytes.
    fn date_sql(&self, date_query: &PhpValue) -> Result<Vec<u8>, QueryError> {
        let _ = date_query;
        Err(not_bound("date_query->get_sql"))
    }

    /// `$this->tax_query->get_sql( $wpdb->posts, 'ID' )` (L2318), its answer as given.
    fn tax_sql(&self, state: &mut QueryState) -> Result<PhpValue, QueryError> {
        let _ = state;
        Err(not_bound("tax_query->get_sql"))
    }

    // The loop, postdata and conditionals' steps (phase 4). Each is provided, failing as not bound, so a `$this`
    // written before them still compiles; [`NativeQuery::with_loop`] answers each with WordPress's body in Rust, and
    // the PHP binding with the PHP object's method.

    /// `$this->next_post()`, as `the_post()` calls it (L3838), its answer as given.
    fn next_post(&self, state: &mut QueryState) -> Result<PhpValue, QueryError> {
        let _ = state;
        Err(not_bound("next_post"))
    }

    /// `$this->next_comment()`, as `the_comment()` calls it (L3940), its answer as given.
    fn next_comment(&self, state: &mut QueryState) -> Result<PhpValue, QueryError> {
        let _ = state;
        Err(not_bound("next_comment"))
    }

    /// `$this->rewind_posts()`, as `have_posts()` calls it at the end of the loop (L3885).
    fn rewind_posts(&self, state: &mut QueryState) -> Result<(), QueryError> {
        let _ = state;
        Err(not_bound("rewind_posts"))
    }

    /// `$this->rewind_comments()`, as `have_comments()` calls it at the end of the comment loop (L3967).
    fn rewind_comments(&self, state: &mut QueryState) -> Result<(), QueryError> {
        let _ = state;
        Err(not_bound("rewind_comments"))
    }

    /// `$this->setup_postdata( $post )`, as `the_post()` (L3857) and `reset_postdata()` (L5158) call it, its answer
    /// read as a bool (neither caller reads it otherwise).
    fn setup_postdata(&self, state: &mut QueryState, post: &PhpValue) -> Result<bool, QueryError> {
        let _ = (state, post);
        Err(not_bound("setup_postdata"))
    }

    /// `$this->generate_postdata( $post )`, as `setup_postdata()` calls it (L4912): its answer as given, `false` or
    /// the `compact()` array, or whatever an override answers.
    fn generate_postdata(
        &self,
        state: &mut QueryState,
        post: &PhpValue,
    ) -> Result<PhpValue, QueryError> {
        let _ = (state, post);
        Err(not_bound("generate_postdata"))
    }

    /// `$this->query( $query )`, as `__construct()` calls it for a query that is not empty (L4137), its answer as
    /// given.
    fn query(&self, state: &mut QueryState, query: &PhpValue) -> Result<PhpValue, QueryError> {
        let _ = (state, query);
        Err(not_bound("query"))
    }

    /// `$this->{$name}( ...$args )` of one of the 31 `is_*()` methods or `is_main_query()`, as query.php's
    /// conditional functions call it on `$wp_query`: its answer as given (an override may answer a value that is not
    /// a bool, and the function returns it as it is).
    fn conditional(
        &self,
        state: &mut QueryState,
        name: &str,
        args: &[PhpValue],
    ) -> Result<PhpValue, QueryError> {
        let _ = (state, args);
        Err(not_bound(name))
    }

    /// `$this->is_home()`, as `is_front_page()` calls it (L4530), its answer read as a bool.
    fn is_home(&self, state: &mut QueryState) -> Result<bool, QueryError> {
        let _ = state;
        Err(not_bound("is_home"))
    }

    /// `$this->is_page( $page )`, as `is_front_page()` (L4533) and `is_privacy_policy()` (L4576) call it, or
    /// `$this->is_page()` (`page` `None`, so an override's own default applies), as `generate_postdata()` does
    /// (L4987): its answer read as a bool.
    fn is_page(&self, state: &mut QueryState, page: Option<&PhpValue>) -> Result<bool, QueryError> {
        let _ = (state, page);
        Err(not_bound("is_page"))
    }

    /// `$this->is_single( $post )`, or `$this->is_single()` (`post` `None`) as `generate_postdata()` calls it
    /// (L4987): its answer read as a bool.
    fn is_single(
        &self,
        state: &mut QueryState,
        post: Option<&PhpValue>,
    ) -> Result<bool, QueryError> {
        let _ = (state, post);
        Err(not_bound("is_single"))
    }

    /// `$this->is_feed( $feeds )`, or `$this->is_feed()` (`feeds` `None`) as `generate_postdata()` calls it
    /// (L4989): its answer read as a bool.
    fn is_feed(
        &self,
        state: &mut QueryState,
        feeds: Option<&PhpValue>,
    ) -> Result<bool, QueryError> {
        let _ = (state, feeds);
        Err(not_bound("is_feed"))
    }

    /// `$this->is_random()`, as the random-content functions call it, its answer as a bool (the method is typed
    /// `: bool`).
    fn is_random(&self, state: &mut QueryState) -> Result<bool, QueryError> {
        let _ = state;
        Err(not_bound("is_random"))
    }

    /// `$this->is_tax( ...$args )`, as the random-content functions call it (`args` as they pass them, so an
    /// override's own defaults apply to the rest): its answer read as a bool.
    fn is_tax(&self, state: &mut QueryState, args: &[PhpValue]) -> Result<bool, QueryError> {
        let _ = (state, args);
        Err(not_bound("is_tax"))
    }

    /// `$this->is_search()`, as the random-content functions call it, its answer read as a bool.
    fn is_search(&self, state: &mut QueryState) -> Result<bool, QueryError> {
        let _ = state;
        Err(not_bound("is_search"))
    }

    /// `$this->is_404()`, as `wp_old_slug_redirect()` calls it on `$wp_query`, its answer read as a bool.
    fn is_404(&self, state: &mut QueryState) -> Result<bool, QueryError> {
        let _ = state;
        Err(not_bound("is_404"))
    }

    /// `$this->is_embed()`, as `wp_old_slug_redirect()` calls it, its answer read as a bool.
    fn is_embed(&self, state: &mut QueryState) -> Result<bool, QueryError> {
        let _ = state;
        Err(not_bound("is_embed"))
    }

    /// `$this->get_queried_object_id()` (L4119), as the global `get_queried_object_id()` (query.php L59-L62) runs it
    /// where `$GLOBALS['wp_query']` holds this query (`generate_postdata()`, L4987): its answer as given, so a
    /// subclass's override runs.
    fn get_queried_object_id(&self, state: &mut QueryState) -> Result<PhpValue, QueryError> {
        let _ = state;
        Err(not_bound("get_queried_object_id"))
    }

    /// `$GLOBALS['wp_query']->get_queried_object_id()` (query.php L59-L62) where the global holds a query that is not
    /// this one (`generate_postdata()` calls the global function, L4987): its answer as given. A `$this` whose objects
    /// live in PHP runs the method on that object, its class's override included; [`NativeQuery`] holds no other
    /// query, and answers for a plain value as [`NativeQuery`]'s documentation says.
    fn global_queried_object_id(&self, query: &PhpValue) -> Result<PhpValue, QueryError> {
        let _ = query;
        Err(not_bound("get_queried_object_id"))
    }

    /// Whether `value`, as a PHP global holds it, is this query's own object (`$GLOBALS['wp_query'] === $this`), by
    /// identity alone: either way the global function's call is dispatched, through
    /// [`get_queried_object_id`](QueryThis::get_queried_object_id) for this query (so an override of it runs) and
    /// [`global_queried_object_id`](QueryThis::global_queried_object_id) for another. By default, whether it is the
    /// [`owner`](QueryThis::owner) read back as a PHP value: a Rust-only world has no object identity but the value's,
    /// so two equal plain values both count as this query. A `$this` whose object lives in PHP answers by the object's
    /// identity.
    fn is_this(&self, value: &PhpValue) -> bool {
        from_hook_value(&self.owner()).is_ok_and(|owner| owner == *value)
    }
}

/// A port call that may run PHP, as a decision-4 boundary: `this` holds `state` for the call
/// ([`QueryThis::lend_state`]) and gives it back after, whatever the call answered. `call` must not need `state`:
/// the arguments it passes are read before. A failed read-back fails a call that answered.
pub(crate) fn across<T>(
    this: &dyn QueryThis,
    state: &mut QueryState,
    call: impl FnOnce() -> Result<T, QueryError>,
) -> Result<T, QueryError> {
    this.lend_state(state);
    let out = call();
    let back = this.reclaim_state(state);
    out.and_then(|answer| back.map(|()| answer))
}

/// Whether any of `names` (or `all`) has a callback, as `has_filter()` answers it: nothing is counted as fired.
pub(crate) fn any_hooked(hooks: &dyn HookApi, names: &[&str]) -> Result<bool, QueryError> {
    for name in names.iter().copied().chain(["all"]) {
        let hooked = hooks
            .has_filter(&HookName::from(name), None, None)
            .map_err(crate::hooks::hook_error)?;
        if !matches!(hooked, HasFilterResult::No) {
            return Ok(true);
        }
    }
    Ok(false)
}

/// A call that fires `names` without `$this` (decision 4's boundary for a hook): where any of them has a callback
/// (`all` included), a callback may read `$GLOBALS['wp_query']`, so `this` writes the state to the object first
/// and reads it back after, also when the call fails.
pub(crate) fn hooked_call<T>(
    this: &dyn QueryThis,
    state: &mut QueryState,
    hooks: &dyn HookApi,
    names: &[&str],
    call: impl FnOnce() -> Result<T, QueryError>,
) -> Result<T, QueryError> {
    if !any_hooked(hooks, names)? {
        return call();
    }
    this.before_hook(state, None)?;
    let out = call();
    let read = this.after_hook(state, None);
    let out = out?;
    read?;
    Ok(out)
}

/// Every hook `get_option( $name )` can reach for a callback to see (RC2 option.php): `pre_option_{$name}` and the
/// generic `pre_option`; `wp_load_alloptions()`'s `pre_wp_load_alloptions`, `wp_autoload_values_to_autoload`,
/// `pre_cache_alloptions` and `alloptions`; wpdb's own `query` filter where the read reaches the table; then
/// `default_option_{$name}` and `option_{$name}`. A deprecated name (`blacklist_keys`, `comment_whitelist`) raises
/// `_deprecated_argument()` (`deprecated_argument_run`, `deprecated_argument_trigger_error`) and reads its
/// replacement instead. A read is a boundary unless none of them (nor `all`) is hooked.
pub(crate) fn option_hooks(name: &str) -> Vec<String> {
    let replacement = match name {
        "blacklist_keys" => Some("disallowed_keys"),
        "comment_whitelist" => Some("comment_previously_approved"),
        _ => None,
    };
    if let Some(replacement) = replacement {
        let mut hooks = vec![
            "deprecated_argument_run".to_owned(),
            "deprecated_argument_trigger_error".to_owned(),
        ];
        hooks.extend(option_hooks(replacement));
        return hooks;
    }
    vec![
        format!("pre_option_{name}"),
        "pre_option".to_owned(),
        "pre_wp_load_alloptions".to_owned(),
        "wp_autoload_values_to_autoload".to_owned(),
        "pre_cache_alloptions".to_owned(),
        "alloptions".to_owned(),
        "query".to_owned(),
        format!("default_option_{name}"),
        format!("option_{name}"),
    ]
}

/// What hands a query's state to its PHP object around a hook given `$this` ([`NativeQuery::exposed`]).
pub trait QueryExposure {
    /// Writes `state` to the object, and publishes `given`, the by-reference query vars the running method holds.
    fn write(&self, state: &QueryState, given: Option<&PhpValue>) -> Result<(), QueryError>;

    /// Reads the object back into `state`, and `given` back from the caller's variable.
    fn read(&self, state: &mut QueryState, given: Option<&mut PhpValue>) -> Result<(), QueryError>;
}

/// The `$this` of a `WP_Query` no subclass changes: each step is WordPress's own body, in Rust, and a hook given
/// `$this` reads nothing back (unless [`exposed`](NativeQuery::exposed)).
///
/// It holds no query but its own. Where the global `$wp_query` holds another one
/// ([`global_queried_object_id`](QueryThis::global_queried_object_id)), a plain `WP_Query` object (a
/// [`PhpValue::Object`] of that class, which is how a Rust-only world, the [`Globals`](speedyspec_wp_query_contracts::Globals)
/// port's in-memory neutral, holds `new WP_Query()`) carries no state it could run, so it stands for a fresh query:
/// `get_queried_object_id()` runs on the declared defaults. A live object is the PHP binding's to dispatch on.
pub struct NativeQuery<'a> {
    api: &'a QueryParserApi,
    owner: HookValue,
    exposure: Option<&'a dyn QueryExposure>,
    runner: Option<&'a QueryRunnerApi>,
    surface: Option<&'a QueryLoopApi>,
}

impl<'a> NativeQuery<'a> {
    /// `api`'s steps, with `owner` as `$this` for the hooks and `is_main_query()`.
    pub fn new(api: &'a QueryParserApi, owner: HookValue) -> Self {
        NativeQuery {
            api,
            owner,
            exposure: None,
            runner: None,
            surface: None,
        }
    }

    /// The same `$this`, also able to run the loop, postdata and conditionals' bodies: [`with_runner`] holds only
    /// the parse and run sides.
    ///
    /// [`with_runner`]: NativeQuery::with_runner
    pub fn with_loop(mut self, surface: &'a QueryLoopApi) -> Self {
        self.surface = Some(surface);
        self
    }

    /// The loop, or the error a step answers without it.
    fn surface(&self, method: &str) -> Result<&'a QueryLoopApi, QueryError> {
        self.surface.ok_or_else(|| not_bound(method))
    }

    /// A property conditional's answer read as a bool.
    fn flag(&self, state: &QueryState, name: &str) -> Result<bool, QueryError> {
        crate::conditionals::property_conditional(state, name)
            .unwrap_or_else(|| Err(not_bound(name)))
            .map(|answer| crate::php::truthy(&answer))
    }

    /// The same `$this`, also able to run the run side's bodies (`get_posts()`, `generate_cache_key()`, the meta,
    /// date and tax query steps): [`new`](NativeQuery::new) holds only the parser.
    pub fn with_runner(mut self, runner: &'a QueryRunnerApi) -> Self {
        self.runner = Some(runner);
        self
    }

    /// The run side, or the error a step answers without it.
    fn runner(&self, method: &str) -> Result<&'a QueryRunnerApi, QueryError> {
        self.runner.ok_or_else(|| not_bound(method))
    }

    /// The same, with `exposure` handing the state to the object around each hook given `$this`.
    pub fn exposed(mut self, exposure: &'a dyn QueryExposure) -> Self {
        self.exposure = Some(exposure);
        self
    }
}

impl QueryThis for NativeQuery<'_> {
    fn owner(&self) -> HookValue {
        self.owner.clone()
    }

    fn before_hook(&self, state: &QueryState, given: Option<&PhpValue>) -> Result<(), QueryError> {
        match self.exposure {
            Some(exposure) => exposure.write(state, given),
            None => Ok(()),
        }
    }

    fn after_hook(
        &self,
        state: &mut QueryState,
        given: Option<&mut PhpValue>,
    ) -> Result<(), QueryError> {
        match self.exposure {
            Some(exposure) => exposure.read(state, given),
            None => Ok(()),
        }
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
        self.api.meta_clauses_of(state)
    }

    fn tax_queries(&self, state: &mut QueryState) -> Result<PhpValue, QueryError> {
        self.api.tax_queries_of(state)
    }

    fn tax_queried_terms(&self, state: &mut QueryState) -> Result<PhpValue, QueryError> {
        self.api.tax_queried_terms_of(state)
    }

    fn get_posts(&self, state: &mut QueryState) -> Result<PhpValue, QueryError> {
        self.runner("get_posts")?.get_posts_with(self, state)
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
        self.runner("generate_cache_key")?
            .generate_cache_key_with(self, state, args, sql)
    }

    fn new_meta_query(&self, state: &mut QueryState, vars: &PhpValue) -> Result<(), QueryError> {
        self.runner("meta_query->parse_query_vars")?
            .new_meta_query_of(state, vars)
    }

    fn meta_sql(&self, state: &mut QueryState, table: &[u8]) -> Result<PhpValue, QueryError> {
        self.runner("meta_query->get_sql")?
            .meta_sql_of(self, state, table)
    }

    fn meta_queries(&self, state: &mut QueryState) -> Result<PhpValue, QueryError> {
        self.runner("meta_query->queries")?.meta_queries_of(state)
    }

    fn new_date_query(&self, args: &PhpValue) -> Result<PhpValue, QueryError> {
        self.runner("new WP_Date_Query")?.new_date_query_of(args)
    }

    fn date_sql(&self, date_query: &PhpValue) -> Result<Vec<u8>, QueryError> {
        self.runner("date_query->get_sql")?
            .date_sql_of(self, date_query)
    }

    fn tax_sql(&self, state: &mut QueryState) -> Result<PhpValue, QueryError> {
        self.runner("tax_query->get_sql")?.tax_sql_of(state)
    }

    fn next_post(&self, state: &mut QueryState) -> Result<PhpValue, QueryError> {
        self.surface("next_post")?.next_post_with(self, state)
    }

    fn next_comment(&self, state: &mut QueryState) -> Result<PhpValue, QueryError> {
        self.surface("next_comment")?.next_comment_with(self, state)
    }

    fn rewind_posts(&self, state: &mut QueryState) -> Result<(), QueryError> {
        self.surface("rewind_posts")?.rewind_posts_with(self, state)
    }

    fn rewind_comments(&self, state: &mut QueryState) -> Result<(), QueryError> {
        self.surface("rewind_comments")?
            .rewind_comments_with(self, state)
    }

    fn setup_postdata(&self, state: &mut QueryState, post: &PhpValue) -> Result<bool, QueryError> {
        self.surface("setup_postdata")?
            .setup_postdata_with(self, state, post)
    }

    fn generate_postdata(
        &self,
        state: &mut QueryState,
        post: &PhpValue,
    ) -> Result<PhpValue, QueryError> {
        Ok(self
            .surface("generate_postdata")?
            .generate_postdata_with(self, state, post)?
            .map_or(PhpValue::Bool(false), |elements| elements.compact()))
    }

    fn query(&self, state: &mut QueryState, query: &PhpValue) -> Result<PhpValue, QueryError> {
        self.runner("query")?.query_with(self, state, query)
    }

    fn conditional(
        &self,
        state: &mut QueryState,
        name: &str,
        args: &[PhpValue],
    ) -> Result<PhpValue, QueryError> {
        self.surface(name)?
            .conditional_with(self, state, name, args)
    }

    fn is_home(&self, state: &mut QueryState) -> Result<bool, QueryError> {
        self.flag(state, "is_home")
    }

    fn is_page(&self, state: &mut QueryState, page: Option<&PhpValue>) -> Result<bool, QueryError> {
        let blank = PhpValue::Str(Vec::new());
        self.surface("is_page")?
            .is_page_with(self, state, page.unwrap_or(&blank))
    }

    fn is_single(
        &self,
        state: &mut QueryState,
        post: Option<&PhpValue>,
    ) -> Result<bool, QueryError> {
        let blank = PhpValue::Str(Vec::new());
        self.surface("is_single")?
            .is_single_with(self, state, post.unwrap_or(&blank))
    }

    fn is_feed(
        &self,
        state: &mut QueryState,
        feeds: Option<&PhpValue>,
    ) -> Result<bool, QueryError> {
        let blank = PhpValue::Str(Vec::new());
        self.surface("is_feed")?
            .is_feed_with(self, state, feeds.unwrap_or(&blank))
    }

    fn is_random(&self, state: &mut QueryState) -> Result<bool, QueryError> {
        self.flag(state, "is_random")
    }

    fn is_tax(&self, state: &mut QueryState, args: &[PhpValue]) -> Result<bool, QueryError> {
        let blank = PhpValue::Str(Vec::new());
        self.surface("is_tax")?.is_tax_with(
            self,
            state,
            args.first().unwrap_or(&blank),
            args.get(1).unwrap_or(&blank),
        )
    }

    fn is_search(&self, state: &mut QueryState) -> Result<bool, QueryError> {
        self.flag(state, "is_search")
    }

    fn is_404(&self, state: &mut QueryState) -> Result<bool, QueryError> {
        self.flag(state, "is_404")
    }

    fn is_embed(&self, state: &mut QueryState) -> Result<bool, QueryError> {
        self.flag(state, "is_embed")
    }

    fn get_queried_object_id(&self, state: &mut QueryState) -> Result<PhpValue, QueryError> {
        self.api.get_queried_object_id_with(self, state)
    }

    fn global_queried_object_id(&self, query: &PhpValue) -> Result<PhpValue, QueryError> {
        match query {
            PhpValue::Object { class, .. }
                if !self.api.ports().objects.instance_of(query, "WP_Query") =>
            {
                return Err(QueryError::Thrown {
                    class: "Error".into(),
                    message: format!("Call to undefined method {class}::get_queried_object_id()"),
                });
            }
            PhpValue::Object { .. } => {}
            _ => {
                return Err(QueryError::Type(
                    "get_queried_object_id() on a query only PHP holds runs in the PHP binding"
                        .into(),
                ));
            }
        }
        let fresh = NativeQuery::new(self.api, to_hook_value(query));
        self.api
            .get_queried_object_id_with(&fresh, &mut QueryState::default())
    }
}
