//! Workers with database credentials serve WordPress's option functions natively, over MySQL.

mod support;

use std::path::PathBuf;
use std::time::{Duration, Instant};

use support::{mysql_env, release, spawn};

fn fixture(name: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures")
        .join(name)
}

#[tokio::test(flavor = "current_thread")]
async fn worker_serves_native_options() {
    let Some(env) = mysql_env("cronworker_") else {
        println!("skip: SPEEDYSPEC_TEST_MYSQL_URL is not set");
        return;
    };
    let dir = tempfile::tempdir().unwrap();
    let app = fixture("options-app");
    let mut worker = spawn(dir.path(), &app, None, &env);
    worker.ready().await;
    let answer = worker.get(&app.join("index.php"), "/").await;
    assert_eq!(
        answer.body(),
        "speedyspec://wp-options|from-worker",
        "{}",
        answer.stdout
    );
}

#[tokio::test(flavor = "current_thread")]
async fn unreachable_database_refuses_to_serve() {
    let dir = tempfile::tempdir().unwrap();
    let app = release(dir.path(), "app", "<?php echo 'served';");
    let env = vec![
        ("DB_NAME".to_string(), "x".to_string()),
        ("DB_HOST".to_string(), "127.0.0.1:1".to_string()),
    ];
    let mut worker = spawn(dir.path(), &app, None, &env);
    let started = Instant::now();
    let status = loop {
        if let Some(status) = worker.child.try_wait().unwrap() {
            break status;
        }
        assert!(
            started.elapsed() < Duration::from_secs(30),
            "the worker kept running"
        );
        tokio::time::sleep(Duration::from_millis(50)).await;
    };
    let stderr = worker.stderr_text();
    assert_eq!(status.code(), Some(1), "{stderr}");
    assert!(
        stderr.contains("php_worker_database_unreachable"),
        "{stderr}"
    );
}

#[tokio::test(flavor = "current_thread")]
async fn drop_in_is_refused() {
    let Some(env) = mysql_env("cronworker_") else {
        println!("skip: SPEEDYSPEC_TEST_MYSQL_URL is not set");
        return;
    };
    let dir = tempfile::tempdir().unwrap();
    let app = release(dir.path(), "app", "<?php echo 'served';");
    let site = dir.path().join("site");
    std::fs::create_dir_all(site.join("wp-content")).unwrap();
    std::fs::write(site.join("wp-content/db.php"), "<?php").unwrap();
    let mut worker = spawn(dir.path(), &app, Some(&site), &env);
    worker.ready().await;
    let answer = worker.get(&app.join("index.php"), "/").await;
    assert_eq!(answer.status(), 500, "{}", answer.stdout);
    assert!(answer.body().contains("db.php"), "{}", answer.stdout);
    assert!(!answer.body().contains("served"), "{}", answer.stdout);
}

#[tokio::test(flavor = "current_thread")]
async fn no_db_name_boots_as_before() {
    let dir = tempfile::tempdir().unwrap();
    let app = release(
        dir.path(),
        "app",
        "<?php echo 'ok', function_exists('get_option') ? '+options' : '';",
    );
    let mut worker = spawn(dir.path(), &app, None, &[]);
    worker.ready().await;
    let answer = worker.get(&app.join("index.php"), "/").await;
    assert_eq!(answer.body(), "ok", "{}", answer.stdout);
}

#[tokio::test(flavor = "current_thread")]
async fn release_drop_in_is_refused_without_a_site_dir() {
    let Some(env) = mysql_env("cronworker_") else {
        println!("skip: SPEEDYSPEC_TEST_MYSQL_URL is not set");
        return;
    };
    let dir = tempfile::tempdir().unwrap();
    let app = release(dir.path(), "app", "<?php echo 'served';");
    // Without a site directory, WP_CONTENT_DIR is the release's own wp-content.
    std::fs::create_dir_all(app.join("wp-content")).unwrap();
    std::fs::write(app.join("wp-content/db.php"), "<?php").unwrap();
    let mut worker = spawn(dir.path(), &app, None, &env);
    worker.ready().await;
    for _ in 0..2 {
        let answer = worker.get(&app.join("index.php"), "/").await;
        assert_eq!(answer.status(), 500, "{}", answer.stdout);
        assert!(answer.body().contains("db.php"), "{}", answer.stdout);
    }
}

