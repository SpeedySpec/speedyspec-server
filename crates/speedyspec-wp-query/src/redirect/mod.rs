//! query.php's old-slug redirect (L1104-L1270, WordPress 7.2-RC2): `wp_old_slug_redirect()`, `_find_post_by_old_slug()`
//! and `_find_post_by_old_date()`, over `$wp_query` as a [`QueryThis`] with its state.
//!
//! [`RedirectApi`] runs each function's body in RC2's order (Composed Method), every `get_query_var()`,
//! `is_404()` and `is_embed()` dispatched on `$wp_query` through its `$this` ([`QueryThis::get`],
//! [`QueryThis::is_404`], [`QueryThis::is_embed`]), so a subclass's override runs where RC2 runs it. The statements go
//! through the wpdb contract (`prepare()` and `get_var()`, Table Data Gateway) and their answers through the salted
//! query cache (Gateway, `post-queries` under the `posts` `last_changed`); the post type through posts-contracts'
//! registry; the link templates and `wp_redirect()` through the [`Links`](speedyspec_wp_query_contracts::Links) port.
//!
//! Every hook that is not given `$this` (`old_slug_redirect_post_id`, `old_slug_redirect_url`, wpdb's `query`, the
//! `gettext` filters of the unset-global notice) and every port call that can run PHP (the link templates,
//! `wp_redirect()`) is a decision-4 boundary: `$wp_query`'s state is written to its object first and read back after.
//!
//! `wp_old_slug_redirect()` ends the request with `exit` after `wp_redirect()`; a native cannot, so it answers whether
//! it called `wp_redirect()`, and the PHP shim exits (decision 3).

mod old_slug;

use std::rc::Rc;

use speedyspec_php_serialize::PhpValue;
use speedyspec_wp_query_contracts::{QueryError, QueryState};

use crate::parse::QueryThis;
use crate::php::string_arg;
use crate::run::{QueryRunnerApi, SurfacePorts};

/// The notice a conditional function raises when `$wp_query` is not set (query.php L907 and the others), before
/// `__()`.
pub(crate) const CONDITIONALS_BEFORE_QUERY: &str = "Conditional query tags do not work before the query is run. Before then, they always return false.";

/// `$wp_query` as query.php's functions reach it: its `$this` and state, or `None` where `! isset( $wp_query )`.
pub type GlobalQuery<'g> = Option<(&'g dyn QueryThis, &'g mut QueryState)>;

/// query.php's old-slug redirect, over the run side ([`QueryRunnerApi`], whose ports it reaches: wpdb, the hooks,
/// the object cache, the post types, `__()` and the notices) and phase 4's [`SurfacePorts`] (the links).
pub struct RedirectApi {
    runner: Rc<QueryRunnerApi>,
    ports: SurfacePorts,
}

impl RedirectApi {
    /// The redirect over `runner` and `ports`.
    pub fn new(runner: Rc<QueryRunnerApi>, ports: SurfacePorts) -> Self {
        RedirectApi { runner, ports }
    }

    /// The run side it reaches the ports through.
    pub fn runner(&self) -> &QueryRunnerApi {
        &self.runner
    }

    /// Phase 4's ports.
    pub fn ports(&self) -> &SurfacePorts {
        &self.ports
    }
}

/// `_doing_it_wrong( $function, __( CONDITIONALS_BEFORE_QUERY ), '3.1.0' )`, as a conditional function raises it
/// when `$wp_query` is not set: the `__()` (its `gettext` filters) and the notice (its `doing_it_wrong_run` action)
/// run PHP, but with no `$wp_query` there is no state to lend.
pub(crate) fn conditional_before_query(
    runner: &QueryRunnerApi,
    function: &str,
) -> Result<(), QueryError> {
    conditional_notice(runner, function, "3.1.0")
}

/// `_doing_it_wrong( $function, __( 'Conditional query tags do not work before the query is run. …' ), $version )`,
/// as each of query.php's conditional functions raises it where `$wp_query` is not set (L162-L947: `3.1.0`, but
/// `is_sitemap()`'s `7.1.0`, `is_random()`'s `7.2.0` and `is_main_query()`'s `6.1.0`). The `__()` (its `gettext`
/// filters) and the notice (its `doing_it_wrong_run` action) run PHP; with no `$wp_query` there is no state to lend.
pub fn conditional_notice(
    runner: &QueryRunnerApi,
    function: &str,
    version: &str,
) -> Result<(), QueryError> {
    let message = runner.translate(CONDITIONALS_BEFORE_QUERY)?;
    let message = string_arg(runner.strings(), "_doing_it_wrong", 2, "message", &message)?;
    runner
        .ports()
        .notices
        .doing_it_wrong(function, &message, version);
    Ok(())
}

/// `get_query_var( $name )` (query.php L27-L30): `$wp_query->get( $name, '' )`, PHP's `Error` on null where
/// `$wp_query` is not set.
pub(crate) fn query_var(global: &mut GlobalQuery<'_>, name: &str) -> Result<PhpValue, QueryError> {
    let Some((this, state)) = global else {
        return Err(get_on_null());
    };
    let blank = PhpValue::Str(Vec::new());
    this.get(
        state,
        &PhpValue::Str(name.as_bytes().to_vec()),
        Some(&blank),
    )
}

/// PHP's `Error` for `$wp_query->get()` where `$wp_query` is null.
pub(crate) fn get_on_null() -> QueryError {
    QueryError::Thrown {
        class: "Error".into(),
        message: "Call to a member function get() on null".into(),
    }
}
