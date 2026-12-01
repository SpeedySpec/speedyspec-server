//! `wp_get_recent_posts( $args, $output )` (post.php L4723).

use speedyspec_php_serialize::PhpValue;
use speedyspec_wp_query_contracts::QueryError;

use super::{Args, PostFamilyApi, defaults};
use crate::php::cast::absint;
use crate::php::{foreach_pairs, is_numeric, key, string, string_arg, truthy};

/// The deprecation's message (L4726), before `__()`.
const NUMBER_DEPRECATED: &str =
    "Passing an integer number of posts is deprecated. Pass an array of arguments instead.";

impl PostFamilyApi {
    /// `wp_get_recent_posts( $args, $output )` (L4723): a number deprecated (`_deprecated_argument()`) and read as
    /// `numberposts`, the defaults under the arguments, then `get_posts()`; for `ARRAY_A` each post's
    /// `get_object_vars()` by its key (none an empty array), else the posts, `false` for none.
    pub fn recent_posts(&self, args: &PhpValue, output: &[u8]) -> Result<PhpValue, QueryError> {
        let mut args = args.clone();
        if is_numeric(&args) {
            let message = self.runner.translate(NUMBER_DEPRECATED)?;
            let message = string_arg(
                self.runner.strings(),
                "_deprecated_argument",
                3,
                "message",
                &message,
            )?;
            self.runner.ports().notices.query_deprecated_argument(
                "wp_get_recent_posts",
                "3.1.0",
                &message,
            )?;
            args = PhpValue::Array(vec![(key("numberposts"), PhpValue::Int(absint(&args)))]);
        }
        let parsed = self.parse_args(
            &args,
            defaults(vec![
                ("numberposts", PhpValue::Int(10)),
                ("offset", PhpValue::Int(0)),
                ("category", PhpValue::Int(0)),
                ("orderby", string("post_date")),
                ("order", string("DESC")),
                ("include", string("")),
                ("exclude", string("")),
                ("meta_key", string("")),
                ("meta_value", string("")),
                ("post_type", string("post")),
                (
                    "post_status",
                    string("draft, publish, future, pending, private"),
                ),
                ("suppress_filters", PhpValue::Bool(true)),
            ]),
        )?;
        let results = self.get_posts(&PhpValue::Array(parsed))?;
        // Backward compatibility. Prior to 3.1 expected posts to be returned in array.
        if output == b"ARRAY_A" {
            let mut posts: Args = Vec::new();
            for (key, result) in foreach_pairs(&*self.runner.parser().ports().objects, &results)? {
                let vars = PhpValue::Array(self.object_vars(&result)?);
                match posts.iter_mut().find(|(k, _)| *k == key) {
                    Some(slot) => slot.1 = vars,
                    None => posts.push((key, vars)),
                }
            }
            return Ok(PhpValue::Array(posts));
        }
        Ok(if truthy(&results) {
            results
        } else {
            PhpValue::Bool(false)
        })
    }
}
