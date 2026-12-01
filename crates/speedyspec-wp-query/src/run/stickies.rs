//! The sticky posts at the top of the home query's first page (class-wp-query.php L3602-L3649): `sticky_posts` read
//! (a decision-4 boundary where its option filters are hooked), each post of the page that is sticky moved to the
//! front in order (strict `in_array()`, `array_splice()` re-keying, `array_search()` and `unset()` of the sticky
//! list), the rest of the list less `post__not_in` (`array_diff()`, compared as strings), and the stickies not on
//! the page fetched with the nested `get_posts()` (posts-contracts' `PostQuery::get_posts`, RC2's nine arguments)
//! and spliced in after them.

use speedyspec_php_serialize::{PhpKey, PhpValue};
use speedyspec_wp_query_contracts::{QueryError, QueryState};

use super::QueryRunnerApi;
use super::build::Build;
use super::ports::post_error;
use super::vars::on;
use crate::parse::vars::read;
use crate::parse::{QueryThis, across};
use crate::php::array::{array_diff, array_search_strict, array_splice, in_array_strict};
use crate::php::sort::spaceship;
use crate::php::{count_value, foreach_values, key, string, truthy, type_error};

impl QueryRunnerApi {
    /// L3602-L3649.
    pub(super) fn stickies(
        &self,
        this: &dyn QueryThis,
        state: &mut QueryState,
        build: &Build,
    ) -> Result<(), QueryError> {
        let sticky_option = self.option_this(this, state, "sticky_posts")?;
        if !on(&state.flags.is_home)
            || spaceship(self.strings(), &build.page, &PhpValue::Int(1))?
                == std::cmp::Ordering::Greater
        {
            return Ok(());
        }
        let PhpValue::Array(mut sticky_posts) = sticky_option else {
            return Ok(());
        };
        if sticky_posts.is_empty() || truthy(&self.qv(state, "ignore_sticky_posts")?) {
            return Ok(());
        }
        let objects = &*self.ports.parser.objects;
        let num_posts = count_value(objects, &Self::posts_of(state))?;
        let mut sticky_offset: i64 = 0;
        for i in 0..num_posts {
            let at = PhpValue::Int(i);
            let post = self.posts_entry(state, &at)?;
            let id = self.parser.property_of(&post, b"ID")?;
            if !in_array_strict(&id, &sticky_posts) {
                continue;
            }
            // `$sticky_post = $this->posts[ $i ];`, read again.
            let sticky_post = self.posts_entry(state, &at)?;
            let posts = Self::spliced(state)?;
            array_splice(posts, i, Some(1), Vec::new());
            array_splice(posts, sticky_offset, Some(0), vec![sticky_post.clone()]);
            this.replaced("posts");
            sticky_offset += 1;
            let id = self.parser.property_of(&sticky_post, b"ID")?;
            // `array_search()`'s `false` is the key `0` to `unset()`.
            let offset = array_search_strict(&id, &sticky_posts).unwrap_or(PhpKey::Int(0));
            sticky_posts.retain(|(k, _)| *k != offset);
        }

        if !sticky_posts.is_empty() && !self.qv_empty(state, "post__not_in")? {
            let not_in = self.qv(state, "post__not_in")?;
            let PhpValue::Array(not_in) = &not_in else {
                // A variadic parameter's `TypeError` names no parameter.
                return Err(QueryError::Type(format!(
                    "array_diff(): Argument #2 must be of type array, {} given",
                    crate::php::value_name(&not_in)
                )));
            };
            sticky_posts = array_diff(self.strings(), &sticky_posts, not_in)?;
        }
        if sticky_posts.is_empty() {
            return Ok(());
        }
        let per_page = sticky_posts.len() as i64;
        let mut args = vec![
            (key("post__in"), PhpValue::Array(sticky_posts)),
            (key("post_type"), build.post_type.clone()),
            (key("post_status"), string("publish")),
            (key("posts_per_page"), PhpValue::Int(per_page)),
        ];
        for name in [
            "suppress_filters",
            "cache_results",
            "update_post_meta_cache",
            "update_post_term_cache",
            "lazy_load_term_meta",
        ] {
            args.push((key(name), self.qv(state, name)?));
        }
        let stickies = across(this, state, || {
            self.ports
                .stickies
                .get_posts(PhpValue::Array(args))
                .map_err(post_error)
        })?;
        for sticky_post in foreach_values(&*self.ports.parser.objects, &stickies)? {
            array_splice(
                Self::spliced(state)?,
                sticky_offset,
                Some(0),
                vec![sticky_post],
            );
            this.replaced("posts");
            sticky_offset += 1;
        }
        Ok(())
    }

    /// `$this->posts[ $i ]`: an array's entry as PHP reads it, a live `ArrayAccess` list's `offsetGet()`.
    /// The list is read where it is held, not copied.
    fn posts_entry(&self, state: &QueryState, at: &PhpValue) -> Result<PhpValue, QueryError> {
        match state.posts.as_ref().unwrap_or(&PhpValue::Null) {
            posts @ PhpValue::Custom { .. } => self.ports.parser.objects.offset_get(posts, at),
            posts => read(posts, at),
        }
    }

    /// `$this->posts` as `array_splice()`'s by-reference `array` argument: anything but an array (a live `Countable`
    /// list the count took) is its `TypeError`.
    fn spliced(state: &mut QueryState) -> Result<&mut Vec<(PhpKey, PhpValue)>, QueryError> {
        match state.posts.as_mut() {
            Some(PhpValue::Array(posts)) => Ok(posts),
            other => {
                let given = other.map_or(PhpValue::Null, |v| v.clone());
                Err(type_error("array_splice", 1, "array", "array", &given))
            }
        }
    }
}
