//! `get_posts()` from the `posts_pre_query` filter to its answer (class-wp-query.php L3255-L3700), as a Composed
//! Method in RC2's order:
//! - `posts_pre_query` (given `$this`, under `suppress_filters` too), whose answer is `$this->posts`;
//! - whether the ID query is cacheable (no ` RAND(` in `$orderby`, `$fields` one of the three cacheable selects);
//! - the salt: the `posts` `last_changed`, and `terms` where the tax query has clauses, each read as a decision-4
//!   boundary;
//! - the query cache read and its three hit branches ([`super::fields`]);
//! - the `ids` and `id=>parent` modes ([`super::fields`]);
//! - `$is_unfiltered_query`, then the split ID request (`split_the_query`, `posts_request_ids`) or the single
//!   request, each with `set_found_posts()` ([`super::found`]);
//! - the posts as `WP_Post`s, the cache write, `posts_results`;
//! - the singular checks and `the_preview` ([`super::checks`]), the singular comment feed ([`super::feed`]), the
//!   sticky posts ([`super::stickies`]), and the rest ([`super::finish`]).
//!
//! The statements run through the `wpdb` contract (Table Data Gateway): `get_col()`, `get_results()` and `get_var()`
//! here, each over the statement as PHP interpolates it.

use speedyspec_php_serialize::{PhpKey, PhpValue};
use speedyspec_wp_db_contracts::{QueryOutcome, WpDbError};
use speedyspec_wp_query_contracts::{Clauses, QueryError, QueryState};

use super::QueryRunnerApi;
use super::build::Build;
use super::request::LINE;
use crate::parse::{QueryThis, across};
use crate::php::array::in_array_strict;
use crate::php::sort::spaceship;
use crate::php::strings::str_replace;
use crate::php::{identical, list, string, string_arg, strtoupper, to_array, truthy};
use crate::walk::interpolate;

/// `WP_List_Util::pluck()`'s `_doing_it_wrong()` message (class-wp-list-util.php L176), before `__()`.
const PLUCK_NOT_LISTABLE: &str = "Values for the input array must be either objects or arrays.";

/// The locals `get_posts()` goes on with from `posts_pre_query` (L3255-L3480).
pub(super) struct Execution {
    /// `$id_query_is_cacheable`.
    pub(super) cacheable: bool,
    /// `$last_changed`: the salt.
    pub(super) last_changed: PhpValue,
    /// `$cache_key`, `None` where RC2 never assigned it.
    pub(super) cache_key: Option<Vec<u8>>,
    /// `$cache_found`.
    pub(super) cache_found: bool,
    /// `$is_unfiltered_query`.
    pub(super) unfiltered: bool,
    /// `$unfiltered_posts`.
    pub(super) unfiltered_posts: PhpValue,
}

/// One row as `$wpdb->get_results()` gives it: a `stdClass` of the columns, strings or null.
fn row_object(row: &speedyspec_wp_db_contracts::WpRow) -> PhpValue {
    PhpValue::Object {
        class: "stdClass".into(),
        properties: row
            .fields
            .iter()
            .map(|(name, value)| {
                (
                    PhpKey::Str(name.as_bytes().to_vec()),
                    value.clone().map_or(PhpValue::Null, PhpValue::Str),
                )
            })
            .collect(),
    }
}

impl QueryRunnerApi {
    /// The rows `$wpdb->query( $query )` answers: none where the statement is falsy (wpdb runs nothing then), failed,
    /// or wrote; a `query` filter callback that threw is the hook's error.
    fn rows_of(
        &self,
        this: &dyn QueryThis,
        state: &mut QueryState,
        query: &PhpValue,
    ) -> Result<Vec<speedyspec_wp_db_contracts::WpRow>, QueryError> {
        if !truthy(query) {
            return Ok(Vec::new());
        }
        let sql = interpolate(self.strings(), query)?;
        let ran = self.statement(this, state, || Ok(self.ports.parser.wpdb.query_bytes(&sql)))?;
        match ran {
            Ok(QueryOutcome::Rows(rows)) => Ok(rows.to_vec()),
            Ok(_) => Ok(Vec::new()),
            Err(WpDbError::Hook(e)) => Err(QueryError::Hook(e.message)),
            Err(_) => Ok(Vec::new()),
        }
    }

