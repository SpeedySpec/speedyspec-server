//! The admin API's CORS decorator: on `ss-admin-api/v1` responses an allowed `Origin` gets the policy's headers and
//! WordPress's `rest_send_cors_headers` (which echoes any origin with credentials) is taken off
//! `rest_pre_serve_request`; any other namespace is left to WordPress.

mod support;

use std::rc::Rc;

use speedyspec_container::Container;
use speedyspec_container_php::ContainerArea;
use speedyspec_hooks_memory::MemoryHooks;
use speedyspec_operation::identity::MemoryIdentity;
use speedyspec_operation_contracts::Identity;
use speedyspec_operation_php::{FixedSiteKey, OperationArea, SiteId};
use speedyspec_php::{BootOptions, NativeArea, Php};
use speedyspec_php_ext::Value as PhpValue;
use speedyspec_rest_php::{CorsHeaders, RestArea, RestService};
use speedyspec_transport::MemoryBindingStore;
use speedyspec_wp_hooks_memory::MemoryHookStore;
use speedyspec_wp_hooks_php::WpHooksArea;
use support::{RELEASE_STUBS, check, load, release};

const ALLOWED: &str = "https://admin.example.com";

/// A stand-in policy: only [`ALLOWED`] gets headers.
fn policy() -> CorsHeaders {
    Rc::new(|origin: Option<&str>| match origin {
        Some(ALLOWED) => vec![
            ("Access-Control-Allow-Origin".to_owned(), ALLOWED.to_owned()),
            (
                "Access-Control-Allow-Credentials".to_owned(),
                "true".to_owned(),
            ),
            ("Vary".to_owned(), "Origin".to_owned()),
        ],
        _ => Vec::new(),
    })
}

/// What WordPress's `WP_REST_Server::serve_request()` calls beyond the release's REST files, as small stand-ins, and
/// `rest_send_cors_headers` as `default-filters.php` hooks it (one argument, so it sends with `header()`). A probe
/// serves `$route` through the real `serve_request()` and answers the headers sent (`headers_list()`) and the body.
const FIXTURE: &str = r#"
function get_http_origin() { return $_SERVER['HTTP_ORIGIN'] ?? ''; }
function sanitize_url( $url ) { return $url; }
function wp_parse_list( $input_list ) { return is_array( $input_list ) ? $input_list : preg_split( '/[\s,]+/', $input_list, -1, PREG_SPLIT_NO_EMPTY ); }
function get_option( $name, $default_value = false ) { return 'blog_charset' === $name ? 'UTF-8' : $default_value; }
function wp_check_jsonp_callback( $callback ) { return (bool) preg_match( '/^[\w\.]+$/', $callback ); }
function get_home_url( $blog_id = null, $path = '', $scheme = null ) { return 'http://x.test/' . ltrim( $path, '/' ); }
function add_query_arg( $key, $value, $url ) { return $url . ( str_contains( $url, '?' ) ? '&' : '?' ) . $key . '=' . $value; }
function is_ssl() { return false; }
function is_admin() { return false; }
function wp_parse_url( $url, $component = -1 ) { return parse_url( $url, $component ); }
function set_url_scheme( $url, $scheme = null ) { return $url; }
function wp_get_nocache_headers() { return []; }
function status_header( $code ) { $GLOBALS['__status'] = $code; }
function wp_unslash( $value ) { return $value; }
function serve_probe( string $route, ?string $origin, array $get ): array {
    if ( null === $origin ) { unset( $_SERVER['HTTP_ORIGIN'] ); } else { $_SERVER['HTTP_ORIGIN'] = $origin; }
    $_SERVER['REQUEST_METHOD'] = 'GET';
    $_GET = $get + [ 'rest_route' => $route ];
    add_filter( 'rest_pre_serve_request', 'rest_send_cors_headers' );
    header( 'Vary: Accept-Encoding' );
    $server = new WP_REST_Server();
    ob_start();
    $server->serve_request( $route );
    $body = ob_get_clean();
    $sent = array_values( array_filter( headers_list(), static fn ( $h ) => ! str_starts_with( $h, 'X-Powered-By:' ) ) );
    return [ 'headers' => $sent, 'body' => $body ];
}
"#;

fn boot() -> Php {
    let container = Rc::new(Container::new());
    let hooks = WpHooksArea::new(container.clone(), Rc::new(MemoryHookStore::new()));
    let identity: Rc<dyn Identity> = Rc::new(MemoryIdentity::new());
    let bindings = Rc::new(MemoryBindingStore::new());
    let operations = Rc::new(OperationArea::new(
        container.clone(),
        identity.clone(),
        Rc::new(FixedSiteKey(SiteId {
            blog: 1,
            fingerprint: String::new(),
        })),
    ));
    let service = RestService::new(
        container.clone(),
        operations.clone(),
        bindings.clone(),
        identity,
        Rc::new(|| "http://x.test/wp-json".to_owned()),
    )
    .with_admin_cors(policy());
    let areas: Vec<Rc<dyn NativeArea>> = vec![
        speedyspec_php_ext::twins_area(),
        Rc::new(ContainerArea::new("test", container)),
        Rc::new(hooks),
        operations,
        Rc::new(RestArea::new(bindings).with_service(Rc::new(service))),
    ];
    Php::boot(BootOptions {
        hooks: Rc::new(MemoryHooks::new()),
        preload: &[],
        areas,
        strip_native_under: Vec::new(),
    })
    .expect("PHP boots")
}

