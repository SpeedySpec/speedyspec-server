//! `get_posts()` from its start to the singular vars (class-wp-query.php L1928-L2187): `$this->parse_query()`, the
//! `pre_get_posts` action, the refill through the alias, `wp_allow_query_attachment_by_filename`, the meta query
//! and the hash, the deprecated `caller_get_posts`, the defaults, `fields`, and the date and title conditions.
//!
//! `$query_vars = &$this->query_vars` (L1947) is the state's own `query_vars`: every read and write here is PHP's
//! offset read and write of whatever it holds ([`read`], [`write`]), so a hook given `$this` that changes
//! `$q->query_vars` changes what the rest of the body reads. The helpers here are the run side's shared ones: the
//! query var reads and writes, `$wpdb->prepare()`, `get_option()` and the filters, given `$this` or not.

use speedyspec_php_serialize::{PhpKey, PhpValue, from_hook_value, to_hook_value};
use speedyspec_wp_hooks_contracts::{Count, HookName};
use speedyspec_wp_query_contracts::{ObjectStrings, QueryError, QueryState};

use super::QueryRunnerApi;
use super::build::Build;
use crate::date::get_option;
use crate::hooks::hook_error;
use crate::parse::vars::{empty, isset, read, write};
use crate::parse::{QueryThis, across, hooked_call, option_hooks, query_vars_hash};
use crate::php::cast::{absint, int_cast, is_scalar};
use crate::php::sprintf::sprintf;
use crate::php::strings::{stripslashes, trim_chars};
use crate::php::{identical, list, loosely_equal, string, string_arg, to_array, truthy};
use crate::walk::interpolate;

/// `$query_vars`: `&$this->query_vars` makes an unset property null.
pub(super) fn vars(state: &mut QueryState) -> &mut PhpValue {
    state.query_vars.get_or_insert(PhpValue::Null)
}

/// A flag's truth: an unset property reads as null.
pub(super) fn on(slot: &Option<PhpValue>) -> bool {
    slot.as_ref().is_some_and(truthy)
}

/// `get_posts()`'s `caller_get_posts` notice (L1990), before `__()`.
const CALLER_GET_POSTS: &str = "%1$s is deprecated. Use %2$s instead.";

/// The `??=` defaults of L2000-L2004, in order.
const DEFAULTS: [(&str, bool); 5] = [
    ("ignore_sticky_posts", false),
    ("suppress_filters", false),
    ("cache_results", true),
    ("update_post_term_cache", true),
    ("update_menu_item_cache", false),
];

/// The time vars of L2122-L2148 and the date query keys they become, in order; the first three are compared to
/// `''` strictly, the rest read for their truth.
const DATE_VARS: [(&str, &str); 7] = [
    ("hour", "hour"),
    ("minute", "minute"),
    ("second", "second"),
    ("year", "year"),
    ("monthnum", "monthnum"),
    ("w", "week"),
    ("day", "day"),
];

/// The `m` parts after the year (L2100-L2114): the length `m` must exceed, the SQL and the offset of the two digits.
const M_PARTS: [(usize, &str, usize); 5] = [
    (5, "MONTH", 4),
    (7, "DAYOFMONTH", 6),
    (9, "HOUR", 8),
    (11, "MINUTE", 10),
    (13, "SECOND", 12),
];

/// `substr( $string, $offset, $length )` of bytes, for a non-negative offset and length: `''` past the end.
pub(super) fn substr(bytes: &[u8], offset: usize, length: usize) -> Vec<u8> {
    let start = offset.min(bytes.len());
    let end = offset.saturating_add(length).min(bytes.len());
    bytes[start..end].to_vec()
}

/// A filter's answer as a PHP value.
pub(super) fn from_filter(
    hook: &str,
    value: &speedyspec_wp_hooks_contracts::HookValue,
) -> Result<PhpValue, QueryError> {
    from_hook_value(value).map_err(|_| {
        QueryError::Hook(format!(
            "the {hook} filter answered a value that is not PHP's"
        ))
    })
}

impl QueryRunnerApi {
    /// `(string)` of objects, through the parser's port.
    pub(super) fn strings(&self) -> &dyn ObjectStrings {
        &*self.ports.parser.strings
    }

