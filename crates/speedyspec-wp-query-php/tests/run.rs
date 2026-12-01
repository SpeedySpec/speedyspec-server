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
//! `wp_options` with its own SQL text, so in the step's statement log a statement the options API issues (told by
//! option.php's and the options area's own statement shapes) is compared by its place, its kind, the option it names
//! and its answer (`compat/query-run/breaks.json`, `query-run:options-statement-text`); every statement of
//! `WP_Query`'s own, one joining `wp_options` included, and every other statement, is compared byte for byte.
//! Needs MySQL (`SPEEDYSPEC_TEST_MYSQL_URL`, database
//! `<database>_query_run`); without it the test reports that it was skipped.

mod support;

/// The options mask touches the options API's own statements only, and keeps the option each names.
fn options_mask_is_narrow() {
    use support::options_statement;
    let cases: [(&str, Option<&str>); 11] = [
        (
            "SELECT option_value FROM wp_options WHERE option_name = 'category_children' LIMIT 1",
            Some("{options read category_children}"),
        ),
        (
            "INSERT INTO `wp_options` (`option_name`, `option_value`, `autoload`) VALUES ('category_children', \
             'a:0:{}', 'auto') ON DUPLICATE KEY UPDATE `option_name` = VALUES(`option_name`), `option_value` = \
             VALUES(`option_value`), `autoload` = VALUES(`autoload`)",
            Some("{options add category_children 'a:0:{}' 'auto'}"),
        ),
        (
            "UPDATE wp_options SET option_value = 'a:0:{}' WHERE option_name = 'sticky_posts'",
            Some("{options update sticky_posts 'a:0:{}'}"),
        ),
        // The value written is kept, so a wrong one differs from the recording's.
        (
            "UPDATE `wp_options` SET `option_value` = 'a:1:{i:0;i:1;}' WHERE `option_name` = 'sticky_posts'",
            Some("{options update sticky_posts 'a:1:{i:0;i:1;}'}"),
        ),
        (
            "INSERT INTO wp_options (option_name, option_value, autoload) VALUES ('category_children', \
             'a:1:{i:8;a:1:{i:0;i:9;}}', 'off') ON DUPLICATE KEY UPDATE option_name = VALUES(option_name), \
             option_value = VALUES(option_value), autoload = VALUES(autoload)",
            Some("{options add category_children 'a:1:{i:8;a:1:{i:0;i:9;}}' 'off'}"),
        ),
        // A quote inside a literal is part of it.
        (
            "SELECT option_value FROM wp_options WHERE option_name = 'it\\'s' LIMIT 1",
            Some("{options read it\\'s}"),
        ),
        (
            "SELECT autoload FROM wp_options WHERE option_name = 'x' LIMIT 1",
            Some("{options autoload x}"),
        ),
        (
            "DELETE FROM `wp_options` WHERE `option_name` = 'x'",
            Some("{options delete x}"),
        ),
        // A WP_Query request a posts_join filter joined to wp_options is compared byte for byte.
        (
            "SELECT SQL_CALC_FOUND_ROWS  wp_posts.ID\n\t\t\t\t\t FROM wp_posts LEFT JOIN wp_options ON \
             ( wp_options.option_name = wp_posts.post_name )\n\t\t\t\t\t WHERE 1=1",
            None,
        ),
        (
            "SELECT option_value FROM wp_options WHERE option_name = 'a' OR 1=1 LIMIT 1",
            None,
        ),
        (
            "SELECT option_name, option_value FROM wp_options LEFT JOIN wp_posts ON 1=1 WHERE autoload IN ('yes')",
            None,
        ),
    ];
    let mut failed = 0;
    for (sql, want) in cases {
        let got = options_statement(sql);
        if got.as_deref() != want {
            eprintln!("FAIL: options_mask_is_narrow: {sql:?} gave {got:?}, not {want:?}");
            failed += 1;
        }
    }
    if failed > 0 {
        std::process::exit(1);
    }
    println!("ok: options_mask_is_narrow");
}

/// The `php_errors` rule: the native may leave out the recording's engine diagnostics, and may not add or change
/// any.
fn php_errors_mask_is_narrow() {
    use serde_json::json;
    let warning = |message: &str| json!({"array": [["level", 2], ["message", message]]});
    let recorded = vec![(
        "/returned".to_owned(),
        vec![
            warning("Array to string conversion"),
            warning("Undefined array key \"join\""),
        ],
    )];
    let cases: [(&str, support::PhpErrors, bool); 6] = [
        ("none", vec![], true),
        ("all", recorded.clone(), true),
        (
            "one left out",
            vec![(
                "/returned".into(),
                vec![warning("Undefined array key \"join\"")],
            )],
            true,
        ),
        (
            "one added",
            vec![(
                "/returned".into(),
                vec![
                    warning("Array to string conversion"),
                    warning("Array to string conversion"),
                    warning("Undefined array key \"join\""),
                ],
            )],
            false,
        ),
        (
            "one changed",
            vec![(
                "/returned".into(),
                vec![
                    warning("Array to string conversion"),
                    warning("Undefined array key \"where\""),
                ],
            )],
            false,
        ),
        (
            "one elsewhere",
            vec![("/state".into(), vec![warning("Array to string conversion")])],
            false,
        ),
    ];
    let mut failed = 0;
    for (name, native, want) in cases {
        if support::php_errors_within(&native, &recorded) != want {
            eprintln!("FAIL: php_errors_mask_is_narrow: {name}");
            failed += 1;
        }
    }
    if failed > 0 {
        std::process::exit(1);
    }
    println!("ok: php_errors_mask_is_narrow");
}

fn main() {
    options_mask_is_narrow();
    php_errors_mask_is_narrow();
    support::replay_and_native_calls("query-run", "query_run", support::OptionsText::StepLog);
}
