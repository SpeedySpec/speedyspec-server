//! The admin API's CORS preflight, answered by the worker before PHP (Chain of Responsibility): a browser's
//! `OPTIONS` for an admin API path is answered from the worker's allow list without starting WordPress.
//!
//! A request that is not a CORS preflight (`OPTIONS` with `Access-Control-Request-Method`) goes to PHP at once. Each
//! link of [`PreflightChain`] decides whether a preflight is one it answers; the first that answers wins, and one no
//! link answers goes to PHP. Links: a REST route in `ss-admin-api/v1` (under the REST prefix, or `?rest_route=`), and
//! the root gate paths.

use speedyspec_admin::cors::CorsPolicy;
use speedyspec_admin_shell::gate::{GateEndpoint, match_gate_path, mount_path};
use speedyspec_rest_php::in_admin_namespace;

use crate::probes::{BeforePhp, EarlyAnswer};

/// The worker environment variable naming the REST prefix (Ruling R4), and its default.
pub const REST_PREFIX_ENV: &str = "SPEEDYSPEC_REST_PREFIX";
pub const DEFAULT_REST_PREFIX: &str = "/wp-json/";

/// The parts of a request a preflight is decided on, from its FastCGI parameters.
pub struct Preflight<'a> {
    pub method: &'a str,
    pub origin: Option<&'a str>,
    pub request_method: &'a str,
    pub request_headers: &'a str,
    /// The request path, query cut off, as sent (not decoded), relative to the app's mount (`SPEEDYSPEC_MOUNT`) when
    /// it is under it.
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
        let path = mount_path(path, param("SPEEDYSPEC_MOUNT").unwrap_or("")).unwrap_or(path);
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

/// `%XX` and `+` decoded, as PHP decodes a query value.
pub(crate) fn query_decode(value: &str) -> String {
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
            .is_some_and(in_admin_namespace);
        // PHP's `$_GET`: `.` and ` ` in a key become `_`, and the last of a repeated key wins.
        let rest_route = request
            .query
            .rsplit('&')
            .filter_map(|pair| {
                let (key, value) = pair.split_once('=').unwrap_or((pair, ""));
                (query_decode(key).replace(['.', ' '], "_") == "rest_route")
                    .then(|| query_decode(value))
            })
            .next();
        let by_query = rest_route.as_deref().is_some_and(in_admin_namespace);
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

/// The root gate paths a browser calls, `site` and `session`, matched by the shell's [`match_gate_path`] as the gate
/// dispatches them (`changes` is the server's alone: no CORS).
struct GatePath;

impl Link for GatePath {
    fn answer(&self, request: &Preflight<'_>, policy: &CorsPolicy) -> Option<Answer> {
        let browser_path = matches!(
            match_gate_path(request.path),
            Some(GateEndpoint::Site | GateEndpoint::Session)
        );
        if browser_path {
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

impl BeforePhp for PreflightChain {
    fn answer(&self, params: &[(String, String)]) -> Option<EarlyAnswer> {
        PreflightChain::answer(self, params).map(|(status, headers)| EarlyAnswer {
            status,
            headers,
            body: Vec::new(),
        })
    }
}