    /// `$wpdb->posts`.
    pub(super) fn posts_table(&self) -> Vec<u8> {
        self.ports.parser.wpdb.table_name("posts").into_bytes()
    }

    /// `"$value"`, as concatenation makes it.
    pub(super) fn text(&self, value: &PhpValue) -> Result<Vec<u8>, QueryError> {
        interpolate(self.strings(), value)
    }

    /// `$query_vars[ $name ]`.
    pub(super) fn qv(&self, state: &mut QueryState, name: &str) -> Result<PhpValue, QueryError> {
        read(vars(state), &string(name))
    }

    /// `$query_vars[ $name ] = $value`.
    pub(super) fn set_qv(
        &self,
        state: &mut QueryState,
        name: &str,
        value: PhpValue,
    ) -> Result<(), QueryError> {
        write(
            &*self.ports.parser.strings,
            vars(state),
            &string(name),
            value,
        )
    }

    /// `isset( $query_vars[ $name ] )`.
    pub(super) fn qv_isset(&self, state: &mut QueryState, name: &str) -> Result<bool, QueryError> {
        isset(vars(state), &string(name))
    }

    /// `empty( $query_vars[ $name ] )`.
    pub(super) fn qv_empty(&self, state: &mut QueryState, name: &str) -> Result<bool, QueryError> {
        empty(vars(state), &string(name))
    }

    /// `$query_vars[ $name ] ??= $value`.
    fn qv_default(
        &self,
        state: &mut QueryState,
        name: &str,
        value: PhpValue,
    ) -> Result<(), QueryError> {
        if !self.qv_isset(state, name)? {
            self.set_qv(state, name, value)?;
        }
        Ok(())
    }

    /// `$wpdb->prepare( $query, ...$args )`: the SQL, or `''` where wpdb answers null (`$where .= null`).
    pub(super) fn prepare(&self, query: &[u8], args: &[PhpValue]) -> Vec<u8> {
        let args: Vec<_> = args.iter().map(to_hook_value).collect();
        self.ports
            .parser
            .wpdb
            .prepare(Some(query), &args)
            .unwrap_or_default()
    }

    /// `$wpdb->prepare( $query, array( $value ) )`: the value wrapped, so an array is one argument (queried as 0)
    /// rather than the argument list.
    pub(super) fn prepare_wrapped(&self, query: &[u8], value: PhpValue) -> Vec<u8> {
        self.prepare(query, &[list(vec![value])])
    }

    /// `get_option( $name )`.
    pub(super) fn option(&self, name: &str) -> Result<PhpValue, QueryError> {
        get_option(&*self.ports.parser.options, name)
    }

    /// `apply_filters_ref_array( $hook, array( $value, ...$args, &$this ) )` (or `apply_filters( $hook, $value,
    /// ...$args, $this )`, the same for an object): skipped when nothing is hooked (`all` included); `this` writes the
    /// state to the object first and reads it back after, also when a callback throws.
    pub(super) fn filter_this(
        &self,
        this: &dyn QueryThis,
        state: &mut QueryState,
        hook: &str,
        value: &PhpValue,
        args: &[PhpValue],
    ) -> Result<PhpValue, QueryError> {
        let mut hook_args: Vec<_> = args.iter().map(to_hook_value).collect();
        hook_args.push(this.owner());
        self.filter_given(this, state, hook, value, hook_args)
    }

    /// `apply_filters( $hook, $value, ...$args )` where `args` holds `$this` where WordPress puts it (`split_the_query`
    /// passes it second, L3428): as [`filter_this`](Self::filter_this), skipped when nothing is hooked, with the
    /// state written to the object first and read back after.
    pub(super) fn filter_given(
        &self,
        this: &dyn QueryThis,
        state: &mut QueryState,
        hook: &str,
        value: &PhpValue,
        args: Vec<speedyspec_wp_hooks_contracts::HookValue>,
    ) -> Result<PhpValue, QueryError> {
        let name = HookName::from(hook);
        let hooks = &*self.ports.parser.hooks;
        if hooks
            .skip_if_empty(&name, Count::Filters)
            .map_err(hook_error)?
        {
            return Ok(value.clone());
        }
        this.before_hook(state, None)?;
        let filtered = hooks
            .apply_filters(&name, to_hook_value(value), args)
            .map_err(hook_error);
        let read = this.after_hook(state, None);
        let filtered = filtered?;
        read?;
        from_filter(hook, &filtered)
    }