#[tokio::test(flavor = "current_thread")]
async fn worker_serves_native_cron() {
    let Some(env) = mysql_env("cronworker_") else {
        println!("skip: SPEEDYSPEC_TEST_MYSQL_URL is not set");
        return;
    };
    let dir = tempfile::tempdir().unwrap();
    let app = fixture("cron-app");
    let mut worker = spawn(dir.path(), &app, None, &env);
    worker.ready().await;
    let answer = worker.get(&app.join("index.php"), "/").await;
    assert_eq!(
        answer.body(),
        "speedyspec://wp-cron|scheduled",
        "{}",
        answer.stdout
    );
}

#[tokio::test(flavor = "current_thread")]
async fn scheduling_reports_next_cron() {
    let Some(env) = mysql_env("cronwake_") else {
        println!("skip: SPEEDYSPEC_TEST_MYSQL_URL is not set");
        return;
    };
    let dir = tempfile::tempdir().unwrap();
    let app = fixture("cron-app");
    let mut worker = spawn(dir.path(), &app, None, &env);
    worker.ready().await;
    let answer = worker.get(&app.join("index.php"), "/").await;
    let report = answer
        .stderr
        .iter()
        .find_map(|record| speedyspec_runtime_contract::WorkerReport::decode(record))
        .expect("a worker report");
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_secs();
    // The fixture schedules an event a minute ahead, in this test's own table.
    assert!(
        report.next_cron.is_some_and(|t| t <= now + 61),
        "{report:?}"
    );
}

/// The posts area's cron port, bound by the runtime to the Rust cron core (`CronScheduling`): the native
/// `_future_post_hook()` (what `wp_insert_post()` runs for a future post) schedules `publish_future_post` once, however
/// often it runs, and another event within ten minutes is refused as a duplicate.
#[tokio::test(flavor = "current_thread")]
async fn post_writers_schedule_through_the_rust_cron_core() {
    let Some(env) = mysql_env("postscron_") else {
        println!("skip: SPEEDYSPEC_TEST_MYSQL_URL is not set");
        return;
    };
    let dir = tempfile::tempdir().unwrap();
    let app = fixture("posts-cron-app");
    let mut worker = spawn(dir.path(), &app, None, &env);
    worker.ready().await;
    let answer = worker.get(&app.join("index.php"), "/").await;
    let state: serde_json::Value =
        serde_json::from_str(answer.body()).unwrap_or_else(|_| panic!("{}", answer.stdout));
    assert_eq!(
        state,
        serde_json::json!({
            "writer": "speedyspec://wp-post-writes",
            "events": 1,
            "next": true,
            "duplicate": false,
        }),
        "{}",
        answer.stdout
    );
}

/// The taxonomy area: every worker declares `WP_Taxonomy` and the registry functions, and registers the built-in
/// taxonomies at the start of each request.
#[tokio::test(flavor = "current_thread")]
async fn taxonomy_registry_declared() {
    let Some(env) = mysql_env("wp_") else {
        println!("skip: SPEEDYSPEC_TEST_MYSQL_URL is not set");
        return;
    };
    let dir = tempfile::tempdir().unwrap();
    let app = fixture("taxonomy-app");
    let mut worker = spawn(dir.path(), &app, None, &env);
    worker.ready().await;
    let answer = worker.get(&app.join("index.php"), "/").await;
    let state: serde_json::Value =
        serde_json::from_str(answer.body()).unwrap_or_else(|_| panic!("{}", answer.stdout));
    assert_eq!(
        state,
        serde_json::json!({
            "declared": true,
            "category": true,
            "tags_rest_base": "tags",
            "queryable": ["category", "post_tag", "post_format"],
        }),
        "{}",
        answer.stdout
    );
}