    /// `$wpdb->get_col( $query )`: the first column of each row as a list, each through `get_var()`'s reading: a
    /// string, or null for `NULL` and for `''`.
    pub(crate) fn get_col_of(
        &self,
        this: &dyn QueryThis,
        state: &mut QueryState,
        query: &PhpValue,
    ) -> Result<PhpValue, QueryError> {
        Ok(list(
            self.rows_of(this, state, query)?
                .iter()
                .map(|row| match row.fields.first() {
                    // wpdb's `get_col()` reads each value through `get_var()`, which answers null for `''`.
                    Some((_, Some(bytes))) if !bytes.is_empty() => PhpValue::Str(bytes.clone()),
                    _ => PhpValue::Null,
                })
                .collect(),
        ))
    }

    /// `$wpdb->get_results( $query )`: each row a `stdClass`, as a list; null where the statement is falsy (wpdb's
    /// `if ( $query ) { … } else { return null; }`), so a `posts_request` filter that empties the request leaves
    /// `$this->posts` null, which `set_found_posts()` does not take for an empty result.
    pub(super) fn get_results_of(
        &self,
        this: &dyn QueryThis,
        state: &mut QueryState,
        query: &PhpValue,
    ) -> Result<PhpValue, QueryError> {
        if !truthy(query) {
            return Ok(PhpValue::Null);
        }
        Ok(list(
            self.rows_of(this, state, query)?
                .iter()
                .map(row_object)
                .collect(),
        ))
    }

    /// `$wpdb->get_var( $query )`: the first column of the first row, null where there is none and for `''`
    /// (`isset( $values[ $x ] ) && '' !== $values[ $x ]`).
    pub(crate) fn get_var(
        &self,
        this: &dyn QueryThis,
        state: &mut QueryState,
        query: &PhpValue,
    ) -> Result<PhpValue, QueryError> {
        Ok(self
            .rows_of(this, state, query)?
            .first()
            .and_then(|row| row.fields.first())
            .and_then(|(_, value)| value.clone())
            .filter(|bytes| !bytes.is_empty())
            .map_or(PhpValue::Null, PhpValue::Str))
    }

    /// `$this->posts`, null where it is unset.
    pub(super) fn posts_of(state: &QueryState) -> PhpValue {
        state.posts.clone().unwrap_or(PhpValue::Null)
    }

    /// `$this->posts = $value`, a whole replacement.
    pub(super) fn set_posts(this: &dyn QueryThis, state: &mut QueryState, value: PhpValue) {
        state.posts = Some(value);
        this.replaced("posts");
    }

    /// `$this->set_found_posts( $query_vars, $limits )`: WP_Query's own body (private), on a copy of the vars.
    pub(super) fn found_posts_now(
        &self,
        this: &dyn QueryThis,
        state: &mut QueryState,
        build: &Build,
    ) -> Result<(), QueryError> {
        let vars = state.query_vars.clone().unwrap_or(PhpValue::Null);
        self.set_found_posts_body(this, state, &vars, &build.clauses.limits)
    }

    /// L3255-L3700: `posts_pre_query` to the answer.
    pub(super) fn execute(
        &self,
        this: &dyn QueryThis,
        state: &mut QueryState,
        build: &mut Build,
    ) -> Result<PhpValue, QueryError> {
        let pre = self.filter_this(this, state, "posts_pre_query", &PhpValue::Null, &[])?;
        Self::set_posts(this, state, pre);

        let mut run = self.cacheability(this, state, build)?;
        if let Some(answer) = self.cache_read(this, state, build, &mut run)? {
            return Ok(answer);
        }
        if let Some(answer) = self.fields_modes(this, state, build, &run)? {
            return Ok(answer);
        }

        run.unfiltered = identical(
            &PhpValue::Str(build.old_request.clone()),
            state.request.as_ref().unwrap_or(&PhpValue::Null),
        ) && identical(&self.all_fields(), &build.clauses.fields);
        if matches!(Self::posts_of(state), PhpValue::Null) {
            self.run_request(this, state, build, run.unfiltered)?;
        }

        if truthy(&Self::posts_of(state)) {
            let posts = Self::posts_of(state);
            let posts = self.posts_from(this, state, &posts)?;
            Self::set_posts(this, state, posts);
        }
        run.unfiltered_posts = Self::posts_of(state);
        if self.cache_results(state)? && run.cacheable && !run.cache_found {
            self.cache_write(this, state, &run)?;
        }
        if self.filtering(state)? {
            let posts = Self::posts_of(state);
            let filtered = self.filter_this(this, state, "posts_results", &posts, &[])?;
            Self::set_posts(this, state, filtered);
        }

        self.singular_checks(this, state, build, &mut run)?;
        self.singular_comment_feed(this, state)?;
        self.stickies(this, state, build)?;
        self.finish(this, state, build, &run)
    }

