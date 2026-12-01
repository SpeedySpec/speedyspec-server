//! Failures reach PHP as WordPress raises them: an exception a filter or action callback throws inside the query
//! classes reaches the caller as the same object, from every hook the classes fire (and the option filters the date
//! query's options run); so does one an override throws; WordPress's `TypeError`s and other throwables carry PHP's
//! class and message; and the documented recursion break is an `Error`.
//!
//! The same holds for every hook `WP_Query`'s parse natives fire (`parse_query`, `parse_tax_query`, `set_404`,
//! `post_search_columns`, `wp_search_stopwords`, `wp_query_search_exclusion_prefix`, `sanitize_key`, `wp_parse_str`,
//! `gettext_with_context`), and nothing is left kept after one throws.
//!
//! So does it for each of the 39 hooks the run natives' `get_posts()` and `set_found_posts()` fire (and the calls they
//! make fire: `get_meta_sql`, `wp_cache_set_last_changed`), as compat/query-run records them, and for a throwing
//! `pre_option_sticky_posts`; after each, the same query runs as stock `WP_Query::query()` runs it.
//!
//! Each case runs in a fresh request over compat/date-query/setup.php, the parse cases over
//! compat/query-parse/setup.php. Needs MySQL (`SPEEDYSPEC_TEST_MYSQL_URL`).

mod support;

use std::rc::Rc;

use speedyspec_php_ext::Value;
use speedyspec_php_serialize::{PhpKey, PhpValue};
use speedyspec_wp_hooks_contracts::HookValue;
use speedyspec_wp_query_contracts::{
    DATE_QUERIES, DateQueries, META_QUERIES, MetaQueries, ObjectValues, QueryError,
};

const PREPARE: &str = "compat_date_options_table(); wp_cache_flush(); \
    $GLOBALS['speedyspec_thrown'] = new RuntimeException('from a callback'); \
    function speedyspec_throw() { throw $GLOBALS['speedyspec_thrown']; } \
    function speedyspec_same(callable $run): bool { \
        try { $run(); } catch (RuntimeException $e) { return $e === $GLOBALS['speedyspec_thrown']; } \
        return false; \
    } \
    return true;";