/// The users area: every worker declares `WP_Roles`, `WP_Role` and `map_meta_cap()`, stores roles in the role option,
/// and adds default-filters.php's `user_has_cap` filters at the start of each request.
#[tokio::test(flavor = "current_thread")]
async fn users_roles_declared() {
    let Some(env) = mysql_env("usersworker_") else {
        println!("skip: SPEEDYSPEC_TEST_MYSQL_URL is not set");
        return;
    };
    let dir = tempfile::tempdir().unwrap();
    let app = fixture("users-app");
    let mut worker = spawn(dir.path(), &app, None, &env);
    worker.ready().await;
    let answer = worker.get(&app.join("index.php"), "/").await;
    let state: serde_json::Value =
        serde_json::from_str(answer.body()).unwrap_or_else(|_| panic!("{}", answer.stdout));
    assert_eq!(
        state,
        serde_json::json!({
            "declared": true,
            "role_cap": true,
            "stored": ["guide_admin"],
            "customize": ["edit_theme_options"],
            "grants": 1,
        }),
        "{}",
        answer.stdout
    );
}

/// The users area reads users natively in every worker: `get_userdata()`, `get_user_by()` and `user_can()` are the
/// area's, over the worker's wpdb, object cache and user meta.
#[tokio::test(flavor = "current_thread")]
async fn users_read_declared() {
    let Some(env) = mysql_env("usersread_") else {
        println!("skip: SPEEDYSPEC_TEST_MYSQL_URL is not set");
        return;
    };
    let dir = tempfile::tempdir().unwrap();
    let app = fixture("users-read-app");
    let mut worker = spawn(dir.path(), &app, None, &env);
    worker.ready().await;
    let answer = worker.get(&app.join("index.php"), "/").await;
    let state: serde_json::Value =
        serde_json::from_str(answer.body()).unwrap_or_else(|_| panic!("{}", answer.stdout));
    assert_eq!(
        state,
        serde_json::json!({ "reads": true }),
        "{}",
        answer.stdout
    );
}

/// The current user is native in every worker: `get_current_user_id()` and `current_user_can()` reach the user a
/// `determine_current_user` callback names, and the operation API's `Caller::can()` checks through the runtime's
/// `IdentityProxy`: the users area's `NativeIdentity`, or a PHP `Identity` bound at its key.
#[tokio::test(flavor = "current_thread")]
async fn users_current_declared() {
    let Some(env) = mysql_env("userscurrent_") else {
        println!("skip: SPEEDYSPEC_TEST_MYSQL_URL is not set");
        return;
    };
    let dir = tempfile::tempdir().unwrap();
    let app = fixture("users-current-app");
    let mut worker = spawn(dir.path(), &app, None, &env);
    worker.ready().await;
    let answer = worker.get(&app.join("index.php"), "/").await;
    let state: serde_json::Value =
        serde_json::from_str(answer.body()).unwrap_or_else(|_| panic!("{}", answer.stdout));
    assert_eq!(
        state,
        serde_json::json!({
            "id": true,
            "can": true,
            "identity": true,
            "anonymous": true,
            "rebound": true,
        }),
        "{}",
        answer.stdout
    );
}

/// User queries in a worker are native: `WP_User_Query` and `get_users()` are declared by the users area
/// (`speedyspec://wp-users-query`), `get_users()` with a role and a meta query finds the one subscriber, a limited query
/// counts every user, and `count_users()` counts with both strategies.
#[tokio::test(flavor = "current_thread")]
async fn users_query_declared() {
    let Some(env) = mysql_env("usersquery_") else {
        println!("skip: SPEEDYSPEC_TEST_MYSQL_URL is not set");
        return;
    };
    let dir = tempfile::tempdir().unwrap();
    let app = fixture("users-query-app");
    let mut worker = spawn(dir.path(), &app, None, &env);
    worker.ready().await;
    let answer = worker.get(&app.join("index.php"), "/").await;
    let state: serde_json::Value =
        serde_json::from_str(answer.body()).unwrap_or_else(|_| panic!("{}", answer.stdout));
    assert_eq!(
        state,
        serde_json::json!({
            "native": true,
            "query": true,
            "total": true,
            "counts": true,
        }),
        "{}",
        answer.stdout
    );
}

