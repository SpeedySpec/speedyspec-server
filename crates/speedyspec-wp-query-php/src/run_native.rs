//! The native functions of `WP_Query`'s run side, under [`NATIVE`](crate::NATIVE) with the `query_` prefix, each
//! given the `WP_Query` object first: `query_get_posts( $q )`, `query_query( $q, $query )`,
//! `query_set_found_posts( $q, $query_vars, $limits )`, `query_generate_cache_key( $q, $args, $sql )`, and the two
//! deprecated lazy-load methods, `query_lazyload_term_meta( $q, $check, $term_id )` and
//! `query_lazyload_comment_meta( $q, $check, $comment_id )`.
//!
//! Each runs WordPress's method body ([`QueryRunnerApi`]'s `*_with`) over the object's state as the parse natives
//! do ([`crate::query_native`]): the object's properties are read in `WP_Query`'s scope, the body runs, and what
//! changed is written back, also when the body failed. An exact `WP_Query` runs every step in Rust, its held
//! `meta_query`, `date_query` and `tax_query` objects called in PHP; a subclass's object has each `$this->` step
//! called on it, `set_found_posts()` apart: it is private, so WordPress's own body always runs.
//!
//! Decision 4's boundaries hold on both paths: a hook not given `$this` that has a callback, and a call to a port
//! whose bound adapter is PHP ([`crate::Boundary`]), see the state on the object and keep what they change.
//!
//! `query_query()` takes its argument unconverted (a raw function), so `$this->query = wp_parse_args( $query );
//! $this->query_vars = $this->query;` copies the caller's own array, references and all, as PHP does. Phase 4's
//! bodies are one line each: `return N\query_get_posts( $this );`, `return N\query_query( $this, $query );`,
//! `N\query_set_found_posts( $this, $query_vars, $limits );`, `return N\query_generate_cache_key( $this, $args,
//! $sql );` and `return N\query_lazyload_term_meta( $this, $check, $term_id );`.

use speedyspec_php::native::Args;
use speedyspec_php_ext::Value;
use speedyspec_php_serialize::PhpValue;

use crate::codec::string;
use crate::native::{Native, R, a, fail, object, shared};
use crate::query_adapters::bytes_or_text;
use crate::query_native::{UntouchedNative, converted, optional, php_in, php_out, with_runner};
use crate::query_this::Argument;

/// The run-side natives, by name under the namespace.
pub(crate) const NATIVES: [(&str, Native); 5] = [
    ("query_get_posts", query_get_posts),
    ("query_set_found_posts", query_set_found_posts),
    ("query_generate_cache_key", query_generate_cache_key),
    ("query_lazyload_term_meta", query_lazyload_term_meta),
    ("query_lazyload_comment_meta", query_lazyload_comment_meta),
];

/// The run-side natives that take an argument as PHP holds it.
pub(crate) const UNTOUCHED_NATIVES: [(&str, UntouchedNative); 1] = [("query_query", query_query)];

/// `get_posts()` (L1928-L3700): `$this->posts`, or the `id=>parent` map.
fn query_get_posts(x: &[Value]) -> R {
    let object = object(x)?;
    let posts = with_runner(
        &object,
        &mut PhpValue::Null,
        None,
        None,
        |runner, this, state, _| runner.get_posts_with(this, state),
    )?;
    php_out(&posts)
}

/// `query( $query )` (L4003): `init()`, the arguments kept as PHP passed them, then `$this->get_posts()`'s answer.
fn query_query(args: &Args<'_>) -> R {
    let x = converted(args, 2)?;
    let object = object(&x)?;
    let query = optional(&x, 1, PhpValue::Str(Vec::new()))?;
    let argument = (args.len() > 1).then(|| Argument::Passed(args.pass(1)));
    let posts = with_runner(
        &object,
        &mut PhpValue::Null,
        None,
        argument,
        |runner, this, state, _| runner.query_with(this, state, &query),
    )?;
    php_out(&posts)
}

/// `set_found_posts( $query_vars, $limits )` (L3713).
fn query_set_found_posts(x: &[Value]) -> R {
    let object = object(x)?;
    let query_vars = php_in(&a(x, 1))?;
    let limits = php_in(&a(x, 2))?;
    with_runner(
        &object,
        &mut PhpValue::Null,
        None,
        None,
        |runner, this, state, _| runner.set_found_posts_with(this, state, &query_vars, &limits),
    )?;
    Ok(Value::Null)
}

/// `generate_cache_key( array $args, $sql )` (L5055): `query_cache_key` written, and answered.
fn query_generate_cache_key(x: &[Value]) -> R {
    let object = object(x)?;
    let args = php_in(&a(x, 1))?;
    let sql = bytes_or_text(&php_in(&a(x, 2))?).map_err(fail)?;
    let key = with_runner(
        &object,
        &mut PhpValue::Null,
        None,
        None,
        |runner, this, state, _| runner.generate_cache_key_with(this, state, &args, &sql),
    )?;
    Ok(string(&key))
}

/// `lazyload_term_meta( $check, $term_id )` (L5172): the deprecation notice, then `$check`. It reads and writes no
/// property, so the object's state is not read.
fn query_lazyload_term_meta(x: &[Value]) -> R {
    let object = object(x)?;
    let check = php_in(&a(x, 1))?;
    let term_id = php_in(&a(x, 2))?;
    let shared = shared()?;
    let runner = &shared.runner;
    let this = runner.native(object);
    let check = runner
        .lazyload_term_meta_with(&this, check, &term_id)
        .map_err(fail)?;
    php_out(&check)
}

/// `lazyload_comment_meta( $check, $comment_id )` (L5187): the deprecation notice, then `$check`.
fn query_lazyload_comment_meta(x: &[Value]) -> R {
    let object = object(x)?;
    let check = php_in(&a(x, 1))?;
    let comment_id = php_in(&a(x, 2))?;
    let shared = shared()?;
    let runner = &shared.runner;
    let this = runner.native(object);
    let check = runner
        .lazyload_comment_meta_with(&this, check, &comment_id)
        .map_err(fail)?;
    php_out(&check)
}
