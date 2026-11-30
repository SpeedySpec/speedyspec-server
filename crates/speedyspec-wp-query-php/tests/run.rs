//! `WP_Query`'s run side, recorded from 7.2-RC2 (`compat/query-run`), replayed through the natives under
//! `SpeedySpec\WpQuery\Native\` (`query_query`, `query_get_posts`, the lazy-load natives) on objects of stock
//! WordPress's own `WP_Query` and the corpus's subclass of it, which the prepared release still declares. Every
//! recorded step must be equal in every field but `php_errors` (the engine's own warnings): the request, every
//! statement the `query` filter saw and its answer, `num_queries`, the hooks the recorders saw with the state at each
//! firing, the snapshots, the answer or the `TypeError`/`Error` thrown (the same class with the same message), the
//! state, the query cache, the lazy-loaded ids, the overridden calls and the notices.
//!
//! Boots the Hook API, `wpdb`, the object cache, the options and the query areas; posts, taxonomy, comments and users
//! are stock WordPress, reached through the area's PHP adapters. The native options area reads and writes
//! `wp_options` with its own SQL text, so a statement on that table is compared by its place and its answer only
//! (`compat/query-run/breaks.json`, `query-run:options-statement-text`); every statement of `WP_Query`'s own, and
//! every other statement, is compared byte for byte. Needs MySQL (`SPEEDYSPEC_TEST_MYSQL_URL`, database
//! `<database>_query_run`); without it the test reports that it was skipped.

mod support;

fn main() {
    support::replay_with("query-run", "query_run", true);
}