/// User writes in a worker are native: `wp_insert_user()` is declared by the users area (`speedyspec://wp-users-write`),
/// `wp_create_user()` makes a user whose password the password area's `wp_check_password()` verifies,
/// `wp_update_user()` and `wp_set_password()` change it, a blank login is `empty_user_login`, and wp-admin's
/// `wp_delete_user()` isn't declared on a front-end request.
#[tokio::test(flavor = "current_thread")]
async fn users_write_declared() {
    let Some(env) = mysql_env("userswrite_") else {
        println!("skip: SPEEDYSPEC_TEST_MYSQL_URL is not set");
        return;
    };
    let dir = tempfile::tempdir().unwrap();
    let app = fixture("users-write-app");
    let mut worker = spawn(dir.path(), &app, None, &env);
    worker.ready().await;
    let answer = worker.get(&app.join("index.php"), "/").await;
    let state: serde_json::Value =
        serde_json::from_str(answer.body()).unwrap_or_else(|_| panic!("{}", answer.stdout));
    assert_eq!(
        state,
        serde_json::json!({
            "native": true,
            "insert": true,
            "update": true,
            "password": true,
            "errors": true,
            "admin_only": true,
        }),
        "{}",
        answer.stdout
    );
}

/// The Secrets API's master key for the keys tests: fixed, so a worker's sealed keys open in its next request.
const KEYS_MASTER_KEY: &str = "AAECAwQFBgcICQoLDA0ODxAREhMUFRYXGBkaGxwdHh8=";

/// `wp_generate_password( 64, true, true )`'s alphabet, the one every generated key and stand-in is drawn from.
const PASSWORD_CHARS: &[u8] =
    b"abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789!@#$%^&*()-_ []{}<>~`+=,.;:/?|";

/// PHP's `hash( 'fnv1a64', $bytes )`: the fixture's fingerprint of a key half, so the test can look for the key in the
/// log without the key ever leaving the worker.
fn fnv1a64(bytes: &[u8]) -> String {
    let hash = bytes.iter().fold(0xcbf2_9ce4_8422_2325_u64, |hash, &byte| {
        (hash ^ u64::from(byte)).wrapping_mul(0x0000_0100_0000_01b3)
    });
    format!("{hash:016x}")
}

/// The fingerprints a step answered (`halves`), each a 16-digit hex string.
fn halves(state: &serde_json::Value) -> Vec<String> {
    let halves: Vec<String> = state["halves"]
        .as_array()
        .map(|items| {
            items
                .iter()
                .filter_map(|v| v.as_str().map(str::to_owned))
                .collect()
        })
        .unwrap_or_default();
    assert!(
        halves.len() == 2 && halves.iter().all(|h| h.len() == 16),
        "the fixture answered no fingerprints"
    );
    halves
}

/// No key half that `fingerprints` names is anywhere in `log` (every 64-byte window is fingerprinted), and no JSON
/// line's `message` holds a 64-character run of the password alphabet. A space ends a run: the alphabet has one, and
/// the Secrets API's messages are English sentences. Only counts are reported, never the log.
fn assert_no_key_in(log: &str, fingerprints: &[String]) {
    let leaked = log
        .as_bytes()
        .windows(64)
        .filter(|window| fingerprints.contains(&fnv1a64(window)))
        .count();
    assert_eq!(leaked, 0, "a key half is in the worker log");
    let longest_run = log
        .lines()
        .filter_map(|line| serde_json::from_str::<serde_json::Value>(line).ok())
        .filter_map(|line| line["message"].as_str().map(str::to_owned))
        .flat_map(|message| {
            message
                .as_bytes()
                .split(|b| *b == b' ' || !PASSWORD_CHARS.contains(b))
                .map(<[u8]>::len)
                .collect::<Vec<_>>()
        })
        .max()
        .unwrap_or(0);
    assert!(
        longest_run < 64,
        "a log message holds a {longest_run}-character run of the password alphabet"
    );
}

