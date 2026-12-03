//! The admin API is served only by the admin API app: a worker whose environment names the `admin-api` role answers
//! `ss-admin-api/v1` routes through the REST server; any other worker answers `rest_no_route`, as if they did not
//! exist.

mod support;

/// WordPress's REST request and response classes (the REST crate's test copies) and the few functions they call, then
/// one `GET` of `$route` through `WP_REST_Server`, printed as JSON.
fn probe(route: &str, prelude: &str) -> String {
    probe_request("GET", route, "{}", prelude)
}

/// [`probe`] with `method` and a JSON object of body parameters.
fn probe_request(method: &str, route: &str, body: &str, prelude: &str) -> String {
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
$request  = new WP_REST_Request( '{method}', '{route}' );
$request->set_body_params( json_decode( '{body}', true ) );
$response = $server->dispatch( $request );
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

/// One `method` of `route` with `body` (a JSON object), by a worker with `env`.
async fn dispatch_request(
    env: &[(String, String)],
    method: &str,
    route: &str,
    body: &str,
) -> serde_json::Value {
    let dir = tempfile::tempdir().unwrap();
    let app = support::release(dir.path(), "app", &probe_request(method, route, body, ""));
    let mut worker = support::spawn(dir.path(), &app, None, env);
    worker.ready().await;
    let answer = worker.get(&app.join("index.php"), "/").await;
    serde_json::from_str(answer.body())
        .unwrap_or_else(|_| panic!("{}\n{}", answer.stdout, worker.stderr_text()))
}

#[tokio::test(flavor = "current_thread")]
async fn backend_is_gone() {
    let got = dispatch(&admin_role(), "/ss-admin-api/v1/backend").await;
    assert_eq!(got["status"], 404, "{got}");
    assert_eq!(got["data"]["code"], "rest_no_route", "{got}");
}

#[tokio::test(flavor = "current_thread")]
async fn admin_app_serves_the_session_route() {
    // Signed out, and nothing bound to read a cookie with.
    let got = dispatch(&admin_role(), "/ss-admin-api/v1/session").await;
    assert_eq!(got["status"], 401, "{got}");
    assert_eq!(got["data"]["code"], "rest_not_logged_in", "{got}");
}

#[tokio::test(flavor = "current_thread")]
async fn session_post_501_without_authentication() {
    let got = dispatch_request(
        &admin_role(),
        "POST",
        "/ss-admin-api/v1/session",
        r#"{"username":"ada","password":"secret"}"#,
    )
    .await;
    assert_eq!(got["status"], 501, "{got}");
    assert_eq!(got["data"]["code"], "ss_admin_unavailable", "{got}");
    assert_eq!(got["data"]["data"]["area"], "auth", "{got}");
    // The arguments are checked first, as WordPress validates them before anything else.
    let got = dispatch_request(&admin_role(), "POST", "/ss-admin-api/v1/session", "{}").await;
    assert_eq!(got["status"], 400, "{got}");
    assert_eq!(got["data"]["code"], "rest_missing_callback_param", "{got}");
}

#[tokio::test(flavor = "current_thread")]
async fn other_apps_do_not_serve_admin_routes() {
    let got = dispatch(&[], "/ss-admin-api/v1/session").await;
    assert_eq!(got["status"], 404, "{got}");
    assert_eq!(got["data"]["code"], "rest_no_route", "{got}");
    let got = dispatch_request(&[], "POST", "/ss-admin-api/v1/session", "{}").await;
    assert_eq!(got["status"], 404, "{got}");
    assert_eq!(got["data"]["code"], "rest_no_route", "{got}");
}

#[tokio::test(flavor = "current_thread")]
async fn other_roles_do_not_serve_admin_routes() {
    let got = dispatch(
        &[("SPEEDYSPEC_APP_ROLE".into(), "front-end".into())],
        "/ss-admin-api/v1/session",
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

const ADMIN_ORIGIN: &str = "https://admin.example.com";

/// A script whose `init` callback writes `marker`, so a test can tell whether PHP served the request.
fn marker_script(marker: &std::path::Path) -> String {
    format!(
        "<?php add_action( 'init', function () {{ file_put_contents( {:?}, 'ran' ); }} ); do_action( 'init' ); echo 'php';",
        marker.display().to_string()
    )
}

fn allow_list() -> (String, String) {
    (
        "SPEEDYSPEC_ADMIN_ORIGINS".into(),
        format!("{ADMIN_ORIGIN}, https://*.sites.example"),
    )
}

/// An `OPTIONS` preflight for `uri` from `origin`, to a worker with `env`: the answer, and whether PHP ran.
async fn preflight(env: &[(String, String)], uri: &str, origin: &str) -> (support::Answer, bool) {
    let dir = tempfile::tempdir().unwrap();
    let marker = dir.path().join("marker");
    let app = support::release(dir.path(), "app", &marker_script(&marker));
    let mut worker = support::spawn(dir.path(), &app, None, env);
    worker.ready().await;
    let answer = worker
        .request(
            "OPTIONS",
            &app.join("index.php"),
            uri,
            &[
                ("HTTP_ORIGIN", origin),
                ("HTTP_ACCESS_CONTROL_REQUEST_METHOD", "POST"),
                (
                    "HTTP_ACCESS_CONTROL_REQUEST_HEADERS",
                    "content-type, x-wp-nonce",
                ),
            ],
        )
        .await;
    (answer, marker.exists())
}

fn cors_headers(answer: &support::Answer) -> Vec<String> {
    answer
        .headers()
        .into_iter()
        .filter(|h| h.to_ascii_lowercase().starts_with("access-control-") || h.starts_with("Vary"))
        .map(str::to_owned)
        .collect()
}

#[tokio::test(flavor = "current_thread")]
async fn preflight_before_php() {
    let env = vec![admin_role().remove(0), allow_list()];
    for uri in [
        "/wp-json/ss-admin-api/v1/menu",
        "/wp-json/ss-admin-api/v1",
        "/?rest_route=/ss-admin-api/v1/screens/acme",
        "/index.php?rest_route=%2Fss-admin-api%2Fv1%2Fmenu",
        "/?rest.route=/wp/v2/posts&rest.route=/ss-admin-api/v1/menu",
        "/ss-admin-api/v1/gate/site",
        "/ss-admin-api/v1/gate/session",
    ] {
        let (answer, ran) = preflight(&env, uri, ADMIN_ORIGIN).await;
        assert!(!ran, "{uri}: PHP served the preflight");
        assert_eq!(answer.status(), 204, "{uri}: {}", answer.stdout);
        assert_eq!(answer.body(), "", "{uri}");
        assert_eq!(
            cors_headers(&answer),
            [
                format!("Access-Control-Allow-Origin: {ADMIN_ORIGIN}"),
                "Access-Control-Allow-Credentials: true".to_owned(),
                "Vary: Origin".to_owned(),
                "Access-Control-Expose-Headers: X-WP-Total, X-WP-TotalPages, Link, ETag, X-SS-Admin-Unavailable"
                    .to_owned(),
                "Access-Control-Allow-Methods: GET, POST, PUT, PATCH, DELETE".to_owned(),
                "Access-Control-Allow-Headers: Authorization, Content-Type, X-WP-Nonce, X-SS-Admin-Base, If-None-Match"
                    .to_owned(),
                "Access-Control-Max-Age: 600".to_owned(),
            ],
            "{uri}: {}",
            answer.stdout
        );
    }
}

#[tokio::test(flavor = "current_thread")]
async fn preflight_disallowed() {
    let env = vec![admin_role().remove(0), allow_list()];
    for origin in ["https://evil.example", "null", "*"] {
        let (answer, ran) = preflight(&env, "/wp-json/ss-admin-api/v1/menu", origin).await;
        assert!(!ran, "{origin}: PHP served the preflight");
        assert_eq!(answer.status(), 204, "{origin}: {}", answer.stdout);
        assert!(
            cors_headers(&answer).is_empty(),
            "{origin}: {}",
            answer.stdout
        );
    }
    // Not the admin API: PHP answers (WordPress's own OPTIONS handling).
    for uri in [
        "/wp-json/wp/v2/posts",
        "/wp-json/ss-admin-api/v10/menu",
        "/SS-ADMIN-API/v1/gate/site",
        "/ss-admin-api/v1/gate/other",
    ] {
        let (_, ran) = preflight(&env, uri, ADMIN_ORIGIN).await;
        assert!(ran, "{uri}: PHP did not serve it");
    }
}

#[tokio::test(flavor = "current_thread")]
async fn public_worker_has_no_preflight() {
    for env in [
        vec![allow_list()],
        vec![
            ("SPEEDYSPEC_APP_ROLE".into(), "front-end".into()),
            allow_list(),
        ],
    ] {
        let (answer, ran) = preflight(&env, "/wp-json/ss-admin-api/v1/menu", ADMIN_ORIGIN).await;
        assert!(ran, "PHP did not serve it: {}", answer.stdout);
        assert_eq!(answer.body(), "php");
        assert!(cors_headers(&answer).is_empty(), "{}", answer.stdout);
    }
}

#[tokio::test(flavor = "current_thread")]
async fn rest_prefix_from_the_environment() {
    let env = vec![
        admin_role().remove(0),
        allow_list(),
        ("SPEEDYSPEC_REST_PREFIX".into(), "/api/".into()),
    ];
    let (answer, ran) = preflight(&env, "/api/ss-admin-api/v1/menu", ADMIN_ORIGIN).await;
    assert!(!ran && answer.status() == 204, "{}", answer.stdout);
    let (_, ran) = preflight(&env, "/wp-json/ss-admin-api/v1/menu", ADMIN_ORIGIN).await;
    assert!(ran, "the default prefix still answered before PHP");
}

#[tokio::test(flavor = "current_thread")]
async fn bad_allow_list_refuses_to_boot() {
    let dir = tempfile::tempdir().unwrap();
    let app = support::release(dir.path(), "app", "<?php echo 'php';");
    let mut worker = support::spawn(
        dir.path(),
        &app,
        None,
        &[("SPEEDYSPEC_ADMIN_ORIGINS".into(), "*".into())],
    );
    // Bounded: a worker that accepted the list would serve until killed (the Drop kills it).
    let started = std::time::Instant::now();
    let status = loop {
        if let Some(status) = worker.child.try_wait().unwrap() {
            break status;
        }
        assert!(
            started.elapsed() < std::time::Duration::from_secs(30),
            "the worker booted with a bad allow list"
        );
        tokio::time::sleep(std::time::Duration::from_millis(100)).await;
    };
    assert!(!status.success());
    assert!(worker.stderr_text().contains("SPEEDYSPEC_ADMIN_ORIGINS"));
}

/// `admin_url( 'options.php' )` as WordPress filters it, served with `X-SS-Admin-Base` by a worker with `env`.
async fn admin_url_with_base(env: &[(String, String)]) -> String {
    let dir = tempfile::tempdir().unwrap();
    let app = support::release(
        dir.path(),
        "app",
        "<?php function admin_url( $path = '' ) { return apply_filters( 'admin_url', 'https://site.example/wp-admin/' . $path, $path, null, 'admin' ); } echo admin_url( 'options.php' );",
    );
    let mut worker = support::spawn(dir.path(), &app, None, env);
    worker.ready().await;
    let answer = worker
        .get_with(
            &app.join("index.php"),
            "/",
            &[("HTTP_X_SS_ADMIN_BASE", "https://admin.example.com/app/")],
        )
        .await;
    answer.body().to_owned()
}

#[tokio::test(flavor = "current_thread")]
async fn admin_base_only_in_the_admin_api() {
    let admin = admin_url_with_base(&[admin_role().remove(0), allow_list()]).await;
    assert_eq!(admin, "https://admin.example.com/app/options.php");
    for env in [
        vec![allow_list()],
        vec![
            ("SPEEDYSPEC_APP_ROLE".into(), "front-end".into()),
            allow_list(),
        ],
    ] {
        let public = admin_url_with_base(&env).await;
        assert_eq!(
            public, "https://site.example/wp-admin/options.php",
            "{env:?}"
        );
    }
}

#[tokio::test(flavor = "current_thread")]
async fn admin_routes_are_never_batchable() {
    let got = dispatch(&admin_role(), "/ss-admin-api/v1").await;
    assert_eq!(got["status"], 200, "{got}");
    let routes = got["data"]["routes"]
        .as_object()
        .expect("the namespace index lists routes");
    assert!(!routes.is_empty(), "{got}");
    for (route, data) in routes {
        for endpoint in data["endpoints"].as_array().into_iter().flatten() {
            assert!(
                endpoint.get("allow_batch").is_none(),
                "{route} is batchable: {endpoint}"
            );
        }
    }
}

use speedyspec_wp_users_contracts::{AUTHENTICATION, SESSION_TOKENS};

#[tokio::test(flavor = "current_thread")]
async fn tokens_unbound_without_authentication() {
    let dir = tempfile::tempdir().unwrap();
    let app = support::release(
        dir.path(),
        "app",
        &format!(
            "<?php $c = \\SpeedySpec\\Container\\Container::getInstance(); echo json_encode( [ $c->has( '{AUTHENTICATION}' ), $c->has( '{SESSION_TOKENS}' ) ] );"
        ),
    );
    for env in [admin_role(), vec![]] {
        let mut worker = support::spawn(dir.path(), &app, None, &env);
        worker.ready().await;
        let answer = worker.get(&app.join("index.php"), "/").await;
        assert_eq!(answer.body(), "[false,false]", "{env:?}: {}", answer.stdout);
    }
}

/// With nothing bound to verify it, a bearer on an API request is refused: 401 `ss_admin_invalid_session`.
#[tokio::test(flavor = "current_thread")]
async fn bearer_refused_while_tokens_unbound() {
    let manifest = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
    let wordpress = manifest.join("../speedyspec-rest-php/tests/wordpress/class-wp-error.php");
    let stubs = manifest.join("tests/fixtures/wordpress-stubs.php");
    let dir = tempfile::tempdir().unwrap();
    let app = support::release(
        dir.path(),
        "app",
        &format!(
            r#"<?php
require_once {:?};
require_once {:?};
define( 'REST_REQUEST', true );
$user   = apply_filters( 'determine_current_user', false );
$errors = apply_filters( 'rest_authentication_errors', null );
echo json_encode( [ $user, $errors->get_error_code(), $errors->get_error_data() ] );"#,
            wordpress.display().to_string(),
            stubs.display().to_string()
        ),
    );
    let mut worker = support::spawn(
        dir.path(),
        &app,
        None,
        &[admin_role().remove(0), allow_list()],
    );
    worker.ready().await;
    let answer = worker
        .get_with(
            &app.join("index.php"),
            "/wp-json/wp/v2/posts",
            &[("HTTP_AUTHORIZATION", "Bearer a.b.c")],
        )
        .await;
    assert_eq!(
        answer.body(),
        r#"[false,"ss_admin_invalid_session",{"status":401}]"#,
        "{}\n{:?}",
        answer.stdout,
        answer.stderr
    );
}
