//! The post loop: `next_post()`, `the_post()`, `have_posts()` and `rewind_posts()` (class-wp-query.php
//! L3774-L3912).

use std::cmp::Ordering;

use speedyspec_php_serialize::{PhpKey, PhpValue};
use speedyspec_wp_query_contracts::{QueryError, QueryState};

use super::{Fire, QueryLoopApi, value};
use crate::parse::{QueryThis, across};
use crate::php::sort::spaceship;
use crate::php::{identical, increment, list, plus_one, string, truthy, type_error};

/// `next_post()` (L3774).
pub const NEXT_POST_FIELDS: &[&str] = &["current_post", "posts", "post"];

/// `rewind_posts()` (L3908).
pub const REWIND_POSTS_FIELDS: &[&str] = &["current_post", "post_count", "posts", "post"];

/// `have_posts()` (L3871): the cursor, the count, `before_loop` and `in_the_loop`, and `$this->rewind_posts()`'s.
pub const HAVE_POSTS_FIELDS: &[&str] = &[
    "current_post",
    "post_count",
    "posts",
    "post",
    "in_the_loop",
    "before_loop",
];

/// `the_post()` (L3793): the loop's, `fields` and the cache flags among the vars, then `$this->next_post()`'s and
/// `$this->setup_postdata()`'s.
pub const THE_POST_FIELDS: &[&str] = &[
    "current_post",
    "post_count",
    "posts",
    "post",
    "in_the_loop",
    "before_loop",
    "query_vars",
    "tax_query",
    "queried_object",
    "queried_object_id",
    "is_category",
    "is_tag",
    "is_tax",
    "is_post_type_archive",
    "is_posts_page",
    "is_singular",
    "is_author",
    "is_page",
    "is_single",
    "is_feed",
];

/// `true`, `false` and the ints the loop writes.
fn bool_value(b: bool) -> Option<PhpValue> {
    Some(PhpValue::Bool(b))
}

impl QueryLoopApi {
    /// `$a < $b` as PHP 8 compares two values.
    pub(crate) fn less(&self, a: &PhpValue, b: &PhpValue) -> Result<bool, QueryError> {
        Ok(spaceship(&*self.parser().ports().strings, a, b)? == Ordering::Less)
    }

    /// `$a > $b` as PHP 8 compares two values.
    pub(crate) fn greater(&self, a: &PhpValue, b: &PhpValue) -> Result<bool, QueryError> {
        Ok(spaceship(&*self.parser().ports().strings, a, b)? == Ordering::Greater)
    }

    /// `next_post()` (L3774): `++$this->current_post`, then `$this->post = $this->posts[ $this->current_post ]`, and
    /// that post. Past the end the offset is undefined, so the post is null (PHP warns). It calls nothing a subclass
    /// can override.
    ///
    /// Its fields, the properties it reads and writes: [`NEXT_POST_FIELDS`].
    pub fn next_post_with(
        &self,
        _this: &dyn QueryThis,
        state: &mut QueryState,
    ) -> Result<PhpValue, QueryError> {
        let current = increment(&value(&state.current_post))?;
        state.current_post = Some(current.clone());
        let post = self.offset(&value(&state.posts), &current)?;
        state.post = Some(post.clone());
        Ok(post)
    }

    /// `the_post()` (L3793), a Composed Method: `global $post`; outside the loop, the caches primed by `fields`; `in_the_loop` set
    /// and `before_loop` cleared; `loop_start` with `$this` at `current_post === -1`; the global `$post` set to
    /// `$this->next_post()`'s answer (a full post for `ids` and partial rows, set again); then
    /// `$this->setup_postdata( $post )`.
    ///
    /// Its fields, the properties it reads and writes: [`THE_POST_FIELDS`].
    pub fn the_post_with(
        &self,
        this: &dyn QueryThis,
        state: &mut QueryState,
    ) -> Result<(), QueryError> {
        self.declare_globals(this, state, &["post"])?;
        if !truthy(&value(&state.in_the_loop)) {
            self.prime_the_loop(this, state)?;
        }
        state.in_the_loop = bool_value(true);
        state.before_loop = bool_value(false);
        if identical(&value(&state.current_post), &PhpValue::Int(-1)) {
            // Loop has just started.
            self.fire(
                this,
                state,
                "loop_start",
                vec![this.owner()],
                Fire::RefArray,
            )?;
        }
        let post = this.next_post(state)?;
        self.set_global(this, state, "post", post.clone())?;
        let post = self.full_post(this, state, post)?;
        this.setup_postdata(state, &post)?;
        Ok(())
    }

