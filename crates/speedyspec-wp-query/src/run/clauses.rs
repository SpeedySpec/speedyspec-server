//! `get_posts()`'s clauses from the `WHERE` to the request (class-wp-query.php L2796-L3192), the Composed Method
//! steps that build [`Clauses`]: the `posts_where` and `posts_join` filters, paging (`LIMIT` from `offset` or `paged`), the post-paging
//! filters and `posts_clauses`, the `posts_selection` action, and the caching plugins' `*_request` filters and
//! `posts_clauses_request`. The comment feed between paging and the post-paging filters is [`super::feed`].
//!
//! Every piece is the value its filters left, any PHP value, interpolated only where WordPress concatenates it. A
//! `posts_clauses` answer becomes an array as `(array)` makes one (an object through
//! [`ObjectValues::array_cast`](speedyspec_wp_query_contracts::ObjectValues::array_cast), a scalar `[0 => v]`) and
//! is read back with `?? ''` per piece ([`Clauses::extract`]).

use speedyspec_php_serialize::{PhpValue, to_hook_value};
use speedyspec_wp_hooks_contracts::{Count, HookName};
use speedyspec_wp_query_contracts::{Clauses, QueryError, QueryState};

use super::QueryRunnerApi;
use super::build::Build;
use super::vars::on;
use crate::hooks::hook_error;
use crate::parse::QueryThis;
use crate::php::cast::absint;
use crate::php::{is_numeric, multiply_int, to_array, truthy};

/// One of the seven pieces.
#[derive(Clone, Copy)]
enum Piece {
    Where,
    Groupby,
    Join,
    Orderby,
    Distinct,
    Fields,
    Limits,
}

/// The post-paging filters (L2955-L3027), in RC2's order.
const PAGED: [(&str, Piece); 7] = [
    ("posts_where_paged", Piece::Where),
    ("posts_groupby", Piece::Groupby),
    ("posts_join_paged", Piece::Join),
    ("posts_orderby", Piece::Orderby),
    ("posts_distinct", Piece::Distinct),
    ("post_limits", Piece::Limits),
    ("posts_fields", Piece::Fields),
];

/// The caching plugins' filters (L3087-L3157), in RC2's order.
const REQUEST: [(&str, Piece); 7] = [
    ("posts_where_request", Piece::Where),
    ("posts_groupby_request", Piece::Groupby),
    ("posts_join_request", Piece::Join),
    ("posts_orderby_request", Piece::Orderby),
    ("posts_distinct_request", Piece::Distinct),
    ("posts_fields_request", Piece::Fields),
    ("post_limits_request", Piece::Limits),
];

/// A piece of `clauses`, to replace.
fn piece(clauses: &mut Clauses, which: Piece) -> &mut PhpValue {
    match which {
        Piece::Where => &mut clauses.r#where,
        Piece::Groupby => &mut clauses.groupby,
        Piece::Join => &mut clauses.join,
        Piece::Orderby => &mut clauses.orderby,
        Piece::Distinct => &mut clauses.distinct,
        Piece::Fields => &mut clauses.fields,
        Piece::Limits => &mut clauses.limits,
    }
}

/// `'LIMIT ' . absint( ( $page - 1 ) * $posts_per_page ) . ', ' . $posts_per_page` (L2832-L2835) without an
/// `offset`: PHP's `*` (a `TypeError` for an operand it cannot multiply), `absint()`, then interpolation.
pub(crate) fn paged_limits(
    strings: &dyn speedyspec_wp_query_contracts::ObjectStrings,
    page: i64,
    posts_per_page: &PhpValue,
) -> Result<Vec<u8>, QueryError> {
    let start = absint(&multiply_int(page - 1, posts_per_page)?);
    let per_page = crate::walk::interpolate(strings, posts_per_page)?;
    Ok([
        b"LIMIT ".as_slice(),
        start.to_string().as_bytes(),
        b", ",
        &per_page,
    ]
    .concat())
}

impl QueryRunnerApi {
    /// `! $query_vars['suppress_filters']`, read where RC2 reads it (a hook given `$this` may change it).
    pub(super) fn filtering(&self, state: &mut QueryState) -> Result<bool, QueryError> {
        Ok(!truthy(&self.qv(state, "suppress_filters")?))
    }

    /// `do_action( $hook, $arg )` of an action not given `$this` (decision 4): where it is hooked, a callback may
    /// read `$GLOBALS['wp_query']`, so `this` writes the state to the object first and reads it back after.
    pub(super) fn action_unbound(
        &self,
        this: &dyn QueryThis,
        state: &mut QueryState,
        hook: &str,
        arg: &PhpValue,
    ) -> Result<(), QueryError> {
        let name = HookName::from(hook);
        let hooks = &*self.ports.parser.hooks;
        if hooks
            .skip_if_empty(&name, Count::Actions)
            .map_err(hook_error)?
        {
            return Ok(());
        }
        this.before_hook(state, None)?;
        let fired = hooks
            .do_action(&name, vec![to_hook_value(arg)])
            .map_err(hook_error);
        let read = this.after_hook(state, None);
        fired.and(read)
    }

