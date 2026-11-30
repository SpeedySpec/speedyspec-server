//! post.php's `WP_Query` callers (WordPress 7.2-RC2): `get_posts()` (L2678), `get_children()` (L1007),
//! `get_pages()` (L6772) and `wp_get_recent_posts()` (L4723).
//!
//! [`PostFamilyApi`] shapes each function's arguments as RC2 does (Composed Method: the defaults through
//! `wp_parse_args()`, then each rule in RC2's order) and runs the query through posts-contracts' [`PostQuery`]
//! (`( new WP_Query() )->query( $args )`), which the worker binds to the native `WP_Query` (decision 1): `get_posts()`
//! calls `PostQuery::query`, `get_children()` and `wp_get_recent_posts()` call `get_posts()`, and `get_pages()` calls
//! `PostQuery::query` with its own arguments. The id lists go through `wp_parse_id_list()` and `wp_parse_list()`, the
//! registries through posts-contracts, `update_post_cache()` and `get_page_children()` through the post objects port,
//! `get_object_vars()` through the objects port, and `get_user_by( 'login' )` through the users port.
//!
//! None of the four is given a query, so there is no `$wp_query` state to lend: their hooks (`get_pages_query_args`,
//! `get_pages`, the deprecation's action) run as they are.

mod children;
mod get_posts;
mod pages;
mod recent;

use std::rc::Rc;

use speedyspec_php_serialize::semantics::to_array_key;
use speedyspec_php_serialize::{PhpKey, PhpValue, from_hook_value, to_hook_value};
use speedyspec_wp_posts_contracts::PostQuery;
use speedyspec_wp_query_contracts::QueryError;

use crate::php::{is_public, key, type_error};
use crate::run::{QueryRunnerApi, SurfacePorts, post_error};

/// post.php's `WP_Query` callers, over the run side ([`QueryRunnerApi`], whose ports it reaches: the hooks, the
/// formatting helpers, the users, the post objects, the registries, `__()` and the notices), phase 4's
/// [`SurfacePorts`] (the globals) and the native `WP_Query` behind [`PostQuery`].
pub struct PostFamilyApi {
    runner: Rc<QueryRunnerApi>,
    ports: SurfacePorts,
    query: Rc<dyn PostQuery>,
}

/// A parsed argument array, as PHP holds it.
type Args = Vec<(PhpKey, PhpValue)>;

impl PostFamilyApi {
    /// The four functions over `runner`, `ports` and `query`.
    pub fn new(runner: Rc<QueryRunnerApi>, ports: SurfacePorts, query: Rc<dyn PostQuery>) -> Self {
        PostFamilyApi {
            runner,
            ports,
            query,
        }
    }

    /// The run side it reaches the ports through.
    pub fn runner(&self) -> &QueryRunnerApi {
        &self.runner
    }

    /// `( new WP_Query() )->query( $args )`, through [`PostQuery`].
    fn run_query(&self, args: PhpValue) -> Result<PhpValue, QueryError> {
        self.query.query(args).map_err(post_error)
    }

    /// `wp_parse_args( $args, $defaults )` (functions.php L4877): `$args` as the formatting port parses it, merged
    /// over `defaults` with `array_merge()`.
    fn parse_args(&self, args: &PhpValue, defaults: Args) -> Result<Args, QueryError> {
        let parsed = self.runner.parser().ports().formatting.parse_args(args)?;
        match parsed {
            PhpValue::Array(items) => Ok(array_merge(defaults, items)),
            other => Err(type_error("array_merge", 2, "array", "array", &other)),
        }
    }

    /// `apply_filters( $hook, $value, ...$args )`, its answer as a PHP value.
    fn filter(
        &self,
        hook: &str,
        value: &PhpValue,
        args: &[&PhpValue],
    ) -> Result<PhpValue, QueryError> {
        let hooks = &*self.runner.parser().ports().hooks;
        let answer = crate::hooks::apply_filters(
            hooks,
            hook,
            to_hook_value(value),
            args.iter().map(|a| to_hook_value(a)).collect(),
        )?;
        from_hook_value(&answer).map_err(|_| {
            QueryError::Hook(format!(
                "the {hook} filter answered a value that is not PHP's"
            ))
        })
    }

    /// `$value->$name` as PHP reads it from outside: null where it is not set.
    fn property(&self, value: &PhpValue, name: &[u8]) -> Result<PhpValue, QueryError> {
        self.runner.parser().property_of(value, name)
    }

    /// `get_object_vars( $object )` from outside the object's class: its public properties (a live object's through
    /// the objects port); anything but an object is PHP's `TypeError`.
    fn object_vars(&self, object: &PhpValue) -> Result<Args, QueryError> {
        match object {
            PhpValue::Object { properties, .. } => Ok(properties
                .iter()
                .filter(|(k, _)| is_public(k))
                .cloned()
                .collect()),
            PhpValue::Custom { .. } => Ok(self
                .runner
                .parser()
                .ports()
                .objects
                .public_properties(object)?
                .into_iter()
                .map(|(k, v)| (array_key(&k), v))
                .collect()),
            other => Err(type_error("get_object_vars", 1, "object", "object", other)),
        }
    }
}

/// A value made an array key as PHP makes it (`$array[ $value ]`), `""` for one PHP cannot use.
fn array_key(value: &PhpValue) -> PhpKey {
    to_array_key(value).unwrap_or_else(|| PhpKey::Str(Vec::new()))
}

/// `$array[ $name ]`, null where it is unset.
fn get(items: &[(PhpKey, PhpValue)], name: &str) -> PhpValue {
    items
        .iter()
        .find(|(k, _)| *k == key(name))
        .map_or(PhpValue::Null, |(_, v)| v.clone())
}

/// `$array[ $name ] = $value`: replaced in place where set, else appended.
fn set(items: &mut Args, name: &str, value: PhpValue) {
    match items.iter_mut().find(|(k, _)| *k == key(name)) {
        Some(slot) => slot.1 = value,
        None => items.push((key(name), value)),
    }
}

/// `array_merge( $defaults, $args )`: the string keys of `args` replacing the defaults' in place (or appended), the
/// int keys of both renumbered from 0.
fn array_merge(defaults: Args, args: Args) -> Args {
    let mut out: Args = Vec::new();
    let mut next = 0;
    for (k, v) in defaults.into_iter().chain(args) {
        match k {
            PhpKey::Int(_) => {
                out.push((PhpKey::Int(next), v));
                next += 1;
            }
            name @ PhpKey::Str(_) => match out.iter_mut().find(|(o, _)| *o == name) {
                Some(slot) => slot.1 = v,
                None => out.push((name, v)),
            },
        }
    }
    out
}

/// An argument array from its defaults as RC2 writes them.
fn defaults(pairs: Vec<(&str, PhpValue)>) -> Args {
    pairs.into_iter().map(|(k, v)| (key(k), v)).collect()
}
