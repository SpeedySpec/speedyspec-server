//! The admin extension routes (phase 9) wired into the runtime: an admin API worker (`SPEEDYSPEC_APP_ROLE=admin-api`)
//! serves every one of them to an administrator, any other worker answers `rest_no_route`, and their operations are
//! served over REST only (no ability, no XML-RPC method).

mod support;

/// Every extension route, as `(method, route, status, code)`: the plain routes and the operation routes the extensions
/// registrar registers (the upload cancels share their path with the stored-package installs, under `DELETE`), with
/// what each answers an administrator who sends no arguments on a worker that binds no extension area: the
/// arguments' 400, an unbound area's 501, or the answer itself (`code` empty: the body has none).
const ROUTES: [(&str, &str, i64, &str); 28] = [
    (
        "GET",
        "/ss-admin-api/v1/filesystem-credentials",
        400,
        "rest_missing_callback_param",
    ),
    (
        "POST",
        "/ss-admin-api/v1/file-editor/save",
        400,
        "rest_missing_callback_param",
    ),
    (
        "POST",
        "/ss-admin-api/v1/file-editor/warning",
        400,
        "rest_missing_callback_param",
    ),
    (
        "POST",
        "/ss-admin-api/v1/plugins/activate",
        400,
        "rest_missing_callback_param",
    ),
    (
        "POST",
        "/ss-admin-api/v1/plugins/deactivate",
        400,
        "rest_missing_callback_param",
    ),
    (
        "POST",
        "/ss-admin-api/v1/plugins/resume",
        400,
        "rest_missing_callback_param",
    ),
    (
        "POST",
        "/ss-admin-api/v1/plugins/bulk",
        400,
        "rest_missing_callback_param",
    ),
    (
        "POST",
        "/ss-admin-api/v1/plugins/auto-updates",
        400,
        "rest_missing_callback_param",
    ),
    ("DELETE", "/ss-admin-api/v1/plugins/recent", 200, ""),
    (
        "POST",
        "/ss-admin-api/v1/plugins/update",
        400,
        "rest_missing_callback_param",
    ),
    (
        "POST",
        "/ss-admin-api/v1/plugins/delete",
        400,
        "rest_missing_callback_param",
    ),
    (
        "POST",
        "/ss-admin-api/v1/plugins/install",
        400,
        "rest_missing_callback_param",
    ),
    (
        "GET",
        "/ss-admin-api/v1/plugins/information",
        400,
        "rest_missing_callback_param",
    ),
    (
        "POST",
        "/ss-admin-api/v1/plugins/favorites-user",
        400,
        "rest_missing_callback_param",
    ),
    (
        "POST",
        "/ss-admin-api/v1/plugins/upload",
        501,
        "ss_admin_unavailable",
    ),
    (
        "POST",
        "/ss-admin-api/v1/plugins/upload/5",
        501,
        "ss_admin_unavailable",
    ),
    (
        "DELETE",
        "/ss-admin-api/v1/plugins/upload/5",
        501,
        "ss_admin_unavailable",
    ),
    (
        "POST",
        "/ss-admin-api/v1/themes/activate",
        400,
        "rest_missing_callback_param",
    ),
    (
        "POST",
        "/ss-admin-api/v1/themes/resume",
        400,
        "rest_missing_callback_param",
    ),
    (
        "POST",
        "/ss-admin-api/v1/themes/auto-updates",
        400,
        "rest_missing_callback_param",
    ),
    (
        "POST",
        "/ss-admin-api/v1/themes/update",
        400,
        "rest_missing_callback_param",
    ),
    (
        "POST",
        "/ss-admin-api/v1/themes/delete",
        400,
        "rest_missing_callback_param",
    ),
    ("GET", "/ss-admin-api/v1/themes/directory", 200, ""),
    (
        "POST",
        "/ss-admin-api/v1/themes/install",
        400,
        "rest_missing_callback_param",
    ),
    (
        "POST",
        "/ss-admin-api/v1/themes/favorites-user",
        400,
        "rest_missing_callback_param",
    ),
    (
        "POST",
        "/ss-admin-api/v1/themes/upload",
        501,
        "ss_admin_unavailable",
    ),
    (
        "POST",
        "/ss-admin-api/v1/themes/upload/5",
        501,
        "ss_admin_unavailable",
    ),
    (
        "DELETE",
        "/ss-admin-api/v1/themes/upload/5",
        501,
        "ss_admin_unavailable",
    ),
];

