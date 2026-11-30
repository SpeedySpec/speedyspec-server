//! post.php's `get_posts()` family as natives, each under its own name in [`NATIVE`](crate::NATIVE) (decision 1),
//! and [`NativePostQuery`], the posts-contracts `PostQuery` the family runs its `WP_Query` through.
//!
//! - `get_posts( $args = null )` (L2678), `get_children( $args = '', $output = OBJECT )` (L1007),
//!   `get_pages( $args = array() )` (L6772) and `wp_get_recent_posts( $args = array(), $output = ARRAY_A )`
//!   (L4723) run [`PostFamilyApi`](speedyspec_wp_query::PostFamilyApi)'s bodies. None is given a query, so none
//!   lends a state; the nested `WP_Query` makes its own boundaries.
//! - [`NativePostQuery`] (Adapter, behind posts-contracts' port): `query( $args )` makes `new WP_Query()` in PHP and
//!   runs `query()`'s body on it in Rust (the exact class, every step native), answering `posts` as the query holds
//!   them; `get_posts( $args )` is the family's `get_posts()`. The worker binds it at posts-php's `POST_QUERY`
//!   (Task 9, the Composition Root).
//!
//! **Exception identity.** posts-contracts' `PostError` carries no PHP object, so a throwable met inside the nested
//! query travels as the kept exception (`adapters::park`): every PHP failure inside the nested query is kept where it
//! is met (the hooks, the ports, the state's writes), and a PHP call `NativePostQuery` makes itself keeps the one it
//! catches, before it answers `PostError::Hook`. The outer native's `fail()` (or its `settled`) then rethrows that
//! very object, and nothing stays kept after it.

use speedyspec_php::native::Args;
use speedyspec_php_ext::Value;
use speedyspec_php_serialize::PhpValue;
use speedyspec_wp_hooks_contracts::HookError;
use speedyspec_wp_posts_contracts::{PostError, PostQuery};
use speedyspec_wp_query_contracts::QueryError;

use crate::adapters::thrown_error;
use crate::codec::helper_untouched;
use crate::native::{R, fail, shared};
use crate::query_adapters::bytes_or_text;
use crate::query_native::{UntouchedNative, converted, php_in, php_out, run_on};

/// The `get_posts()` family's natives, by name under the namespace.
pub(crate) const NATIVES: [(&str, UntouchedNative); 4] = [
    ("get_posts", get_posts),
    ("get_children", get_children),
    ("get_pages", get_pages),
    ("wp_get_recent_posts", wp_get_recent_posts),
];

/// A query failure as posts-contracts report it; a PHP exception behind it stays kept.
fn post_error(e: QueryError) -> PostError {
    match e {
        QueryError::Database(message) => PostError::Db(message),
        other => PostError::Hook(HookError::message(other.to_string())),
    }
}

/// posts-contracts' `PostQuery` over a native `WP_Query` (see the module's docs).
pub struct NativePostQuery;

impl PostQuery for NativePostQuery {
    /// `( new WP_Query() )->query( $args )`, its `posts`.
    fn query(&self, args: PhpValue) -> Result<PhpValue, PostError> {
        let shared =
            shared().map_err(|_| PostError::Db("the query area is not available".into()))?;
        let object = helper_untouched("query_new_wp_query", &[])
            .map_err(|thrown| post_error(thrown_error(thrown)))?;
        let ran = run_on(
            &shared.surface,
            &object,
            None,
            &mut PhpValue::Null,
            None,
            None,
            |surface, this, state, _| surface.runner().query_with(this, state, &args),
        )
        .map_err(|thrown| post_error(thrown_error(thrown)))?;
        ran.into_result().map_err(post_error)
    }

    /// `get_posts( $args )` (post.php L2678).
    fn get_posts(&self, args: PhpValue) -> Result<PhpValue, PostError> {
        let shared =
            shared().map_err(|_| PostError::Db("the query area is not available".into()))?;
        shared.family.get_posts(&args).map_err(post_error)
    }
}

/// Argument `i`, or `default` where it was left out.
fn given(
    x: &[Value],
    i: usize,
    default: PhpValue,
) -> Result<PhpValue, speedyspec_php::native::NativeError> {
    match x.get(i) {
        Some(value) => php_in(value),
        None => Ok(default),
    }
}

/// An `$output` argument as the family compares it with `OBJECT`, `ARRAY_A` and `ARRAY_N`.
fn output(
    x: &[Value],
    i: usize,
    default: &str,
) -> Result<Vec<u8>, speedyspec_php::native::NativeError> {
    let value = given(x, i, PhpValue::Str(default.as_bytes().to_vec()))?;
    bytes_or_text(&value).map_err(fail)
}

fn get_posts(args: &Args<'_>) -> R {
    let x = converted(args, 1)?;
    let query_args = given(&x, 0, PhpValue::Null)?;
    let posts = shared()?.family.get_posts(&query_args).map_err(fail)?;
    php_out(&posts)
}

fn get_children(args: &Args<'_>) -> R {
    let x = converted(args, 2)?;
    let query_args = given(&x, 0, PhpValue::Str(Vec::new()))?;
    let output = output(&x, 1, "OBJECT")?;
    let children = shared()?
        .family
        .get_children(&query_args, &output)
        .map_err(fail)?;
    php_out(&children)
}

fn get_pages(args: &Args<'_>) -> R {
    let x = converted(args, 1)?;
    let query_args = given(&x, 0, PhpValue::Array(Vec::new()))?;
    let pages = shared()?.family.get_pages(&query_args).map_err(fail)?;
    php_out(&pages)
}

fn wp_get_recent_posts(args: &Args<'_>) -> R {
    let x = converted(args, 2)?;
    let query_args = given(&x, 0, PhpValue::Array(Vec::new()))?;
    let output = output(&x, 1, "ARRAY_A")?;
    let posts = shared()?
        .family
        .recent_posts(&query_args, &output)
        .map_err(fail)?;
    php_out(&posts)
}
