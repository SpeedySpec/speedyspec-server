//! The admin API is served only by the admin API app: a worker whose environment names the `admin-api` role answers
//! `ss-admin-api/v1` routes through the REST server; any other worker answers `rest_no_route`, as if they did not
//! exist.

mod support;

/// WordPress's REST request and response classes (the REST crate's test copies) and the few functions they call, then
/// one dispatch of `$route` through `WP_REST_Server`, printed as JSON.
fn probe(route: &str, prelude: &str) -> String {
    let wordpress = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../speedyspec-rest-php/tests/wordpress");
    let requires: String = [
        "class-wp-error.php",
        "class-wp-http-response.php",
        "class-wp-rest-response.php",
        "class-wp-rest-request.php",
    ]
    .iter()
    .map(|file| {
        format!(
            "require_once {:?};\n",
            wordpress.join(file).display().to_string()
        )
    })
    .collect();
    format!(
        r#"<?php
{requires}
if ( ! function_exists( 'absint' ) ) {{ function absint( $maybeint ) {{ return abs( (int) $maybeint ); }} }}
if ( ! function_exists( 'wp_is_json_media_type' ) ) {{ function wp_is_json_media_type( $media_type ) {{ return 'application/json' === $media_type; }} }}
if ( ! function_exists( 'is_user_logged_in' ) ) {{ function is_user_logged_in() {{ return false; }} }}
if ( ! function_exists( 'get_current_user_id' ) ) {{ function get_current_user_id() {{ return 0; }} }}
if ( ! function_exists( 'is_wp_error' ) ) {{ function is_wp_error( $thing ) {{ return $thing instanceof WP_Error; }} }}
{prelude}
do_action( 'init' );
$server   = new WP_REST_Server();
$response = $server->dispatch( new WP_REST_Request( 'GET', '{route}' ) );
echo json_encode( [ 'status' => $response->get_status(), 'data' => $response->get_data() ] );
"#
    )
}

async fn dispatch(env: &[(String, String)], route: &str) -> serde_json::Value {
    dispatch_with(env, route, "").await
}

async fn dispatch_with(env: &[(String, String)], route: &str, prelude: &str) -> serde_json::Value {
    let dir = tempfile::tempdir().unwrap();
    let app = support::release(dir.path(), "app", &probe(route, prelude));
    let mut worker = support::spawn(dir.path(), &app, None, env);
    worker.ready().await;
    let answer = worker.get(&app.join("index.php"), "/").await;
    let stderr: Vec<String> = answer
        .stderr
        .iter()
        .map(|b| String::from_utf8_lossy(b).into_owned())
        .collect();
    assert_eq!(
        answer.status(),
        200,
        "{}\n{stderr:?}\n{}",
        answer.stdout,
        worker.stderr_text()
    );
    serde_json::from_str(answer.body())
        .unwrap_or_else(|_| panic!("{}\n{}", answer.stdout, worker.stderr_text()))
}

fn admin_role() -> Vec<(String, String)> {
    vec![("SPEEDYSPEC_APP_ROLE".into(), "admin-api".into())]
}

#[tokio::test(flavor = "current_thread")]
async fn admin_app_serves_the_backend_route() {
    let got = dispatch(&admin_role(), "/ss-admin-api/v1/backend").await;
    assert_eq!(got["status"], 200, "{got}");
    assert_eq!(got["data"]["backend"], "speedyspec", "{got}");
    assert_eq!(got["data"]["namespace"], "ss-admin-api/v1", "{got}");
}

#[tokio::test(flavor = "current_thread")]
async fn other_apps_do_not_serve_admin_routes() {
    let got = dispatch(&[], "/ss-admin-api/v1/backend").await;
    assert_eq!(got["status"], 404, "{got}");
    assert_eq!(got["data"]["code"], "rest_no_route", "{got}");
}

#[tokio::test(flavor = "current_thread")]
async fn other_roles_do_not_serve_admin_routes() {
    let got = dispatch(
        &[("SPEEDYSPEC_APP_ROLE".into(), "front-end".into())],
        "/ss-admin-api/v1/backend",
    )
    .await;
    assert_eq!(got["status"], 404, "{got}");
}

/// An operation under the admin vendor, registered by PHP: its default REST binding is `ss-admin-api/v1`.
const ADMIN_OPERATION: &str = r#"
function probe_admin_op( array $input, $caller ): array { return [ 'served' => true ]; }
function probe_admin_init(): void {
    \SpeedySpec\Operation\Operation::query( 'ss-admin-api/probe-op' )->input( null, \SpeedySpec\Operation\S::object( [] ) )->output( null, \SpeedySpec\Operation\S::object( [] ) )->public()->register();
    \SpeedySpec\Operation\Handler::for( 'ss-admin-api/probe-op', 'probe_admin_op' );
}
add_action( 'wp_operations_init', 'probe_admin_init' );
"#;

#[tokio::test(flavor = "current_thread")]
async fn other_apps_hide_admin_operations() {
    let got = dispatch_with(&[], "/ss-admin-api/v1/probe-op", ADMIN_OPERATION).await;
    assert_eq!(got["status"], 404, "{got}");
    assert_eq!(got["data"]["code"], "rest_no_route", "{got}");
}

#[tokio::test(flavor = "current_thread")]
async fn admin_app_serves_admin_operations() {
    let got = dispatch_with(&admin_role(), "/ss-admin-api/v1/probe-op", ADMIN_OPERATION).await;
    assert_eq!(got["status"], 200, "{got}");
    assert_eq!(got["data"]["served"], true, "{got}");
}

#[tokio::test(flavor = "current_thread")]
async fn admin_functions_exist_in_every_app() {
    let dir = tempfile::tempdir().unwrap();
    let app = support::release(
        dir.path(),
        "app",
        "<?php echo json_encode( [ function_exists( 'register_admin_page' ), function_exists( 'add_menu_page' ) ] );",
    );
    let mut worker = support::spawn(dir.path(), &app, None, &[]);
    worker.ready().await;
    let answer = worker.get(&app.join("index.php"), "/").await;
    assert_eq!(answer.body(), "[true,true]", "{}", answer.stdout);
}
