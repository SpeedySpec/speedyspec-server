//! The posts ports the admin's content routes resolve: a worker with a database binds `POSTS` and `POST_WRITES` to
//! the posts area's native instances; the content ports other lanes bind stay unbound, and a worker without a
//! database binds none of them.

mod support;

use speedyspec_wp_posts_contracts::{POST_EDITING, POST_LOCKS, POST_WRITES, POSTS};

/// Whether each key is bound, as PHP's container sees it, and what `POSTS` and `POST_WRITES` resolve to: `native`
/// when the container holds a Rust value (which has no PHP form), `unbound` when nothing is bound.
fn probe() -> String {
    let quoted = |key: &str| format!("'{}'", key.replace('\\', "\\\\"));
    format!(
        r#"<?php
$c = \SpeedySpec\Container\Container::getInstance();
$resolves = function ( $key ) use ( $c ) {{
    if ( ! $c->has( $key ) ) {{
        return 'unbound';
    }}
    try {{
        return get_debug_type( $c->make( $key ) );
    }} catch ( Throwable $e ) {{
        return str_contains( $e->getMessage(), 'a Rust value with no PHP form' ) ? 'native' : $e->getMessage();
    }}
}};
echo json_encode( [ $resolves( {posts} ), $resolves( {writes} ), $c->has( {editing} ), $c->has( {locks} ) ] );"#,
        posts = quoted(POSTS),
        writes = quoted(POST_WRITES),
        editing = quoted(POST_EDITING),
        locks = quoted(POST_LOCKS),
    )
}

#[tokio::test(flavor = "current_thread")]
async fn posts_ports_bound_with_a_database() {
    let dir = tempfile::tempdir().unwrap();
    let app = support::release(dir.path(), "app", &probe());

    // Without a database, nothing is bound.
    let mut worker = support::spawn(dir.path(), &app, None, &[]);
    worker.ready().await;
    let answer = worker.get(&app.join("index.php"), "/").await;
    assert_eq!(
        answer.body(),
        r#"["unbound","unbound",false,false]"#,
        "{}",
        answer.stdout
    );

    drop(worker);

    let Some(env) = support::mysql_env("contentbindings_") else {
        println!("skip: SPEEDYSPEC_TEST_MYSQL_URL is not set");
        return;
    };
    // With one, the native read and write APIs are; post editing and locks wait for their lanes.
    let mut worker = support::spawn(dir.path(), &app, None, &env);
    worker.ready().await;
    let answer = worker.get(&app.join("index.php"), "/").await;
    assert_eq!(
        answer.body(),
        r#"["native","native",false,false]"#,
        "{}",
        answer.stdout
    );
}
