//! The gate's dispatch: a native callback on `parse_request` at `PHP_INT_MIN`, before `rest_api_loaded` (at 10), in
//! front of WordPress's REST server (Chain of Responsibility). Only the admin API app adds it.
//!
//! The raw `REQUEST_URI` path (query cut off, never percent-decoded or slash-merged), with `home_url()`'s path prefix
//! removed as `WP::parse_request()` removes it, goes to the shell's [`match_gate_path`] and [`match_probe_path`]. A
//! match is answered here and the request ends, as `rest_api_loaded()` ends a REST request; anything else passes on
//! untouched, so `/wp-json/ss-admin-api/v1/gate/*`, `?rest_route=…`, `/index.php/…`, other letter case and encoded
//! spellings are WordPress's to answer.
//!
//! The reply carries the admin allow list's CORS headers for an allowed `Origin`, nothing for any other.

use speedyspec_admin::cors::CorsPolicy;
use speedyspec_admin_contracts::AdminReply;
use speedyspec_admin_shell::PortsFactory;
use speedyspec_admin_shell::gate::{
    self, GATE_CHANGES_PATH, GATE_SESSION_PATH, GATE_SITE_PATH, GateRequest, HEALTHZ_PATH,
    READYZ_PATH, VERSIONZ_PATH, match_gate_path, match_probe_path,
};
use speedyspec_hooks::Value;
use speedyspec_php::native::NativeError;

use crate::wp::{call, text_of, truthy};

/// The `parse_request` callback.
pub(crate) const GATE_DISPATCH: &str = "_ss_admin_gate_dispatch";

/// Every path the dispatch answers (each also with one trailing `/`).
const PATHS: [&str; 6] = [
    GATE_SITE_PATH,
    GATE_SESSION_PATH,
    GATE_CHANGES_PATH,
    HEALTHZ_PATH,
    READYZ_PATH,
    VERSIONZ_PATH,
];

/// The request's parts the gate reads, through the compiler so the JIT `$_SERVER` is filled.
const REQUEST: &str = "return array( (string) ( $_SERVER['REQUEST_URI'] ?? '' ), (string) ( $_SERVER['REQUEST_METHOD'] ?? '' ), (string) ( $_SERVER['REMOTE_ADDR'] ?? '' ), $_SERVER['HTTP_COOKIE'] ?? null, $_SERVER['HTTP_ORIGIN'] ?? null, ( isset( $_GET['since'] ) && is_string( $_GET['since'] ) ) ? $_GET['since'] : null );";

/// Adds the callback, first on `parse_request`.
pub(crate) fn request_start() {
    if !call("function_exists", &[Value::Str("add_action".into())]).is_ok_and(|v| truthy(&v)) {
        return;
    }
    let _ = call(
        "add_action",
        &[
            Value::Str("parse_request".into()),
            Value::Str(GATE_DISPATCH.into()),
            Value::Int(i64::MIN),
            Value::Int(1),
        ],
    );
}

/// The path of an absolute URL (`home_url()`), `/` trimmed.
fn url_path(url: &str) -> &str {
    let after = url.find("://").map_or(0, |i| i + 3);
    let rest = &url[after..];
    let path = rest.find('/').map_or("", |i| &rest[i..]);
    path[..path.find(['?', '#']).unwrap_or(path.len())].trim_matches('/')
}

/// `path` with `home`'s path prefix removed as `WP::parse_request()` removes it (case-insensitive, at the start);
/// unchanged when it does not start with it.
pub(crate) fn app_path<'a>(path: &'a str, home: &str) -> &'a str {
    if home.is_empty() {
        return path;
    }
    let rest = path.strip_prefix('/').unwrap_or(path);
    match rest.get(..home.len()) {
        Some(prefix) if prefix.eq_ignore_ascii_case(home) => &rest[home.len()..],
        _ => path,
    }
}

/// Whether `path` could be one of [`PATHS`] once the home prefix is removed (so most requests never call
/// `home_url()` here).
fn candidate(path: &str) -> bool {
    let path = path.strip_suffix('/').unwrap_or(path);
    PATHS.iter().any(|p| path.ends_with(p))
}

fn string(value: Option<&Value>) -> Option<String> {
    value.and_then(|v| match &*v.read() {
        Value::Str(s) => Some(s.clone()),
        _ => None,
    })
}

