//! post.php's two MIME type helpers as natives (decision 1, as the `get_posts()` family): `wp_match_mime_types()`
//! (L3900) and `wp_post_mime_type_where()` (L3953), over [`speedyspec_wp_query::match_mime_types`] and
//! [`speedyspec_wp_query::post_mime_type_where`]. `WP_Query`'s `post_mime_type` clause calls the second through
//! PHP, so a call from either side runs the same rule.

use speedyspec_php::native::Args;
use speedyspec_php_serialize::PhpValue;
use speedyspec_php_serialize::semantics::to_php_string;

use crate::native::{R, fail};
use crate::query_native::{UntouchedNative, converted, php_in, php_out};

/// The MIME helpers' natives, by name under the namespace.
pub(crate) const NATIVES: [(&str, UntouchedNative); 2] = [
    ("wp_match_mime_types", wp_match_mime_types),
    ("wp_post_mime_type_where", wp_post_mime_type_where),
];

fn wp_match_mime_types(args: &Args<'_>) -> R {
    let x = converted(args, 2)?;
    let arg = |i: usize| x.get(i).map_or(Ok(PhpValue::Null), php_in);
    let matches = speedyspec_wp_query::match_mime_types(&arg(0)?, &arg(1)?).map_err(fail)?;
    php_out(&matches)
}

fn wp_post_mime_type_where(args: &Args<'_>) -> R {
    let x = converted(args, 2)?;
    let types = x.first().map_or(Ok(PhpValue::Null), php_in)?;
    let alias = x.get(1).map_or(Ok(PhpValue::Str(Vec::new())), php_in)?;
    let clause = speedyspec_wp_query::post_mime_type_where(&types, &to_php_string(&alias));
    php_out(&PhpValue::Str(clause))
}
