//! Failures reach PHP as WordPress raises them: an exception a filter or action callback throws inside the query
//! classes reaches the caller as the same object, from every hook the classes fire (and the option filters the date
//! query's options run); so does one an override throws; WordPress's `TypeError`s and other throwables carry PHP's
//! class and message; and the documented recursion break is an `Error`.
//!
//! Each case runs in a fresh request over compat/date-query/setup.php. Needs MySQL (`SPEEDYSPEC_TEST_MYSQL_URL`).

mod support;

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
    let booted = support::boot(&url);
    let root = support::prepared();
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

    support::finish(failures);
}
