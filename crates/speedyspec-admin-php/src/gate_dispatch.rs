//! The gate's dispatch: a native callback on `parse_request` at `PHP_INT_MIN`, before `rest_api_loaded` (at 10), in
//! front of WordPress's REST server (Chain of Responsibility). Only the admin API app adds it.
//!
//! The raw `REQUEST_URI` path (query cut off, never percent-decoded or slash-merged), relative to the app's root, goes
//! to the shell's [`match_gate_path`] and [`match_probe_path`]. The root is the mount speedyspec-server names
//! (`SPEEDYSPEC_MOUNT`, removed exactly, as the server built the path); behind another front, which names none,
//! `home_url()`'s path prefix removed as `WP::parse_request()` removes it. A
//! match is answered here and the request ends, as `rest_api_loaded()` ends a REST request; anything else passes on
//! untouched, so `/wp-json/ss-admin-api/v1/gate/*`, `?rest_route=…`, `/index.php/…`, other letter case and encoded
//! spellings are WordPress's to answer.
//!
//! The reply carries the admin allow list's CORS headers for an allowed `Origin`, nothing for any other.
//!
//! What the gate reads of the request is captured as the request starts, before any plugin loads, so plugin code can't
//! change it (a plugin that rewrites `$_SERVER['REMOTE_ADDR']` can't make a visitor look like the server). A request
//! is the server's own only when `REMOTE_ADDR` was sent and is empty (speedyspec-server's internal calls); a front
//! that sends none is a client.

use speedyspec_admin::cors::CorsPolicy;
use speedyspec_admin_contracts::AdminReply;
use speedyspec_admin_shell::PortsFactory;
use speedyspec_admin_shell::gate::{
    self, GATE_CHANGES_PATH, GATE_SESSION_PATH, GATE_SITE_PATH, GateRequest, HEALTHZ_PATH,
    READYZ_PATH, VERSIONZ_PATH, match_gate_path, match_probe_path, mount_path,
};
use speedyspec_hooks::Value;
use speedyspec_php::native::NativeError;
use std::cell::RefCell;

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

/// The request's parts the gate reads, through the compiler so the JIT `$_SERVER` is filled. `REMOTE_ADDR` is `null`
/// when it was not sent at all.
const REQUEST: &str = "return array( (string) ( $_SERVER['REQUEST_URI'] ?? '' ), (string) ( $_SERVER['REQUEST_METHOD'] ?? '' ), array_key_exists( 'REMOTE_ADDR', $_SERVER ) ? (string) $_SERVER['REMOTE_ADDR'] : null, $_SERVER['HTTP_COOKIE'] ?? null, $_SERVER['HTTP_ORIGIN'] ?? null, ( isset( $_GET['since'] ) && is_string( $_GET['since'] ) ) ? $_GET['since'] : null, $_SERVER['SPEEDYSPEC_MOUNT'] ?? null );";

/// The request as it arrived, captured before any plugin ran.
struct Captured {
    uri: String,
    method: String,
    remote_addr: Option<String>,
    cookie: Option<String>,
    origin: Option<String>,
    since: Option<String>,
    mount: Option<String>,
}

thread_local! {
    static CAPTURED: RefCell<Option<Captured>> = const { RefCell::new(None) };
}

/// Captures the request, then adds the callback, first on `parse_request`.
pub(crate) fn request_start() {
    let captured = match speedyspec_php::eval("speedyspec://admin/gate", REQUEST) {
        Ok(Value::Array(parts)) => {
            let parts: Vec<Value> = parts.into_iter().map(|(_, v)| v).collect();
            Some(Captured {
                uri: string(parts.first()).unwrap_or_default(),
                method: string(parts.get(1)).unwrap_or_default(),
                remote_addr: string(parts.get(2)),
                cookie: string(parts.get(3)),
                origin: string(parts.get(4)),
                since: string(parts.get(5)),
                mount: string(parts.get(6)),
            })
        }
        _ => None,
    };
    CAPTURED.with(|c| *c.borrow_mut() = captured);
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

/// The request ended: what was captured is forgotten.
pub(crate) fn request_end() {
    CAPTURED.with(|c| c.borrow_mut().take());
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
    let Some(request) = CAPTURED.with(|c| c.borrow_mut().take()) else {
        return Ok(Value::Null);
    };
    let path = request.uri.split('?').next().unwrap_or_default();
    if !candidate(path) {
        return Ok(Value::Null);
    }
    let path = match request.mount.as_deref().filter(|m| !m.is_empty()) {
        // speedyspec-server named the mount: the app's root is there, whatever WordPress's home is.
        Some(mount) => match mount_path(path, mount) {
            Some(path) => path,
            None => return Ok(Value::Null),
        },
        None => {
            let home = if call("function_exists", &[Value::Str("home_url".into())])
                .is_ok_and(|v| truthy(&v))
            {
                text_of(&call("home_url", &[])?)
            } else {
                String::new()
            };
            app_path(path, url_path(&home))
        }
    };
    let method = request.method.as_str();
    let reply = if let Some(endpoint) = match_gate_path(path) {
        let gate_request = GateRequest {
            method,
            cookie: request.cookie.as_deref(),
            since: request.since.as_deref(),
            // Sent, and empty: only speedyspec-server's own calls.
            from_server: request.remote_addr.as_deref() == Some(""),
        };
        gate::answer(&ports(), endpoint, &gate_request)
    } else if let Some(probe) = match_probe_path(path) {
        gate::probe(&ports(), probe, method)
    } else {
        return Ok(Value::Null);
    };
    send(
        &reply,
        method == "HEAD",
        &cors.response_headers(request.origin.as_deref()),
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

/// Test only: see `auth::soil`.
#[cfg(test)]
pub(crate) fn soil(dirty: bool) -> bool {
    if dirty {
        CAPTURED.with(|c| {
            *c.borrow_mut() = Some(Captured {
                uri: "/_speedyspec/session".into(),
                method: "GET".into(),
                remote_addr: None,
                cookie: None,
                origin: None,
                since: None,
                mount: None,
            })
        });
    }
    CAPTURED.with(|c| c.borrow().is_none())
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