    /// `"{$wpdb->posts}.*"`.
    pub(super) fn all_fields(&self) -> PhpValue {
        PhpValue::Str([self.posts_table().as_slice(), b".*"].concat())
    }

    /// `$query_vars['cache_results']`'s truth.
    pub(super) fn cache_results(&self, state: &mut QueryState) -> Result<bool, QueryError> {
        Ok(truthy(&self.qv(state, "cache_results")?))
    }

    /// L3268-L3283: `$id_query_is_cacheable` and the salt.
    fn cacheability(
        &self,
        this: &dyn QueryThis,
        state: &mut QueryState,
        build: &Build,
    ) -> Result<Execution, QueryError> {
        let orderby = strtoupper(self.strings(), &build.clauses.orderby)?;
        let mut cacheable = !orderby.windows(6).any(|w| w == b" RAND(");
        let posts = self.posts_table();
        let cacheable_fields = [
            [posts.as_slice(), b".*"].concat(),
            [posts.as_slice(), b".ID, ", &posts, b".post_parent"].concat(),
            [posts.as_slice(), b".ID"].concat(),
        ];
        let listed: Vec<(PhpKey, PhpValue)> = cacheable_fields
            .into_iter()
            .enumerate()
            .map(|(i, f)| (PhpKey::Int(i as i64), PhpValue::Str(f)))
            .collect();
        if !in_array_strict(&build.clauses.fields, &listed) {
            cacheable = false;
        }
        let posts_changed = self.last_changed(this, state, "posts")?;
        let mut last_changed = to_array(&*self.ports.parser.objects, posts_changed)?;
        if truthy(&this.tax_queries(state)?) {
            let terms = self.last_changed(this, state, "terms")?;
            let next = last_changed
                .iter()
                .filter_map(|(k, _)| match k {
                    PhpKey::Int(i) => Some(*i + 1),
                    PhpKey::Str(_) => None,
                })
                .max()
                .unwrap_or(0);
            last_changed.push((PhpKey::Int(next), terms));
        }
        Ok(Execution {
            cacheable,
            last_changed: PhpValue::Array(last_changed),
            cache_key: None,
            cache_found: false,
            unfiltered: false,
            unfiltered_posts: PhpValue::Null,
        })
    }

    /// `str_replace( $fields, "{$wpdb->posts}.*", $this->request )` as `generate_cache_key()` is given it: the
    /// request as `str_replace()` reads its subject (an array subject is replaced entry by entry, and `$sql` then
    /// interpolates as `Array`; an object without `__toString()` is the `TypeError`).
    fn new_request(&self, fields: &[u8], request: &PhpValue) -> Result<Vec<u8>, QueryError> {
        let all = self.all_fields();
        let all = match &all {
            PhpValue::Str(bytes) => bytes.clone(),
            _ => Vec::new(),
        };
        match request {
            PhpValue::Array(_) => Ok(b"Array".to_vec()),
            other => {
                let subject = string_arg(self.strings(), "str_replace", 3, "subject", other)
                    .map_err(|_| {
                        crate::php::type_error("str_replace", 3, "subject", "array|string", other)
                    })?;
                Ok(str_replace(fields, &all, &subject))
            }
        }
    }

