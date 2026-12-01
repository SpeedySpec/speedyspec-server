//! query.php's random-content functions (L1274-L1930, WordPress 7.2-RC2): the 13 functions `WP::handle_random()`
//! hooks onto a random-content request and the redirect it sends, over the query as a [`QueryThis`] with its state.
//!
//! - `query` is the check (`wp_is_random_content_query()`, `wp_get_random_content_post_types()`) and
//!   `wp_random_content_pre_get_posts()`;
//! - `clauses` the sample (`wp_get_random_content_sample_ids()`, `_wp_random_content_sample_clause()`) and the four
//!   clause filters;
//! - `pool` `wp_random_content_posts_pre_query()`: the sample's attempts, then the pool of up to 1000 IDs kept in
//!   the `random-content` group, fresh, stale or empty, behind a lock;
//! - `flush` `wp_random_content_flush_rewrite_rules_for_post()`;
//! - here, `wp_is_random_content_redirect_enabled()` and `wp_random_content_redirect()`.
//!
//! Every `$query->…()` call is dispatched through the query's `$this`, so a subclass's `is_random()`,
//! `is_main_query()`, `is_tax()`, `is_search()`, `get()` or `set()` runs where RC2 calls it. Each function is a Composed
//! Method in RC2's order. The cache is the object cache (Gateway, the `random-content` group with RC2's expiries), the
//! statements go through wpdb (Table Data Gateway), `wp_rand()` and `shuffle()` through the [`Random`] port, the
//! headers through [`Responses`], `$wp_rewrite` through [`RewriteRules`], and `time()` is
//! `Clock::timestamp( now_gmt() )`.
//!
//! Every hook not given the query (`wp_enable_random_content_redirect`, wpdb's `query`, `nocache_headers`, the
//! `gettext` filters) and every port call that can run PHP is a decision-4 boundary over the query where there is one.
//! A native cannot `exit`, so [`RandomContentApi::redirect`] answers whether it called `wp_redirect()` and the PHP shim
//! exits (decision 3).
//!
//! [`Random`]: speedyspec_wp_query_contracts::Random
//! [`Responses`]: speedyspec_wp_query_contracts::Responses
//! [`RewriteRules`]: speedyspec_wp_query_contracts::RewriteRules

mod clauses;
mod flush;
mod pool;
mod query;

use std::rc::Rc;

use speedyspec_php_serialize::{PhpValue, from_hook_value};
use speedyspec_wp_db_contracts::{QueryOutcome, WpDbError};
use speedyspec_wp_hooks_contracts::HookValue;
use speedyspec_wp_query_contracts::QueryError;

use crate::parse::across;
use crate::php::truthy;
use crate::redirect::GlobalQuery;
use crate::run::{QueryRunnerApi, SurfacePorts};

/// The cache group the random-content functions keep their values in.
const GROUP: &str = "random-content";

/// `MINUTE_IN_SECONDS`.
const MINUTE: i64 = 60;

/// query.php's random-content functions, over the run side ([`QueryRunnerApi`], whose ports it reaches: wpdb, the
/// hooks, the object cache, the post types and objects, the request, the terms, `__()`, the notices, the clock) and
/// phase 4's [`SurfacePorts`] (the links, `$wp_rewrite`, the response headers and the random numbers).
pub struct RandomContentApi {
    runner: Rc<QueryRunnerApi>,
    ports: SurfacePorts,
}

impl RandomContentApi {
    /// The random-content functions over `runner` and `ports`.
    pub fn new(runner: Rc<QueryRunnerApi>, ports: SurfacePorts) -> Self {
        RandomContentApi { runner, ports }
    }

    /// The run side it reaches the ports through.
    pub fn runner(&self) -> &QueryRunnerApi {
        &self.runner
    }

    /// Phase 4's ports.
    pub fn ports(&self) -> &SurfacePorts {
        &self.ports
    }

    /// `wp_is_random_content_redirect_enabled()` (L1274): `(bool) apply_filters( 'wp_enable_random_content_redirect',
    /// true )`.
    pub fn redirect_enabled(&self) -> Result<bool, QueryError> {
        self.enabled(&mut None)
    }