    /// L2796-L2819: the pieces the steps to the `WHERE` built become the [`Clauses`], then the `posts_where` and
    /// `posts_join` filters (given `$this`) unless `suppress_filters`.
    pub(super) fn where_and_join(
        &self,
        this: &dyn QueryThis,
        state: &mut QueryState,
        build: &mut Build,
    ) -> Result<(), QueryError> {
        build.clauses = Clauses {
            r#where: PhpValue::Str(build.where_.clone()),
            groupby: PhpValue::Str(build.groupby.clone()),
            join: PhpValue::Str(build.join.clone()),
            orderby: build.orderby.clone(),
            distinct: PhpValue::Str(build.distinct.clone()),
            fields: PhpValue::Str(build.fields.clone()),
            limits: PhpValue::Str(build.limits.clone()),
        };
        if self.filtering(state)? {
            let where_ = build.clauses.r#where.clone();
            build.clauses.r#where = self.filter_this(this, state, "posts_where", &where_, &[])?;
            let join = build.clauses.join.clone();
            build.clauses.join = self.filter_this(this, state, "posts_join", &join, &[])?;
        }
        Ok(())
    }

    /// L2821-L2836: without `nopaging`, and not singular, `$page` from `paged` (1 at least) and `LIMIT` from a
    /// numeric `offset` (made `absint()` in the vars) or the page.
    pub(super) fn paging(
        &self,
        state: &mut QueryState,
        build: &mut Build,
    ) -> Result<(), QueryError> {
        if !self.qv_empty(state, "nopaging")? || on(&state.flags.is_singular) {
            return Ok(());
        }
        let page = match absint(&self.qv(state, "paged")?) {
            0 => 1,
            page => page,
        };
        build.page = PhpValue::Int(page);
        let limits = if self.qv_isset(state, "offset")? && is_numeric(&self.qv(state, "offset")?) {
            let offset = absint(&self.qv(state, "offset")?);
            self.set_qv(state, "offset", PhpValue::Int(offset))?;
            let pgstrt = [self.text(&self.qv(state, "offset")?)?, b", ".to_vec()].concat();
            let per_page = self.text(&self.qv(state, "posts_per_page")?)?;
            [b"LIMIT ".as_slice(), &pgstrt, &per_page].concat()
        } else {
            paged_limits(self.strings(), page, &self.qv(state, "posts_per_page")?)?
        };
        build.clauses.limits = PhpValue::Str(limits);
        Ok(())
    }

    /// L2947-L3058: unless `suppress_filters`, the post-paging filters, then `posts_clauses` with `compact( $pieces )`,
    /// its answer cast `(array)` and read back piece by piece.
    pub(super) fn paged_clauses(
        &self,
        this: &dyn QueryThis,
        state: &mut QueryState,
        build: &mut Build,
    ) -> Result<(), QueryError> {
        if !self.filtering(state)? {
            return Ok(());
        }
        self.filter_pieces(this, state, build, &PAGED)?;
        self.filter_all(this, state, build, "posts_clauses")
    }

    /// L3060-L3070: `posts_selection` with `$where . $groupby . $orderby . $limits . $join`, built whether or not it
    /// is hooked (an object without `__toString()` is PHP's `Error` either way).
    pub(super) fn selection(
        &self,
        this: &dyn QueryThis,
        state: &mut QueryState,
        build: &Build,
    ) -> Result<(), QueryError> {
        let c = &build.clauses;
        let mut selection = Vec::new();
        for value in [&c.r#where, &c.groupby, &c.orderby, &c.limits, &c.join] {
            selection.extend(self.text(value)?);
        }
        self.action_unbound(this, state, "posts_selection", &PhpValue::Str(selection))
    }

    /// L3072-L3192: unless `suppress_filters`, the caching plugins' filters, then `posts_clauses_request`, read back
    /// as `posts_clauses` is.
    pub(super) fn request_clauses(
        &self,
        this: &dyn QueryThis,
        state: &mut QueryState,
        build: &mut Build,
    ) -> Result<(), QueryError> {
        if !self.filtering(state)? {
            return Ok(());
        }
        self.filter_pieces(this, state, build, &REQUEST)?;
        self.filter_all(this, state, build, "posts_clauses_request")
    }

    /// Each `(hook, piece)`: `$piece = apply_filters_ref_array( $hook, array( $piece, &$this ) )`.
    fn filter_pieces(
        &self,
        this: &dyn QueryThis,
        state: &mut QueryState,
        build: &mut Build,
        filters: &[(&str, Piece)],
    ) -> Result<(), QueryError> {
        for (hook, which) in filters {
            let value = piece(&mut build.clauses, *which).clone();
            *piece(&mut build.clauses, *which) =
                self.filter_this(this, state, hook, &value, &[])?;
        }
        Ok(())
    }

    /// `$clauses = (array) apply_filters_ref_array( $hook, array( compact( $pieces ), &$this ) )`, then each piece
    /// `$clauses[ $piece ] ?? ''`.
    fn filter_all(
        &self,
        this: &dyn QueryThis,
        state: &mut QueryState,
        build: &mut Build,
        hook: &str,
    ) -> Result<(), QueryError> {
        let answer = self.filter_this(this, state, hook, &build.clauses.compact(), &[])?;
        let clauses = PhpValue::Array(to_array(&*self.ports.parser.objects, answer)?);
        build.clauses = Clauses::extract(&clauses);
        Ok(())
    }
}