    /// L3285-L3346: the cache key (through `$this`), and the cache read where `posts_pre_query` answered null; a hit
    /// answers through its `fields` branch, and only `ids` and `id=>parent` return from here.
    fn cache_read(
        &self,
        this: &dyn QueryThis,
        state: &mut QueryState,
        build: &Build,
        run: &mut Execution,
    ) -> Result<Option<PhpValue>, QueryError> {
        if !(self.cache_results(state)? && run.cacheable) {
            return Ok(None);
        }
        let fields = match &build.clauses.fields {
            PhpValue::Str(bytes) => bytes.clone(),
            _ => Vec::new(),
        };
        let request = state.request.clone().unwrap_or(PhpValue::Null);
        let new_request = self.new_request(&fields, &request)?;
        let vars = state.query_vars.clone().unwrap_or(PhpValue::Null);
        let key = this.generate_cache_key(state, &vars, &new_request)?;
        run.cache_key = Some(key.clone());
        run.cache_found = false;
        if !matches!(Self::posts_of(state), PhpValue::Null) {
            return Ok(None);
        }
        let cached = self
            .query_cache()
            .get_salted(&key, "post-queries", &run.last_changed)?;
        match cached {
            Some(cached) if truthy(&cached) => {
                run.cache_found = true;
                self.cache_hit(this, state, &cached)
            }
            _ => Ok(None),
        }
    }

