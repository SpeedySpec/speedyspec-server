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
        "/ss-admin-api/v1/gate/session/",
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
        // No CORS header at all; the answer still varies by `Origin`.
        assert_eq!(
            cors_headers(&answer),
            ["Vary: Origin"],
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
        "/ss-admin-api/v1/gate/site//",
        // The server's alone: no browser calls it, so no CORS.
        "/ss-admin-api/v1/gate/changes",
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

// ---- The gate and the probes at the app's root ---------------------------------------------------------------------

/// A WordPress stand-in: `get_option()` (with a `siteurl`), `home_url()` at `home`, a `$wpdb` whose connection check
/// answers `$ss_db_up` (true unless `extra` sets it), an `init` callback writing `marker`, `extra` PHP, then
/// `parse_request` as `WP::parse_request()` fires it, then `wordpress` (WordPress went on).
fn wordpress_script(marker: &std::path::Path, home: &str, extra: &str) -> String {
    format!(
        r#"<?php
if ( ! function_exists( 'get_option' ) ) {{ function get_option( $name, $default = false ) {{ return 'siteurl' === $name ? 'https://site.test' : $default; }} }}
if ( ! function_exists( 'home_url' ) ) {{ function home_url( $path = '' ) {{ return {home:?} . $path; }} }}
$wpdb = new class {{ public function check_connection( $allow_bail = true ) {{ return $GLOBALS['ss_db_up'] ?? true; }} }};
add_action( 'init', function () {{ file_put_contents( {marker:?}, 'ran' ); }} );
{extra}
do_action( 'init' );
$wp = new stdClass();
do_action( 'parse_request', $wp );
echo 'wordpress';
"#,
        marker = marker.display().to_string(),
    )
}

/// `method uri` with `extra` FastCGI params, to a worker with `env` serving [`wordpress_script`]: the answer, and
/// whether PHP ran.
async fn root_request(
    env: &[(String, String)],
    method: &str,
    uri: &str,
    extra: &[(&str, &str)],
    home: &str,
    php: &str,
) -> (support::Answer, bool) {
    let dir = tempfile::tempdir().unwrap();
    let marker = dir.path().join("marker");
    let app = support::release(dir.path(), "app", &wordpress_script(&marker, home, php));
    let mut worker = support::spawn(dir.path(), &app, None, env);
    worker.ready().await;
    let query = uri.split_once('?').map_or("", |(_, q)| q);
    let mut params = vec![("QUERY_STRING", query)];
    params.extend_from_slice(extra);
    let answer = worker
        .request(method, &app.join("index.php"), uri, &params)
        .await;
    (answer, marker.exists())
}

async fn root_get(uri: &str) -> (support::Answer, bool) {
    root_request(
        &[admin_role().remove(0), allow_list()],
        "GET",
        uri,
        &[],
        "https://site.test",
        "",
    )
    .await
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
async fn gate_site_at_root_200() {
    for uri in ["/ss-admin-api/v1/gate/site", "/ss-admin-api/v1/gate/site/"] {
        let (answer, _) = root_get(uri).await;
        assert_eq!(answer.status(), 200, "{uri}: {}", answer.stdout);
        assert_eq!(
            body_json(&answer),
            serde_json::json!({"installed": true, "maintenance": false}),
            "{uri}"
        );
        assert_eq!(
            header_value(&answer, "Content-Type"),
            Some("application/json; charset=UTF-8")
        );
        assert_eq!(header_value(&answer, "Cache-Control"), Some("no-store"));
        assert!(!answer.body().contains("wordpress"), "{}", answer.stdout);
    }
    // An allowed origin gets the allow list's CORS headers; any other none.
    let env = [admin_role().remove(0), allow_list()];
    let (answer, _) = root_request(
        &env,
        "GET",
        "/ss-admin-api/v1/gate/site",
        &[("HTTP_ORIGIN", ADMIN_ORIGIN)],
        "https://site.test",
        "",
    )
    .await;
    assert_eq!(
        header_value(&answer, "Access-Control-Allow-Origin"),
        Some(ADMIN_ORIGIN)
    );
    let (answer, _) = root_request(
        &env,
        "GET",
        "/ss-admin-api/v1/gate/site",
        &[("HTTP_ORIGIN", "https://evil.example")],
        "https://site.test",
        "",
    )
    .await;
    assert_eq!(answer.status(), 200);
    assert_eq!(cors_headers(&answer), ["Vary: Origin"], "{}", answer.stdout);
    // Nothing binds Authentication yet: the session check fails closed.
    let (answer, _) = root_request(
        &env,
        "GET",
        "/ss-admin-api/v1/gate/session",
        &[("HTTP_COOKIE", "ss_admin_session_x=a.b.c")],
        "https://site.test",
        "",
    )
    .await;
    assert_eq!(answer.status(), 401, "{}", answer.stdout);
    assert_eq!(body_json(&answer)["code"], "rest_not_logged_in");
    // `changes`: only the server's own calls (a client address sent, and empty); unbound, a reset.
    let (answer, _) = root_request(
        &env,
        "GET",
        "/ss-admin-api/v1/gate/changes?since=3",
        &[("REMOTE_ADDR", "")],
        "https://site.test",
        "",
    )
    .await;
    assert_eq!(answer.status(), 200, "{}", answer.stdout);
    assert_eq!(
        body_json(&answer),
        serde_json::json!({"cursor": "0", "reset": true})
    );
    let (answer, _) = root_request(
        &env,
        "GET",
        "/ss-admin-api/v1/gate/changes",
        &[("REMOTE_ADDR", "203.0.113.9")],
        "https://site.test",
        "",
    )
    .await;
    assert_eq!(answer.status(), 404, "{}", answer.stdout);
    // A front that sends no client address at all is not the server either.
    let (answer, _) = root_get("/ss-admin-api/v1/gate/changes").await;
    assert_eq!(answer.status(), 404, "{}", answer.stdout);
    // Any other method: 405.
    let (answer, _) = root_request(
        &env,
        "POST",
        "/ss-admin-api/v1/gate/site",
        &[],
        "https://site.test",
        "",
    )
    .await;
    assert_eq!(answer.status(), 405, "{}", answer.stdout);
    assert_eq!(header_value(&answer, "Allow"), Some("GET"));
}

#[tokio::test(flavor = "current_thread")]
async fn wp_json_gate_path_is_rest_no_route() {
    for route in [
        "/ss-admin-api/v1/gate/site",
        "/ss-admin-api/v1/gate/session",
        "/ss-admin-api/v1/gate/changes",
    ] {
        let got = dispatch(&admin_role(), route).await;
        assert_eq!(got["status"], 404, "{route}: {got}");
        assert_eq!(got["data"]["code"], "rest_no_route", "{route}: {got}");
    }
    // Under the REST prefix, the dispatch leaves the request to WordPress.
    let (answer, _) = root_get("/wp-json/ss-admin-api/v1/gate/site").await;
    assert_eq!(answer.body(), "wordpress", "{}", answer.stdout);
}

#[tokio::test(flavor = "current_thread")]
async fn rest_route_query_is_not_the_gate() {
    for uri in [
        "/?rest_route=/ss-admin-api/v1/gate/site",
        "/index.php?rest_route=%2Fss-admin-api%2Fv1%2Fgate%2Fsession",
    ] {
        let (answer, _) = root_get(uri).await;
        assert_eq!(answer.body(), "wordpress", "{uri}: {}", answer.stdout);
    }
}

#[tokio::test(flavor = "current_thread")]
async fn gate_under_home_path_prefix() {
    let env = [admin_role().remove(0), allow_list()];
    for uri in ["/blog/ss-admin-api/v1/gate/site", "/Blog/readyz"] {
        let (answer, _) = root_request(&env, "GET", uri, &[], "https://site.test/blog", "").await;
        assert_eq!(answer.status(), 200, "{uri}: {}", answer.stdout);
        assert!(
            !answer.body().contains("wordpress"),
            "{uri}: {}",
            answer.stdout
        );
    }
    for uri in [
        "/blog/wp-json/ss-admin-api/v1/gate/site",
        "/blogs/ss-admin-api/v1/gate/site",
        "/other/ss-admin-api/v1/gate/site",
    ] {
        let (answer, _) = root_request(&env, "GET", uri, &[], "https://site.test/blog", "").await;
        assert_eq!(answer.body(), "wordpress", "{uri}: {}", answer.stdout);
    }
}

#[tokio::test(flavor = "current_thread")]
async fn non_gate_root_path_passes_to_wordpress() {
    for uri in [
        "/",
        "/ss-admin-api/v1/gate/other",
        "/SS-ADMIN-API/v1/gate/site",
        "/ss-admin-api/v1/gate/%73ite",
        "//ss-admin-api/v1/gate/site",
        "/ss-admin-api/v1/gate/site//",
        "/index.php/ss-admin-api/v1/gate/site",
        "/Healthz",
    ] {
        let (answer, ran) = root_get(uri).await;
        assert!(ran, "{uri}: PHP did not run");
        assert_eq!(answer.body(), "wordpress", "{uri}: {}", answer.stdout);
    }
}

#[tokio::test(flavor = "current_thread")]
async fn healthz_before_php() {
    for (method, body) in [("GET", r#"{"status":"ok"}"#), ("HEAD", "")] {
        for uri in ["/healthz", "/healthz/", "/healthz?probe=1"] {
            let (answer, ran) = root_request(
                &[admin_role().remove(0), allow_list()],
                method,
                uri,
                &[],
                "https://site.test",
                // Even a filter that would hide everything: /healthz is not filterable.
                "add_filter( 'speedyspec_versionz', '__return_false' );",
            )
            .await;
            assert!(!ran, "{method} {uri}: PHP served the probe");
            assert_eq!(answer.status(), 200, "{method} {uri}: {}", answer.stdout);
            assert_eq!(answer.body(), body, "{method} {uri}");
            assert_eq!(header_value(&answer, "Cache-Control"), Some("no-store"));
        }
    }
}

#[tokio::test(flavor = "current_thread")]
async fn healthz_post_405() {
    let (answer, ran) = root_request(
        &[admin_role().remove(0), allow_list()],
        "POST",
        "/healthz",
        &[],
        "https://site.test",
        "",
    )
    .await;
    assert!(!ran, "PHP served the probe");
    assert_eq!(answer.status(), 405, "{}", answer.stdout);
    assert_eq!(header_value(&answer, "Allow"), Some("GET, HEAD"));
    // The other probes, in PHP, answer the same.
    for uri in ["/readyz", "/versionz"] {
        let (answer, _) = root_request(
            &[admin_role().remove(0), allow_list()],
            "PUT",
            uri,
            &[],
            "https://site.test",
            "",
        )
        .await;
        assert_eq!(answer.status(), 405, "{uri}: {}", answer.stdout);
        assert_eq!(header_value(&answer, "Allow"), Some("GET, HEAD"), "{uri}");
    }
}

/// `GET /versionz` with `filter` (PHP adding `speedyspec_versionz` callbacks).
async fn versionz(filter: &str) -> support::Answer {
    root_request(
        &[admin_role().remove(0), allow_list()],
        "GET",
        "/versionz",
        &[],
        "https://site.test",
        filter,
    )
    .await
    .0
}

#[tokio::test(flavor = "current_thread")]
async fn versionz_reports_runtime_version() {
    let answer = versionz("").await;
    assert_eq!(answer.status(), 200, "{}", answer.stdout);
    assert_eq!(
        body_json(&answer),
        serde_json::json!({"speedyspec": env!("CARGO_PKG_VERSION")})
    );
    assert_eq!(header_value(&answer, "Cache-Control"), Some("no-store"));
}

#[tokio::test(flavor = "current_thread")]
async fn versionz_filter_empty_array_204() {
    let answer =
        versionz("add_filter( 'speedyspec_versionz', function () { return array(); } );").await;
    assert_eq!(answer.status(), 204, "{}", answer.stdout);
    assert_eq!(answer.body(), "");
    assert_eq!(header_value(&answer, "Cache-Control"), Some("no-store"));
}

#[tokio::test(flavor = "current_thread")]
async fn versionz_filter_false_204() {
    let answer = versionz("add_filter( 'speedyspec_versionz', '__return_false' ); function __return_false() { return false; }").await;
    assert_eq!(answer.status(), 204, "{}", answer.stdout);
    assert_eq!(answer.body(), "");
}

#[tokio::test(flavor = "current_thread")]
async fn versionz_filter_replaces_value() {
    let answer = versionz(
        "add_filter( 'speedyspec_versionz', function ( $versions ) { return array( 'build' => 'abc', 'seen' => $versions['speedyspec'] ); } );",
    )
    .await;
    assert_eq!(answer.status(), 200, "{}", answer.stdout);
    assert_eq!(
        body_json(&answer),
        serde_json::json!({"build": "abc", "seen": env!("CARGO_PKG_VERSION")})
    );
}

#[tokio::test(flavor = "current_thread")]
async fn versionz_filter_non_map_204() {
    for filter in [
        "return 'hidden';",
        "return array( 'a', 'b' );",
        "return array( 'nested' => array( 'x' => 1 ) );",
        "return new stdClass();",
        "return null;",
    ] {
        let answer = versionz(&format!(
            "add_filter( 'speedyspec_versionz', function () {{ {filter} }} );"
        ))
        .await;
        assert_eq!(answer.status(), 204, "{filter}: {}", answer.stdout);
        assert_eq!(answer.body(), "", "{filter}");
    }
}

#[tokio::test(flavor = "current_thread")]
async fn probes_need_no_sign_in() {
    for uri in ["/readyz", "/versionz", "/healthz"] {
        let (answer, _) = root_get(uri).await;
        assert_eq!(answer.status(), 200, "{uri}: {}", answer.stdout);
        assert_eq!(
            header_value(&answer, "Cache-Control"),
            Some("no-store"),
            "{uri}"
        );
    }
    let (answer, _) = root_get("/readyz").await;
    assert_eq!(body_json(&answer), serde_json::json!({"status": "ok"}));
    // The database not answering: 503, no reason.
    let (answer, _) = root_request(
        &[admin_role().remove(0), allow_list()],
        "GET",
        "/readyz",
        &[],
        "https://site.test",
        "function get_option( $name, $default = false ) { throw new RuntimeException( 'the database is down' ); }",
    )
    .await;
    assert_eq!(answer.status(), 503, "{}", answer.stdout);
    assert_eq!(
        body_json(&answer),
        serde_json::json!({"status": "unavailable"})
    );
    assert_eq!(header_value(&answer, "Retry-After"), Some("5"));
}

#[tokio::test(flavor = "current_thread")]
async fn public_worker_healthz_reaches_wordpress() {
    for env in [
        vec![allow_list()],
        vec![
            ("SPEEDYSPEC_APP_ROLE".into(), "front-end".into()),
            allow_list(),
        ],
    ] {
        for uri in [
            "/healthz",
            "/readyz",
            "/versionz",
            "/ss-admin-api/v1/gate/site",
        ] {
            let (answer, ran) = root_request(&env, "GET", uri, &[], "https://site.test", "").await;
            assert!(ran, "{env:?} {uri}: PHP did not run");
            assert_eq!(
                answer.body(),
                "wordpress",
                "{env:?} {uri}: {}",
                answer.stdout
            );
        }
    }
}

#[tokio::test(flavor = "current_thread")]
async fn plugin_rewriting_remote_addr_cannot_open_changes() {
    // A plugin (a proxy-IP fixer) that empties REMOTE_ADDR after the request started: the gate still sees the client.
    let (answer, _) = root_request(
        &[admin_role().remove(0), allow_list()],
        "GET",
        "/ss-admin-api/v1/gate/changes?since=3",
        &[("REMOTE_ADDR", "203.0.113.9")],
        "https://site.test",
        "$_SERVER['REMOTE_ADDR'] = ''; unset( $_SERVER['REMOTE_ADDR'] );",
    )
    .await;
    assert_eq!(answer.status(), 404, "{}", answer.stdout);
    assert_eq!(body_json(&answer)["code"], "rest_no_route");
}

/// The admin API app mounted at `/admin-api/`: speedyspec-server sends `SPEEDYSPEC_MOUNT` and builds its calls as
/// mount + path.
fn mounted() -> Vec<(String, String)> {
    vec![admin_role().remove(0), allow_list()]
}

#[tokio::test(flavor = "current_thread")]
async fn probes_and_gate_under_a_mount() {
    let mount = [("SPEEDYSPEC_MOUNT", "/admin-api/")];
    // /healthz under the mount: before PHP.
    let (answer, ran) = root_request(
        &mounted(),
        "GET",
        "/admin-api/healthz",
        &mount,
        "https://site.test",
        "",
    )
    .await;
    assert!(!ran, "PHP served the probe");
    assert_eq!(answer.status(), 200, "{}", answer.stdout);
    assert_eq!(answer.body(), r#"{"status":"ok"}"#);
    // The gate and the other probes, in PHP: the mount is the app's root, whatever WordPress's home path is.
    for (uri, status) in [
        ("/admin-api/ss-admin-api/v1/gate/site", 200),
        ("/admin-api/readyz", 200),
        ("/admin-api/versionz", 200),
        ("/admin-api/ss-admin-api/v1/gate/session", 401),
    ] {
        let (answer, _) =
            root_request(&mounted(), "GET", uri, &mount, "https://site.test/blog", "").await;
        assert_eq!(answer.status(), status, "{uri}: {}", answer.stdout);
        assert!(
            !answer.body().contains("wordpress"),
            "{uri}: {}",
            answer.stdout
        );
    }
    // Outside the mount, or the root path of a mounted app: WordPress's.
    for uri in [
        "/ss-admin-api/v1/gate/site",
        "/healthz",
        "/blog/ss-admin-api/v1/gate/site",
        "/Admin-api/ss-admin-api/v1/gate/site",
    ] {
        let (answer, ran) =
            root_request(&mounted(), "GET", uri, &mount, "https://site.test/blog", "").await;
        assert!(ran, "{uri}: PHP did not run");
        assert_eq!(answer.body(), "wordpress", "{uri}: {}", answer.stdout);
    }
}

#[tokio::test(flavor = "current_thread")]
async fn preflight_under_a_mount() {
    let dir = tempfile::tempdir().unwrap();
    let marker = dir.path().join("marker");
    let app = support::release(dir.path(), "app", &marker_script(&marker));
    let mut worker = support::spawn(dir.path(), &app, None, &mounted());
    worker.ready().await;
    for uri in [
        "/admin-api/ss-admin-api/v1/gate/site",
        "/admin-api/wp-json/ss-admin-api/v1/menu",
    ] {
        let answer = worker
            .request(
                "OPTIONS",
                &app.join("index.php"),
                uri,
                &[
                    ("SPEEDYSPEC_MOUNT", "/admin-api/"),
                    ("HTTP_ORIGIN", ADMIN_ORIGIN),
                    ("HTTP_ACCESS_CONTROL_REQUEST_METHOD", "GET"),
                ],
            )
            .await;
        assert_eq!(answer.status(), 204, "{uri}: {}", answer.stdout);
        assert_eq!(
            header_value(&answer, "Access-Control-Allow-Origin"),
            Some(ADMIN_ORIGIN),
            "{uri}"
        );
    }
    assert!(!marker.exists(), "PHP served a preflight");
}

#[tokio::test(flavor = "current_thread")]
async fn readyz_503_when_wordpress_database_is_down() {
    // Without a native database, WordPress's get_option() swallows the error; the connection check does not.
    let (answer, _) = root_request(
        &[admin_role().remove(0), allow_list()],
        "GET",
        "/readyz",
        &[],
        "https://site.test",
        "$ss_db_up = false;",
    )
    .await;
    assert_eq!(answer.status(), 503, "{}", answer.stdout);
    assert_eq!(
        body_json(&answer),
        serde_json::json!({"status": "unavailable"})
    );
    assert_eq!(header_value(&answer, "Retry-After"), Some("5"));
}

/// A TCP proxy to `target` on a free local port; `cut()` closes it and every connection through it.
struct Proxy {
    port: u16,
    accept: tokio::task::JoinHandle<()>,
    connections: std::sync::Arc<std::sync::Mutex<Vec<tokio::task::AbortHandle>>>,
}

impl Proxy {
    async fn start(target: String) -> Proxy {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let connections = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
        let kept = connections.clone();
        let accept = tokio::spawn(async move {
            while let Ok((mut inbound, _)) = listener.accept().await {
                let target = target.clone();
                let handle = tokio::spawn(async move {
                    if let Ok(mut outbound) = tokio::net::TcpStream::connect(&target).await {
                        let _ = tokio::io::copy_bidirectional(&mut inbound, &mut outbound).await;
                    }
                });
                kept.lock().unwrap().push(handle.abort_handle());
            }
        });
        Proxy {
            port,
            accept,
            connections,
        }
    }

    fn cut(&self) {
        self.accept.abort();
        for connection in self.connections.lock().unwrap().drain(..) {
            connection.abort();
        }
    }
}

#[tokio::test(flavor = "current_thread")]
async fn readyz_503_before_php_when_native_database_is_down() {
    let Some(mut env) = support::mysql_env("gateready_") else {
        println!("skip: SPEEDYSPEC_TEST_MYSQL_URL is not set");
        return;
    };
    let host = env.iter().find(|(k, _)| k == "DB_HOST").unwrap().1.clone();
    let proxy = Proxy::start(host).await;
    for (key, value) in &mut env {
        if key == "DB_HOST" {
            *value = format!("127.0.0.1:{}", proxy.port);
        }
    }
    env.extend(mounted());
    let stubs =
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/wordpress-stubs.php");
    let dir = tempfile::tempdir().unwrap();
    let marker = dir.path().join("marker");
    let app = support::release(
        dir.path(),
        "app",
        &format!(
            r#"<?php
require {stubs:?};
file_put_contents( {marker:?}, 'ran' );
global $wpdb;
$wpdb->set_prefix( getenv( 'TABLE_PREFIX' ) );
wp_cache_init();
$wpdb->query( "CREATE TABLE IF NOT EXISTS {{$wpdb->options}} (option_id bigint(20) unsigned NOT NULL auto_increment, option_name varchar(191) NOT NULL default '', option_value longtext NOT NULL, autoload varchar(20) NOT NULL default 'yes', PRIMARY KEY (option_id), UNIQUE KEY option_name (option_name), KEY autoload (autoload)) DEFAULT CHARSET=utf8mb4 COLLATE=utf8mb4_unicode_520_ci" );
if ( ! function_exists( 'home_url' ) ) {{ function home_url( $path = '' ) {{ return 'https://site.test' . $path; }} }}
do_action( 'parse_request', new stdClass() );
echo 'wordpress';
"#,
            stubs = stubs.display().to_string(),
            marker = marker.display().to_string(),
        ),
    );
    let mut worker = support::spawn(dir.path(), &app, None, &env);
    worker.ready().await;
    let script = app.join("index.php");
    let answer = worker.get(&script, "/readyz").await;
    assert_eq!(answer.status(), 200, "{}", answer.stdout);
    assert_eq!(answer.body(), r#"{"status":"ok"}"#, "{}", answer.stdout);
    assert!(marker.exists(), "PHP checked that WordPress loaded");
    std::fs::remove_file(&marker).unwrap();
    // The database goes away: answered before PHP, which would only reach WordPress's database error page.
    proxy.cut();
    let answer = worker.get(&script, "/readyz").await;
    assert_eq!(answer.status(), 503, "{}", answer.stdout);
    assert_eq!(answer.body(), r#"{"status":"unavailable"}"#);
    assert_eq!(header_value(&answer, "Retry-After"), Some("5"));
    assert!(!marker.exists(), "PHP ran with the database down");
}

// ---- The router (Task 12) ----------------------------------------------------------------------------------------

/// The router served by a real worker: the operation route `ss-admin-api/router`, registered from Rust. Signed out it
/// answers the reference's 401; a public worker does not have it.
#[tokio::test(flavor = "current_thread")]
async fn router_through_worker() {
    let got = dispatch(&admin_role(), "/ss-admin-api/v1/router").await;
    assert_eq!(got["status"], 401, "{got}");
    assert_eq!(got["data"]["code"], "rest_not_logged_in", "{got}");
    let got = dispatch(&[], "/ss-admin-api/v1/router").await;
    assert_eq!(got["status"], 404, "{got}");
    assert_eq!(got["data"]["code"], "rest_no_route", "{got}");
}

#[tokio::test(flavor = "current_thread")]
async fn notices_and_screen_assets_through_worker() {
    for route in ["/ss-admin-api/v1/notices", "/ss-admin-api/v1/screen-assets"] {
        let got = dispatch(&admin_role(), route).await;
        assert_eq!(got["status"], 401, "{route}: {got}");
        assert_eq!(got["data"]["code"], "rest_not_logged_in", "{route}: {got}");
        let got = dispatch(&[], route).await;
        assert_eq!(got["status"], 404, "{route}: {got}");
        assert_eq!(got["data"]["code"], "rest_no_route", "{route}: {got}");
    }
}

/// A registered page's notices and screen assets on the admin-api worker, signed in: no screen or script registry is
/// bound in this worker, so both answer their empty shape and name what was unavailable.
#[tokio::test(flavor = "current_thread")]
async fn notices_and_screen_assets_signed_in_without_a_screen() {
    let prelude = format!(
        "{SIGNED_IN_ROUTER}\nif ( ! function_exists( 'admin_url' ) ) {{ function admin_url( $path = '' ) {{ return 'https://site.test/wp-admin/' . $path; }} }}\nadd_action( 'admin_notices', function () {{ echo '<div>never run</div>'; }} );\n"
    );
    for (route, assets) in [
        ("/ss-admin-api/v1/notices", "/assets"),
        ("/ss-admin-api/v1/screen-assets", ""),
    ] {
        let dir = tempfile::tempdir().unwrap();
        let script = probe_query(route, r#"{"path":"admin.php?page=acme"}"#, &prelude);
        let app = support::release(dir.path(), "app", &script);
        let mut worker = support::spawn(dir.path(), &app, None, &admin_role());
        worker.ready().await;
        let answer = worker.get(&app.join("index.php"), "/").await;
        let got: serde_json::Value = serde_json::from_str(answer.body())
            .unwrap_or_else(|_| panic!("{}\n{}", answer.stdout, worker.stderr_text()));
        assert_eq!(
            got["status"],
            200,
            "{route}: {got}\n{}",
            worker.stderr_text()
        );
        let data = &got["data"];
        assert_eq!(
            data["unavailable"],
            serde_json::json!(["screen", "scripts"]),
            "{route}: {got}"
        );
        let assets = data.pointer(assets).unwrap();
        assert_eq!(assets["scripts"], serde_json::json!([]), "{route}: {got}");
        assert_eq!(assets["baseline"], serde_json::json!([]), "{route}: {got}");
        // No admin base: the admin is the site's own `/wp-admin/`, so root-relative (Ruling R5, Jacob 2026-12-10).
        assert_eq!(
            assets["ajaxurl"], "/wp-admin/admin-ajax.php",
            "{route}: {got}"
        );
        if route.ends_with("notices") {
            assert_eq!(data["notices"], serde_json::json!([]), "{route}: {got}");
        } else {
            assert_eq!(data["globals"], serde_json::Value::Null, "{route}: {got}");
        }
    }
}

/// A signed-in user 7 who may `read`, the WordPress helpers the router calls as small stand-ins, the options in
/// memory, the classic menu already built (`admin_menu` fired, so the empty menu globals are WordPress's), and a page
/// whose `data_callback` answers what the `WP_REST_Request` it is given holds.
const SIGNED_IN_ROUTER: &str = r#"
function get_current_user_id() { return 7; }
function is_user_logged_in() { return true; }
if ( ! function_exists( '__' ) ) { function __( $text, $domain = 'default' ) { return $text; } }
if ( ! function_exists( 'wp_strip_all_tags' ) ) { function wp_strip_all_tags( $text ) { return trim( strip_tags( $text ) ); } }
if ( ! function_exists( 'wp_kses_post' ) ) { function wp_kses_post( $html ) { return $html; } }
if ( ! function_exists( 'home_url' ) ) { function home_url( $path = '' ) { return 'https://site.test' . $path; } }
if ( ! function_exists( 'site_url' ) ) { function site_url( $path = '' ) { return 'https://site.test' . $path; } }
if ( ! function_exists( 'is_rtl' ) ) { function is_rtl() { return false; } }
if ( ! function_exists( 'is_multisite' ) ) { function is_multisite() { return false; } }
if ( ! function_exists( 'wp_timezone_string' ) ) { function wp_timezone_string() { return 'UTC'; } }
if ( ! function_exists( 'wp_generate_uuid4' ) ) { function wp_generate_uuid4() { return uniqid( '', true ); } }
if ( ! function_exists( 'user_can' ) ) { function user_can( $user, $cap ) { return 7 === (int) $user && 'read' === $cap; } }
if ( ! function_exists( 'current_user_can' ) ) { function current_user_can( $cap ) { return 'read' === $cap; } }
$GLOBALS['probe_options'] = [ 'date_format' => 'Y-m-d', 'time_format' => 'H:i', 'start_of_week' => '1' ];
if ( ! function_exists( 'get_option' ) ) { function get_option( $name, $default = false ) { return $GLOBALS['probe_options'][ $name ] ?? $default; } }
if ( ! function_exists( 'update_option' ) ) { function update_option( $name, $value, $autoload = null ) { $GLOBALS['probe_options'][ $name ] = $value; return true; } }
function probe_page_data( $request ) {
    if ( ! $request instanceof WP_REST_Request ) { return [ 'class' => 'not a WP_REST_Request' ]; }
    return [ 'class' => get_class( $request ), 'path' => $request->get_param( 'path' ), 'route' => $request->get_route() ];
}
register_admin_page( 'admin.php?page=acme', [ 'title' => 'Acme', 'capability' => 'read', 'component' => 'acme/dashboard', 'module' => 'acme/dashboard', 'data_callback' => 'probe_page_data' ] );
do_action( 'admin_menu', '' );
"#;

/// [`probe`] with query parameters, after a prelude that may define WordPress's functions first.
fn probe_query(route: &str, query: &str, prelude: &str) -> String {
    probe(route, prelude).replace(
        "$request->set_body_params(",
        &format!("$request->set_query_params( json_decode( '{query}', true ) );\n$request->set_body_params("),
    )
}

/// The router's page through a real worker: the page's `data_callback` is given the REST adapter's own
/// `WP_REST_Request` for the router call (not a stand-in), and its answer is the page's data.
#[tokio::test(flavor = "current_thread")]
async fn router_page_data_through_the_rest_request() {
    let dir = tempfile::tempdir().unwrap();
    let script = probe_query(
        "/ss-admin-api/v1/router",
        r#"{"path":"admin.php?page=acme"}"#,
        SIGNED_IN_ROUTER,
    );
    let app = support::release(dir.path(), "app", &script);
    let mut worker = support::spawn(dir.path(), &app, None, &admin_role());
    worker.ready().await;
    let answer = worker.get(&app.join("index.php"), "/").await;
    let got: serde_json::Value = serde_json::from_str(answer.body())
        .unwrap_or_else(|_| panic!("{}\n{}", answer.stdout, worker.stderr_text()));
    assert_eq!(got["status"], 200, "{got}\n{}", worker.stderr_text());
    let data = &got["data"];
    assert_eq!(data["apiVersion"], 1, "{got}");
    // Without a database the admin API's worker has no journal (phase 5): no store, so only the live transports.
    assert_eq!(data["features"], serde_json::json!(["live"]), "{got}");
    assert_eq!(data["user"]["id"], 7, "{got}");
    let page = &data["page"];
    assert_eq!(page["component"], "acme/dashboard", "{got}");
    assert_eq!(page["module"], "acme/dashboard", "{got}");
    assert_eq!(page["data"]["path"], "admin.php?page=acme", "{got}");
    assert_eq!(page["data"]["route"], "/ss-admin-api/v1/router", "{got}");
    // The REST adapter's proxy, a WP_REST_Request.
    assert_eq!(
        page["data"]["class"], "SpeedySpec\\Rest\\RequestProxy",
        "{got}"
    );
}

/// A `data_callback` that exits ends the request (as in the reference); the client still gets the router's answer,
/// with no data, and nothing the callback printed.
#[tokio::test(flavor = "current_thread")]
async fn router_data_callback_exit_answers_the_router_shape() {
    let dir = tempfile::tempdir().unwrap();
    let prelude = SIGNED_IN_ROUTER.replace(
        "function probe_page_data( $request ) {",
        "function probe_page_data( $request ) {\n    echo 'plugin output';\n    exit;",
    );
    let script = probe_query(
        "/ss-admin-api/v1/router",
        r#"{"path":"admin.php?page=acme"}"#,
        &prelude,
    );
    let app = support::release(dir.path(), "app", &script);
    let mut worker = support::spawn(dir.path(), &app, None, &admin_role());
    worker.ready().await;
    let answer = worker.get(&app.join("index.php"), "/").await;
    assert_eq!(
        answer.status(),
        200,
        "{}\n{}",
        answer.stdout,
        worker.stderr_text()
    );
    assert!(
        !answer.body().contains("plugin output"),
        "{}",
        answer.body()
    );
    let got: serde_json::Value = serde_json::from_str(answer.body())
        .unwrap_or_else(|_| panic!("{}\n{}", answer.stdout, worker.stderr_text()));
    assert_eq!(got["apiVersion"], 1, "{got}");
    assert_eq!(got["page"]["component"], "acme/dashboard", "{got}");
    assert_eq!(got["page"]["data"], serde_json::json!({}), "{got}");
}

/// What `WP_REST_Server::serve_request()` sends to every origin before it dispatches.
const SERVED_ANYWAY: &str = "header( 'Access-Control-Allow-Headers: Authorization, X-WP-Nonce' );\nheader( 'Access-Control-Expose-Headers: X-WP-Total' );\n";

/// Serves `script` on an admin-api worker with the allow list, as a REST request for `route` (`?rest_route=`) from
/// `origin` (none for `None`), and gives the answer.
async fn served_exit(script: &str, route: &str, origin: Option<&str>) -> support::Answer {
    let dir = tempfile::tempdir().unwrap();
    let app = support::release(dir.path(), "app", script);
    let env = [admin_role().remove(0), allow_list()];
    let mut worker = support::spawn(dir.path(), &app, None, &env);
    worker.ready().await;
    let query = format!("rest_route={route}");
    let mut extra = vec![("QUERY_STRING", query.as_str())];
    if let Some(origin) = origin {
        extra.push(("HTTP_ORIGIN", origin));
    }
    let uri = format!("/?{query}");
    worker.get_with(&app.join("index.php"), &uri, &extra).await
}

/// An exit answer's CORS: an allowed origin gets the allow list's headers; another, or none, gets no
/// `Access-Control-*` at all (not even what `serve_request()` sent to every origin); every answer varies by `Origin`.
fn check_exit_cors(answer: &support::Answer, origin: Option<&str>) {
    let cors = cors_headers(answer);
    let vary = answer
        .headers()
        .into_iter()
        .any(|h| h.eq_ignore_ascii_case("Vary: Origin"));
    assert!(vary, "{origin:?}: {}", answer.stdout);
    if origin == Some(ADMIN_ORIGIN) {
        assert_eq!(
            header_value(answer, "Access-Control-Allow-Origin"),
            Some(ADMIN_ORIGIN),
            "{}",
            answer.stdout
        );
        assert_eq!(
            header_value(answer, "Access-Control-Allow-Credentials"),
            Some("true")
        );
        assert_eq!(
            header_value(answer, "Access-Control-Expose-Headers"),
            Some("X-WP-Total, X-WP-TotalPages, Link, ETag, X-SS-Admin-Unavailable")
        );
        assert!(
            header_value(answer, "Access-Control-Allow-Headers").is_none(),
            "{cors:?}"
        );
    } else {
        assert!(
            cors.iter().all(|h| h.starts_with("Vary")),
            "{origin:?}: {cors:?}\n{}",
            answer.stdout
        );
    }
}

/// A `data_callback` that exits answers through the shared exit path, which a cross-origin admin must be able to read:
/// it carries the admin API's CORS answer, as `rest_pre_serve_request` would have sent it.
#[tokio::test(flavor = "current_thread")]
async fn data_callback_exit_answers_with_the_admin_cors() {
    let prelude = format!(
        "{SERVED_ANYWAY}{}",
        SIGNED_IN_ROUTER.replace(
            "function probe_page_data( $request ) {",
            "function probe_page_data( $request ) {\n    echo 'plugin output';\n    exit;",
        )
    );
    let script = probe_query(
        "/ss-admin-api/v1/router",
        r#"{"path":"admin.php?page=acme"}"#,
        &prelude,
    );
    for origin in [Some(ADMIN_ORIGIN), Some("https://evil.example"), None] {
        let answer = served_exit(&script, "/ss-admin-api/v1/router", origin).await;
        assert_eq!(answer.status(), 200, "{}", answer.stdout);
        let got: serde_json::Value =
            serde_json::from_str(answer.body()).unwrap_or_else(|_| panic!("{}", answer.stdout));
        assert_eq!(got["page"]["component"], "acme/dashboard", "{got}");
        check_exit_cors(&answer, origin);
    }
}

/// A plugin that redirects and exits on `admin_init` while the admin builds its menu: the 409 `admin_init_redirect`
/// answer carries the admin API's CORS answer too. The stand-in release has no WordPress files for the classic menu,
/// so the guard's state is set as `_wp_admin_guard_admin_init( true )` leaves it (the guard global, the exit handler
/// registered, the `wp_redirect` filter remembering the location; its message given, as the stand-in has no
/// translations), then the plugin redirects and exits.
#[tokio::test(flavor = "current_thread")]
async fn admin_init_exit_answers_with_the_admin_cors() {
    let prelude = format!(
        "{SERVED_ANYWAY}{SIGNED_IN_ROUTER}
$GLOBALS['_wp_admin_init_guard'] = [ 'location' => null, 'message' => 'A plugin redirected the admin while it started.' ];
register_shutdown_function( '_wp_admin_exit_handler' );
_wp_admin_remember_admin_init_redirect( 'https://site.test/wp-admin/welcome.php' );
header( 'Location: https://site.test/wp-admin/welcome.php', true, 302 );
exit;
"
    );
    let script = probe_query(
        "/ss-admin-api/v1/router",
        r#"{"path":"admin.php?page=acme"}"#,
        &prelude,
    );
    for origin in [Some(ADMIN_ORIGIN), Some("https://evil.example"), None] {
        let answer = served_exit(&script, "/ss-admin-api/v1/router", origin).await;
        assert_eq!(answer.status(), 409, "{}", answer.stdout);
        let got: serde_json::Value =
            serde_json::from_str(answer.body()).unwrap_or_else(|_| panic!("{}", answer.stdout));
        assert_eq!(got["code"], "admin_init_redirect", "{got}");
        assert!(
            header_value(&answer, "Location").is_none(),
            "{}",
            answer.stdout
        );
        check_exit_cors(&answer, origin);
    }
}

/// A theme that redirects to its welcome page and exits on `after_switch_theme` (which runs on `init`, before the
/// request is parsed), for an admin API request in path form: the pretty `/wp-json/…` and the PATHINFO
/// `/index.php/wp-json/…`, with no `rest_route` query. The theme-switch guard catches it, and the 409
/// `admin_init_redirect` answer carries the admin API's CORS answer, as the route is read from the path.
/// The stand-in release has no translations: the guard's text is translated through an empty domain.
#[tokio::test(flavor = "current_thread")]
async fn after_switch_theme_exit_on_a_path_answers_with_the_admin_cors() {
    let script = format!(
        r#"<?php
{SERVED_ANYWAY}
// The runtime's native get_translations_for_domain() answers WordPress's NOOP_Translations for the guard's domain.
class NOOP_Translations {{
    public function translate( $text, $context = null ) {{ return $text; }}
    public function translate_plural( $single, $plural, $number, $context = null ) {{ return 1 === $number ? $single : $plural; }}
}}
function wp_redirect( $location, $status = 302 ) {{
    $location = apply_filters( 'wp_redirect', $location, $status );
    header( "Location: $location", true, $status );
    return true;
}}
function probe_welcome() {{
    echo 'welcome page';
    wp_redirect( 'https://site.test/wp-admin/themes.php?welcome' );
    exit;
}}
add_action( 'after_switch_theme', 'probe_welcome' );
do_action( 'after_switch_theme', 'Old', null );
echo 'not reached';
"#
    );
    for uri in [
        "/wp-json/ss-admin-api/v1/router",
        "/index.php/wp-json/ss-admin-api/v1/router",
    ] {
        let dir = tempfile::tempdir().unwrap();
        let app = support::release(dir.path(), "app", &script);
        let env = [admin_role().remove(0), allow_list()];
        let mut worker = support::spawn(dir.path(), &app, None, &env);
        worker.ready().await;
        for origin in [Some(ADMIN_ORIGIN), Some("https://evil.example"), None] {
            let extra: Vec<(&str, &str)> = origin.map(|o| ("HTTP_ORIGIN", o)).into_iter().collect();
            let answer = worker.get_with(&app.join("index.php"), uri, &extra).await;
            let stderr: Vec<String> = answer
                .stderr
                .iter()
                .map(|bytes| String::from_utf8_lossy(bytes).into_owned())
                .collect();
            assert_eq!(answer.status(), 409, "{uri}: {}\n{stderr:?}", answer.stdout);
            let got: serde_json::Value = serde_json::from_str(answer.body())
                .unwrap_or_else(|_| panic!("{uri}: {}", answer.stdout));
            assert_eq!(got["code"], "admin_init_redirect", "{uri}: {got}");
            assert_eq!(
                got["data"]["location"], "https://site.test/wp-admin/themes.php?welcome",
                "{uri}: {got}"
            );
            assert!(
                header_value(&answer, "Location").is_none(),
                "{uri}: {}",
                answer.stdout
            );
            check_exit_cors(&answer, origin);
        }
    }
}

#[tokio::test(flavor = "current_thread")]
async fn plugin_screens_through_worker() {
    let got = dispatch(&admin_role(), "/ss-admin-api/v1/screens/acme").await;
    assert_eq!(got["status"], 401, "{got}");
    assert_eq!(got["data"]["code"], "rest_not_logged_in", "{got}");
    let got = dispatch(&[], "/ss-admin-api/v1/screens/acme").await;
    assert_eq!(got["status"], 404, "{got}");
    assert_eq!(got["data"]["code"], "rest_no_route", "{got}");
}

/// A signed-in user 7 who may `read`, and a plugin's classic pages: `acme`, and `acme/tools.php` (a `/` in its slug),
/// whose callbacks and `admin_init` would print if they ran.
const CLASSIC_PLUGIN: &str = r#"
function get_current_user_id() { return 7; }
function is_user_logged_in() { return true; }
if ( ! function_exists( '__' ) ) { function __( $text, $domain = 'default' ) { return $text; } }
if ( ! function_exists( 'current_user_can' ) ) { function current_user_can( $cap ) { return 'read' === $cap; } }
if ( ! function_exists( 'plugin_basename' ) ) { function plugin_basename( $file ) { return trim( $file, '/' ); } }
if ( ! function_exists( 'sanitize_title' ) ) { function sanitize_title( $title ) { return strtolower( preg_replace( '/[^A-Za-z0-9]+/', '-', strip_tags( $title ) ) ); } }
add_action( 'admin_menu', function () {
    add_menu_page( 'Acme', 'Acme', 'read', 'acme', function () { echo 'PAGE RAN'; } );
    add_menu_page( 'Tools', 'Tools', 'read', 'acme/tools.php', function () { echo 'PAGE RAN'; } );
} );
add_action( 'admin_init', function () { echo 'ADMIN_INIT RAN'; } );
do_action( 'admin_menu', '' );
"#;

/// A classic plugin page on the admin-api worker, signed in: no screen or script registry is bound in this worker, so
/// nothing of the page runs and the answer names what was unavailable; a page whose slug has a `/` comes as one
/// path segment (`%2F`); a page that is no classic plugin page is 404.
#[tokio::test(flavor = "current_thread")]
async fn plugin_screens_signed_in_without_a_screen() {
    for (segment, status) in [("acme", 200), ("acme%2Ftools.php", 200), ("nope", 404)] {
        let dir = tempfile::tempdir().unwrap();
        let script = probe(
            &format!("/ss-admin-api/v1/screens/{segment}"),
            CLASSIC_PLUGIN,
        );
        let app = support::release(dir.path(), "app", &script);
        let mut worker = support::spawn(dir.path(), &app, None, &admin_role());
        worker.ready().await;
        let answer = worker.get(&app.join("index.php"), "/").await;
        assert!(
            !answer.body().contains("RAN"),
            "{segment}: {}",
            answer.body()
        );
        let got: serde_json::Value = serde_json::from_str(answer.body())
            .unwrap_or_else(|_| panic!("{}\n{}", answer.stdout, worker.stderr_text()));
        assert_eq!(
            got["status"],
            status,
            "{segment}: {got}\n{}",
            worker.stderr_text()
        );
        if status == 404 {
            assert_eq!(got["data"]["code"], "rest_admin_page_not_found", "{got}");
            continue;
        }
        let data = &got["data"];
        assert_eq!(
            data["unavailable"],
            serde_json::json!(["screen", "scripts"]),
            "{segment}: {got}"
        );
        assert_eq!(data["body"], "", "{segment}: {got}");
        assert_eq!(data["notices"], serde_json::json!([]), "{segment}: {got}");
    }
}

// ---- The People routes (phase 8): users and privacy -------------------------------------------------------------

/// Every route `users_registrar` and `privacy_registrar` register: method, then the route with ids filled in.
const PEOPLE_ROUTES: [(&str, &str); 19] = [
    ("POST", "/ss-admin-api/v1/users"),
    ("POST", "/ss-admin-api/v1/users/bulk"),
    ("POST", "/ss-admin-api/v1/users/delete"),
    ("POST", "/ss-admin-api/v1/users/remove"),
    ("POST", "/ss-admin-api/v1/users/existing"),
    ("GET", "/ss-admin-api/v1/users/suggest"),
    ("GET", "/ss-admin-api/v1/users/generate-password"),
    ("POST", "/ss-admin-api/v1/users/7"),
    ("DELETE", "/ss-admin-api/v1/users/7/sessions"),
    ("POST", "/ss-admin-api/v1/users/7/password-reset"),
    ("GET", "/ss-admin-api/v1/users/7/application-passwords"),
    ("DELETE", "/ss-admin-api/v1/users/me/email-change"),
    ("POST", "/ss-admin-api/v1/users/me/color-scheme"),
    ("POST", "/ss-admin-api/v1/application-passwords/authorize"),
    ("POST", "/ss-admin-api/v1/privacy/requests"),
    ("POST", "/ss-admin-api/v1/privacy/requests/bulk"),
    ("POST", "/ss-admin-api/v1/privacy/requests/7/retry"),
    ("POST", "/ss-admin-api/v1/privacy/requests/7/export"),
    ("POST", "/ss-admin-api/v1/privacy/requests/7/erase"),
];

/// A script dispatching each of `requests` (method, route, JSON body) through one `WP_REST_Server`, printed as a JSON
/// list of `{status, data}`.
fn probe_many(requests: &[(&str, &str, &str)], prelude: &str) -> String {
    let first = probe_request("GET", "/", "{}", prelude);
    let head = first
        .split("$server")
        .next()
        .expect("the probe starts with its prelude");
    let mut script = format!("{head}$server = new WP_REST_Server();\n$all = [];\n");
    for (method, route, body) in requests {
        script.push_str(&format!(
            "$request = new WP_REST_Request( '{method}', '{route}' );\n$request->set_body_params( json_decode( '{body}', true ) );\n$response = $server->dispatch( $request );\n$all[] = [ 'status' => $response->get_status(), 'data' => $response->get_data() ];\n"
        ));
    }
    script.push_str("echo json_encode( $all );\n");
    script
}

/// The answers of `requests` on a worker with `env`.
async fn dispatch_many(
    env: &[(String, String)],
    requests: &[(&str, &str, &str)],
    prelude: &str,
) -> Vec<serde_json::Value> {
    let dir = tempfile::tempdir().unwrap();
    let app = support::release(dir.path(), "app", &probe_many(requests, prelude));
    let mut worker = support::spawn(dir.path(), &app, None, env);
    worker.ready().await;
    let answer = worker.get(&app.join("index.php"), "/").await;
    serde_json::from_str(answer.body())
        .unwrap_or_else(|_| panic!("{}\n{}", answer.stdout, worker.stderr_text()))
}

/// A signed-in administrator 7 who may do anything, with the WordPress functions the People routes' PHP adapters call
/// as small stand-ins, and the user meta in memory.
const SIGNED_IN_ADMIN: &str = r#"
function get_current_user_id() { return 7; }
function is_user_logged_in() { return true; }
function user_can( $user, $cap ) { return true; }
function current_user_can( $cap ) { return true; }
if ( ! function_exists( '__' ) ) { function __( $text, $domain = 'default' ) { return $text; } }
if ( ! function_exists( 'sanitize_key' ) ) { function sanitize_key( $key ) { return strtolower( preg_replace( '/[^a-zA-Z0-9_\-]/', '', (string) $key ) ); } }
if ( ! function_exists( 'is_multisite' ) ) { function is_multisite() { return false; } }
if ( ! function_exists( 'home_url' ) ) { function home_url( $path = '' ) { return 'https://site.test' . $path; } }
if ( ! function_exists( 'site_url' ) ) { function site_url( $path = '' ) { return 'https://site.test' . $path; } }
$GLOBALS['probe_meta'] = [];
if ( ! function_exists( 'get_user_meta' ) ) { function get_user_meta( $id, $key = '', $single = false ) { return $GLOBALS['probe_meta'][ $id ][ $key ] ?? ''; } }
if ( ! function_exists( 'update_user_meta' ) ) { function update_user_meta( $id, $key, $value, $prev = '' ) { $GLOBALS['probe_meta'][ $id ][ $key ] = $value; return true; } }
if ( ! function_exists( 'get_metadata' ) ) { function get_metadata( $type, $id, $key = '', $single = false ) { return $GLOBALS['probe_meta'][ $id ][ $key ] ?? ( $single ? '' : [] ); } }
if ( ! function_exists( 'update_metadata' ) ) { function update_metadata( $type, $id, $key, $value, $prev = '' ) { $GLOBALS['probe_meta'][ $id ][ $key ] = $value; return true; } }
$GLOBALS['_wp_admin_css_colors'] = [ 'fresh' => (object) [ 'name' => 'Default' ], 'light' => (object) [ 'name' => 'Light' ] ];
"#;

#[tokio::test(flavor = "current_thread")]
async fn people_routes_registered() {
    let requests: Vec<(&str, &str, &str)> = PEOPLE_ROUTES
        .iter()
        .map(|(method, route)| (*method, *route, "{}"))
        .collect();
    let got = dispatch_many(&admin_role(), &requests, "").await;
    assert_eq!(got.len(), 19, "{got:?}");
    let missing: Vec<String> = PEOPLE_ROUTES
        .iter()
        .zip(&got)
        .filter(|(_, answer)| answer["data"]["code"] == "rest_no_route")
        .map(|((method, route), answer)| format!("{method} {route}: {answer}"))
        .collect();
    assert!(missing.is_empty(), "not registered: {missing:#?}");
}

#[tokio::test(flavor = "current_thread")]
async fn people_routes_hidden_on_public_worker() {
    let requests: Vec<(&str, &str, &str)> = PEOPLE_ROUTES
        .iter()
        .map(|(method, route)| (*method, *route, "{}"))
        .collect();
    let got = dispatch_many(&[], &requests, "").await;
    for ((method, route), answer) in PEOPLE_ROUTES.iter().zip(&got) {
        assert_eq!(answer["status"], 404, "{method} {route}: {answer}");
        assert_eq!(
            answer["data"]["code"], "rest_no_route",
            "{method} {route}: {answer}"
        );
    }
}

#[tokio::test(flavor = "current_thread")]
async fn users_create_501_users_until_writes_bound() {
    let got = dispatch_many(
        &admin_role(),
        &[(
            "POST",
            "/ss-admin-api/v1/users",
            r#"{"user_login":"ada","email":"ada@example.com","role":"subscriber"}"#,
        )],
        SIGNED_IN_ADMIN,
    )
    .await;
    assert_eq!(got[0]["status"], 501, "{}", got[0]);
    assert_eq!(got[0]["data"]["code"], "ss_admin_unavailable", "{}", got[0]);
    assert_eq!(got[0]["data"]["data"]["area"], "users", "{}", got[0]);
}

#[tokio::test(flavor = "current_thread")]
async fn color_scheme_works_end_to_end() {
    let got = dispatch_many(
        &admin_role(),
        &[
            (
                "POST",
                "/ss-admin-api/v1/users/me/color-scheme",
                r#"{"scheme":"light"}"#,
            ),
            (
                "POST",
                "/ss-admin-api/v1/users/me/color-scheme",
                r#"{"scheme":"nope"}"#,
            ),
        ],
        SIGNED_IN_ADMIN,
    )
    .await;
    assert_eq!(got[0]["status"], 200, "{}", got[0]);
    assert_eq!(
        got[0]["data"]["currentScheme"], "admin-color-light",
        "{}",
        got[0]
    );
    assert_eq!(got[1]["status"], 400, "{}", got[1]);
    assert_eq!(got[1]["data"]["code"], "invalid_color_scheme", "{}", got[1]);
}

#[tokio::test(flavor = "current_thread")]
async fn privacy_add_501_privacy() {
    let got = dispatch_many(
        &admin_role(),
        &[(
            "POST",
            "/ss-admin-api/v1/privacy/requests",
            r#"{"type":"export_personal_data","user":"ada@example.com"}"#,
        )],
        SIGNED_IN_ADMIN,
    )
    .await;
    assert_eq!(got[0]["status"], 501, "{}", got[0]);
    assert_eq!(got[0]["data"]["code"], "ss_admin_unavailable", "{}", got[0]);
    assert_eq!(got[0]["data"]["data"]["area"], "privacy", "{}", got[0]);
}

/// The phase 8 operations are not abilities: the abilities transport's native listing, which the worker always has
/// (it needs no WordPress), names none of them, nor any other `ss-admin-api/` operation. Their specs also declare
/// the `rest` transport only.
#[tokio::test(flavor = "current_thread")]
async fn operations_not_exposed_as_abilities() {
    let dir = tempfile::tempdir().unwrap();
    let script = r#"<?php
do_action( 'init' );
$exists = function_exists( 'SpeedySpec\Abilities\Native\operation_abilities' );
$names  = $exists ? array_map( function ( $row ) { return $row[0]; }, \SpeedySpec\Abilities\Native\operation_abilities() ) : [];
echo json_encode( [ 'exists' => $exists, 'admin' => array_values( array_filter( $names, function ( $n ) { return 0 === strpos( $n, 'ss-admin-api/' ); } ) ) ] );
"#;
    let app = support::release(dir.path(), "app", script);
    let mut worker = support::spawn(dir.path(), &app, None, &admin_role());
    worker.ready().await;
    let answer = worker.get(&app.join("index.php"), "/").await;
    let got: serde_json::Value = serde_json::from_str(answer.body())
        .unwrap_or_else(|_| panic!("{}\n{}", answer.stdout, worker.stderr_text()));
    assert_eq!(got["exists"], true, "the native listing exists: {got}");
    assert_eq!(got["admin"], serde_json::json!([]), "{got}");

    let users: speedyspec_admin_users::UsersPortsFactory =
        std::rc::Rc::new(|| unreachable!("listing operations builds no ports"));
    let privacy: speedyspec_admin_privacy::PrivacyPortsFactory =
        std::rc::Rc::new(|| unreachable!("listing operations builds no ports"));
    let operations: Vec<_> = speedyspec_admin_users::users_operations(users)
        .into_iter()
        .chain(speedyspec_admin_privacy::privacy_operations(privacy))
        .collect();
    assert!(operations.len() >= 9, "{} operations", operations.len());
    for operation in operations {
        let name = operation.spec.name.as_str();
        assert!(operation.spec.exposed_on("rest"), "{name} is on REST");
        assert!(
            !operation.spec.exposed_on("abilities"),
            "{name} is an ability"
        );
    }
}

/// Without a database the posts area is unbound: Retry answers 501 `posts` after the permission check.
#[tokio::test(flavor = "current_thread")]
async fn privacy_retry_501_posts_on_a_default_worker() {
    let got = dispatch_many(
        &admin_role(),
        &[(
            "POST",
            "/ss-admin-api/v1/privacy/requests/7/retry",
            r#"{"type":"export_personal_data"}"#,
        )],
        SIGNED_IN_ADMIN,
    )
    .await;
    assert_eq!(got[0]["status"], 501, "{}", got[0]);
    assert_eq!(got[0]["data"]["code"], "ss_admin_unavailable", "{}", got[0]);
    assert_eq!(got[0]["data"]["data"]["area"], "posts", "{}", got[0]);
}

// ---- The settings screens (phase 3, Task 12) ----------------------------------------------------------------------

/// [`SIGNED_IN_ROUTER`] for a user who may also `manage_options`, with the WordPress functions the General screen
/// reads as small stand-ins.
fn settings_prelude() -> String {
    let router = SIGNED_IN_ROUTER
        .replace(
            "return 7 === (int) $user && 'read' === $cap;",
            "return 7 === (int) $user && in_array( $cap, [ 'read', 'manage_options' ], true );",
        )
        .replace(
            "function current_user_can( $cap ) { return 'read' === $cap; }",
            "function current_user_can( $cap ) { return in_array( $cap, [ 'read', 'manage_options' ], true ); }",
        );
    format!(
        r#"{router}
$GLOBALS['probe_options'] += [ 'blogname' => 'Probe', 'blogdescription' => 'Tagline', 'siteurl' => 'https://site.test', 'home' => 'https://site.test', 'admin_email' => 'a@site.test', 'users_can_register' => '0', 'default_role' => 'subscriber', 'timezone_string' => 'UTC', 'gmt_offset' => '0', 'WPLANG' => '', 'site_icon' => '0', 'new_admin_email' => '', 'blog_charset' => 'UTF-8' ];
if ( ! function_exists( '_x' ) ) {{ function _x( $text, $context, $domain = 'default' ) {{ return $text; }} }}
if ( ! function_exists( '_n' ) ) {{ function _n( $single, $plural, $number, $domain = 'default' ) {{ return 1 == $number ? $single : $plural; }} }}
if ( ! function_exists( 'esc_attr' ) ) {{ function esc_attr( $text ) {{ return htmlspecialchars( $text, ENT_QUOTES ); }} }}
if ( ! function_exists( 'esc_html' ) ) {{ function esc_html( $text ) {{ return htmlspecialchars( $text, ENT_QUOTES ); }} }}
if ( ! function_exists( 'get_locale' ) ) {{ function get_locale() {{ return 'en_US'; }} }}
if ( ! function_exists( 'get_user_locale' ) ) {{ function get_user_locale() {{ return 'en_US'; }} }}
if ( ! function_exists( 'get_site_option' ) ) {{ function get_site_option( $name, $default = false ) {{ return $default; }} }}
if ( ! function_exists( 'is_utf8_charset' ) ) {{ function is_utf8_charset() {{ return true; }} }}
if ( ! function_exists( 'translate_user_role' ) ) {{ function translate_user_role( $name ) {{ return $name; }} }}
if ( ! function_exists( 'date_i18n' ) ) {{ function date_i18n( $format, $timestamp = false, $gmt = false ) {{ return gmdate( $format ); }} }}
if ( ! function_exists( 'wp_date' ) ) {{ function wp_date( $format, $timestamp = null ) {{ return gmdate( $format, $timestamp ?? time() ); }} }}
if ( ! function_exists( 'wp_get_timezone_choices' ) ) {{ function wp_get_timezone_choices( $locale = null ) {{ return [ [ 'group' => 'UTC', 'options' => [ [ 'value' => 'UTC', 'label' => 'UTC' ] ] ] ]; }} }}
if ( ! function_exists( 'get_editable_roles' ) ) {{ function get_editable_roles() {{ return [ 'subscriber' => [ 'name' => 'Subscriber' ] ]; }} }}
// get_translations_for_domain() is now the runtime's native, WordPress's own: a domain with nothing loaded asks
// $wp_textdomain_registry for a just-in-time path, then answers with WordPress's NOOP_Translations. The stand-in
// declares and sets both as wp-settings.php does, with no translations.
if ( ! class_exists( 'NOOP_Translations' ) ) {{
    class NOOP_Translations {{
        public function translate( $singular, $context = null ) {{ return $singular; }}
        public function translate_plural( $singular, $plural, $count, $context = null ) {{ return 1 === (int) $count ? $singular : $plural; }}
    }}
}}
if ( class_exists( 'WP_Textdomain_Registry' ) && ! isset( $GLOBALS['wp_textdomain_registry'] ) ) {{
    $GLOBALS['wp_textdomain_registry'] = new WP_Textdomain_Registry();
}}
// The worker's native `_x()` reads the domain's translations from WordPress's `get_translations_for_domain()`.
class Probe_Translations {{ public function translate( $text, $context = null ) {{ return $text; }} public function translate_plural( $single, $plural, $number, $context = null ) {{ return 1 == $number ? $single : $plural; }} }}
if ( ! function_exists( 'get_translations_for_domain' ) ) {{ function get_translations_for_domain( $domain ) {{ return new Probe_Translations(); }} }}
class Probe_Locale {{ public function get_weekday( $day ) {{ return [ 'Sunday', 'Monday', 'Tuesday', 'Wednesday', 'Thursday', 'Friday', 'Saturday' ][ $day ] ?? ''; }} }}
$GLOBALS['wp_locale'] = new Probe_Locale();
"#
    )
}

/// The General screen's settings through a real admin-api worker: the settings operations are bound and their ports
/// resolve, so a signed-in manager gets 200 and the screen's values.
#[tokio::test(flavor = "current_thread")]
async fn settings_general_through_worker() {
    let dir = tempfile::tempdir().unwrap();
    let script = probe("/ss-admin-api/v1/settings/general", &settings_prelude());
    let app = support::release(dir.path(), "app", &script);
    let mut worker = support::spawn(dir.path(), &app, None, &admin_role());
    worker.ready().await;
    let answer = worker.get(&app.join("index.php"), "/").await;
    let got: serde_json::Value = serde_json::from_str(answer.body())
        .unwrap_or_else(|_| panic!("{}\n{}", answer.stdout, worker.stderr_text()));
    assert_eq!(got["status"], 200, "{got}\n{}", worker.stderr_text());
    assert_eq!(got["data"]["blogname"], "Probe", "{got}");
    // A public worker does not have it.
    let got = dispatch(&[], "/ss-admin-api/v1/settings/general").await;
    assert_eq!(got["status"], 404, "{got}");
    assert_eq!(got["data"]["code"], "rest_no_route", "{got}");
}