fn main() {
    let Some(url) = support::mysql("query_errors") else {
        return;
    };
    let booted = support::boot_stock_class(&url);
    let root = support::prepared_stock();
    let setup = format!(
        "{} {PREPARE}",
        support::setup_code("date-query", &root, false)
    );
    let php = &booted.php;
    let mut failures = 0;
    let mut yes = |name: &str, code: &str| support::yes(php, &setup, &mut failures, name, code);

    let meta_sql = "(new WP_Meta_Query([['key' => 'a', 'value' => '1'], ['key' => 'b']]))\
                    ->get_sql('post', 'wp_posts', 'ID')";
    for hook in [
        "get_meta_sql",
        "meta_query_find_compatible_table_alias",
        "sanitize_key",
    ] {
        yes(
            &format!("meta_filter_exception_is_the_same_object: {hook}"),
            &format!(
                "add_filter('{hook}', 'speedyspec_throw'); \
                 return speedyspec_same(fn () => {meta_sql});"
            ),
        );
    }

    let date_sql =
        "(new WP_Date_Query([['year' => 2026, 'week' => 5, 'after' => 'yesterday']]))->get_sql()";
    for hook in [
        "get_date_sql",
        "date_query_valid_columns",
        "pre_option_start_of_week",
        "pre_option_timezone_string",
    ] {
        yes(
            &format!("date_filter_exception_is_the_same_object: {hook}"),
            &format!(
                "add_filter('{hook}', 'speedyspec_throw'); \
                 return speedyspec_same(fn () => {date_sql});"
            ),
        );
    }
    // The date checks' own filters: wp_checkdate for a valid date, esc_html and doing_it_wrong_run for a notice.
    for (hook, query) in [
        (
            "wp_checkdate",
            "[['year' => 2026, 'month' => 2, 'day' => 30]]",
        ),
        ("esc_html", "[['month' => 13]]"),
        ("doing_it_wrong_run", "[['month' => 13]]"),
    ] {
        yes(
            &format!("date_filter_exception_is_the_same_object: {hook}"),
            &format!(
                "add_filter('{hook}', 'speedyspec_throw'); \
                 return speedyspec_same(fn () => new WP_Date_Query({query}));"
            ),
        );
    }

    yes(
        "override_exception_is_the_same_object",
        r#"
        class Speedyspec_Throwing_Meta_Query extends WP_Meta_Query {
            public function get_cast_for_type($type = '') { speedyspec_throw(); }
        }
        class Speedyspec_Throwing_Date_Query extends WP_Date_Query {
            protected function get_sql_for_clause($query, $parent_query) { speedyspec_throw(); }
        }
        return speedyspec_same(fn () => (new Speedyspec_Throwing_Meta_Query([['key' => 'a']]))->get_sql('post', 'wp_posts', 'ID'))
            && speedyspec_same(fn () => (new Speedyspec_Throwing_Date_Query([['year' => 2026]]))->get_sql());
        "#,
    );

    yes(
        "type_errors_carry_php_messages",
        r#"
        try {
            (new WP_Meta_Query([['key' => 'a', 'type' => ['DATE']]]))->get_sql('post', 'wp_posts', 'ID');
            return 'no TypeError';
        } catch (TypeError $e) {
            if ('strtoupper(): Argument #1 ($string) must be of type string, array given' !== $e->getMessage()) {
                return $e->getMessage();
            }
        }
        try {
            new WP_Date_Query([['year' => '2026abc', 'month' => 1]]);
            return 'no TypeError';
        } catch (TypeError $e) {
            return 'mktime(): Argument #6 ($year) must be of type ?int, string given' === $e->getMessage();
        }
        "#,
    );

    yes(
        "a_bad_timezone_is_php_own_exception",
        r#"
        add_filter('pre_option_timezone_string', fn () => 'Not/AZone');
        try {
            (new WP_Date_Query([]))->build_mysql_datetime('2026-03-15 yesterday');
            return 'no exception';
        } catch (DateInvalidTimeZoneException $e) {
            return 'DateTimeZone::__construct(): Unknown or bad timezone (Not/AZone)' === $e->getMessage();
        }
        "#,
    );

    yes(
        "recursion_is_an_error",
        r#"
        try {
            new WP_Date_Query([['month' => 3, 'column' => ['a', 'b']]]);
            return 'no Error';
        } catch (TypeError $e) {
            return 'a TypeError';
        } catch (Error $e) {
            return str_contains($e->getMessage(), 'inherits itself') && Error::class === get_class($e);
        }
        "#,
    );

    yes(
        "the_request_goes_on_after_a_failure",
        &format!(
            "add_filter('get_meta_sql', 'speedyspec_throw'); speedyspec_same(fn () => {meta_sql}); \
             remove_filter('get_meta_sql', 'speedyspec_throw'); \
             $sql = {meta_sql}; \
             return str_contains($sql['where'], \"wp_postmeta.meta_key = 'a'\");"
        ),
    );

    parse_hooks_rethrow(&booted, &root, &mut failures);
    run_hooks_rethrow(&booted, &root, &mut failures);
    rust_caller_drains_what_it_met(&booted, &setup, &mut failures);
    build_value_drains_what_was_kept(&booted, &setup, &mut failures);

    support::finish(failures);
}

