//! `WP_Query`'s run side, recorded from 7.2-RC2 (`compat/query-run`), replayed through the natives under
//! `SpeedySpec\WpQuery\Native\` (`query_query`, `query_get_posts`, the lazy-load natives) on objects of stock
//! WordPress's own `WP_Query` and the corpus's subclass of it, which the prepared release still declares. Every
//! recorded step must be equal in every field but `php_errors` (the engine's own warnings): the request, every
//! statement the `query` filter saw and its answer, `num_queries`, the hooks the recorders saw with the state at each
//! firing, the snapshots, the answer or the `TypeError`/`Error` thrown (the same class with the same message), the
//! state, the query cache, the lazy-loaded ids, the overridden calls and the notices.
//!
//! Boots the Hook API, `wpdb`, the object cache, the options and the query areas; posts, taxonomy, comments and users
//! are stock WordPress, reached through the area's PHP adapters. Every statement is compared byte for byte,
//! the options API's own included (the native options area runs option.php's text). Needs MySQL
//! (`SPEEDYSPEC_TEST_MYSQL_URL`, database `<database>_query_run`); without it the test reports that it was skipped.

mod support;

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
    php_errors_mask_is_narrow();
    support::replay_and_native_calls("query-run", "query_run");
}
