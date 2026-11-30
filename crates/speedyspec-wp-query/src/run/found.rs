//! `set_found_posts( $query_vars, $limits )` (class-wp-query.php L3713-L3765): the early return for `no_found_rows`
//! or an empty posts array, `found_posts` from the `found_posts_query` filter's statement (`max( 0, (int) … )`) where
//! there are limits, else from the posts (their count, 0 for null, 1 for any other value), then the `found_posts`
//! filter (`max( 0, (int) … )`) and, where there are limits, `max_num_pages` as `max( 0, (int) ceil( $found /
//! (int) $ppp ) )`. Both filters are given `$this` and run under `suppress_filters` too, as RC2 does.

use speedyspec_php_serialize::PhpValue;
use speedyspec_php_serialize::semantics::is_empty;
use speedyspec_wp_query_contracts::{QueryError, QueryState};

use super::QueryRunnerApi;
use crate::parse::QueryThis;
use crate::parse::vars::read;
use crate::php::array::{ceil_div, php_max0};
use crate::php::cast::int_cast;
use crate::php::{string, truthy};

impl QueryRunnerApi {
    /// L3713-L3765, on `query_vars` (the caller's copy) and `limits` (its `$limits`).
    pub(super) fn set_found_posts_body(
        &self,
        this: &dyn QueryThis,
        state: &mut QueryState,
        query_vars: &PhpValue,
        limits: &PhpValue,
    ) -> Result<(), QueryError> {
        let posts = state.posts.clone().unwrap_or(PhpValue::Null);
        let empty_array = matches!(&posts, PhpValue::Array(items) if items.is_empty());
        if truthy(&read(query_vars, &string("no_found_rows"))?) || empty_array {
            return Ok(());
        }
        let found = if !is_empty(limits) {
            let sql = self.filter_this(
                this,
                state,
                "found_posts_query",
                &string("SELECT FOUND_ROWS()"),
                &[],
            )?;
            php_max0(int_cast(&self.get_var(this, state, &sql)?))
        } else {
            match &posts {
                PhpValue::Array(items) => items.len() as i64,
                PhpValue::Null => 0,
                _ => 1,
            }
        };
        state.found_posts = Some(PhpValue::Int(found));
        let given = state.found_posts.clone().unwrap_or(PhpValue::Null);
        let filtered = self.filter_this(this, state, "found_posts", &given, &[])?;
        let found = php_max0(int_cast(&filtered));
        state.found_posts = Some(PhpValue::Int(found));
        if !is_empty(limits) {
            let per_page = int_cast(&read(query_vars, &string("posts_per_page"))?);
            state.max_num_pages = Some(PhpValue::Int(php_max0(ceil_div(found, per_page)?)));
        }
        Ok(())
    }
}