/// `_ss_admin_gate_dispatch( $wp )`: `$wp` is not read.
pub(crate) fn dispatch(ports: &PortsFactory, cors: &CorsPolicy) -> Result<Value, NativeError> {
    let parts = match speedyspec_php::eval("speedyspec://admin/gate", REQUEST) {
        Ok(Value::Array(parts)) => parts.into_iter().map(|(_, v)| v).collect::<Vec<_>>(),
        _ => return Ok(Value::Null),
    };
    let uri = string(parts.first()).unwrap_or_default();
    let path = uri.split('?').next().unwrap_or_default();
    if !candidate(path) {
        return Ok(Value::Null);
    }
    let method = string(parts.get(1)).unwrap_or_default();
    let home =
        if call("function_exists", &[Value::Str("home_url".into())]).is_ok_and(|v| truthy(&v)) {
            text_of(&call("home_url", &[])?)
        } else {
            String::new()
        };
    let path = app_path(path, url_path(&home));
    let reply = if let Some(endpoint) = match_gate_path(path) {
        let cookie = string(parts.get(3));
        let since = string(parts.get(5));
        let request = GateRequest {
            method: &method,
            cookie: cookie.as_deref(),
            since: since.as_deref(),
            from_server: string(parts.get(2)).unwrap_or_default().is_empty(),
        };
        gate::answer(&ports(), endpoint, &request)
    } else if let Some(probe) = match_probe_path(path) {
        gate::probe(&ports(), probe, &method)
    } else {
        return Ok(Value::Null);
    };
    let origin = string(parts.get(4));
    send(
        &reply,
        method == "HEAD",
        &cors.response_headers(origin.as_deref()),
    );
    // The request ends here, as `rest_api_loaded()` ends a REST request.
    let _ = speedyspec_php::eval("speedyspec://admin/gate", "exit;");
    Err(NativeError::Silent)
}

/// Sends `reply`: its status, its headers and `cors`, then its body as JSON (none for `HEAD` or a 204).
fn send(reply: &AdminReply, head: bool, cors: &[(String, String)]) {
    let _ = call("http_response_code", &[Value::Int(i64::from(reply.status))]);
    for (name, value) in reply.headers.iter().chain(cors) {
        // A line with a CR or LF would be another header: never sent.
        if name.contains(['\r', '\n', ':']) || value.contains(['\r', '\n']) {
            continue;
        }
        let _ = call(
            "header",
            &[Value::Str(format!("{name}: {value}")), Value::Bool(true)],
        );
    }
    if head || reply.status == 204 {
        return;
    }
    let body = crate::exit_answer::json_value(&reply.body);
    let json = call("wp_json_encode", std::slice::from_ref(&body))
        .or_else(|_| call("json_encode", &[body]))
        .unwrap_or(Value::Str("null".into()));
    let _ = call("printf", &[Value::Str("%s".into()), json]);
}

#[cfg(test)]
mod tests {
    use super::{app_path, candidate, url_path};

    #[test]
    fn home_prefix() {
        assert_eq!(url_path("https://site.test"), "");
        assert_eq!(url_path("https://site.test/"), "");
        assert_eq!(url_path("https://site.test/blog/"), "blog");
        assert_eq!(url_path("https://site.test/a/b?x=1"), "a/b");
        assert_eq!(
            app_path("/ss-admin-api/v1/gate/site", ""),
            "/ss-admin-api/v1/gate/site"
        );
        assert_eq!(
            app_path("/blog/ss-admin-api/v1/gate/site", "blog"),
            "/ss-admin-api/v1/gate/site"
        );
        assert_eq!(app_path("/BLOG/readyz", "blog"), "/readyz");
        assert_eq!(
            app_path("/ss-admin-api/v1/gate/site", "blog"),
            "/ss-admin-api/v1/gate/site"
        );
        assert_eq!(app_path("/blogs/readyz", "blog"), "s/readyz");
        assert_eq!(app_path("//blog/readyz", "blog"), "//blog/readyz");
    }

    #[test]
    fn candidates() {
        assert!(candidate("/healthz"));
        assert!(candidate("/blog/ss-admin-api/v1/gate/site/"));
        assert!(!candidate("/"));
        assert!(!candidate("/wp-admin/"));
    }
}