    /// L3796-L3824: `update_post_author_caches()` of the posts, primed first by `_prime_post_caches()` and made full
    /// by `array_map( 'get_post', … )` where `fields` is not `all` (the ids as they are for `ids`, else the `ID` of
    /// each row that has one, through `array_reduce()`).
    fn prime_the_loop(
        &self,
        this: &dyn QueryThis,
        state: &mut QueryState,
    ) -> Result<(), QueryError> {
        let posts = &*self.parser().ports().posts;
        let fields = crate::parse::vars::query_var(state, "fields")?;
        let post_objects = if identical(&fields, &string("all")) {
            // Full post objects queried.
            value(&state.posts)
        } else {
            let post_ids = if identical(&fields, &string("ids")) {
                // Post IDs queried.
                value(&state.posts)
            } else {
                // Only partial objects queried, need to prime the cache for the loop.
                let rows = value(&state.posts);
                let PhpValue::Array(rows) = &rows else {
                    return Err(type_error("array_reduce", 1, "array", "array", &rows));
                };
                let mut carry = Vec::new();
                for (_, row) in rows {
                    if let Some(id) = self.isset_property(row, b"ID")? {
                        carry.push(id);
                    }
                }
                list(carry)
            };
            // `_get_non_cached_ids()`'s `array_filter( $object_ids, … )` takes an array only.
            let PhpValue::Array(entries) = post_ids else {
                return Err(type_error("array_filter", 1, "array", "array", &post_ids));
            };
            let ids: Vec<PhpValue> = entries.iter().map(|(_, id)| id.clone()).collect();
            let terms = truthy(&crate::parse::vars::query_var(
                state,
                "update_post_term_cache",
            )?);
            let meta = truthy(&crate::parse::vars::query_var(
                state,
                "update_post_meta_cache",
            )?);
            across(this, state, || posts.prime_post_caches(&ids, terms, meta))?;
            let objects = across(this, state, || posts.posts_from(&ids))?;
            // `array_map()` of one array keeps its keys.
            let keys: Vec<PhpKey> = entries.into_iter().map(|(k, _)| k).collect();
            PhpValue::Array(keys.into_iter().zip(objects).collect())
        };
        across(this, state, || {
            posts.update_post_author_caches(&post_objects)
        })
    }

    /// L3840-L3854: the post the loop sets up, for `fields` other than `all`: `get_post( $post )` of an id, or
    /// `get_post( $post->ID )` of a partial row that has one, each set as the global `$post` too.
    fn full_post(
        &self,
        this: &dyn QueryThis,
        state: &mut QueryState,
        post: PhpValue,
    ) -> Result<PhpValue, QueryError> {
        let fields = crate::parse::vars::query_var(state, "fields")?;
        if identical(&fields, &string("all")) {
            return Ok(post);
        }
        let posts = &*self.parser().ports().posts;
        let full = if identical(&fields, &string("ids")) {
            across(this, state, || posts.get_post(&post))?
        } else if let Some(id) = self.isset_property(&post, b"ID")? {
            across(this, state, || posts.get_post(&id))?
        } else {
            return Ok(post);
        };
        self.set_global(this, state, "post", full.clone())?;
        Ok(full)
    }

    /// `have_posts()` (L3871): `true` while `current_post + 1 < post_count`. At the last post (strictly
    /// `current_post + 1 === post_count`, and `post_count > 0`) `loop_end` with `$this`, then
    /// `$this->rewind_posts()`; with `0 === post_count` `before_loop` cleared and `loop_no_results` with `$this`.
    /// Then `in_the_loop` `false`, and `false`.
    ///
    /// Its fields, the properties it reads and writes: [`HAVE_POSTS_FIELDS`].
    pub fn have_posts_with(
        &self,
        this: &dyn QueryThis,
        state: &mut QueryState,
    ) -> Result<bool, QueryError> {
        let count = value(&state.post_count);
        if self.less(&plus_one(&value(&state.current_post))?, &count)? {
            return Ok(true);
        } else if identical(&plus_one(&value(&state.current_post))?, &count)
            && self.greater(&count, &PhpValue::Int(0))?
        {
            self.fire(this, state, "loop_end", vec![this.owner()], Fire::RefArray)?;
            // Do some cleaning up after the loop.
            this.rewind_posts(state)?;
        } else if identical(&PhpValue::Int(0), &count) {
            state.before_loop = bool_value(false);
            self.fire(
                this,
                state,
                "loop_no_results",
                vec![this.owner()],
                Fire::Action,
            )?;
        }
        state.in_the_loop = bool_value(false);
        Ok(false)
    }

    /// `rewind_posts()` (L3908): `current_post` back to `-1`, and `post` to `posts[0]` where `post_count > 0`. It
    /// calls nothing a subclass can override.
    ///
    /// Its fields, the properties it reads and writes: [`REWIND_POSTS_FIELDS`].
    pub fn rewind_posts_with(
        &self,
        _this: &dyn QueryThis,
        state: &mut QueryState,
    ) -> Result<(), QueryError> {
        state.current_post = Some(PhpValue::Int(-1));
        if self.greater(&value(&state.post_count), &PhpValue::Int(0))? {
            state.post = Some(self.offset(&value(&state.posts), &PhpValue::Int(0))?);
        }
        Ok(())
    }
}