/// One JSON step of the `users-keys-app` fixture: its status and answer. The answer holds a nonce, an md5 and
/// fingerprints, never a key, so it may be shown.
async fn keys_step(
    worker: &support::Worker,
    app: &std::path::Path,
    query: &str,
) -> (u16, serde_json::Value) {
    let answer = worker
        .get_with(&app.join("index.php"), "/", &[("QUERY_STRING", query)])
        .await;
    let state = serde_json::from_str(answer.body()).unwrap_or_else(|_| panic!("{}", answer.stdout));
    (answer.status(), state)
}

/// A worker keeps its keys across requests. With the Secrets API over the options storage and a fixed master key:
/// `wp_salt()` is the users area's (`speedyspec://wp-users-keys`), `wp_salt( 'nonce' )` is the same 128 characters in
/// two requests (a 64-character key and salt, sealed as secrets), no `nonce_key` option row is written, a nonce made
/// in one request verifies as `1` in the next, and `check_ajax_referer( 'x' )` with no nonce, outside an Ajax request,
/// ends the request with RC2's `die( '-1' )`. No key half is in the worker log.
#[tokio::test(flavor = "current_thread")]
async fn users_keys_declared() {
    let Some(mut env) = mysql_env("userskeys_") else {
        println!("skip: SPEEDYSPEC_TEST_MYSQL_URL is not set");
        return;
    };
    env.push(("SPEEDYSPEC_SECRETS_STORAGE".into(), "options".into()));
    env.push(("SPEEDYSPEC_SECRETS_KEY".into(), KEYS_MASTER_KEY.into()));
    let dir = tempfile::tempdir().unwrap();
    let app = fixture("users-keys-app");
    let mut worker = spawn(dir.path(), &app, None, &env);
    worker.ready().await;
    let (status, first) = keys_step(&worker, &app, "step=first").await;
    assert_eq!(status, 200, "{first}");
    let nonce = first["n"].as_str().unwrap_or_default();
    let salt_md5 = first["s"].as_str().unwrap_or_default();
    let fingerprints = halves(&first);
    let query = format!("step=second&n={nonce}&s={salt_md5}");
    let (status, mut second) = keys_step(&worker, &app, &query).await;
    assert_eq!(status, 200, "{second}");
    assert_eq!(
        halves(&second),
        fingerprints,
        "the second request's key or salt differs from the first's"
    );
    second.as_object_mut().unwrap().remove("halves");
    assert_eq!(
        second,
        serde_json::json!({
            "native": true,
            "stable": true,
            "no_option": true,
            "nonce": true,
        })
    );
    let ajax = worker
        .get_with(
            &app.join("index.php"),
            "/",
            &[("QUERY_STRING", "step=ajax")],
        )
        .await;
    assert_eq!(ajax.body(), "-1", "{}", ajax.stdout);
    worker.child.kill().unwrap();
    worker.child.wait().unwrap();
    let log = worker.stderr_text();
    assert!(
        !log.contains("users_keys_unavailable"),
        "the keys failed closed with the Secrets API up"
    );
    assert_no_key_in(&log, &fingerprints);
}

/// With the Secrets API down the keys fail closed. The options storage with no master key and no site directory is
/// `Unavailable`: both requests still answer 200, but `wp_salt()` answers per-request stand-ins that are never
/// stored, so the first request's nonce doesn't verify in the second. The worker log holds `users_keys_unavailable`,
/// and no stand-in.
#[tokio::test(flavor = "current_thread")]
async fn users_keys_fail_closed() {
    let Some(mut env) = mysql_env("userskeysdown_") else {
        println!("skip: SPEEDYSPEC_TEST_MYSQL_URL is not set");
        return;
    };
    env.push(("SPEEDYSPEC_SECRETS_STORAGE".into(), "options".into()));
    let dir = tempfile::tempdir().unwrap();
    let app = fixture("users-keys-app");
    let mut worker = spawn(dir.path(), &app, None, &env);
    worker.ready().await;
    let (status, first) = keys_step(&worker, &app, "step=first").await;
    assert_eq!(status, 200, "{first}");
    let nonce = first["n"].as_str().unwrap_or_default();
    assert_eq!(
        nonce.len(),
        10,
        "the first request printed no usable nonce (length {})",
        nonce.len()
    );
    let mut fingerprints = halves(&first);
    let query = format!("step=second&n={nonce}&s=");
    let (status, second) = keys_step(&worker, &app, &query).await;
    assert_eq!(status, 200, "{second}");
    assert_eq!(second["native"], serde_json::json!(true), "{second}");
    assert_eq!(second["no_option"], serde_json::json!(true), "{second}");
    assert_eq!(second["nonce"], serde_json::json!(false), "{second}");
    let stand_ins = halves(&second);
    assert!(
        stand_ins.iter().all(|half| !fingerprints.contains(half)),
        "a stand-in outlived its request"
    );
    fingerprints.extend(stand_ins);
    worker.child.kill().unwrap();
    worker.child.wait().unwrap();
    let log = worker.stderr_text();
    assert!(
        log.contains("users_keys_unavailable"),
        "the worker log holds no users_keys_unavailable"
    );
    assert_no_key_in(&log, &fingerprints);
}

