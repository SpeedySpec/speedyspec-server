//! The content routes mounted in the admin API worker: the posts and media areas' routes (7A) are served, the areas
//! not mounted yet answer no route, and every shell route stays served.

mod support;

use std::rc::Rc;

use speedyspec_admin::{MemoryPageRegistry, MemoryRouteRegistry};
use speedyspec_admin_contracts::RouteRegistry;

/// WordPress's REST request and response classes (the REST crate's test copies) and the few functions they call, then
/// one dispatch through `WP_REST_Server` of each `[method, path]` in `requests`: the error code each answered (`null`
/// for an answer that is not an error), in order, as JSON.
fn probe(requests: &[(String, String)]) -> String {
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
    let requests = serde_json::to_string(requests).unwrap();
    format!(
        r#"<?php
{requires}
function absint( $maybeint ) {{ return abs( (int) $maybeint ); }}
function wp_is_json_media_type( $media_type ) {{ return 'application/json' === $media_type; }}
function is_user_logged_in() {{ return false; }}
function get_current_user_id() {{ return 0; }}
function is_wp_error( $thing ) {{ return $thing instanceof WP_Error; }}
do_action( 'init' );
$server = new WP_REST_Server();
$codes  = [];
foreach ( json_decode( '{requests}', true ) as [ $method, $path ] ) {{
    $data    = $server->dispatch( new WP_REST_Request( $method, $path ) )->get_data();
    $codes[] = is_array( $data ) && isset( $data['code'] ) ? $data['code'] : null;
}}
echo json_encode( $codes );
"#
    )
}

/// One request per method of each shell route, as its registrar registers it (path parameters filled with `x`).
fn shell_requests() -> Vec<(String, String)> {
    let ports: speedyspec_admin_shell::PortsFactory =
        Rc::new(|| unreachable!("registering builds no ports"));
    let (pages, routes) = (MemoryPageRegistry::new(), MemoryRouteRegistry::new());
    speedyspec_admin_shell::shell_registrar(ports)(&pages, &routes);
    let mut out = Vec::new();
    for route in routes.routes() {
        let path = format!("/ss-admin-api/v1{}", fill(&route.route));
        for method in &route.methods {
            out.push((method.as_str().to_owned(), path.clone()));
        }
    }
    out
}

/// `route` with each named group (`(?P<name>[^/]+)`) replaced by `x`.
fn fill(route: &str) -> String {
    let mut out = String::new();
    let mut rest = route;
    while let Some(at) = rest.find("(?P<") {
        out.push_str(&rest[..at]);
        let mut depth = 0;
        let mut end = rest.len();
        for (i, c) in rest[at..].char_indices() {
            match c {
                '(' => depth += 1,
                ')' => {
                    depth -= 1;
                    if depth == 0 {
                        end = at + i + 1;
                        break;
                    }
                }
                _ => {}
            }
        }
        out.push('x');
        rest = &rest[end..];
    }
    out.push_str(rest);
    out
}

#[tokio::test(flavor = "current_thread")]
async fn content_registrars_mounted() {
    let shell = shell_requests();
    assert!(!shell.is_empty());
    // The posts and media routes of 7A, the term routes of 7B, the comment and link routes of 7C and the Dashboard
    // routes of 7D, each as its pattern registers it.
    let mounted: Vec<(String, String)> = [
        ("POST", "/ss-admin-api/v1/posts/5/inline"),
        ("POST", "/ss-admin-api/v1/posts/bulk"),
        ("POST", "/ss-admin-api/v1/posts/5/trash"),
        ("POST", "/ss-admin-api/v1/posts/5/untrash"),
        ("POST", "/ss-admin-api/v1/posts/5/delete"),
        ("GET", "/ss-admin-api/v1/posts/locks"),
        ("GET", "/ss-admin-api/v1/posts/find"),
        ("POST", "/ss-admin-api/v1/media/bulk"),
        ("POST", "/ss-admin-api/v1/media/attach"),
        ("POST", "/ss-admin-api/v1/media/upload"),
        ("POST", "/ss-admin-api/v1/terms"),
        ("POST", "/ss-admin-api/v1/terms/bulk"),
        ("POST", "/ss-admin-api/v1/terms/5"),
        ("DELETE", "/ss-admin-api/v1/terms/5"),
        ("POST", "/ss-admin-api/v1/terms/5/inline"),
        ("GET", "/ss-admin-api/v1/terms/search"),
        ("GET", "/ss-admin-api/v1/comments"),
        ("POST", "/ss-admin-api/v1/comments/bulk"),
        ("DELETE", "/ss-admin-api/v1/comments/5"),
        ("POST", "/ss-admin-api/v1/comments/5"),
        ("PUT", "/ss-admin-api/v1/comments/5"),
        ("PATCH", "/ss-admin-api/v1/comments/5"),
        ("POST", "/ss-admin-api/v1/comments/5/status"),
        ("POST", "/ss-admin-api/v1/comments/5/reply"),
        ("POST", "/ss-admin-api/v1/links"),
        ("POST", "/ss-admin-api/v1/links/5"),
        ("DELETE", "/ss-admin-api/v1/links/5"),
        ("POST", "/ss-admin-api/v1/links/categories"),
        ("POST", "/ss-admin-api/v1/links/bulk"),
        ("GET", "/ss-admin-api/v1/dashboard"),
        ("POST", "/ss-admin-api/v1/dashboard/quick-draft"),
        ("GET", "/ss-admin-api/v1/dashboard/events"),
        ("POST", "/ss-admin-api/v1/dashboard/events"),
        ("GET", "/ss-admin-api/v1/dashboard/news"),
    ]
    .iter()
    .map(|(m, p)| ((*m).to_owned(), (*p).to_owned()))
    .collect();
    // Where content areas still to come will mount (none answers yet): every phase 7 area is mounted now.
    let content: Vec<(String, String)> = Vec::new();
    let requests: Vec<(String, String)> = shell
        .iter()
        .chain(&mounted)
        .chain(&content)
        .cloned()
        .collect();

    let dir = tempfile::tempdir().unwrap();
    let app = support::release(dir.path(), "app", &probe(&requests));
    let env = [("SPEEDYSPEC_APP_ROLE".to_owned(), "admin-api".to_owned())];
    let mut worker = support::spawn(dir.path(), &app, None, &env);
    worker.ready().await;
    let answer = worker.get(&app.join("index.php"), "/").await;
    let codes: Vec<Option<String>> = serde_json::from_str(answer.body())
        .unwrap_or_else(|_| panic!("{}\n{}", answer.stdout, worker.stderr_text()));
    assert_eq!(codes.len(), requests.len(), "{codes:?}");
    let no_route = Some("rest_no_route".to_owned());
    for ((method, path), code) in requests.iter().zip(&codes) {
        let is_content = content.iter().any(|(m, p)| m == method && p == path);
        if is_content {
            assert_eq!(
                code, &no_route,
                "{method} {path}: this content area is not mounted yet"
            );
        } else {
            assert_ne!(
                code, &no_route,
                "{method} {path}: the shell's route is still served"
            );
        }
    }
}