    /// `get_option( $name )` as a decision-4 boundary: where `pre_option_{name}`, the generic `pre_option`,
    /// `default_option_{name}` or `option_{name}` is hooked (`all` included), a callback may read
    /// `$GLOBALS['wp_query']`, so `this` writes the state to the object first and reads it back after. The options
    /// port fires them, as WordPress's `get_option()` does.
    pub(super) fn option_this(
        &self,
        this: &dyn QueryThis,
        state: &mut QueryState,
        name: &str,
    ) -> Result<PhpValue, QueryError> {
        let hooks = option_hooks(name);
        let names: Vec<&str> = hooks.iter().map(String::as_str).collect();
        hooked_call(this, state, &*self.ports.parser.hooks, &names, || {
            self.option(name)
        })
    }

    /// A statement through wpdb, whose own `query` filter is a decision-4 boundary: where it is hooked (`all`
    /// included), `this` writes the state to the object first and reads it back after.
    pub(super) fn statement<T>(
        &self,
        this: &dyn QueryThis,
        state: &mut QueryState,
        call: impl FnOnce() -> Result<T, QueryError>,
    ) -> Result<T, QueryError> {
        hooked_call(this, state, &*self.ports.parser.hooks, &["query"], call)
    }

    /// `apply_filters( $hook, $value )` of a filter not given `$this` (decision 4): where it is hooked, a callback
    /// may read `$GLOBALS['wp_query']`, so `this` writes the state to the object first and reads it back after.
    pub(super) fn filter_unbound(
        &self,
        this: &dyn QueryThis,
        state: &mut QueryState,
        hook: &str,
        value: &PhpValue,
    ) -> Result<PhpValue, QueryError> {
        let name = HookName::from(hook);
        let hooks = &*self.ports.parser.hooks;
        if hooks
            .skip_if_empty(&name, Count::Filters)
            .map_err(hook_error)?
        {
            return Ok(value.clone());
        }
        this.before_hook(state, None)?;
        let filtered = hooks
            .apply_filters(&name, to_hook_value(value), Vec::new())
            .map_err(hook_error);
        let read = this.after_hook(state, None);
        let filtered = filtered?;
        read?;
        from_filter(hook, &filtered)
    }

    /// L1931-L1971: `$this->parse_query()`, `pre_get_posts` with `$this`, the vars refilled through the alias, the
    /// attachment filename filter (then `remove_all_filters()` of it), the meta query, and `query_vars_changed` where
    /// the hash moved.
    pub(super) fn start(
        &self,
        this: &dyn QueryThis,
        state: &mut QueryState,
    ) -> Result<(), QueryError> {
        this.parse_query(state, None)?;
        self.parser.action(this, state, "pre_get_posts", None)?;
        // `$query_vars = &$this->query_vars;` then a whole replacement through it.
        vars(state);
        if !this.refilled(state)? {
            let given = state.query_vars.clone().unwrap_or(PhpValue::Null);
            let filled = this.fill_query_vars(state, &given)?;
            state.query_vars = Some(filled);
            this.replaced("query_vars");
        }
        let allow = self.filter_unbound(
            this,
            state,
            "wp_allow_query_attachment_by_filename",
            &PhpValue::Bool(false),
        )?;
        state.allow_query_attachment_by_filename = Some(allow);
        self.ports
            .registry_hooks
            .remove_all_filters(b"wp_allow_query_attachment_by_filename")?;
        let given = state.query_vars.clone().unwrap_or(PhpValue::Null);
        this.new_meta_query(state, &given)?;
        let hash = query_vars_hash(
            &*self.ports.parser.objects,
            state.query_vars.as_ref().unwrap_or(&PhpValue::Null),
        )?;
        if !state
            .query_vars_hash
            .as_ref()
            .is_some_and(|held| identical(held, &hash))
        {
            state.query_vars_changed = Some(PhpValue::Bool(true));
            state.query_vars_hash = Some(hash);
        }
        Ok(())
    }

