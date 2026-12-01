//! post.php's `get_posts()` family as natives, each under its own name in [`NATIVE`](crate::NATIVE) (decision 1),
//! and [`NativePostQuery`], the posts-contracts `PostQuery` the family runs its `WP_Query` through.
//!
//! - `get_posts( $args = null )` (L2678), `get_children( $args = '', $output = OBJECT )` (L1007),
//!   `get_pages( $args = array() )` (L6772) and `wp_get_recent_posts( $args = array(), $output = ARRAY_A )`
//!   (L4723) run [`PostFamilyApi`](speedyspec_wp_query::PostFamilyApi)'s bodies. None is given a query, so none
//!   lends a state; the nested `WP_Query` makes its own boundaries.
//! - [`NativePostQuery`] (Adapter, behind posts-contracts' port): `query( $args )` makes `new WP_Query()` through
//!   the `SpeedySpec\WpQuery\Php\new_query()` helper and runs `query()`'s body on it in Rust
//!   ([`QueryRunnerApi::query_with`](speedyspec_wp_query::QueryRunnerApi::query_with) on the exact class, every step
//!   native), answering `posts` as the query holds them; `get_posts( $args )` is
//!   [`PostFamilyApi::get_posts`](speedyspec_wp_query::PostFamilyApi::get_posts). [`QueryArea::post_query`](crate::QueryArea::post_query)
//!   hands out the one instance, bound at [`STICKY_POSTS`](crate::STICKY_POSTS) too, and the runtime binds it at
//!   posts-php's `POST_QUERY` (decision 1, the Composition Root).
//! - The family and the run side's sticky posts reach it through [`StickyPosts`], a [`Resolved`] at `STICKY_POSTS`
//!   (P3), not through the instance itself, so the two hold no `Rc` of each other.
//!
//! **Exception identity.** posts-contracts' `PostError` names no PHP object of its own, so a throwable met inside the
//! nested query is kept where it is met (`adapters::park`: the hooks, the ports, the state's writes), and a PHP call
//! `NativePostQuery` makes itself keeps the one it catches, before it answers `PostError::Hook`. Then:
//! - inside this crate's natives (the family's `get_posts()`, the sticky posts of a running `WP_Query`), through
//!   [`StickyPosts`], it stays kept: the outer native's `fail()` (or its `settled`) rethrows that very object, and
//!   nothing stays kept after it;
//! - for any other caller (posts-php's `wp_insert_post()` asking at `POST_QUERY`, a Rust caller), through the
//!   port's own methods, it is taken back and carried whole as the `HookError`'s payload, as posts-php's own ports
//!   carry theirs, so that caller's native rethrows the same object and nothing stays kept here. Such a caller also
//!   gets the posts copied ([`copied`](crate::codec::copied)): it cannot read this crate's live markers.

use std::any::Any;
use std::rc::Rc;

use speedyspec_php::native::Args;
use speedyspec_php_ext::Value;
use speedyspec_php_serialize::PhpValue;
use speedyspec_wp_hooks_contracts::HookError;
use speedyspec_wp_posts_contracts::{PostError, PostQuery};
use speedyspec_wp_query_contracts::QueryError;

use crate::adapters::{Resolved, describe, exists, is_parked, stopped, take_parked, thrown_error};
use crate::boundary::crossing_post;
use crate::codec::{copied, helper_untouched, kept};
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

/// posts-contracts' `PostQuery` over a native `WP_Query` (see the module's docs). Its port methods answer a caller
/// outside this crate's natives; [`StickyPosts`] runs the same bodies for the natives.
pub struct NativePostQuery {
    _private: (),
}

impl NativePostQuery {
    pub(crate) fn new() -> NativePostQuery {
        NativePostQuery { _private: () }
    }

    /// `( new WP_Query() )->query( $args )`, its `posts` as the query holds them; a PHP exception stays kept.
    fn query_kept(&self, args: &PhpValue) -> Result<PhpValue, PostError> {
        let shared =
            shared().map_err(|_| PostError::Db("the query area is not available".into()))?;
        let object = helper_untouched("new_query", &[])
            .map_err(|thrown| post_error(thrown_error(thrown)))?;
        let ran = run_on(
            &shared.surface,
            &object,
            None,
            &mut PhpValue::Null,
            None,
            None,
            |surface, this, state, _| surface.runner().query_with(this, state, args),
        )
        .map_err(|thrown| post_error(thrown_error(thrown)))?;
        ran.into_result().map_err(post_error)
    }

