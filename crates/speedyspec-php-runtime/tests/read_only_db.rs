//! A read-only worker's database session refuses writes (R3): with `SPEEDYSPEC_DB_READ_ONLY` set, or as a
//! connected installation's member worker whose connection is not read-write, the MySQL session is opened with
//! `transaction_read_only = 1`, on connect, reconnect and reset alike, so `$wpdb`'s writes fail while its reads
//! succeed. Needs `SPEEDYSPEC_TEST_MYSQL_URL`; skipped without it.

mod support;

use std::path::Path;

use support::{mysql_env, release, spawn};

/// A release that creates (when `create`) and then writes to the probe table, and answers what it read back.
fn probe(dir: &Path, name: &str, create: bool) -> std::path::PathBuf {
    let stubs = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/wordpress-stubs.php");
    let create = if create {
        "$wpdb->query( \"CREATE TABLE IF NOT EXISTS {$table} (id int NOT NULL, PRIMARY KEY (id))\" ); $wpdb->query( \"DELETE FROM {$table}\" );"
    } else {
        ""
    };
    release(
        dir,
        name,
        &format!(
            r#"<?php
require {stubs:?};
global $wpdb;
$wpdb->set_prefix( getenv( 'TABLE_PREFIX' ) );
$table = $wpdb->prefix . 'read_only_probe';
{create}
$wrote = $wpdb->query( "INSERT INTO {{$table}} (id) VALUES (7)" );
$rows = $wpdb->get_var( "SELECT COUNT(*) FROM {{$table}} WHERE id = 7" );
echo $wrote === false ? 'refused' : 'wrote', '|', $rows;
"#,
            stubs = stubs.display().to_string(),
        ),
    )
}

#[tokio::test(flavor = "current_thread")]
async fn a_read_only_worker_cannot_write_through_wpdb() {
    let Some(env) = mysql_env("readonly_") else {
        println!("skip: SPEEDYSPEC_TEST_MYSQL_URL is not set");
        return;
    };
    let dir = tempfile::tempdir().unwrap();

    // A worker that may write empties the probe table.
    let writer = probe(dir.path(), "writer", true);
    let mut worker = spawn(dir.path(), &writer, None, &env);
    worker.ready().await;
    let answer = worker.get(&writer.join("index.php"), "/").await;
    assert_eq!(answer.body(), "wrote|1", "{}", answer.stdout);
    drop(worker);

    // Empty it again, then a read-only worker tries to write: refused, and the row is not there.
    let reset = release(
        dir.path(),
        "reset",
        &format!(
            r#"<?php
require {stubs:?};
global $wpdb;
$wpdb->set_prefix( getenv( 'TABLE_PREFIX' ) );
$wpdb->query( "DELETE FROM {{$wpdb->prefix}}read_only_probe" );
echo 'reset';
"#,
            stubs = Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("tests/fixtures/wordpress-stubs.php")
                .display()
                .to_string(),
        ),
    );
    let mut worker = spawn(dir.path(), &reset, None, &env);
    worker.ready().await;
    let answer = worker.get(&reset.join("index.php"), "/").await;
    assert_eq!(answer.body(), "reset", "{}", answer.stdout);
    drop(worker);

    let reader = probe(dir.path(), "reader", false);
    let mut read_only = env.clone();
    read_only.push(("SPEEDYSPEC_DB_READ_ONLY".into(), "1".into()));
    let mut worker = spawn(dir.path(), &reader, None, &read_only);
    worker.ready().await;
    for _ in 0..2 {
        // Twice: the session stays read-only after the connection is reset between requests.
        let answer = worker.get(&reader.join("index.php"), "/").await;
        assert_eq!(answer.body(), "refused|0", "{}", answer.stdout);
    }
}