    /// L1987-L1998: `caller_get_posts` is deprecated (`_deprecated_argument()` with the translated notice) and
    /// stands in for `ignore_sticky_posts`.
    pub(super) fn caller_get_posts(
        &self,
        this: &dyn QueryThis,
        state: &mut QueryState,
    ) -> Result<(), QueryError> {
        if !self.qv_isset(state, "caller_get_posts")? {
            return Ok(());
        }
        let format = across(this, state, || self.translate(CALLER_GET_POSTS))?;
        let format = string_arg(self.strings(), "sprintf", 1, "format", &format)?;
        let message = sprintf(
            &format,
            &[
                b"<code>caller_get_posts</code>",
                b"<code>ignore_sticky_posts</code>",
            ],
        )?;
        across(this, state, || {
            self.ports
                .notices
                .query_deprecated_argument("WP_Query", "3.1.0", &message)
        })?;
        if !self.qv_isset(state, "ignore_sticky_posts")? {
            let caller = self.qv(state, "caller_get_posts")?;
            self.set_qv(state, "ignore_sticky_posts", caller)?;
        }
        Ok(())
    }

    /// L2000-L2084: the cache and sticky defaults, `lazy_load_term_meta`, `post_type` (`$post_type` read from it),
    /// `posts_per_page` (the option, `showposts`, `posts_per_archive_page`, the feed's `posts_per_rss`, then cast),
    /// `nopaging`, `comments_per_page`, the static front page, `page` and `no_found_rows`.
    pub(super) fn defaults(
        &self,
        this: &dyn QueryThis,
        state: &mut QueryState,
        build: &mut Build,
    ) -> Result<(), QueryError> {
        for (name, value) in DEFAULTS {
            self.qv_default(state, name, PhpValue::Bool(value))?;
        }
        if !self.qv_isset(state, "lazy_load_term_meta")? {
            let terms = self.qv(state, "update_post_term_cache")?;
            self.set_qv(state, "lazy_load_term_meta", terms)?;
        } else if truthy(&self.qv(state, "lazy_load_term_meta")?) {
            self.set_qv(state, "update_post_term_cache", PhpValue::Bool(true))?;
        }
        self.qv_default(state, "update_post_meta_cache", PhpValue::Bool(true))?;
        if !self.qv_isset(state, "post_type")? {
            let any = if on(&state.flags.is_search) {
                "any"
            } else {
                ""
            };
            self.set_qv(state, "post_type", string(any))?;
        }
        build.post_type = self.qv(state, "post_type")?;
        self.posts_per_page(this, state)?;
        if !self.qv_isset(state, "comments_per_page")?
            || loosely_equal(
                self.strings(),
                &PhpValue::Int(0),
                &self.qv(state, "comments_per_page")?,
            )?
        {
            let option = self.option_this(this, state, "comments_per_page")?;
            self.set_qv(state, "comments_per_page", option)?;
        }
        self.static_front_page(this, state)?;
        if self.qv_isset(state, "page")? {
            let page = self.qv(state, "page")?;
            let page = if is_scalar(&page) {
                let text = string_arg(self.strings(), "trim", 1, "string", &page)?;
                absint(&PhpValue::Str(trim_chars(&text, b"/")))
            } else {
                0
            };
            self.set_qv(state, "page", PhpValue::Int(page))?;
        }
        let no_found_rows =
            self.qv_isset(state, "no_found_rows")? && truthy(&self.qv(state, "no_found_rows")?);
        self.set_qv(state, "no_found_rows", PhpValue::Bool(no_found_rows))
    }

