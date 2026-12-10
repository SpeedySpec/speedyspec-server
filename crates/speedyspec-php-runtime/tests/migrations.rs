//! Schema migrations at the release switch: the admin API worker answers `POST /ss-admin-api/v1/migrate` before PHP,
//! only for the server's own calls (`REMOTE_ADDR` sent and empty, as `gate/changes`), by running every registered
//! migration. Over MySQL the first one, `admin-journal`, creates the journal table; its failure answers 500 naming the
//! migration and nothing of the SQL, which only the worker's log carries.

mod support;

use std::path::Path;

const MIGRATE: &str = "/ss-admin-api/v1/migrate";

fn admin_role() -> (String, String) {
    ("SPEEDYSPEC_APP_ROLE".into(), "admin-api".into())
}

/// The release's front controller: `/seed` drops this prefix's journal table and recreates its options table,
/// `/seed-bare` drops both, `/tables` tells whether the journal table and its version option exist; any other path
/// writes `marker` and answers `php`.
fn script(marker: &Path) -> String {
    format!(
        r#"<?php
$uri = $_SERVER['REQUEST_URI'] ?? '/';
if ( '/seed' === $uri || '/seed-bare' === $uri || '/tables' === $uri ) {{
    global $wpdb;
    $wpdb->set_prefix( getenv( 'TABLE_PREFIX' ) );
    $journal = $wpdb->prefix . 'speedyspec_admin_journal';
    if ( '/tables' === $uri ) {{
        echo json_encode( array(
            'journal' => (int) $wpdb->get_var( "SELECT COUNT(*) FROM information_schema.tables WHERE table_schema = DATABASE() AND table_name = '$journal'" ),
            'version' => $wpdb->get_var( "SELECT option_value FROM {{$wpdb->options}} WHERE option_name = 'speedyspec_admin_journal_db_version'" ),
        ) );
        return;
    }}
    $wpdb->query( "DROP TABLE IF EXISTS $journal" );
    $wpdb->query( "DROP TABLE IF EXISTS {{$wpdb->options}}" );
    if ( '/seed' === $uri ) {{
        $wpdb->query( "CREATE TABLE {{$wpdb->options}} (option_id bigint(20) unsigned NOT NULL auto_increment, option_name varchar(191) NOT NULL default '', option_value longtext NOT NULL, autoload varchar(20) NOT NULL default 'yes', PRIMARY KEY (option_id), UNIQUE KEY option_name (option_name), KEY autoload (autoload)) DEFAULT CHARSET=utf8mb4 COLLATE=utf8mb4_unicode_520_ci" );
    }}
    echo 'seeded';
    return;
}}
file_put_contents( {marker:?}, 'ran' );
echo 'php';
"#,
        marker = marker.display().to_string(),
    )
}

/// A worker with `env` serving [`script`].
struct App {
    _dir: tempfile::TempDir,
    worker: support::Worker,
    index: std::path::PathBuf,
    marker: std::path::PathBuf,
}

impl App {
    async fn start(env: &[(String, String)]) -> App {
        let dir = tempfile::tempdir().unwrap();
        let marker = dir.path().join("marker");
        let app = support::release(dir.path(), "app", &script(&marker));
        let mut worker = support::spawn(dir.path(), &app, None, env);
        worker.ready().await;
        App {
            index: app.join("index.php"),
            _dir: dir,
            worker,
            marker,
        }
    }

    /// `method uri` with `extra` FastCGI params: the answer, and whether PHP ran (the marker is removed again).
    async fn send(
        &self,
        method: &str,
        uri: &str,
        extra: &[(&str, &str)],
    ) -> (support::Answer, bool) {
        let query = uri.split_once('?').map_or("", |(_, q)| q);
        let mut params = vec![("QUERY_STRING", query)];
        params.extend_from_slice(extra);
        let answer = self.worker.request(method, &self.index, uri, &params).await;
        let ran = self.marker.exists();
        if ran {
            std::fs::remove_file(&self.marker).unwrap();
        }
        (answer, ran)
    }

    /// The server's own `POST` of the migrate path.
    async fn migrate(&self) -> support::Answer {
        let (answer, ran) = self.send("POST", MIGRATE, &[("REMOTE_ADDR", "")]).await;
        assert!(!ran, "PHP ran: {}", answer.stdout);
        answer
    }

    async fn php(&self, uri: &str) -> String {
        let (answer, _) = self.send("GET", uri, &[]).await;
        answer.body().to_string()
    }
}

fn header_value<'a>(answer: &'a support::Answer, name: &str) -> Option<&'a str> {
    answer.headers().into_iter().find_map(|line| {
        let (key, value) = line.split_once(':')?;
        key.trim().eq_ignore_ascii_case(name).then(|| value.trim())
    })
}

fn body_json(answer: &support::Answer) -> serde_json::Value {
    serde_json::from_str(answer.body()).unwrap_or_else(|_| panic!("{}", answer.stdout))
}

