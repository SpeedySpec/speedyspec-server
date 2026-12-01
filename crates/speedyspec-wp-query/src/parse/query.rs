//! `parse_query( $query )` (class-wp-query.php L827-L1197) as a Composed Method in WordPress's order: the
//! arguments, `fill_query_vars()`, the scalar casts, the singular or archive flags ([`flags`](super::flags), with
//! `parse_tax_query()` in the middle), the request flags, the home page, the front page and the posts page
//! ([`front`](super::front)), `post_type` and `post_status`, the 404, `is_embed`, `is_random`, the hash, then the
//! `parse_query` action with `$this`.
//!
//! `$query_vars = &$this->query_vars` (L837) is the state's own `query_vars`: every step reads and writes it as PHP
//! reads and writes an offset of whatever it holds.

use speedyspec_php_serialize::PhpValue;
use speedyspec_php_serialize::semantics::is_empty;
use speedyspec_wp_query_contracts::{QueryError, QueryState, Slot};

use super::vars::{empty, isset, read, write};
use super::{QueryParserApi, QueryThis, across, hooked_call, query_vars_hash};
use crate::php::cast::{absint, int_cast, is_scalar};
use crate::php::patterns::{CAT, DIGITS, POST_STATUS, preg_replace};
use crate::php::sort::{array_unique, php_sort};
use crate::php::strings::sanitize_key_value;
use crate::php::strings::str_replace;
use crate::php::{identical, loosely_equal, string, trim, truthy};

/// A flag's truth: an unset property reads as null.
pub(super) fn on(slot: &Slot) -> bool {
    slot.as_ref().is_some_and(truthy)
}

/// `true`, as a property holds it.
pub(super) fn yes() -> Slot {
    Some(PhpValue::Bool(true))
}

/// `false`, as a property holds it.
pub(super) fn no() -> Slot {
    Some(PhpValue::Bool(false))
}

/// A bool, as a property holds it.
pub(super) fn flag(value: bool) -> Slot {
    Some(PhpValue::Bool(value))
}

/// `$query_vars` as the state holds it: `&$this->query_vars` makes an unset property null.
pub(super) fn vars(state: &mut QueryState) -> &mut PhpValue {
    state.query_vars.get_or_insert(PhpValue::Null)
}