    /// L2028-L2061: `posts_per_page` from the option where empty, `showposts`, `posts_per_archive_page` on an
    /// archive or search, `nopaging` where unset, the feed's `posts_per_rss`, then `(int)`, `abs()` below -1 and 1
    /// for 0.
    fn posts_per_page(
        &self,
        this: &dyn QueryThis,
        state: &mut QueryState,
    ) -> Result<(), QueryError> {
        if self.qv_empty(state, "posts_per_page")? {
            let option = self.option_this(this, state, "posts_per_page")?;
            self.set_qv(state, "posts_per_page", option)?;
        }
        if self.qv_isset(state, "showposts")? && truthy(&self.qv(state, "showposts")?) {
            let showposts = PhpValue::Int(int_cast(&self.qv(state, "showposts")?));
            self.set_qv(state, "showposts", showposts)?;
            let showposts = self.qv(state, "showposts")?;
            self.set_qv(state, "posts_per_page", showposts)?;
        }
        if self.qv_isset(state, "posts_per_archive_page")?
            && !loosely_equal(
                self.strings(),
                &PhpValue::Int(0),
                &self.qv(state, "posts_per_archive_page")?,
            )?
            && (on(&state.flags.is_archive) || on(&state.flags.is_search))
        {
            let per_archive = self.qv(state, "posts_per_archive_page")?;
            self.set_qv(state, "posts_per_page", per_archive)?;
        }
        if !self.qv_isset(state, "nopaging")? {
            let all = loosely_equal(
                self.strings(),
                &PhpValue::Int(-1),
                &self.qv(state, "posts_per_page")?,
            )?;
            self.set_qv(state, "nopaging", PhpValue::Bool(all))?;
        }
        if on(&state.flags.is_feed) {
            let per_rss = if !self.qv_empty(state, "posts_per_rss")? {
                self.qv(state, "posts_per_rss")?
            } else {
                self.option_this(this, state, "posts_per_rss")?
            };
            self.set_qv(state, "posts_per_page", per_rss)?;
            self.set_qv(state, "nopaging", PhpValue::Bool(false))?;
        }
        let per_page = int_cast(&self.qv(state, "posts_per_page")?);
        let per_page = if per_page < -1 {
            // `abs( PHP_INT_MIN )` overflows to a float.
            per_page
                .checked_abs()
                .map_or(PhpValue::Float(-(per_page as f64)), PhpValue::Int)
        } else if per_page == 0 {
            PhpValue::Int(1)
        } else {
            PhpValue::Int(per_page)
        };
        self.set_qv(state, "posts_per_page", per_page)
    }

    /// L2067-L2071: the home query of a site showing a page on the front is that page, unless it was given
    /// arguments other than a preview.
    fn static_front_page(
        &self,
        this: &dyn QueryThis,
        state: &mut QueryState,
    ) -> Result<(), QueryError> {
        if !on(&state.flags.is_home) {
            return Ok(());
        }
        let no_query = state
            .query
            .as_ref()
            .is_none_or(speedyspec_php_serialize::semantics::is_empty);
        if !(no_query || identical(&string("true"), &self.qv(state, "preview")?)) {
            return Ok(());
        }
        if !identical(
            &self.option_this(this, state, "show_on_front")?,
            &string("page"),
        ) || !truthy(&self.option_this(this, state, "page_on_front")?)
        {
            return Ok(());
        }
        state.flags.is_page = Some(PhpValue::Bool(true));
        state.flags.is_home = Some(PhpValue::Bool(false));
        let page_on_front = self.option_this(this, state, "page_on_front")?;
        self.set_qv(state, "page_id", page_on_front)
    }

    /// L2086-L2104: `$fields` by `fields` (a loose `switch`), `''` becoming `all` (Strategy: ids, `id=>parent`, all).
    pub(super) fn fields(
        &self,
        state: &mut QueryState,
        build: &mut Build,
    ) -> Result<(), QueryError> {
        let fields = self.qv(state, "fields")?;
        let posts = self.posts_table();
        let is = |case: &str| loosely_equal(self.strings(), &fields, &string(case));
        build.fields = if is("ids")? {
            [posts.as_slice(), b".ID"].concat()
        } else if is("id=>parent")? {
            [posts.as_slice(), b".ID, ", &posts, b".post_parent"].concat()
        } else {
            if is("")? {
                self.set_qv(state, "fields", string("all"))?;
            }
            [posts.as_slice(), b".*"].concat()
        };
        Ok(())
    }

