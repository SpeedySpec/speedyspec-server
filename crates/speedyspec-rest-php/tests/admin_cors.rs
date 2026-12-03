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

/// A `WP_REST_Server` that records what it sends; `rest_send_cors_headers` as `default-filters.php` hooks it (one
/// argument, so it sends with `header()`). A probe answers what the server and `header()` sent.
const FIXTURE: &str = r#"
class Recording_Server extends WP_REST_Server {
    public array $sent = [];
    public function __construct() {}
    public function send_header( $key, $value ) { $this->sent[] = "$key: $value"; }
}
function get_http_origin() { return $_SERVER['HTTP_ORIGIN'] ?? ''; }
function sanitize_url( $url ) { return $url; }
function wp_parse_list( $input_list ) { return is_array( $input_list ) ? $input_list : preg_split( '/[\s,]+/', $input_list, -1, PREG_SPLIT_NO_EMPTY ); }
function serve_probe( string $route, ?string $origin ): array {
    if ( null === $origin ) { unset( $_SERVER['HTTP_ORIGIN'] ); } else { $_SERVER['HTTP_ORIGIN'] = $origin; }
    add_filter( 'rest_pre_serve_request', 'rest_send_cors_headers' );
    header( 'Vary: Accept-Encoding' );
    $server = new Recording_Server();
    apply_filters( 'rest_pre_serve_request', false, new WP_REST_Response( [] ), new WP_REST_Request( 'GET', $route ), $server );
    $sent = array_values( array_filter( headers_list(), static fn ( $h ) => ! str_starts_with( $h, 'X-Powered-By:' ) ) );
    return array_merge( $server->sent, $sent );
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

fn sent(php: &Php, route: &str, origin: Option<&str>) -> Vec<String> {
    load_wordpress(php);
    let origin = origin.map_or("null".to_owned(), |o| format!("{o:?}"));
    match php.eval("t", &format!("return serve_probe( {route:?}, {origin} );")) {
        Ok(PhpValue::Array(items)) => items
            .into_iter()
            .map(|(_, v)| match v {
                PhpValue::Str(s) => s,
                other => format!("{other:?}"),
            })
            .collect(),
        other => panic!("serve_probe: {other:?}"),
    }
}

fn main() {
    let php = boot();

    let got = sent(&php, "/ss-admin-api/v1/menu", Some(ALLOWED));
    check(
        "allowed_origin_gets_headers",
        got == [
            format!("Access-Control-Allow-Origin: {ALLOWED}"),
            "Access-Control-Allow-Credentials: true".to_owned(),
            "Vary: Accept-Encoding".to_owned(),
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
        got.get(1).map(String::as_str) == Some("Access-Control-Allow-Origin: https://evil.example"),
        &got,
    );
    let got = sent(&php, "/ss-admin-api/v10/menu", Some("https://evil.example"));
    check(
        "other_namespace_untouched_prefix",
        got.get(1).map(String::as_str) == Some("Access-Control-Allow-Origin: https://evil.example"),
        &got,
    );

    let mut all = Vec::new();
    for origin in [Some("*"), Some(ALLOWED), Some("https://evil.example")] {
        all.extend(sent(&php, "/ss-admin-api/v1/menu", origin));
    }
    check("never_star", all.iter().all(|h| !h.ends_with(": *")), &all);
}