impl QueryParserApi {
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
        write(&*self.ports.strings, vars(state), &string(name), value)
    }

    /// `empty( $query_vars[ $name ] )`.
    pub(super) fn qv_empty(&self, state: &mut QueryState, name: &str) -> Result<bool, QueryError> {
        empty(vars(state), &string(name))
    }

    /// `isset( $query_vars[ $name ] )`.
    pub(super) fn qv_isset(&self, state: &mut QueryState, name: &str) -> Result<bool, QueryError> {
        isset(vars(state), &string(name))
    }

    /// `'' != $query_vars[ $name ]`.
    pub(super) fn qv_not_blank(
        &self,
        state: &mut QueryState,
        name: &str,
    ) -> Result<bool, QueryError> {
        let value = self.qv(state, name)?;
        Ok(!loosely_equal(&*self.ports.strings, &string(""), &value)?)
    }

    /// `parse_query( $query )`, step by step.
    pub(super) fn parse_query_body(
        &self,
        this: &dyn QueryThis,
        state: &mut QueryState,
        query: &PhpValue,
    ) -> Result<(), QueryError> {
        self.take_arguments(this, state, query)?;
        self.robots_favicon_sitemap(state)?;
        self.cast_scalars(state)?;
        self.singular_or_archive(this, state)?;
        self.request_flags(state)?;
        self.comments_feed(state)?;
        self.home(this, state)?;
        self.front_page(this, state)?;
        self.pagename_object(this, state)?;
        self.page_id_pages(this, state)?;
        self.post_type_and_status(this, state)?;
        self.posts_page_comments(state)?;
        state.flags.is_singular = flag(self.singular(state));
        if loosely_equal(
            &*self.ports.strings,
            &string("404"),
            &self.qv(state, "error")?,
        )? {
            this.set_404(state)?;
        }
        self.embed_and_random(state)?;
        let hash = query_vars_hash(
            &*self.ports.objects,
            state.query_vars.as_ref().unwrap_or(&PhpValue::Null),
        )?;
        state.query_vars_hash = Some(hash);
        state.query_vars_changed = no();
        self.action(this, state, "parse_query", None)
    }

    /// L828-L838: a new query parsed with `wp_parse_args()` after `init()`, or the vars re-parsed as the query when
    /// none was kept; then `fill_query_vars()`, through `$this`, and `query_vars_changed`.
    fn take_arguments(
        &self,
        this: &dyn QueryThis,
        state: &mut QueryState,
        query: &PhpValue,
    ) -> Result<(), QueryError> {
        if !is_empty(query) {
            this.init(state)?;
            let parsed = across(this, state, || self.ports.formatting.parse_args(query))?;
            // An array is handed on as it is, and an object as its properties, so the two properties hold the
            // caller's own entries, references and all.
            let as_it_is = match query {
                PhpValue::Array(_) => parsed == *query,
                PhpValue::Object { .. } | PhpValue::Custom { .. } | PhpValue::Enum { .. } => true,
                _ => false,
            };
            state.query = Some(parsed.clone());
            state.query_vars = Some(parsed);
            // Where `$this` made the assignment on the object from the caller's own value, the object holds the
            // two properties with the caller's references; otherwise they are assigned whole.
            if !(as_it_is && this.kept_argument(state)?) {
                this.replaced("query");
                this.replaced("query_vars");
            }
        } else if !on_isset(&state.query) {
            this.copied(state, "query", "query_vars")?;
            state.query = Some(state.query_vars.clone().unwrap_or(PhpValue::Null));
        }
        if !this.refilled(state)? {
            let given = state.query_vars.clone().unwrap_or(PhpValue::Null);
            let filled = this.fill_query_vars(state, &given)?;
            state.query_vars = Some(filled);
        }
        state.query_vars_changed = yes();
        Ok(())
    }

    /// L840-L846.
    fn robots_favicon_sitemap(&self, state: &mut QueryState) -> Result<(), QueryError> {
        if !self.qv_empty(state, "robots")? {
            state.flags.is_robots = yes();
        } else if !self.qv_empty(state, "favicon")? {
            state.flags.is_favicon = yes();
        } else if !self.qv_empty(state, "sitemap")? {
            state.flags.is_sitemap = Some(true);
        }
        Ok(())
    }

    /// `is_scalar( $v ) ? absint( $v ) : 0`.
    fn absint_or_zero(&self, state: &mut QueryState, name: &str) -> Result<(), QueryError> {
        let value = self.qv(state, name)?;
        let cast = if is_scalar(&value) { absint(&value) } else { 0 };
        self.set_qv(state, name, PhpValue::Int(cast))
    }

    /// `is_scalar( $v ) ? trim( $v ) : ''`.
    fn trimmed(&self, state: &mut QueryState, name: &str) -> Result<(), QueryError> {
        let value = self.qv(state, name)?;
        let text = if is_scalar(&value) {
            trim(&*self.ports.strings, &value)?
        } else {
            Vec::new()
        };
        self.set_qv(state, name, PhpValue::Str(text))
    }

    /// `is_scalar( $v ) && '' !== $v ? absint( $v ) : ''`.
    fn absint_or_blank(&self, state: &mut QueryState, name: &str) -> Result<(), QueryError> {
        let value = self.qv(state, name)?;
        let cast = if is_scalar(&value) && !identical(&value, &string("")) {
            PhpValue::Int(absint(&value))
        } else {
            string("")
        };
        self.set_qv(state, name, cast)
    }

    /// L848-L905: `p`, the ints, `m`, `cat`, `author`, the trimmed slugs, the time vars, `s`, `subpost` and
    /// `attachment_id`.
    fn cast_scalars(&self, state: &mut QueryState) -> Result<(), QueryError> {
        let strings = &*self.ports.strings;
        let p = self.qv(state, "p")?;
        if !is_scalar(&p) || int_cast(&p) < 0 {
            self.set_qv(state, "p", PhpValue::Int(0))?;
            self.set_qv(state, "error", string("404"))?;
        } else {
            self.set_qv(state, "p", PhpValue::Int(int_cast(&p)))?;
        }

        for name in ["page_id", "year", "monthnum", "day", "w"] {
            self.absint_or_zero(state, name)?;
        }
        let m = self.qv(state, "m")?;
        let m = if is_scalar(&m) {
            preg_replace(strings, &DIGITS, b"", &m)?
        } else {
            string("")
        };
        self.set_qv(state, "m", m)?;
        self.absint_or_zero(state, "paged")?;
        let cat = preg_replace(strings, &CAT, b"", &self.qv(state, "cat")?)?;
        self.set_qv(state, "cat", cat)?;
        let author = self.qv(state, "author")?;
        let author = if is_scalar(&author) {
            preg_replace(strings, &CAT, b"", &author)?
        } else {
            string("")
        };
        self.set_qv(state, "author", author)?;
        for name in ["pagename", "name", "title"] {
            self.trimmed(state, name)?;
        }
        for name in ["hour", "minute", "second", "menu_order"] {
            self.absint_or_blank(state, name)?;
        }

        // Fairly large, potentially too large, upper bound for search string lengths.
        let s = self.qv(state, "s")?;
        if !is_scalar(&s)
            || (!is_empty(&s)
                && speedyspec_php_serialize::semantics::to_php_string(&s).len() > 1600)
        {
            self.set_qv(state, "s", string(""))?;
        }

        // Compat. Map subpost to attachment.
        for (from, to) in [("subpost", "attachment"), ("subpost_id", "attachment_id")] {
            let value = self.qv(state, from)?;
            if is_scalar(&value) && !loosely_equal(strings, &string(""), &value)? {
                self.set_qv(state, to, value)?;
            }
        }
        self.absint_or_zero(state, "attachment_id")
    }

    /// `$this->is_single || $this->is_page || $this->is_attachment`.
    pub(super) fn singular(&self, state: &QueryState) -> bool {
        on(&state.flags.is_single) || on(&state.flags.is_page) || on(&state.flags.is_attachment)
    }

    /// L1040-L1060: `feed`, `embed`, `tb`, `paged`, `preview` and the admin screen.
    fn request_flags(&self, state: &mut QueryState) -> Result<(), QueryError> {
        if self.qv_not_blank(state, "feed")? {
            state.flags.is_feed = yes();
        }
        if self.qv_not_blank(state, "embed")? {
            state.flags.is_embed = yes();
        }
        if self.qv_not_blank(state, "tb")? {
            state.flags.is_trackback = yes();
        }
        if self.qv_not_blank(state, "paged")? && int_cast(&self.qv(state, "paged")?) > 1 {
            state.flags.is_paged = yes();
        }
        // If we're previewing inside the write screen.
        if self.qv_not_blank(state, "preview")? {
            state.flags.is_preview = yes();
        }
        if self.ports.request.is_admin()? {
            state.flags.is_admin = yes();
        }
        Ok(())
    }

    /// L1062-L1073: a `comments-` feed, `is_singular`, and `is_comment_feed`.
    fn comments_feed(&self, state: &mut QueryState) -> Result<(), QueryError> {
        let strings = &*self.ports.strings;
        let feed = self.qv(state, "feed")?;
        if crate::php::strings::str_contains_checked(strings, &feed, b"comments-")? {
            let text = crate::php::string_arg(strings, "str_replace", 3, "subject", &feed)?;
            self.set_qv(
                state,
                "feed",
                PhpValue::Str(str_replace(b"comments-", b"", &text)),
            )?;
            self.set_qv(state, "withcomments", PhpValue::Int(1))?;
        }
        state.flags.is_singular = flag(self.singular(state));
        if on(&state.flags.is_feed)
            && (!self.qv_empty(state, "withcomments")?
                || (self.qv_empty(state, "withoutcomments")? && on(&state.flags.is_singular)))
        {
            state.flags.is_comment_feed = yes();
        }
        Ok(())
    }

    /// L1075-L1079: the home page when the query is nothing else (asking `is_main_query()` only while serving a
    /// REST request, and only when every flag before it is false).
    fn home(&self, this: &dyn QueryThis, state: &mut QueryState) -> Result<(), QueryError> {
        let f = &state.flags;
        let mut other =
            on(&f.is_singular) || on(&f.is_archive) || on(&f.is_search) || on(&f.is_feed);
        if !other && self.ports.request.is_serving_rest_request()? {
            other = this.is_main_query(state)?;
        }
        let f = &state.flags;
        other = other
            || on(&f.is_trackback)
            || on(&f.is_404)
            || on(&f.is_admin)
            || on(&f.is_robots)
            || on(&f.is_favicon)
            || f.is_sitemap.unwrap_or(false);
        if !other {
            state.flags.is_home = yes();
        }
        Ok(())
    }

    /// L1133-L1155: `post_type` and `post_status`, an array made unique, sanitized and sorted.
    ///
    /// `sanitize_key` is a decision-4 boundary: a callback not given `$this` may read `$GLOBALS['wp_query']`.
    fn post_type_and_status(
        &self,
        this: &dyn QueryThis,
        state: &mut QueryState,
    ) -> Result<(), QueryError> {
        let strings = &*self.ports.strings;
        let hooks = &*self.ports.hooks;
        for name in ["post_type", "post_status"] {
            if self.qv_empty(state, name)? {
                continue;
            }
            let value = self.qv(state, name)?;
            let cleaned = match &value {
                PhpValue::Array(items) => {
                    let unique = array_unique(strings, items)?;
                    let mapped = hooked_call(this, state, hooks, &["sanitize_key"], || {
                        unique
                            .into_iter()
                            .map(|(k, v)| Ok((k, sanitize_key_value(hooks, &v)?)))
                            .collect::<Result<Vec<_>, QueryError>>()
                    })?;
                    php_sort(strings, &PhpValue::Array(mapped))?
                }
                _ if name == "post_type" => {
                    hooked_call(this, state, hooks, &["sanitize_key"], || {
                        sanitize_key_value(hooks, &value)
                    })?
                }
                _ => preg_replace(strings, &POST_STATUS, b"", &value)?,
            };
            self.set_qv(state, name, cleaned)?;
        }
        Ok(())
    }

    /// L1157-L1159: the posts page is no comment feed unless `withcomments` asks for one.
    fn posts_page_comments(&self, state: &mut QueryState) -> Result<(), QueryError> {
        if on(&state.flags.is_posts_page)
            && (!self.qv_isset(state, "withcomments")? || !truthy(&self.qv(state, "withcomments")?))
        {
            state.flags.is_comment_feed = no();
        }
        Ok(())
    }

    /// L1168-L1177: an embed only of a singular or a 404; `is_random` for a home or archive query given `random`.
    fn embed_and_random(&self, state: &mut QueryState) -> Result<(), QueryError> {
        let embed =
            on(&state.flags.is_embed) && (on(&state.flags.is_singular) || on(&state.flags.is_404));
        state.flags.is_embed = flag(embed);
        let random = self.qv_isset(state, "random")?;
        let f = &state.flags;
        let random = random
            && !on(&f.is_feed)
            && !on(&f.is_search)
            && !on(&f.is_robots)
            && !on(&f.is_favicon)
            && !f.is_sitemap.unwrap_or(false)
            && !on(&f.is_trackback)
            && (on(&f.is_home) || on(&f.is_archive));
        state.flags.is_random = Some(random);
        Ok(())
    }
}

/// `isset( $this->query )`: set and not null.
fn on_isset(slot: &Slot) -> bool {
    !matches!(slot, None | Some(PhpValue::Null))
}