    /// `get_posts( $args )` (post.php L2678); a PHP exception stays kept.
    fn get_posts_kept(&self, args: &PhpValue) -> Result<PhpValue, PostError> {
        let shared =
            shared().map_err(|_| PostError::Db("the query area is not available".into()))?;
        shared.family.get_posts(args).map_err(post_error)
    }
}

/// Runs one call for a caller outside this crate's natives: a boundary (an outer query's lent state is on its object
/// while the nested query's hooks run), its live values kept for the request, the posts copied, and a kept exception
/// taken back as the payload of its `PostError::Hook`.
fn for_caller(call: impl FnOnce() -> Result<PhpValue, PostError>) -> Result<PhpValue, PostError> {
    if is_parked() {
        // An exception another call kept is not rethrown yet: WordPress would not have got here.
        return Err(post_error(stopped()));
    }
    let out = kept(|| {
        let posts = crossing_post(call)?;
        copied(&posts).map_err(|thrown| post_error(thrown_error(thrown)))
    });
    match take_parked() {
        Some(exception) => {
            let (class, message) = describe(&exception);
            Err(PostError::Hook(HookError {
                message: format!("{class}: {message}"),
                payload: Some(Rc::new(exception) as Rc<dyn Any>),
            }))
        }
        None => out,
    }
}

impl PostQuery for NativePostQuery {
    /// `( new WP_Query() )->query( $args )`, its `posts`.
    fn query(&self, args: PhpValue) -> Result<PhpValue, PostError> {
        for_caller(|| self.query_kept(&args))
    }

    /// `get_posts( $args )` (post.php L2678).
    fn get_posts(&self, args: PhpValue) -> Result<PhpValue, PostError> {
        for_caller(|| self.get_posts_kept(&args))
    }
}

/// The `PostQuery` the family and the run side's sticky posts use: the port bound at `STICKY_POSTS`, resolved per
/// call ([`Resolved`]). Where that is the area's own [`NativePostQuery`] (the default), its bodies run as this crate's
/// natives need them: a boundary, the live posts, a kept exception left kept for the outer native to rethrow. Any
/// other binding is called through its port, as the run side always called it.
pub(crate) struct StickyPosts {
    resolved: Resolved<dyn PostQuery>,
    own: Rc<NativePostQuery>,
    /// Whether the own bodies run as a decision-4 boundary: for the run side, whose sticky posts' query runs while
    /// the outer query's state is lent; the family lends nothing.
    boundary: bool,
}

impl StickyPosts {
    pub(crate) fn new(
        resolved: Resolved<dyn PostQuery>,
        own: Rc<NativePostQuery>,
        boundary: bool,
    ) -> StickyPosts {
        StickyPosts {
            resolved,
            own,
            boundary,
        }
    }

    /// Runs one of the own bodies, as a boundary where it is one.
    fn own<T>(&self, call: impl FnOnce() -> Result<T, PostError>) -> Result<T, PostError> {
        if self.boundary {
            crossing_post(call)
        } else {
            call()
        }
    }

    /// The bound port, or `None` where it is the area's own instance.
    fn other(&self) -> Result<Option<Rc<dyn PostQuery>>, PostError> {
        let port = self.resolved.port().map_err(post_error)?;
        Ok((!std::ptr::addr_eq(Rc::as_ptr(&port), Rc::as_ptr(&self.own))).then_some(port))
    }
}

impl PostQuery for StickyPosts {
    fn query(&self, args: PhpValue) -> Result<PhpValue, PostError> {
        match self.other()? {
            Some(port) => port.query(args),
            None => self.own(|| self.own.query_kept(&args)),
        }
    }

    fn get_posts(&self, args: PhpValue) -> Result<PhpValue, PostError> {
        match self.other()? {
            Some(port) => port.get_posts(args),
            // `get_posts()` undeclared (a bare worker without post.php): the contract's neutral answer, as every port
            // to code that is not there gives (the run side's `NoStickies`).
            None if !exists("get_posts") => Ok(PhpValue::Array(Vec::new())),
            None => self.own(|| self.own.get_posts_kept(&args)),
        }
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