/// The parse natives' hooks, over compat/query-parse/setup.php: a callback that throws on any of them reaches the
/// caller as the same object, and nothing stays kept, so the same call then runs normally in the same request.
fn parse_hooks_rethrow(booted: &support::Booted, root: &std::path::Path, failures: &mut usize) {
    let setup = format!(
        "{} $GLOBALS['speedyspec_thrown'] = new RuntimeException('from a callback'); \
         function speedyspec_throw() {{ throw $GLOBALS['speedyspec_thrown']; }} \
         function speedyspec_same(callable $run): bool {{ \
             try {{ $run(); }} catch (RuntimeException $e) {{ return $e === $GLOBALS['speedyspec_thrown']; }} \
             return false; \
         }} \
         return true;",
        support::setup_code("query-parse", root, false)
    );
    let search = "N\\query_parse_search(new WP_Query(), \
        ['s' => 'the foo -bar', 'sentence' => '', 'exact' => '', 'search_columns' => []], null)";
    let cases = [
        (
            "parse_query",
            "N\\query_parse_query(new WP_Query(), ['p' => '1'])".to_owned(),
        ),
        (
            "parse_tax_query",
            "N\\query_parse_query(new WP_Query(), ['cat' => '5'])".to_owned(),
        ),
        ("set_404", "N\\query_set_404(new WP_Query())".to_owned()),
        ("post_search_columns", search.to_owned()),
        ("wp_search_stopwords", search.to_owned()),
        ("wp_query_search_exclusion_prefix", search.to_owned()),
        ("gettext_with_context", search.to_owned()),
        (
            "sanitize_key",
            "N\\query_parse_query(new WP_Query(), ['post_type' => 'post'])".to_owned(),
        ),
        (
            "wp_parse_str",
            "N\\query_parse_query(new WP_Query(), 'cat=5')".to_owned(),
        ),
    ];
    for (hook, call) in cases {
        support::yes(
            &booted.php,
            &setup,
            failures,
            &format!("parse_hook_exception_is_the_same_object: {hook}"),
            &format!(
                "use SpeedySpec\\WpQuery\\Native as N; \
                 if (!function_exists('wp_parse_args') || !function_exists('_x')) {{ return 'WordPress is not loaded'; }} \
                 add_filter('{hook}', 'speedyspec_throw'); \
                 $same = speedyspec_same(fn () => {call}); \
                 remove_filter('{hook}', 'speedyspec_throw'); \
                 try {{ {call}; }} catch (Throwable $e) {{ return 'still failing: ' . $e->getMessage(); }} \
                 return $same ?: 'not the same exception';"
            ),
        );
    }
}

/// The 39 hooks compat/query-run records (`compat_run_hook_names()`), in RC2's order, then `pre_option_sticky_posts`,
/// each with a query that fires it and the user logged in for it.
const RUN_HOOKS: [(&str, &str, u32); 40] = [
    ("pre_get_posts", "array()", 0),
    ("wp_allow_query_attachment_by_filename", "array()", 0),
    ("posts_search", "array('s' => 'foo')", 0),
    ("posts_search_orderby", "array('s' => 'foo')", 0),
    ("posts_where", "array()", 0),
    ("posts_join", "array()", 0),
    ("comment_feed_join", "array('feed' => 'comments-rss2')", 0),
    ("comment_feed_where", "array('feed' => 'comments-rss2')", 0),
    (
        "comment_feed_groupby",
        "array('feed' => 'comments-rss2')",
        0,
    ),
    (
        "comment_feed_orderby",
        "array('feed' => 'comments-rss2')",
        0,
    ),
    ("comment_feed_limits", "array('feed' => 'comments-rss2')", 0),
    ("posts_where_paged", "array()", 0),
    ("posts_groupby", "array()", 0),
    ("posts_join_paged", "array()", 0),
    ("posts_orderby", "array()", 0),
    ("posts_distinct", "array()", 0),
    ("post_limits", "array()", 0),
    ("posts_fields", "array()", 0),
    ("posts_clauses", "array()", 0),
    ("posts_selection", "array()", 0),
    ("posts_where_request", "array()", 0),
    ("posts_groupby_request", "array()", 0),
    ("posts_join_request", "array()", 0),
    ("posts_orderby_request", "array()", 0),
    ("posts_distinct_request", "array()", 0),
    ("posts_fields_request", "array()", 0),
    ("post_limits_request", "array()", 0),
    ("posts_clauses_request", "array()", 0),
    ("posts_request", "array()", 0),
    ("posts_pre_query", "array()", 0),
    ("split_the_query", "array()", 0),
    ("posts_request_ids", "array()", 0),
    ("posts_results", "array()", 0),
    ("the_preview", "array('p' => 20, 'preview' => 'true')", 1),
    ("the_posts", "array()", 0),
    ("found_posts_query", "array()", 0),
    ("found_posts", "array()", 0),
    (
        "get_meta_sql",
        "array('meta_query' => array(array('key' => 'color')))",
        0,
    ),
    ("wp_cache_set_last_changed", "array()", 0),
    ("pre_option_sticky_posts", "array()", 0),
];