/// The query area in a worker: `WP_Meta_Query`, `WP_Date_Query` and `get_meta_sql()` are declared, and
/// `get_meta_sql()` answers what WordPress 7.2-RC2 recorded for the same call (`compat/meta-query`, scenario
/// `get-meta-sql`, step 0). The prefix is `wp_`, the one the recording used.
#[tokio::test(flavor = "current_thread")]
async fn query_classes_declared() {
    let Some(env) = mysql_env("wp_") else {
        println!("skip: SPEEDYSPEC_TEST_MYSQL_URL is not set");
        return;
    };
    let dir = tempfile::tempdir().unwrap();
    let app = fixture("query-app");
    let mut worker = spawn(dir.path(), &app, None, &env);
    worker.ready().await;
    let answer = worker.get(&app.join("index.php"), "/").await;
    let state: serde_json::Value =
        serde_json::from_str(answer.body()).unwrap_or_else(|_| panic!("{}", answer.stdout));
    assert_eq!(
        state,
        serde_json::json!({
            "declared": true,
            "sql": {
                "join": " INNER JOIN wp_postmeta ON ( wp_posts.ID = wp_postmeta.post_id )",
                "where": " AND ( \n  ( wp_postmeta.meta_key = 'a' AND wp_postmeta.meta_value = '1' )\n)",
            },
        }),
        "{}",
        answer.stdout
    );
}

/// The query area's class: every worker declares the native `WP_Query` (no gate), query.php's functions and the
/// `get_posts()` family, beside the parse and run natives and their twins (`TaxQuery`, `Comments`), and starts each
/// request with `$wp_query` and `$wp_the_query` set to one new `WP_Query`, as wp-settings.php sets them.
#[tokio::test(flavor = "current_thread")]
async fn query_class_declared() {
    let Some(env) = mysql_env("wp_") else {
        println!("skip: SPEEDYSPEC_TEST_MYSQL_URL is not set");
        return;
    };
    let dir = tempfile::tempdir().unwrap();
    let app = fixture("query-class-app");
    let mut worker = spawn(dir.path(), &app, None, &env);
    worker.ready().await;
    let answer = worker.get(&app.join("index.php"), "/").await;
    let state: serde_json::Value =
        serde_json::from_str(answer.body()).unwrap_or_else(|_| panic!("{}", answer.stdout));
    assert_eq!(
        state,
        serde_json::json!({
            "class": true,
            "functions": true,
            "globals": true,
            "natives": true,
        }),
        "{}",
        answer.stdout
    );
}

/// `get_posts()` is native: on an empty posts table it answers `array()`, and the query it ran is the native
/// `WP_Query` (the declared class, not the request's main query), which a `posts_request` filter sees. The prefix is
/// the test's own, so the table it truncates is no other test's.
#[tokio::test(flavor = "current_thread")]
async fn get_posts_is_native() {
    let Some(env) = mysql_env("querygetposts_") else {
        println!("skip: SPEEDYSPEC_TEST_MYSQL_URL is not set");
        return;
    };
    let dir = tempfile::tempdir().unwrap();
    let app = fixture("query-get-posts-app");
    let mut worker = spawn(dir.path(), &app, None, &env);
    worker.ready().await;
    let answer = worker.get(&app.join("index.php"), "/").await;
    let state: serde_json::Value =
        serde_json::from_str(answer.body()).unwrap_or_else(|_| panic!("{}", answer.stdout));
    assert_eq!(
        state,
        serde_json::json!({
            "posts": [],
            "seen": [["WP_Query", "speedyspec://wp-query-class", false, true]],
            "native": "speedyspec://wp-post-query-functions",
        }),
        "{}",
        answer.stdout
    );
}