/// The extension operations' names, as the extensions crate gives them: none may be an ability or an XML-RPC method.
fn operation_names() -> Vec<String> {
    let never: speedyspec_admin_extensions::ExtensionPortsFactory =
        std::rc::Rc::new(|| unreachable!("the operations' specs are read, never run"));
    speedyspec_admin_extensions::extensions_operations(never)
        .into_iter()
        .map(|operation| operation.spec.name.as_str().to_owned())
        .collect()
}

/// WordPress's REST request and response classes (the REST crate's test copies), a signed-in administrator (user 1,
/// who may do anything) and the few WordPress functions the routes call, as small stand-ins.
fn prelude() -> String {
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
if ( ! function_exists( 'is_wp_error' ) ) {{ function is_wp_error( $thing ) {{ return $thing instanceof WP_Error; }} }}
if ( ! function_exists( 'get_current_user_id' ) ) {{ function get_current_user_id() {{ return 1; }} }}
if ( ! function_exists( 'is_user_logged_in' ) ) {{ function is_user_logged_in() {{ return true; }} }}
if ( ! function_exists( 'user_can' ) ) {{ function user_can( $user, $cap, ...$args ) {{ return 1 === (int) ( is_object( $user ) ? $user->ID : $user ); }} }}
if ( ! function_exists( 'current_user_can' ) ) {{ function current_user_can( $cap, ...$args ) {{ return true; }} }}
if ( ! function_exists( 'is_multisite' ) ) {{ function is_multisite() {{ return false; }} }}
if ( ! function_exists( '__' ) ) {{ function __( $text, $domain = 'default' ) {{ return $text; }} }}
if ( ! function_exists( '_x' ) ) {{ function _x( $text, $context, $domain = 'default' ) {{ return $text; }} }}
if ( ! function_exists( 'wp_strip_all_tags' ) ) {{ function wp_strip_all_tags( $text ) {{ return trim( strip_tags( $text ) ); }} }}
if ( ! function_exists( 'admin_url' ) ) {{ function admin_url( $path = '' ) {{ return 'https://site.test/wp-admin/' . ltrim( $path, '/' ); }} }}
if ( ! function_exists( 'self_admin_url' ) ) {{ function self_admin_url( $path = '' ) {{ return admin_url( $path ); }} }}
if ( ! function_exists( 'wp_validate_redirect' ) ) {{ function wp_validate_redirect( $location, $fallback = '' ) {{ return 0 === strpos( $location, 'https://site.test/' ) ? $location : $fallback; }} }}
$GLOBALS['probe_options'] = [];
if ( ! function_exists( 'get_option' ) ) {{ function get_option( $name, $default = false ) {{ return $GLOBALS['probe_options'][ $name ] ?? $default; }} }}
if ( ! function_exists( 'update_option' ) ) {{ function update_option( $name, $value, $autoload = null ) {{ $GLOBALS['probe_options'][ $name ] = $value; return true; }} }}
"#
    )
}

/// After [`prelude`]: `init`, then each of [`ROUTES`] dispatched through `WP_REST_Server`, printed as
/// `[ [method, route, status, code, message], … ]` (a route whose dispatch threw answers its exception's class as the code).
fn dispatch_every_route() -> String {
    let routes: String = ROUTES
        .iter()
        .map(|(method, route, _, _)| format!("[ '{method}', '{route}' ],\n"))
        .collect();
    format!(
        r#"{prelude}
do_action( 'init' );
$server  = new WP_REST_Server();
$answers = [];
foreach ( [ {routes} ] as [ $method, $route ] ) {{
    try {{
        $response = $server->dispatch( new WP_REST_Request( $method, $route ) );
        $data     = $response->get_data();
        $code     = is_array( $data ) && isset( $data['code'] ) ? $data['code'] : null;
        $answers[] = [ $method, $route, $response->get_status(), $code, is_array( $data ) ? ( $data['message'] ?? null ) : null ];
    }} catch ( Throwable $thrown ) {{
        $answers[] = [ $method, $route, 0, get_class( $thrown ) . ': ' . $thrown->getMessage() ];
    }}
}}
echo json_encode( $answers );
"#,
        prelude = prelude()
    )
}