/// The run natives' hooks, over compat/query-run/setup.php: a callback that throws on any of them reaches the caller
/// of `query_query()` as the same object, and nothing stays kept: the same query then runs, and its request, posts,
/// found rows, comment count, query vars and `is_*` flags are stock `WP_Query::query()`'s.
fn run_hooks_rethrow(booted: &support::Booted, root: &std::path::Path, failures: &mut usize) {
    let setup = format!(
        "{} $GLOBALS['speedyspec_thrown'] = new RuntimeException('from a callback'); \
         function speedyspec_throw() {{ throw $GLOBALS['speedyspec_thrown']; }} \
         function speedyspec_same(callable $run): bool {{ \
             try {{ $run(); }} catch (RuntimeException $e) {{ return $e === $GLOBALS['speedyspec_thrown']; }} \
             return false; \
         }} \
         function speedyspec_ran(WP_Query $q): array {{ \
             return array($q->request, array_map(static fn ($p) => $p->ID, $q->posts), $q->found_posts, \
                 $q->comment_count, $q->query_vars, array_filter(get_object_vars($q), \
                 static fn ($name) => str_starts_with($name, 'is_'), ARRAY_FILTER_USE_KEY)); \
         }} \
         return true;",
        support::setup_code("query-run", root, false)
    );
    for (hook, args, user) in RUN_HOOKS {
        support::yes(
            &booted.php,
            &setup,
            failures,
            &format!("run_hook_exception_is_the_same_object: {hook}"),
            &format!(
                "use SpeedySpec\\WpQuery\\Native as N; \
                 wp_set_current_user({user}); \
                 wp_cache_flush(); \
                 add_filter('{hook}', 'speedyspec_throw'); \
                 $same = speedyspec_same(fn () => N\\query_query(new WP_Query(), {args})); \
                 remove_filter('{hook}', 'speedyspec_throw'); \
                 wp_cache_flush(); \
                 $q = new WP_Query(); \
                 try {{ N\\query_query($q, {args}); }} catch (Throwable $e) {{ return 'still failing: ' . $e->getMessage(); }} \
                 wp_cache_flush(); \
                 $stock = new WP_Query(); \
                 $stock->query({args}); \
                 if (speedyspec_ran($q) !== speedyspec_ran($stock)) {{ \
                     return var_export(array(speedyspec_ran($q), speedyspec_ran($stock)), true); \
                 }} \
                 return $same ?: 'not the same exception';"
            ),
        );
    }
}