    /// `wp_random_content_redirect()` (L1823) over `$wp_the_query` (`None` where it holds no `WP_Query`):
    /// `Ok(true)` once it has sent `nocache_headers()`, the `X-Robots-Tag` header where none were sent, and
    /// `wp_redirect( get_permalink( $wp_the_query->post ), 302 )`, where RC2 then `exit`s.
    pub fn redirect(&self, global: GlobalQuery<'_>) -> Result<bool, QueryError> {
        let Some((this, state)) = global else {
            return Ok(false);
        };
        if !self.is_random_content_query(this, state)? {
            return Ok(false);
        }
        let objects = &*self.runner.parser().ports().objects;
        let post = state.post.clone().unwrap_or(PhpValue::Null);
        if !objects.instance_of(&post, "WP_Post") {
            return Ok(false);
        }
        let responses = &*self.ports.responses;
        across(this, state, || responses.nocache_headers())?;
        if !responses.headers_sent() {
            responses.header(b"X-Robots-Tag: noindex, follow")?;
        }
        // `$wp_the_query->post`, read again: `nocache_headers` may have run PHP.
        let post = state.post.clone().unwrap_or(PhpValue::Null);
        let links = &*self.ports.links;
        let location = across(this, state, || links.get_permalink(&post))?;
        across(this, state, || links.redirect(&location, 302))?;
        Ok(true)
    }

    /// `wp_is_random_content_redirect_enabled()` as a call from inside a function over `held`: the filter a boundary
    /// over its query.
    fn enabled(&self, held: &mut GlobalQuery<'_>) -> Result<bool, QueryError> {
        const HOOK: &str = "wp_enable_random_content_redirect";
        let enabled = match held {
            Some((this, state)) => {
                self.runner
                    .filter_unbound(*this, state, HOOK, &PhpValue::Bool(true))?
            }
            None => {
                let hooks = &*self.runner.parser().ports().hooks;
                let answer =
                    crate::hooks::apply_filters(hooks, HOOK, HookValue::Bool(true), Vec::new())?;
                from_hook_value(&answer).map_err(|_| {
                    QueryError::Hook(format!(
                        "the {HOOK} filter answered a value that is not PHP's"
                    ))
                })?
            }
        };
        Ok(truthy(&enabled))
    }

    /// `$wpdb->get_var( $query )` over `held`: through the run side's statement boundary where there is a query, else
    /// run as it is.
    fn get_var(&self, held: &mut GlobalQuery<'_>, sql: Vec<u8>) -> Result<PhpValue, QueryError> {
        match held {
            Some((this, state)) => self.runner.get_var(*this, state, &PhpValue::Str(sql)),
            None => Ok(self
                .rows(&sql)?
                .first()
                .and_then(|row| row.fields.first())
                .and_then(|(_, value)| value.clone())
                .filter(|bytes| !bytes.is_empty())
                .map_or(PhpValue::Null, PhpValue::Str)),
        }
    }

    /// The rows `$wpdb->query( $sql )` answers, with no query to lend: none where it failed or wrote.
    fn rows(&self, sql: &[u8]) -> Result<Vec<speedyspec_wp_db_contracts::WpRow>, QueryError> {
        match self.runner.parser().ports().wpdb.query_bytes(sql) {
            Ok(QueryOutcome::Rows(rows)) => Ok(rows.to_vec()),
            Ok(_) => Ok(Vec::new()),
            Err(WpDbError::Hook(e)) => Err(QueryError::Hook(e.message)),
            Err(_) => Ok(Vec::new()),
        }
    }
}

/// A port call that may run PHP, as a decision-4 boundary over the query `held` holds, where it holds one.
fn lent<T>(
    held: &mut GlobalQuery<'_>,
    call: impl FnOnce() -> Result<T, QueryError>,
) -> Result<T, QueryError> {
    match held {
        Some((this, state)) => across(*this, state, call),
        None => call(),
    }
}