    /// L2106-L2188: `menu_order`, `m` and its parts, the time vars as a date query, the `date_query` itself (kept in
    /// `$this->date_query`), a post type's own query var as `name` or `pagename`, and `title`.
    pub(super) fn dates_and_title(
        &self,
        this: &dyn QueryThis,
        state: &mut QueryState,
        build: &mut Build,
    ) -> Result<(), QueryError> {
        let posts = self.posts_table();
        let menu_order = self.qv(state, "menu_order")?;
        if !identical(&menu_order, &string("")) {
            let sql = [b" AND ".as_slice(), &posts, b".menu_order = %d"].concat();
            build.where_.extend(self.prepare_wrapped(&sql, menu_order));
        }
        let m = self.qv(state, "m")?;
        if truthy(&m) {
            let text = string_arg(self.strings(), "substr", 1, "string", &m)?;
            let sql = [b" AND YEAR(".as_slice(), &posts, b".post_date)=%d"].concat();
            build
                .where_
                .extend(self.prepare(&sql, &[PhpValue::Str(substr(&text, 0, 4))]));
            for (longer_than, part, offset) in M_PARTS {
                if string_arg(self.strings(), "strlen", 1, "string", &m)?.len() > longer_than {
                    let text = string_arg(self.strings(), "substr", 1, "string", &m)?;
                    let sql = [
                        b" AND ".as_slice(),
                        part.as_bytes(),
                        b"(",
                        &posts,
                        b".post_date)=%02d",
                    ]
                    .concat();
                    build
                        .where_
                        .extend(self.prepare(&sql, &[PhpValue::Str(substr(&text, offset, 2))]));
                }
            }
        }
        let mut date_parameters: Vec<(PhpKey, PhpValue)> = Vec::new();
        for (i, (var, key)) in DATE_VARS.iter().enumerate() {
            let value = self.qv(state, var)?;
            let take = if i < 3 {
                !identical(&value, &string(""))
            } else {
                truthy(&value)
            };
            if take {
                date_parameters.push((PhpKey::Str(key.as_bytes().to_vec()), value));
            }
        }
        if !date_parameters.is_empty() {
            // `new WP_Date_Query()` fires `date_query_valid_columns` and may raise `_doing_it_wrong()`: a boundary.
            let args = list(vec![PhpValue::Array(date_parameters)]);
            let date_query = across(this, state, || this.new_date_query(&args))?;
            // `get_date_sql` is not given `$this`: a decision-4 boundary.
            build
                .where_
                .extend(across(this, state, || this.date_sql(&date_query))?);
        }
        if !self.qv_empty(state, "date_query")? {
            let args = self.qv(state, "date_query")?;
            let made = across(this, state, || this.new_date_query(&args))?;
            state.date_query = Some(made);
            let held = state.date_query.clone().unwrap_or(PhpValue::Null);
            build
                .where_
                .extend(across(this, state, || this.date_sql(&held))?);
        }
        self.post_type_query_var(state)?;
        let title = self.qv(state, "title")?;
        if !identical(&title, &string("")) {
            let title = stripslashes(&string_arg(
                self.strings(),
                "stripslashes",
                1,
                "string",
                &title,
            )?);
            let sql = [b" AND ".as_slice(), &posts, b".post_title = %s"].concat();
            build
                .where_
                .extend(self.prepare(&sql, &[PhpValue::Str(title)]));
        }
        Ok(())
    }

    /// L2166-L2184: the first queried post type whose own query var is set gives `name` (or, hierarchical,
    /// `pagename`, with `name` blanked).
    fn post_type_query_var(&self, state: &mut QueryState) -> Result<(), QueryError> {
        let post_type = self.qv(state, "post_type")?;
        if !truthy(&post_type) || identical(&post_type, &string("any")) {
            return Ok(());
        }
        for (_, name) in to_array(&*self.ports.parser.objects, post_type)? {
            let object = self.ports.parser.posts.post_type_object(&name)?;
            if !truthy(&object) {
                continue;
            }
            let query_var = self.parser.property_of(&object, b"query_var")?;
            if !truthy(&query_var) || empty(vars(state), &query_var)? {
                continue;
            }
            let value = read(vars(state), &query_var)?;
            if !truthy(&self.parser.property_of(&object, b"hierarchical")?) {
                self.set_qv(state, "name", value)?;
            } else {
                self.set_qv(state, "pagename", value)?;
                self.set_qv(state, "name", string(""))?;
            }
            break;
        }
        Ok(())
    }
}