#[tokio::test(flavor = "current_thread")]
async fn worker_serves_secrets_over_options() {
    let Some(env) = mysql_env("secretsworker_") else {
        println!("skip: SPEEDYSPEC_TEST_MYSQL_URL is not set");
        return;
    };
    let dir = tempfile::tempdir().unwrap();
    let site = dir.path().join("site");
    std::fs::create_dir_all(&site).unwrap();
    let app = fixture("secrets-app");
    let mut worker = spawn(dir.path(), &app, Some(&site), &env);
    worker.ready().await;
    let cleanup = worker
        .get_with(
            &app.join("index.php"),
            "/",
            &[("QUERY_STRING", "step=cleanup")],
        )
        .await;
    assert_eq!(cleanup.status(), 200, "{}", cleanup.stdout);
    let answer = worker.get(&app.join("index.php"), "/").await;
    worker.child.kill().unwrap();
    worker.child.wait().unwrap();
    let stderr = worker.stderr_text();
    assert_eq!(
        answer.body(),
        "set|sealed|off|e2e-plaintext|imported|smtp-plaintext",
        "{}\n{:?}\n{stderr}",
        answer.stdout,
        answer.stderr
    );
    let key_file = site.join("secrets/master.key");
    let key = std::fs::read_to_string(&key_file).unwrap();
    assert!(
        stderr.contains("php_worker_secrets_key_generated")
            && stderr.contains(&key_file.display().to_string()),
        "{stderr}"
    );
    assert!(!stderr.contains(key.trim()), "the key was logged");
}

/// `delete_option()` then `get_option()` in one request: on a table seeded by `seed`, the reads after each delete.
async fn delete_then_get(seed: &str, prefix: &str) -> Option<String> {
    let env = mysql_env(prefix)?;
    let dir = tempfile::tempdir().unwrap();
    let app = fixture("options-delete-app");
    let mut worker = spawn(dir.path(), &app, None, &env);
    worker.ready().await;
    let query = format!("step={seed}");
    let seeded = worker
        .get_with(
            &app.join("index.php"),
            "/",
            &[("QUERY_STRING", query.as_str())],
        )
        .await;
    assert_eq!(seeded.body(), "true", "{}", seeded.stdout);
    Some(
        worker
            .get(&app.join("index.php"), "/")
            .await
            .body()
            .to_owned(),
    )
}

/// A deleted option is gone for the rest of the request, whether an earlier request or this one wrote it.
#[tokio::test(flavor = "current_thread")]
async fn delete_option_then_get_option_misses() {
    let Some(body) = delete_then_get("seed-site", "optdelete_").await else {
        println!("skip: SPEEDYSPEC_TEST_MYSQL_URL is not set");
        return;
    };
    assert_eq!(body, "'stale'/true/false|'v'/true/false");
}

/// WordPress's own behaviour, kept by the port: with no autoloaded row at all, `wp_load_alloptions()` falls back to
/// every row (`SELECT option_name, option_value FROM $wpdb->options`), so non-autoloaded options sit in
/// `alloptions`. `delete_option()` clears only a non-autoloaded option's own cache entry, so the next `get_option()`
/// in the request still answers the deleted value from `alloptions`. A real site always has autoloaded rows; only a
/// bare table meets this. The port must answer as WordPress does, stale value included.
#[tokio::test(flavor = "current_thread")]
async fn delete_option_with_no_autoloaded_rows_is_stale_as_in_wordpress() {
    let Some(body) = delete_then_get("seed-bare", "optbare_").await else {
        println!("skip: SPEEDYSPEC_TEST_MYSQL_URL is not set");
        return;
    };
    assert_eq!(body, "'stale'/true/'stale'|'v'/true/'v'");
}
