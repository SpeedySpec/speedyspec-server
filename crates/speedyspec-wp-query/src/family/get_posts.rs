//! `get_posts( $args )` (post.php L2678).

use speedyspec_php_serialize::PhpValue;
use speedyspec_wp_query_contracts::QueryError;

use super::{PostFamilyApi, defaults, get, set};
use crate::php::ids::wp_parse_id_list;
use crate::php::{count, identical, list, string, truthy};

impl PostFamilyApi {
    /// `get_posts()`'s argument shaping (L2678-L2729), without running it: post.php's defaults under the arguments,
    /// `post_status` `inherit` for attachments or `publish` where it is empty, `posts_per_page` from a non-empty
    /// `numberposts` where it is empty, `cat` from `category`, `include` (as `post__in`, `posts_per_page` its count)
    /// or else `exclude` (as `post__not_in`) through `wp_parse_id_list()`, then `ignore_sticky_posts` and
    /// `no_found_rows`: the array `WP_Query::query()` is given.
    pub fn get_posts_args(&self, args: &PhpValue) -> Result<PhpValue, QueryError> {
        let strings = self.runner.strings();
        let mut parsed = self.parse_args(
            args,
            defaults(vec![
                ("numberposts", PhpValue::Int(5)),
                ("category", PhpValue::Int(0)),
                ("orderby", string("date")),
                ("order", string("DESC")),
                ("include", list(Vec::new())),
                ("exclude", list(Vec::new())),
                ("meta_key", string("")),
                ("meta_value", string("")),
                ("post_type", string("post")),
                ("suppress_filters", PhpValue::Bool(true)),
            ]),
        )?;
        if !truthy(&get(&parsed, "post_status")) {
            let status = if identical(&get(&parsed, "post_type"), &string("attachment")) {
                "inherit"
            } else {
                "publish"
            };
            set(&mut parsed, "post_status", string(status));
        }
        if truthy(&get(&parsed, "numberposts")) && !truthy(&get(&parsed, "posts_per_page")) {
            let number = get(&parsed, "numberposts");
            set(&mut parsed, "posts_per_page", number);
        }
        if truthy(&get(&parsed, "category")) {
            let category = get(&parsed, "category");
            set(&mut parsed, "cat", category);
        }
        if truthy(&get(&parsed, "include")) {
            let included = wp_parse_id_list(strings, &get(&parsed, "include"))?;
            // Only the number of posts included.
            set(
                &mut parsed,
                "posts_per_page",
                PhpValue::Int(count(&included)? as i64),
            );
            set(&mut parsed, "post__in", included);
        } else if truthy(&get(&parsed, "exclude")) {
            let excluded = wp_parse_id_list(strings, &get(&parsed, "exclude"))?;
            set(&mut parsed, "post__not_in", excluded);
        }
        set(&mut parsed, "ignore_sticky_posts", PhpValue::Bool(true));
        set(&mut parsed, "no_found_rows", PhpValue::Bool(true));
        Ok(PhpValue::Array(parsed))
    }

    /// `get_posts( $args )` (L2678): `( new WP_Query() )->query()` of [`get_posts_args`](Self::get_posts_args)'s
    /// array, through [`PostQuery`](speedyspec_wp_posts_contracts::PostQuery).
    pub fn get_posts(&self, args: &PhpValue) -> Result<PhpValue, QueryError> {
        let args = self.get_posts_args(args)?;
        self.run_query(args)
    }
}
