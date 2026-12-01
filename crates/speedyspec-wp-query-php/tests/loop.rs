//! `WP_Query`'s loop, comment loop, postdata, conditionals and magic methods, and the query.php loop functions,
//! recorded from 7.2-RC2 (`compat/query-loop`), replayed through the declared class (the worker's own `WP_Query`, its
//! methods over the natives) on MySQL. Every recorded step must be equal in every field: the answers, the cursor, the
//! flags, the globals (and which query `$wp_query` and `$wp_the_query` hold), the hooks the recorders saw with each
//! query's cursor, the statements and `num_queries`, the overridden calls and the notices; `php_errors` under the
//! subset rule (phase 3: the engine's own warnings may be left out, never added or changed,
//! `query-loop:engine-warnings-and-deprecations`). The options API's own statements are compared by their place,
//! kind, option and answer (`query-loop:options-statement-text`).
//!
//! Every step replays, the ones the Rust replays (`speedyspec-wp-query`'s) skip included: a subclass's overrides,
//! magic from outside the class, the PHP global readers, postdata where `$wp_query` is another query that ran, the
//! preview posts redated in memory, the partial rows sanitized in place and the functions on a third query.
//!
//! Boots the Hook API, `wpdb`, the object cache, the options and the query areas; `WP`, `WP_Rewrite`, posts,
//! taxonomy, comments, users and the templates are stock WordPress. Needs MySQL (`SPEEDYSPEC_TEST_MYSQL_URL`,
//! database `<database>_query_loop`); without it the test reports that it was skipped.

mod support;

fn main() {
    support::replay_with("query-loop", "query_loop", support::OptionsText::EveryLog);
}
