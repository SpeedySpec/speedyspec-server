//! The end of `get_posts()` (class-wp-query.php L3651-L3700): the `the_posts` filter (unless `suppress_filters`);
//! where there are posts, `post_count`, the posts as `WP_Post`s again, then `update_post_caches()` where the query is
//! unfiltered and the posts are identical to `$unfiltered_posts`, else `_prime_post_caches()` of their IDs (both
//! through [`PostObjects`](speedyspec_wp_query_contracts::PostObjects), only with `cache_results`), and `$this->post =
//! reset( $this->posts )`; else a count of 0 and an empty array; then `update_menu_item_cache()` and
//! `wp_queue_posts_for_term_meta_lazyload()`; and `$this->posts` as the answer.

use speedyspec_php_serialize::PhpValue;
use speedyspec_php_serialize::semantics::is_empty;
use speedyspec_wp_query_contracts::{QueryError, QueryState};

use super::QueryRunnerApi;
use super::build::Build;
use super::execute::Execution;
use crate::parse::{QueryThis, across};
use crate::php::array::wp_list_pluck;
use crate::php::{count_value, foreach_values, identical, reset, truthy};

impl QueryRunnerApi {
    /// L3651-L3700.
    pub(super) fn finish(
        &self,
        this: &dyn QueryThis,
        state: &mut QueryState,
        build: &Build,
        run: &Execution,
    ) -> Result<PhpValue, QueryError> {
        if self.filtering(state)? {
            let posts = Self::posts_of(state);
            let filtered = self.filter_this(this, state, "the_posts", &posts, &[])?;
            Self::set_posts(this, state, filtered);
        }
        let objects = &*self.ports.parser.objects;
        let post_objects = &*self.ports.parser.posts;
        if truthy(&Self::posts_of(state)) {
            state.post_count = Some(PhpValue::Int(count_value(objects, &Self::posts_of(state))?));
            let posts = Self::posts_of(state);
            let posts = self.posts_from(this, state, &posts)?;
            Self::set_posts(this, state, posts);
            if self.cache_results(state)? {
                let (terms, meta) = self.cache_flags(state)?;
                let posts = Self::posts_of(state);
                if run.unfiltered && identical(&run.unfiltered_posts, &posts) {
                    across(this, state, || {
                        post_objects.update_post_caches(&posts, &build.post_type, terms, meta)
                    })?;
                } else {
                    let ids = wp_list_pluck(objects, &*self.ports.notices, &posts, b"ID")?;
                    let ids = foreach_values(objects, &PhpValue::Array(ids))?;
                    across(this, state, || {
                        post_objects.prime_post_caches(&ids, terms, meta)
                    })?;
                }
            }
            state.post = Some(reset(objects, &Self::posts_of(state))?);
            this.replaced("post");
        } else {
            state.post_count = Some(PhpValue::Int(0));
            Self::set_posts(this, state, PhpValue::Array(Vec::new()));
        }
        if !is_empty(&Self::posts_of(state)) && truthy(&self.qv(state, "update_menu_item_cache")?) {
            let posts = Self::posts_of(state);
            across(this, state, || {
                self.ports.menus.update_menu_item_cache(&posts)
            })?;
        }
        if truthy(&self.qv(state, "lazy_load_term_meta")?) {
            let posts = Self::posts_of(state);
            across(this, state, || {
                post_objects.queue_term_meta_lazyload(&posts)
            })?;
        }
        Ok(Self::posts_of(state))
    }
}