/// Runs `script` as a worker's `index.php` with `env`, and reads its JSON answer.
async fn serve(env: &[(String, String)], script: &str) -> serde_json::Value {
    let dir = tempfile::tempdir().unwrap();
    let app = support::release(dir.path(), "app", script);
    let mut worker = support::spawn(dir.path(), &app, None, env);
    worker.ready().await;
    let answer = worker.get(&app.join("index.php"), "/").await;
    assert_eq!(
        answer.status(),
        200,
        "{}\n{}",
        answer.stdout,
        worker.stderr_text()
    );
    serde_json::from_str(answer.body())
        .unwrap_or_else(|_| panic!("{}\n{}", answer.stdout, worker.stderr_text()))
}

fn admin_role() -> Vec<(String, String)> {
    vec![("SPEEDYSPEC_APP_ROLE".into(), "admin-api".into())]
}

/// Each answer's `(method, route, status, code)`.
fn answers(got: &serde_json::Value) -> Vec<(String, String, i64, String)> {
    got.as_array()
        .unwrap_or_else(|| panic!("{got}"))
        .iter()
        .map(|row| {
            (
                row[0].as_str().unwrap_or_default().to_owned(),
                row[1].as_str().unwrap_or_default().to_owned(),
                row[2].as_i64().unwrap_or_default(),
                row[3].as_str().unwrap_or_default().to_owned(),
            )
        })
        .collect()
}

#[tokio::test(flavor = "current_thread")]
async fn admin_worker_serves_the_28_routes() {
    let got = serve(&admin_role(), &dispatch_every_route()).await;
    let answers = answers(&got);
    assert_eq!(answers.len(), ROUTES.len(), "{got}");
    for ((method, route, status, code), (want_method, want_route, want_status, want_code)) in
        answers.iter().zip(ROUTES)
    {
        assert_eq!((method.as_str(), route.as_str()), (want_method, want_route));
        assert_eq!(
            (*status, code.as_str()),
            (want_status, want_code),
            "{method} {route}: {got}"
        );
    }
}

/// No role, and a role that is not the admin API's: every route is `rest_no_route`.
#[tokio::test(flavor = "current_thread")]
async fn public_worker_hides_them() {
    for env in [
        Vec::new(),
        vec![("SPEEDYSPEC_APP_ROLE".to_owned(), "public".to_owned())],
    ] {
        let got = serve(&env, &dispatch_every_route()).await;
        let answers = answers(&got);
        assert_eq!(answers.len(), ROUTES.len(), "{env:?}: {got}");
        for (method, route, status, code) in &answers {
            assert_eq!(code, "rest_no_route", "{env:?} {method} {route}: {got}");
            assert_eq!(*status, 404, "{env:?} {method} {route}: {got}");
        }
    }
}

#[tokio::test(flavor = "current_thread")]
async fn operations_are_rest_only() {
    let script = format!(
        r#"{prelude}
do_action( 'init' );
$abilities = array_map( fn ( $row ) => $row[0], \SpeedySpec\Abilities\Native\operation_abilities() );
$methods   = array_values( \SpeedySpec\XmlRpc\Native\operation_methods() );
$server    = new WP_REST_Server();
$response  = $server->dispatch( new WP_REST_Request( 'GET', '/ss-admin-api/v1/themes/directory' ) );
$data      = $response->get_data();
echo json_encode( [ 'abilities' => $abilities, 'methods' => $methods, 'rest' => is_array( $data ) ? ( $data['code'] ?? null ) : null ] );
"#,
        prelude = prelude()
    );
    let got = serve(&admin_role(), &script).await;
    // Served over REST on this worker.
    assert_ne!(got["rest"], "rest_no_route", "{got}");
    let listed = |key: &str| -> Vec<String> {
        got[key]
            .as_array()
            .unwrap_or_else(|| panic!("{key}: {got}"))
            .iter()
            .map(|v| v.as_str().unwrap_or_default().to_owned())
            .collect()
    };
    let (abilities, methods) = (listed("abilities"), listed("methods"));
    let operations = operation_names();
    // One operation per operation route of the registrar.
    assert_eq!(operations.len(), 15, "{operations:?}");
    for operation in &operations {
        assert!(
            !abilities.contains(operation),
            "{operation} is an ability: {got}"
        );
        assert!(
            !methods.contains(operation),
            "{operation} is an XML-RPC method: {got}"
        );
    }
}