/// The release's error, response and request classes and REST functions, with the stubs (WordPress's hook functions
/// are the native ones).
fn load_wordpress(php: &Php) {
    php.restart_request().expect("a fresh request");
    load(php, RELEASE_STUBS);
    let root = release().join("wp-includes");
    for file in [
        "class-wp-error.php",
        "class-wp-http-response.php",
        "rest-api/class-wp-rest-response.php",
        "rest-api/class-wp-rest-request.php",
        "rest-api.php",
    ] {
        load(
            php,
            &format!("require_once {:?};", root.join(file).display().to_string()),
        );
    }
    load(php, FIXTURE);
}

/// What serving `route` from `origin` sent: the `Access-Control-*` and `Vary` headers, and the body.
fn serve(php: &Php, route: &str, origin: Option<&str>, get: &str) -> (Vec<String>, String) {
    load_wordpress(php);
    let origin = origin.map_or("null".to_owned(), |o| format!("{o:?}"));
    let got = php.eval(
        "t",
        &format!("return serve_probe( {route:?}, {origin}, {get} );"),
    );
    let Ok(PhpValue::Array(parts)) = got else {
        panic!("serve_probe: {got:?}");
    };
    let mut headers = Vec::new();
    let mut body = String::new();
    for (key, value) in parts {
        match (key, value) {
            (speedyspec_php_ext::Key::Str(k), PhpValue::Array(items)) if k == "headers" => {
                headers = items
                    .into_iter()
                    .filter_map(|(_, v)| match v {
                        PhpValue::Str(h) => Some(h),
                        _ => None,
                    })
                    .filter(|h| h.starts_with("Access-Control-") || h.starts_with("Vary"))
                    .collect();
            }
            (speedyspec_php_ext::Key::Str(k), PhpValue::Str(b)) if k == "body" => body = b,
            _ => {}
        }
    }
    (headers, body)
}

fn sent(php: &Php, route: &str, origin: Option<&str>) -> Vec<String> {
    serve(php, route, origin, "[]").0
}

fn main() {
    let php = boot();

    let got = sent(&php, "/ss-admin-api/v1/menu", Some(ALLOWED));
    check(
        "allowed_origin_gets_headers",
        got == [
            "Vary: Accept-Encoding".to_owned(),
            format!("Access-Control-Allow-Origin: {ALLOWED}"),
            "Access-Control-Allow-Credentials: true".to_owned(),
            "Vary: Origin".to_owned(),
        ],
        &got,
    );

    for route in [
        "/ss-admin-api/v1/menu",
        "/SS-Admin-API/v1",
        "/ss-admin-api/v1",
    ] {
        for origin in [Some("https://evil.example"), None, Some("null")] {
            let got = sent(&php, route, origin);
            check(
                "disallowed_origin_gets_none",
                got == ["Vary: Accept-Encoding"],
                (route, origin, &got),
            );
        }
    }

    let got = sent(&php, "/wp/v2/posts", Some("https://evil.example"));
    check(
        "other_namespace_untouched",
        got.contains(&"Access-Control-Allow-Origin: https://evil.example".to_owned())
            && got
                .iter()
                .any(|h| h.starts_with("Access-Control-Allow-Headers: ")),
        &got,
    );
    let got = sent(&php, "/ss-admin-api/v10/menu", Some("https://evil.example"));
    check(
        "other_namespace_untouched_prefix",
        got.contains(&"Access-Control-Allow-Origin: https://evil.example".to_owned()),
        &got,
    );

    let mut all = Vec::new();
    for origin in [Some("*"), Some(ALLOWED), Some("https://evil.example")] {
        all.extend(sent(&php, "/ss-admin-api/v1/menu", origin));
    }
    check("never_star", all.iter().all(|h| !h.ends_with(": *")), &all);

    let (_, body) = serve(
        &php,
        "/ss-admin-api/v1/menu",
        Some(ALLOWED),
        "[ '_jsonp' => 'steal' ]",
    );
    check(
        "admin_namespace_has_no_jsonp",
        !body.contains("steal(") && body.starts_with('{'),
        &body,
    );
    let (_, body) = serve(&php, "/wp/v2/posts", None, "[ '_jsonp' => 'steal' ]");
    check(
        "other_namespace_keeps_jsonp",
        body.contains("steal("),
        &body,
    );
}
