//! query.php's 62 functions and post.php's `get_posts()` family, recorded from 7.2-RC2 (`compat/query-functions`),
//! replayed through the declared functions and class (the worker's own, over the natives) on MySQL. Every recorded
//! step must be equal in every field: the answer or what it threw, `$wp_query` and `$wp_the_query` (which query each
//! is and its state), the globals, the hooks recorded, the statements and `num_queries`, the `random-content` and
//! `post-queries` cache entries, the redirect, the headers and status, and the notices; `php_errors` under the
//! subset rule (phase 3, `query-functions:engine-warnings-and-deprecations`). The options API's own statements are
//! compared by their place, kind, option and answer (`query-functions:options-statement-text`).
//!
//! Every step replays, the ones the Rust replays skip included: the subclass steps (old slug, random content), the
//! requests that run code after the main query (`the_posts`, `query_posts()` on `wp` and `template_redirect`, the
//! `wp` and `wp_redirect` recorders, whose hook order is compared) and the PHP global readers inside
//! `pre_get_posts`.
//!
//! Boots the Hook API, `wpdb`, the object cache, the options and the query areas; `WP`, `WP_Rewrite`, posts,
//! taxonomy, comments, users and the templates are stock WordPress. Needs MySQL (`SPEEDYSPEC_TEST_MYSQL_URL`,
//! database `<database>_query_functions`); without it the test reports that it was skipped.

mod support;

fn main() {
    support::replay_with(
        "query-functions",
        "query_functions",
        support::OptionsText::EveryLog,
    );
}
