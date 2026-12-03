//! The admin API's CORS preflight, answered by the worker before PHP (Chain of Responsibility): a browser's
//! `OPTIONS` for an admin API path is answered from the worker's allow list without starting WordPress.
//!
//! A request that is not a CORS preflight (`OPTIONS` with `Access-Control-Request-Method`) goes to PHP at once. Each
//! link of [`PreflightChain`] decides whether a preflight is one it answers; the first that answers wins, and one no
//! link answers goes to PHP. Links: a REST route in `ss-admin-api/v1` (under the REST prefix, or `?rest_route=`), and
//! the root gate paths.

use speedyspec_admin::cors::CorsPolicy;

/// The worker environment variable naming the REST prefix (Ruling R4), and its default.
pub const REST_PREFIX_ENV: &str = "SPEEDYSPEC_REST_PREFIX";
pub const DEFAULT_REST_PREFIX: &str = "/wp-json/";
/// The admin gate's root paths: exactly these, as the gate dispatches them.
pub const GATE_PATHS: [&str; 2] = [
    "/ss-admin-api/v1/gate/site",
    "/ss-admin-api/v1/gate/session",
];

/// The parts of a request a preflight is decided on, from its FastCGI parameters.
pub struct Preflight<'a> {
    pub method: &'a str,
    pub origin: Option<&'a str>,
    pub request_method: &'a str,
    pub request_headers: &'a str,
    /// The request path, query cut off, as sent (not decoded).
    pub path: &'a str,
    pub query: &'a str,
}

impl<'a> Preflight<'a> {
    /// The request `params` describe.
    pub fn from_params(params: &'a [(String, String)]) -> Self {
        let param = |name: &str| {
            params
                .iter()
                .find(|(k, _)| k == name)
                .map(|(_, v)| v.as_str())
        };
        let uri = param("REQUEST_URI").unwrap_or("");
        let (path, uri_query) = uri.split_once('?').unwrap_or((uri, ""));
        Preflight {
            method: param("REQUEST_METHOD").unwrap_or(""),
            origin: param("HTTP_ORIGIN"),
            request_method: param("HTTP_ACCESS_CONTROL_REQUEST_METHOD").unwrap_or(""),
            request_headers: param("HTTP_ACCESS_CONTROL_REQUEST_HEADERS").unwrap_or(""),
            path,
            query: param("QUERY_STRING").unwrap_or(uri_query),
        }
    }
}

/// A preflight's answer: the status and headers.
pub type Answer = (u16, Vec<(String, String)>);

/// One link: `Some` answers the request, `None` passes it on.
trait Link {
    fn answer(&self, request: &Preflight<'_>, policy: &CorsPolicy) -> Option<Answer>;
}

/// Whether `route` (a REST route, leading slash optional) is in `ss-admin-api/v1`; routes match case-insensitively, as
/// in WordPress.
fn admin_route(route: &str) -> bool {
    let route = format!("/{}", route.trim_start_matches('/')).to_ascii_lowercase();
    let namespace = format!("/{}", speedyspec_admin_contracts::NAMESPACE);
    route
        .strip_prefix(&namespace)
        .is_some_and(|rest| rest.is_empty() || rest.starts_with('/'))
}

/// `%XX` and `+` decoded, as PHP decodes a query value.
fn query_decode(value: &str) -> String {
    let hex = |b: u8| (b as char).to_digit(16);
    let bytes = value.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        let escaped = bytes
            .get(i + 1..i + 3)
            .and_then(|pair| Some(hex(pair[0])? * 16 + hex(pair[1])?));
        match (bytes[i], escaped) {
            (b'+', _) => out.push(b' '),
            (b'%', Some(byte)) => {
                out.push(byte as u8);
                i += 2;
            }
            (b, _) => out.push(b),
        }
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// A REST route in `ss-admin-api/v1`: under the REST prefix, or named by `?rest_route=`.
struct AdminRestRoute {
    prefix: String,
}

impl Link for AdminRestRoute {
    fn answer(&self, request: &Preflight<'_>, policy: &CorsPolicy) -> Option<Answer> {
        let by_prefix = request
            .path
            .strip_prefix(self.prefix.as_str())
            .is_some_and(admin_route);
        let by_query = request.query.split('&').any(|pair| {
            let (key, value) = pair.split_once('=').unwrap_or((pair, ""));
            query_decode(key) == "rest_route" && admin_route(&query_decode(value))
        });
        if by_prefix || by_query {
            policy.preflight(
                request.origin,
                request.request_method,
                request.request_headers,
            )
        } else {
            None
        }
    }
}

/// Exactly one of the root gate paths ([`GATE_PATHS`]).
struct GatePath;

impl Link for GatePath {
    fn answer(&self, request: &Preflight<'_>, policy: &CorsPolicy) -> Option<Answer> {
        if GATE_PATHS.contains(&request.path) {
            policy.preflight(
                request.origin,
                request.request_method,
                request.request_headers,
            )
        } else {
            None
        }
    }
}

/// The admin API worker's preflight chain over its CORS policy.
pub struct PreflightChain {
    policy: CorsPolicy,
    links: Vec<Box<dyn Link>>,
}

impl PreflightChain {
    /// The chain for a worker with `env`: its allow list (`SPEEDYSPEC_ADMIN_ORIGINS`) and REST prefix
    /// ([`REST_PREFIX_ENV`], default [`DEFAULT_REST_PREFIX`]).
    pub fn new(policy: CorsPolicy, env: &[(String, String)]) -> Self {
        let prefix = env
            .iter()
            .find(|(k, _)| k == REST_PREFIX_ENV)
            .map_or(DEFAULT_REST_PREFIX, |(_, v)| v.as_str());
        let prefix = match prefix.trim_matches('/') {
            "" => "/".to_owned(),
            inner => format!("/{inner}/"),
        };
        PreflightChain {
            policy,
            links: vec![Box::new(AdminRestRoute { prefix }), Box::new(GatePath)],
        }
    }

    /// The answer for the request `params` describe, or `None` for PHP to serve it.
    pub fn answer(&self, params: &[(String, String)]) -> Option<Answer> {
        let request = Preflight::from_params(params);
        if request.method != "OPTIONS" || request.request_method.is_empty() {
            return None;
        }
        self.links
            .iter()
            .find_map(|link| link.answer(&request, &self.policy))
    }
}