    /// L3400-L3472: the split ID request, or the single request, each with `set_found_posts()`.
    fn run_request(
        &self,
        this: &dyn QueryThis,
        state: &mut QueryState,
        build: &Build,
        unfiltered: bool,
    ) -> Result<(), QueryError> {
        let mut split = false;
        if unfiltered {
            split = self.ports.parser.request.using_ext_object_cache()?;
            if !split && truthy(&build.clauses.limits) {
                let per_page = self.qv(state, "posts_per_page")?;
                split = spaceship(self.strings(), &per_page, &PhpValue::Int(500))?
                    == std::cmp::Ordering::Less;
            }
        }
        let split_args = vec![
            this.owner(),
            speedyspec_php_serialize::to_hook_value(&PhpValue::Str(build.old_request.clone())),
            speedyspec_php_serialize::to_hook_value(&Clauses::compact(&build.clauses)),
        ];
        let split = self.filter_given(
            this,
            state,
            "split_the_query",
            &PhpValue::Bool(split),
            split_args,
        )?;
        if !truthy(&split) {
            let request = state.request.clone().unwrap_or(PhpValue::Null);
            let rows = self.get_results_of(this, state, &request)?;
            Self::set_posts(this, state, rows);
            return self.found_posts_now(this, state, build);
        }
        let c = &build.clauses;
        let posts = self.posts_table();
        let ids_request = [
            b"SELECT ".as_slice(),
            &build.found_rows,
            b" ",
            &self.text(&c.distinct)?,
            b" ",
            &posts,
            b".ID",
            LINE,
            b"FROM ",
            &posts,
            b" ",
            &self.text(&c.join)?,
            LINE,
            b"WHERE 1=1 ",
            &self.text(&c.r#where)?,
            LINE,
            &self.text(&c.groupby)?,
            LINE,
            &self.text(&c.orderby)?,
            LINE,
            &self.text(&c.limits)?,
        ]
        .concat();
        state.request = Some(PhpValue::Str(ids_request));
        this.replaced("request");
        let request = state.request.clone().unwrap_or(PhpValue::Null);
        let filtered = self.filter_this(this, state, "posts_request_ids", &request, &[])?;
        state.request = Some(filtered);
        this.replaced("request");
        let request = state.request.clone().unwrap_or(PhpValue::Null);
        let post_ids = self.get_col_of(this, state, &request)?;
        if truthy(&post_ids) {
            Self::set_posts(this, state, post_ids.clone());
            self.found_posts_now(this, state, build)?;
            let ids = crate::php::foreach_values(&*self.ports.parser.objects, &post_ids)?;
            let (terms, meta) = self.cache_flags(state)?;
            across(this, state, || {
                self.ports.parser.posts.prime_post_caches(&ids, terms, meta)
            })
        } else {
            Self::set_posts(this, state, PhpValue::Array(Vec::new()));
            Ok(())
        }
    }

    /// `$query_vars['update_post_term_cache']` and `['update_post_meta_cache']`'s truth, as `_prime_post_caches()`
    /// and `update_post_caches()` test them.
    pub(super) fn cache_flags(&self, state: &mut QueryState) -> Result<(bool, bool), QueryError> {
        Ok((
            truthy(&self.qv(state, "update_post_term_cache")?),
            truthy(&self.qv(state, "update_post_meta_cache")?),
        ))
    }

    /// `array_map( 'get_post', $posts )` (one array, so its keys are kept): the posts through
    /// [`PostObjects::posts_from`](speedyspec_wp_query_contracts::PostObjects::posts_from); anything but an array is
    /// `array_map()`'s `TypeError`.
    pub(super) fn posts_from(
        &self,
        this: &dyn QueryThis,
        state: &mut QueryState,
        posts: &PhpValue,
    ) -> Result<PhpValue, QueryError> {
        let PhpValue::Array(items) = posts else {
            return Err(crate::php::type_error(
                "array_map",
                2,
                "array",
                "array",
                posts,
            ));
        };
        let values: Vec<PhpValue> = items.iter().map(|(_, v)| v.clone()).collect();
        // `get_post()` of a post not cached reads it through wpdb (its `query` filter): a decision-4 boundary.
        let objects = across(this, state, || self.ports.parser.posts.posts_from(&values))?;
        Ok(PhpValue::Array(
            items.iter().map(|(k, _)| k.clone()).zip(objects).collect(),
        ))
    }

    /// `wp_list_pluck( $this->posts, 'ID' )` (L3482, L3679). A post `get_post()` could not find is null, and
    /// `WP_List_Util::pluck()` skips it after `_doing_it_wrong( __METHOD__, __( … ), '6.2.0' )`
    /// (class-wp-list-util.php L174-L178): the `__()` (its `gettext` filters) and the notice (its
    /// `doing_it_wrong_run` action) are one decision-4 boundary.
    pub(super) fn pluck_ids(
        &self,
        this: &dyn QueryThis,
        state: &mut QueryState,
        posts: &PhpValue,
    ) -> Result<Vec<(PhpKey, PhpValue)>, QueryError> {
        crate::php::array::wp_list_pluck(&*self.ports.parser.objects, posts, b"ID", &mut || {
            across(this, state, || {
                let message = self.translate(PLUCK_NOT_LISTABLE)?;
                // `_doing_it_wrong()` passes `$message` on as it is; the contract carries it as its bytes.
                let message =
                    string_arg(self.strings(), "_doing_it_wrong", 2, "message", &message)?;
                self.ports
                    .notices
                    .doing_it_wrong("WP_List_Util::pluck", &message, "6.2.0");
                Ok(())
            })
        })
    }

    /// L3480-L3490: the IDs, `found_posts` and `max_num_pages` stored under the key, with the salt.
    fn cache_write(
        &self,
        this: &dyn QueryThis,
        state: &mut QueryState,
        run: &Execution,
    ) -> Result<(), QueryError> {
        let posts = Self::posts_of(state);
        let ids = self.pluck_ids(this, state, &posts)?;
        self.store(state, run, PhpValue::Array(ids))
    }

    /// `wp_cache_set_salted( $cache_key, array( 'posts' => $ids, 'found_posts' => …, 'max_num_pages' => … ),
    /// 'post-queries', $last_changed )`.
    pub(super) fn store(
        &self,
        state: &QueryState,
        run: &Execution,
        ids: PhpValue,
    ) -> Result<(), QueryError> {
        let value = PhpValue::Array(vec![
            (crate::php::key("posts"), ids),
            (
                crate::php::key("found_posts"),
                state.found_posts.clone().unwrap_or(PhpValue::Null),
            ),
            (
                crate::php::key("max_num_pages"),
                state.max_num_pages.clone().unwrap_or(PhpValue::Null),
            ),
        ]);
        // `$cache_key` is assigned only where the read's condition held; a callback that turned `cache_results` on
        // later leaves it undefined. RC2 then hands the cache null, which stock `WP_Object_Cache::set()` refuses with
        // its own `_doing_it_wrong()`; the `ObjectCache` key cannot be null, so nothing is written and nothing raised
        // (compat/query-run/breaks.json, `query-run:null-cache-key`).
        let Some(key) = &run.cache_key else {
            return Ok(());
        };
        self.query_cache()
            .set_salted(key, value, "post-queries", &run.last_changed)
    }

    /// `'ids' === $query_vars['fields']`.
    pub(super) fn fields_are(
        &self,
        state: &mut QueryState,
        mode: &str,
    ) -> Result<bool, QueryError> {
        Ok(identical(&self.qv(state, "fields")?, &string(mode)))
    }
}
