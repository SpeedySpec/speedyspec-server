//! The admin API's CORS answer on `rest_pre_serve_request` ([`crate::RestService::with_admin_cors`]).
//!
//! WordPress hooks `rest_send_cors_headers` there at priority 10, echoing any `Origin` with credentials. For a
//! `ss-admin-api/v1` response this callback, at priority 9, removes it (as the detached admin's session controller does
//! for its route in `restrict_cors_headers()`) and sends the service's own headers for the request's `Origin`, which
//! are none for an origin that is not allowed. The `Access-Control-Allow-Headers` and `Access-Control-Expose-Headers`
//! WordPress's `serve_request()` sends to every origin are taken back first, so a disallowed origin gets no
//! `Access-Control-*` header at all. JSONP, which gets around CORS, is off for the namespace (`rest_jsonp_enabled`, as
//! the reference's session controller turns it off for its route). Other namespaces are left to WordPress.

use std::cell::Cell;

use speedyspec_php::native::NativeError;
use speedyspec_php_ext::{Key, Value as PhpValue};

use crate::RestService;

/// The admin API's REST namespace.
pub const ADMIN_NAMESPACE: &str = "ss-admin-api/v1";

/// The native callbacks' PHP names.
const CALLBACK: &str = "SpeedySpec\\Rest\\Native\\admin_cors";
const JSONP_CALLBACK: &str = "SpeedySpec\\Rest\\Native\\admin_jsonp";
const HOOK: &str = "rest_pre_serve_request";
const JSONP_HOOK: &str = "rest_jsonp_enabled";
/// The CORS headers WordPress's `serve_request()` sends whatever the origin.
const SERVED_ANYWAY: [&str; 2] = [
    "Access-Control-Allow-Headers",
    "Access-Control-Expose-Headers",
];

thread_local! {
    /// Whether the callback is on `rest_pre_serve_request` in this request.
    static HOOKED: Cell<bool> = const { Cell::new(false) };
}

fn text(name: &str) -> PhpValue {
    PhpValue::Str(name.to_owned())
}

fn call(callable: &PhpValue, args: &[PhpValue]) -> Option<PhpValue> {
    speedyspec_php::call(callable, args).ok()
}

fn is_true(value: Option<PhpValue>) -> bool {
    matches!(value, Some(PhpValue::Bool(true)))
}

/// Puts the callback on `rest_pre_serve_request` once per request, when `service` answers the admin API's CORS and
/// WordPress's hook functions exist.
pub(crate) fn ensure_hook(service: &RestService) {
    if HOOKED.with(Cell::get) || service.admin_cors().is_none() {
        return;
    }
    if !is_true(call(&text("function_exists"), &[text("add_filter")])) {
        return;
    }
    let added = call(
        &text("add_filter"),
        &[
            text(HOOK),
            text(CALLBACK),
            PhpValue::Int(9),
            PhpValue::Int(4),
        ],
    );
    // Last, so no plugin turns it back on for the namespace.
    let jsonp = call(
        &text("add_filter"),
        &[
            text(JSONP_HOOK),
            text(JSONP_CALLBACK),
            PhpValue::Int(i64::MAX),
            PhpValue::Int(1),
        ],
    );
    if added.is_some() && jsonp.is_some() {
        HOOKED.with(|h| h.set(true));
    }
}

/// The request ended, and the callback with it.
pub(crate) fn request_end() {
    HOOKED.with(|h| h.set(false));
}

/// Whether `route` (a REST route such as `WP_REST_Request::get_route()`, leading slash optional) is in
/// [`ADMIN_NAMESPACE`]; routes match case-insensitively, as in WordPress. The one matcher for who gets the admin API's
/// CORS answer (the runtime's preflight uses it too).
pub fn in_admin_namespace(route: &str) -> bool {
    let route = format!("/{}", route.trim_start_matches('/')).to_ascii_lowercase();
    let namespace = format!("/{ADMIN_NAMESPACE}");
    route
        .strip_prefix(&namespace)
        .is_some_and(|rest| rest.is_empty() || rest.starts_with('/'))
}

fn is_a(value: &PhpValue, class: &str) -> bool {
    is_true(call(&text("is_a"), &[value.clone(), text(class)]))
}

/// `$object->$method( …$args )`.
fn method(object: &PhpValue, name: &str, args: &[PhpValue]) -> Option<PhpValue> {
    let callable = PhpValue::Array(vec![
        (Key::Int(0), object.clone()),
        (Key::Int(1), text(name)),
    ]);
    call(&callable, args)
}

