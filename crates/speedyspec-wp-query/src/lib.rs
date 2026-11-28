//! WordPress's query classes in Rust, over the query contracts ([`speedyspec_wp_query_contracts`]).
//!
//! [`MetaQueryApi`] is `WP_Meta_Query` (class-wp-meta-query.php, WordPress 7.2-RC2) as the
//! [`MetaQueries`](speedyspec_wp_query_contracts::MetaQueries) operations over a plain
//! [`MetaQueryState`](speedyspec_wp_query_contracts::MetaQueryState); [`WpdbMetaTables`] is `_get_meta_table()`
//! (meta.php) over wpdb, the Rust default of the [`MetaTables`](speedyspec_wp_query_contracts::MetaTables) port.
//!
//! The SQL is WordPress's, byte for byte: the same joins, aliases, indentation and `wpdb::prepare()`
//! calls, replayed against the recordings in `compat/meta-query`.
//!
//! One difference Rust cannot avoid: WordPress keeps a reference to each compiled clause in `$this->clauses`
//! (`=& $clause`), so a caller who changes a clause after calling `get_sql_for_clause()` directly changes
//! `get_clauses()` too. Here `state.clauses` holds a copy; the PHP binding keeps WordPress's reference semantics.
//!
//! ## Patterns
//!
//! - **Query Object**: a meta query is data ([`MetaQueryState`](speedyspec_wp_query_contracts::MetaQueryState))
//!   that [`MetaQueryApi`] turns into SQL fragments; nothing here runs a query.
//! - **Composite**: the clause tree is the sanitized `queries` array itself (a `PhpValue`), first-order clauses as
//!   leaves and nested queries with their `relation` as branches, walked recursively by `get_sql()`.
//! - **Interpreter**: each first-order clause is compiled by its compare family, one function per family for the
//!   `meta_key` condition (`compare_key`) and one for the `meta_value` condition (`compare`).
//!
//! The crate depends on contracts only: the hooks contract for the filters WordPress fires, the wpdb contract for
//! `prepare()` and the table names, and the query contracts it implements and whose `MetaTables` port it reads.

mod meta;
mod php;

pub use meta::{MetaQueryApi, WpdbMetaTables};
