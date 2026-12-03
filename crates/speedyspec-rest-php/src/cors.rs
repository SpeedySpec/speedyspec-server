//! The admin API's CORS answer on `rest_pre_serve_request` ([`crate::RestService::with_admin_cors`]).
//!
//! WordPress hooks `rest_send_cors_headers` there at priority 10, echoing any `Origin` with credentials. For a
//! `ss-admin-api/v1` response this callback, at priority 9, removes it (as the detached admin's session controller does
//! for its route in `restrict_cors_headers()`) and sends the service's own headers for the request's `Origin`, which
//! are none for an origin that is not allowed. Other namespaces are left to WordPress.

use std::cell::Cell;

use speedyspec_php::native::NativeError;
use speedyspec_php_ext::{Key, Value as PhpValue};

use crate::RestService;

/// The admin API's REST namespace.
pub const ADMIN_NAMESPACE: &str = "ss-admin-api/v1";

/// The native callback's PHP name.
const CALLBACK: &str = "SpeedySpec\\Rest\\Native\\admin_cors";
const HOOK: &str = "rest_pre_serve_request";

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
    if added.is_some() {
        HOOKED.with(|h| h.set(true));
    }
}

/// The request ended, and the callback with it.
pub(crate) fn request_end() {
    HOOKED.with(|h| h.set(false));
}

/// Whether `route` (`WP_REST_Request::get_route()`) is in [`ADMIN_NAMESPACE`]; routes match case-insensitively, as in
/// WordPress.
fn in_admin_namespace(route: &str) -> bool {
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