/// A Rust caller of the container-bound rules meets a throwing filter: it gets the exception as `QueryError::Thrown`,
/// nothing stays kept, and a PHP query in the same request then runs as it normally does. A live object a Rust
/// caller's answer carries stays live after that PHP query.
fn rust_caller_drains_what_it_met(booted: &support::Booted, setup: &str, failures: &mut usize) {
    let php = &booted.php;
    php.restart_request().unwrap();
    php.eval("speedyspec://query/setup", setup).unwrap();
    php.eval(
        "speedyspec://query/case",
        "add_filter('get_meta_sql', 'speedyspec_throw'); return true;",
    )
    .unwrap();
    let meta: Rc<dyn MetaQueries> = booted.container.make_port(META_QUERIES).unwrap();
    let query = PhpValue::Array(vec![(
        PhpKey::Int(0),
        PhpValue::Array(vec![(
            PhpKey::Str(b"key".to_vec()),
            PhpValue::Str(b"a".to_vec()),
        )]),
    )]);
    let mut state = meta.construct(&query).unwrap();
    let met = meta.get_sql(
        &mut state,
        &HookValue::Null,
        b"post",
        b"wp_posts",
        b"ID",
        &HookValue::Null,
    );
    support::check(
        failures,
        "rust_caller_gets_the_exception_as_thrown",
        matches!(&met, Err(QueryError::Thrown { class, message })
            if class == "RuntimeException" && message == "from a callback"),
        &met,
    );
    let after = php.eval(
        "speedyspec://query/case",
        r#"
        remove_filter('get_meta_sql', 'speedyspec_throw');
        $sql = (new WP_Meta_Query([['key' => 'a']]))->get_sql('post', 'wp_posts', 'ID');
        $dq = (new WP_Date_Query([['year' => 2026, 'column' => 'registered']]))->get_sql();
        return is_array($sql) && str_contains($sql['where'], "wp_postmeta.meta_key = 'a'")
            && str_contains($dq, 'wp_posts.post_date');
        "#,
    );
    support::check(
        failures,
        "a_php_query_after_a_rust_callers_failure_runs_normally",
        matches!(after, Ok(Value::Bool(true))),
        &after,
    );
    // A live object a Rust caller holds (read outside any native call) still reads as that object after PHP
    // queries ran and their native calls returned.
    let object = php
        .eval(
            "speedyspec://query/case",
            "return $GLOBALS['speedyspec_kept'] = new ArrayObject();",
        )
        .unwrap();
    let held = speedyspec_wp_query_php::from_php(&object).unwrap();
    php.eval(
        "speedyspec://query/case",
        "(new WP_Meta_Query([['key' => 'b']]))->get_sql('post', 'wp_posts', 'ID'); \
         (new WP_Date_Query([['year' => 2026]]))->get_sql(); return true;",
    )
    .unwrap();
    let back = speedyspec_wp_query_php::to_php(&held);
    let same = back.as_ref().ok().and_then(speedyspec_php::object_id)
        == speedyspec_php::object_id(&object);
    support::check(
        failures,
        "a_rust_callers_live_object_outlives_php_queries",
        same && back
            .as_ref()
            .is_ok_and(|v| speedyspec_php::object_id(v).is_some()),
        &back,
    );
}

/// The date rules' `build_value()` for a Rust caller is guarded too: an exception kept before it (a port a Rust
/// caller asked directly, outside the guarded rules) is drained there, its answer `false`, and a PHP query in the same
/// request then runs as it normally does.
fn build_value_drains_what_was_kept(booted: &support::Booted, setup: &str, failures: &mut usize) {
    let php = &booted.php;
    php.restart_request().unwrap();
    php.eval("speedyspec://query/setup", setup).unwrap();
    let object = php
        .eval(
            "speedyspec://query/case",
            "return $GLOBALS['speedyspec_trap'] = new class { \
             public function __isset($name) { throw new RuntimeException('from __isset'); } };",
        )
        .unwrap();
    let held = speedyspec_wp_query_php::from_php(&object).unwrap();
    let objects: Rc<dyn ObjectValues> = booted
        .container
        .make_port(speedyspec_wp_query_php::OBJECT_VALUES)
        .unwrap();
    // The port keeps the exception for a native function to rethrow; no native function is running.
    let kept = objects.property(&held, b"anything");
    let dates: Rc<dyn DateQueries> = booted.container.make_port(DATE_QUERIES).unwrap();
    let list = PhpValue::Array(vec![(PhpKey::Int(0), PhpValue::Str(b"3".to_vec()))]);
    let built = dates.build_value(b"IN", &list);
    let after = php.eval(
        "speedyspec://query/case",
        "return '(3)' === (new WP_Date_Query(array()))->build_value('IN', array('3'));",
    );
    support::check(
        failures,
        "build_value_drains_what_was_kept",
        kept.is_err() && built.is_none() && matches!(after, Ok(Value::Bool(true))),
        (&kept, &built, &after),
    );
}