#[tokio::test(flavor = "current_thread")]
async fn migrate_path_runs_all_and_reports() {
    // Nothing registered without a database: every migration (none) ran.
    let app = App::start(&[admin_role()]).await;
    let answer = app.migrate().await;
    assert_eq!(answer.status(), 200, "{}", answer.stdout);
    assert_eq!(
        body_json(&answer),
        serde_json::json!({"migrations": {}}),
        "{}",
        answer.stdout
    );
    assert_eq!(
        header_value(&answer, "Content-Type"),
        Some("application/json; charset=UTF-8")
    );
    assert_eq!(header_value(&answer, "Cache-Control"), Some("no-store"));
    // With one trailing `/`, and under the mount the server names.
    let (answer, ran) = app
        .send("POST", "/ss-admin-api/v1/migrate/", &[("REMOTE_ADDR", "")])
        .await;
    assert_eq!((answer.status(), ran), (200, false), "{}", answer.stdout);
    let (answer, ran) = app
        .send(
            "POST",
            "/admin-api/ss-admin-api/v1/migrate",
            &[("REMOTE_ADDR", ""), ("SPEEDYSPEC_MOUNT", "/admin-api/")],
        )
        .await;
    assert_eq!((answer.status(), ran), (200, false), "{}", answer.stdout);

    let Some(mut env) = support::mysql_env("migrate_") else {
        println!("skip (MySQL part): SPEEDYSPEC_TEST_MYSQL_URL is not set");
        return;
    };
    env.push(admin_role());
    let app = App::start(&env).await;
    assert_eq!(app.php("/seed").await, "seeded");
    let answer = app.migrate().await;
    assert_eq!(answer.status(), 200, "{}", answer.stdout);
    assert_eq!(
        body_json(&answer),
        serde_json::json!({"migrations": {"admin-journal": "changed"}})
    );
    assert_eq!(
        serde_json::from_str::<serde_json::Value>(&app.php("/tables").await).unwrap(),
        serde_json::json!({"journal": 1, "version": "1"})
    );
    // Run again: nothing to do.
    let answer = app.migrate().await;
    assert_eq!(
        body_json(&answer),
        serde_json::json!({"migrations": {"admin-journal": "current"}}),
        "{}",
        answer.stdout
    );
    // A PHP request in between (WordPress sets its own prefix and blog) changes nothing for the next run.
    assert_eq!(app.php("/other").await, "php");
    let answer = app.migrate().await;
    assert_eq!(
        body_json(&answer),
        serde_json::json!({"migrations": {"admin-journal": "current"}}),
        "{}",
        answer.stdout
    );
}

#[tokio::test(flavor = "current_thread")]
async fn migrate_path_refuses_client_address() {
    let app = App::start(&[admin_role()]).await;
    // A client address, or none at all (a front that sends none is not the server either): 404, before PHP.
    for extra in [
        &[("REMOTE_ADDR", "203.0.113.9")][..],
        &[("REMOTE_ADDR", "127.0.0.1")][..],
        &[][..],
    ] {
        for method in ["POST", "GET", "OPTIONS"] {
            let (answer, ran) = app.send(method, MIGRATE, extra).await;
            assert_eq!(
                answer.status(),
                404,
                "{method} {extra:?}: {}",
                answer.stdout
            );
            assert!(!ran, "{method} {extra:?}: PHP ran");
            assert_eq!(body_json(&answer)["code"], "rest_no_route");
        }
    }
    // Only the exact path at the app's root is the endpoint: anything else is PHP's, even from the server.
    for uri in [
        "/wp-json/ss-admin-api/v1/migrate",
        "/?rest_route=/ss-admin-api/v1/migrate",
        "/SS-ADMIN-API/v1/migrate",
        "/ss-admin-api/v1/migrate//",
        "/ss-admin-api/v1/migrate/x",
        "/ss-admin-api/v1/%6Digrate",
        "/index.php/ss-admin-api/v1/migrate",
    ] {
        let (answer, ran) = app.send("POST", uri, &[("REMOTE_ADDR", "")]).await;
        assert!(ran, "{uri}: PHP did not run: {}", answer.stdout);
        assert_eq!(answer.body(), "php", "{uri}");
    }
    // A worker without the admin role has no such endpoint.
    let public = App::start(&[]).await;
    let (answer, ran) = public.send("POST", MIGRATE, &[("REMOTE_ADDR", "")]).await;
    assert!(ran, "a public worker answered it: {}", answer.stdout);
}

#[tokio::test(flavor = "current_thread")]
async fn migrate_path_post_only() {
    let app = App::start(&[admin_role()]).await;
    for method in ["GET", "HEAD", "PUT", "OPTIONS"] {
        let (answer, ran) = app.send(method, MIGRATE, &[("REMOTE_ADDR", "")]).await;
        assert_eq!(answer.status(), 405, "{method}: {}", answer.stdout);
        assert!(!ran, "{method}: PHP ran");
        assert_eq!(header_value(&answer, "Allow"), Some("POST"), "{method}");
        if method != "HEAD" {
            assert_eq!(body_json(&answer)["code"], "ss_admin_method_not_allowed");
        }
    }
}

#[tokio::test(flavor = "current_thread")]
async fn migrate_failure_500_without_sql() {
    let Some(mut env) = support::mysql_env("migratefail_") else {
        println!("skip: SPEEDYSPEC_TEST_MYSQL_URL is not set");
        return;
    };
    env.push(admin_role());
    let mut app = App::start(&env).await;
    // No options table: the journal's migration can't read its version.
    assert_eq!(app.php("/seed-bare").await, "seeded");
    let answer = app.migrate().await;
    assert_eq!(answer.status(), 500, "{}", answer.stdout);
    let body = body_json(&answer);
    assert_eq!(body["code"], "ss_admin_migration_failed", "{body}");
    assert_eq!(body["data"]["status"], 500, "{body}");
    assert_eq!(body["data"]["migration"], "admin-journal", "{body}");
    for leak in [
        "SELECT",
        "migratefail_",
        "options",
        "doesn't exist",
        "Table",
    ] {
        assert!(!answer.body().contains(leak), "{leak} in {}", answer.body());
    }
    // The error itself is in the worker's log.
    app.worker.child.kill().ok();
    app.worker.child.wait().ok();
    let log = app.worker.stderr_text();
    let line = log
        .lines()
        .find(|line| line.contains("php_worker_migration_failed"))
        .unwrap_or_else(|| panic!("no log line: {log}"));
    assert!(line.contains("admin-journal"), "{line}");
    assert!(line.contains("migratefail_options"), "{line}");
}
