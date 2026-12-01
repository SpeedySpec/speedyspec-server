//! `WP_Query`'s parse side, recorded from 7.2-RC2 (`compat/query-parse`), replayed through the natives under
//! `SpeedySpec\WpQuery\Native\` on objects of stock WordPress's own `WP_Query` (and the corpus's subclass of
//! it), which the prepared release still declares. Every recorded step must be equal in every field but `php_errors`
//! (the engine's own warnings): the answers, each state with its private and unset properties, the hooks the
//! recorders saw with the state at each firing, the overridden calls, the notices, and a `TypeError` or `Error` as
//! the same class with the same message.
//!
//! Boots the Hook API, `wpdb`, the object cache, the options and the query areas; the rest of WordPress is stock.
//! Needs MySQL (`SPEEDYSPEC_TEST_MYSQL_URL`, database `<database>_query_parse`); without it the test reports that it
//! was skipped.

mod support;

fn main() {
    support::replay_and_native_calls("query-parse", "query_parse", support::OptionsText::Kept);
}
