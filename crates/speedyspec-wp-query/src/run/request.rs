//! `get_posts()`'s request (class-wp-query.php L3194-L3236): `GROUP BY ` and `ORDER BY ` before a piece that is not
//! empty, `SQL_CALC_FOUND_ROWS` where there are limits and `no_found_rows` is off, `$old_request` with its
//! `"\n\t\t\t\t\t "` lines (each piece interpolated as PHP does: an array is `Array`, a `Stringable` object its
//! `__toString()` through [`ObjectStrings`](speedyspec_wp_query_contracts::ObjectStrings), any other object PHP's
//! `Error`), `$this->request`, and the `posts_request` filter.

use speedyspec_php_serialize::PhpValue;
use speedyspec_php_serialize::semantics::is_empty;
use speedyspec_wp_query_contracts::{QueryError, QueryState};

use super::QueryRunnerApi;
use super::build::Build;
use crate::parse::QueryThis;
use crate::php::truthy;

/// The break between the request's lines (L3218-L3223, and the split ID request's, L3441-L3446).
pub(super) const LINE: &[u8] = b"\n\t\t\t\t\t ";

impl QueryRunnerApi {
    /// `"$prefix$piece"` where the piece is not `empty()` (L3195-L3200).
    fn prefixed(&self, prefix: &[u8], value: &PhpValue) -> Result<PhpValue, QueryError> {
        if is_empty(value) {
            return Ok(value.clone());
        }
        Ok(PhpValue::Str([prefix, &self.text(value)?].concat()))
    }

    /// L3194-L3236: the prefixes, `$found_rows`, `$old_request` as `$this->request`, then `posts_request` (given
    /// `$this`) unless `suppress_filters`.
    pub(super) fn request(
        &self,
        this: &dyn QueryThis,
        state: &mut QueryState,
        build: &mut Build,
    ) -> Result<(), QueryError> {
        build.clauses.groupby = self.prefixed(b"GROUP BY ", &build.clauses.groupby)?;
        build.clauses.orderby = self.prefixed(b"ORDER BY ", &build.clauses.orderby)?;
        build.found_rows =
            if !truthy(&self.qv(state, "no_found_rows")?) && !is_empty(&build.clauses.limits) {
                b"SQL_CALC_FOUND_ROWS".to_vec()
            } else {
                Vec::new()
            };
        let c = &build.clauses;
        let posts = self.posts_table();
        let old_request = [
            b"SELECT ".as_slice(),
            &build.found_rows,
            b" ",
            &self.text(&c.distinct)?,
            b" ",
            &self.text(&c.fields)?,
            LINE,
            b"FROM ",
            &posts,
            b" ",
            &self.text(&c.join)?,
            LINE,
            b"WHERE 1=1 ",
            &self.text(&c.r#where)?,
            LINE,
            &self.text(&c.groupby)?,
            LINE,
            &self.text(&c.orderby)?,
            LINE,
            &self.text(&c.limits)?,
        ]
        .concat();
        build.old_request = old_request.clone();
        state.request = Some(PhpValue::Str(old_request));
        this.replaced("request");
        if self.filtering(state)? {
            let request = state.request.clone().unwrap_or(PhpValue::Null);
            let filtered = self.filter_this(this, state, "posts_request", &request, &[])?;
            state.request = Some(filtered);
            this.replaced("request");
        }
        Ok(())
    }
}