/// The request's `Origin` header, as the client sent it.
fn origin() -> Option<String> {
    // Through the compiler, so the JIT `$_SERVER` is filled.
    match speedyspec_php::eval(
        "speedyspec://rest/origin",
        "return $_SERVER['HTTP_ORIGIN'] ?? null;",
    ) {
        Ok(PhpValue::Str(origin)) => Some(origin),
        _ => None,
    }
}

/// `rest_pre_serve_request( $served, $result, $request, $server )`: `$served` unchanged.
pub(crate) fn admin_cors(
    service: &RestService,
    args: &[PhpValue],
) -> Result<PhpValue, NativeError> {
    let served = args.first().cloned().unwrap_or(PhpValue::Bool(false));
    let request = args.get(2).cloned().unwrap_or(PhpValue::Null);
    let server = args.get(3).cloned().unwrap_or(PhpValue::Null);
    let Some(headers) = service.admin_cors() else {
        return Ok(served);
    };
    if !is_a(&request, "WP_REST_Request") {
        return Ok(served);
    }
    let route = match method(&request, "get_route", &[]) {
        Some(PhpValue::Str(route)) => route,
        _ => return Ok(served),
    };
    if !in_admin_namespace(&route) {
        return Ok(served);
    }
    call(
        &text("remove_filter"),
        &[
            text(HOOK),
            text("rest_send_cors_headers"),
            PhpValue::Int(10),
        ],
    );
    let through_server = is_a(&server, "WP_REST_Server");
    for name in SERVED_ANYWAY {
        if through_server {
            method(&server, "remove_header", &[text(name)]);
        } else if !is_true(call(&text("headers_sent"), &[])) {
            call(&text("header_remove"), &[text(name)]);
        }
    }
    for (name, value) in headers(origin().as_deref()) {
        // `WP_REST_Server::send_header()` replaces a header, and `Vary` must be appended to (as WordPress does).
        let append = name.eq_ignore_ascii_case("Vary");
        if through_server && !append {
            method(&server, "send_header", &[text(&name), text(&value)]);
        } else if !is_true(call(&text("headers_sent"), &[])) {
            call(
                &text("header"),
                &[text(&format!("{name}: {value}")), PhpValue::Bool(!append)],
            );
        }
    }
    Ok(served)
}

/// The route the current request serves, as WordPress's `rest_api_loaded()` reads it: the `rest_route` query var, or
/// `$_GET['rest_route']`.
fn served_route() -> Option<String> {
    let code = "if ( isset( $GLOBALS['wp'] ) && is_object( $GLOBALS['wp'] ) && ! empty( $GLOBALS['wp']->query_vars['rest_route'] ) ) { return (string) $GLOBALS['wp']->query_vars['rest_route']; } return isset( $_GET['rest_route'] ) && is_string( $_GET['rest_route'] ) ? $_GET['rest_route'] : null;";
    match speedyspec_php::eval("speedyspec://rest/route", code) {
        Ok(PhpValue::Str(route)) => Some(route),
        _ => None,
    }
}

/// `rest_jsonp_enabled( $enabled )`: `false` while serving a route in [`ADMIN_NAMESPACE`], else `$enabled`.
pub(crate) fn admin_jsonp(args: &[PhpValue]) -> Result<PhpValue, NativeError> {
    let enabled = args.first().cloned().unwrap_or(PhpValue::Bool(true));
    Ok(match served_route() {
        Some(route) if in_admin_namespace(&route) => PhpValue::Bool(false),
        _ => enabled,
    })
}

#[cfg(test)]
mod tests {
    use super::in_admin_namespace;

    #[test]
    fn admin_namespace_routes() {
        for route in [
            "/ss-admin-api/v1",
            "/ss-admin-api/v1/",
            "/ss-admin-api/v1/menu",
            "ss-admin-api/v1/menu",
            "/SS-ADMIN-API/V1/menu",
        ] {
            assert!(in_admin_namespace(route), "{route}");
        }
        for route in [
            "/",
            "/wp/v2/posts",
            "/ss-admin-api/v10",
            "/ss-admin-api/v1x/menu",
            "/x/ss-admin-api/v1",
        ] {
            assert!(!in_admin_namespace(route), "{route}");
        }
    }
}
