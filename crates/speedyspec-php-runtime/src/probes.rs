//! The worker's pre-PHP chain (Chain of Responsibility): each link may answer a request before PHP starts, so the
//! answer never boots WordPress or touches the database; the first link that answers wins, and a request no link
//! answers goes to PHP. The admin API app's links: its CORS preflight ([`crate::preflight::PreflightChain`]), the
//! liveness probe ([`LiveProbe`], `/healthz`) and, with a native database, [`UnreadyProbe`] (`/readyz` while the
//! database does not answer). A public WordPress worker has no links: `/healthz` is WordPress's. A connected
//! installation's worker has one, [`MemberOnlyAdmin`]: anything but an `ss-admin-api/v1` REST path is 404.
//!
//! Paths are matched relative to the app's mount (`SPEEDYSPEC_MOUNT`, which speedyspec-server sends; the root when
//! none is sent), as the server builds its probe calls (mount + path).

use std::rc::Rc;

use speedyspec_admin_contracts::AdminReply;
use speedyspec_admin_shell::DatabaseHealth;
use speedyspec_admin_shell::gate::{Probe, live, match_probe_path, mount_path, unready};
use speedyspec_operation_contracts::Value;
use speedyspec_rest_php::in_admin_namespace;

use crate::preflight::{DEFAULT_REST_PREFIX, REST_PREFIX_ENV, query_decode};

/// An answer given before PHP: the status, the headers and the body.
pub struct EarlyAnswer {
    pub status: u16,
    pub headers: Vec<(String, String)>,
    pub body: Vec<u8>,
}

/// One link of the pre-PHP chain: `Some` answers the request its FastCGI `params` describe, `None` passes it on.
pub trait BeforePhp {
    fn answer(&self, params: &[(String, String)]) -> Option<EarlyAnswer>;
}

/// The first answer of `links`, in order.
pub fn first_answer(
    links: &[Box<dyn BeforePhp>],
    params: &[(String, String)],
) -> Option<EarlyAnswer> {
    links.iter().find_map(|link| link.answer(params))
}

fn param<'a>(params: &'a [(String, String)], name: &str) -> Option<&'a str> {
    params
        .iter()
        .find(|(k, _)| k == name)
        .map(|(_, v)| v.as_str())
}

/// `/healthz`, exactly (one optional trailing `/`, as the gate's paths are matched): `200 {"status":"ok"}` with
/// `Cache-Control: no-store`, for `GET` and `HEAD` (no body); any other method 405 with `Allow: GET, HEAD`. Not
/// filterable: no PHP runs.
pub struct LiveProbe;

/// The probe the request's path names, relative to the app's mount, and the request method.
fn probe_of(params: &[(String, String)]) -> Option<(Probe, &str)> {
    let uri = param(params, "REQUEST_URI").unwrap_or("");
    let path = uri.split('?').next().unwrap_or("");
    let path = mount_path(path, param(params, "SPEEDYSPEC_MOUNT").unwrap_or(""))?;
    let probe = match_probe_path(path)?;
    Some((probe, param(params, "REQUEST_METHOD").unwrap_or("")))
}

impl BeforePhp for LiveProbe {
    fn answer(&self, params: &[(String, String)]) -> Option<EarlyAnswer> {
        let (Probe::Live, method) = probe_of(params)? else {
            return None;
        };
        let reply = match method {
            "GET" | "HEAD" => live(),
            _ => method_not_allowed(),
        };
        Some(early(reply, method == "HEAD"))
    }
}

/// `/readyz` (`GET`, `HEAD`) while the native database does not answer: its 503, before PHP. WordPress would only
/// reach its database error page (a 500) before the PHP dispatch could answer. While the database answers, the request
/// goes on to PHP, which checks that WordPress loaded too.
pub struct UnreadyProbe(pub Rc<dyn DatabaseHealth>);

impl BeforePhp for UnreadyProbe {
    fn answer(&self, params: &[(String, String)]) -> Option<EarlyAnswer> {
        let (Probe::Ready, method @ ("GET" | "HEAD")) = probe_of(params)? else {
            return None;
        };
        (!self.0.answers()).then(|| early(unready(), method == "HEAD"))
    }
}

/// A connected installation's worker serves the admin API and nothing else: a request that is not a REST route in
/// `ss-admin-api/v1` (under the REST prefix, relative to the mount, or named by `?rest_route=`) answers WordPress's
/// 404 `rest_no_route` before PHP. The front sends a member only such requests, rewritten; this link is the member's
/// own guard. It fails closed: an encoded separator or dot, a dot segment, a `rest_route` PHP would read as an array
/// or under another spelling, or more than one `rest_route`, is 404 too. (A `rest_route` in a POST body is beyond
/// what the params show; WordPress serves it under the assertion's user and that user's own capabilities.)
pub struct MemberOnlyAdmin {
    /// The REST prefix, `/{prefix}/`.
    prefix: String,
}

impl MemberOnlyAdmin {
    /// The link for a worker with `env`: its REST prefix ([`REST_PREFIX_ENV`], default [`DEFAULT_REST_PREFIX`]).
    pub fn from_env(env: &[(String, String)]) -> Self {
        let prefix = env
            .iter()
            .rev()
            .find(|(k, _)| k == REST_PREFIX_ENV)
            .map_or(DEFAULT_REST_PREFIX, |(_, v)| v.as_str());
        let prefix = match prefix.trim_matches('/') {
            "" => "/".to_owned(),
            inner => format!("/{inner}/"),
        };
        MemberOnlyAdmin { prefix }
    }

    /// Whether the request `params` describe is a REST route in the admin namespace.
    fn admin_api(&self, params: &[(String, String)]) -> bool {
        let uri = param(params, "REQUEST_URI").unwrap_or("");
        let (path, uri_query) = uri.split_once('?').unwrap_or((uri, ""));
        let query = param(params, "QUERY_STRING").unwrap_or(uri_query);
        if has_encoded_separator(path) || has_dot_segment(path) {
            return false;
        }
        let Some(relative) = mount_path(path, param(params, "SPEEDYSPEC_MOUNT").unwrap_or(""))
        else {
            return false;
        };
        match rest_route(query) {
            RestRoute::Absent => relative
                .strip_prefix(self.prefix.as_str())
                .is_some_and(in_admin_namespace),
            RestRoute::One(route) => {
                in_admin_namespace(&route) && !has_dot_segment(&route) && !route.contains('\\')
            }
            RestRoute::Ambiguous => false,
        }
    }
}

impl BeforePhp for MemberOnlyAdmin {
    fn answer(&self, params: &[(String, String)]) -> Option<EarlyAnswer> {
        if self.admin_api(params) {
            return None;
        }
        let head = param(params, "REQUEST_METHOD") == Some("HEAD");
        Some(early(no_route(), head))
    }
}

/// What the query says of `rest_route`, as PHP's `$_GET` would read it.
enum RestRoute {
    Absent,
    /// Exactly one `rest_route` pair, decoded.
    One(String),
    /// An array, another spelling PHP would also call `rest_route`, or more than one pair.
    Ambiguous,
}

fn rest_route(query: &str) -> RestRoute {
    let mut found = RestRoute::Absent;
    for pair in query.split('&').filter(|pair| !pair.is_empty()) {
        let (key, value) = pair.split_once('=').unwrap_or((pair, ""));
        let decoded = query_decode(key);
        let name = decoded.trim_start_matches(' ');
        // PHP turns `.`, ` ` and an unclosed `[` into `_`: anything that might read as `rest_route` counts.
        if !name.replace(['.', ' ', '['], "_").starts_with("rest_route") {
            continue;
        }
        let exact = name.replace(['.', ' '], "_") == "rest_route";
        found = match (found, exact) {
            (RestRoute::Absent, true) => RestRoute::One(query_decode(value)),
            _ => RestRoute::Ambiguous,
        };
    }
    found
}

/// Whether `path` encodes a `/`, `.` or `\`, or has a raw `\`.
fn has_encoded_separator(path: &str) -> bool {
    let lower = path.to_ascii_lowercase();
    path.contains('\\') || ["%2f", "%2e", "%5c"].iter().any(|e| lower.contains(e))
}

/// Whether `path` has a `.` or `..` segment.
fn has_dot_segment(path: &str) -> bool {
    path.split('/')
        .any(|segment| segment == "." || segment == "..")
}

/// WordPress's 404 for a REST route it does not have, untranslated (no PHP is running to translate it).
fn no_route() -> AdminReply {
    AdminReply {
        status: 404,
        body: Value::map([
            ("code", Value::from("rest_no_route")),
            (
                "message",
                Value::from("No route was found matching the URL and request method."),
            ),
            ("data", Value::map([("status", Value::Int(404))])),
        ]),
        headers: vec![
            (
                "Content-Type".into(),
                "application/json; charset=UTF-8".into(),
            ),
            ("Cache-Control".into(), "no-store".into()),
        ],
    }
}

/// 405 before PHP: WordPress's REST error shape, untranslated (no PHP is running to translate it).
fn method_not_allowed() -> AdminReply {
    AdminReply {
        status: 405,
        body: Value::map([
            ("code", Value::from("ss_admin_method_not_allowed")),
            ("message", Value::from("Method not allowed.")),
            ("data", Value::map([("status", Value::Int(405))])),
        ]),
        headers: vec![
            (
                "Content-Type".into(),
                "application/json; charset=UTF-8".into(),
            ),
            ("Cache-Control".into(), "no-store".into()),
            ("Allow".into(), "GET, HEAD".into()),
        ],
    }
}

/// `reply` as bytes to send: its body as JSON, none for `HEAD`.
fn early(reply: AdminReply, head: bool) -> EarlyAnswer {
    let body = if head {
        Vec::new()
    } else {
        serde_json::to_vec(&json(&reply.body)).unwrap_or_default()
    };
    EarlyAnswer {
        status: reply.status,
        headers: reply.headers,
        body,
    }
}

/// A neutral value as JSON (the probes' replies hold maps, strings and integers).
fn json(value: &Value) -> serde_json::Value {
    match value {
        Value::Null => serde_json::Value::Null,
        Value::Bool(b) => (*b).into(),
        Value::Int(i) => (*i).into(),
        Value::Float(f) => (*f).into(),
        Value::String(s) => s.clone().into(),
        Value::List(items) => items.iter().map(json).collect(),
        Value::Map(map) => map.iter().map(|(k, v)| (k.clone(), json(v))).collect(),
        Value::Binary(_) | Value::DateTime(_) => serde_json::Value::Null,
    }
}

#[cfg(test)]
mod tests {
    use std::cell::Cell;
    use std::rc::Rc;

    use speedyspec_admin_shell::DatabaseHealth;

    use super::{BeforePhp, LiveProbe, MemberOnlyAdmin, UnreadyProbe};

    fn params(method: &str, uri: &str) -> Vec<(String, String)> {
        vec![
            ("REQUEST_METHOD".into(), method.into()),
            ("REQUEST_URI".into(), uri.into()),
        ]
    }

    fn mounted(method: &str, uri: &str, mount: &str) -> Vec<(String, String)> {
        let mut params = params(method, uri);
        params.push(("SPEEDYSPEC_MOUNT".into(), mount.into()));
        params
    }

    struct Database(Cell<bool>);

    impl DatabaseHealth for Database {
        fn answers(&self) -> bool {
            self.0.get()
        }
    }

    #[test]
    fn under_a_mount() {
        let ok = LiveProbe
            .answer(&mounted("GET", "/admin-api/healthz", "/admin-api/"))
            .unwrap();
        assert_eq!(ok.status, 200);
        assert!(
            LiveProbe
                .answer(&mounted("GET", "/healthz", "/admin-api/"))
                .is_none()
        );
        assert!(
            LiveProbe
                .answer(&mounted("GET", "/other/healthz", "/admin-api/"))
                .is_none()
        );
        assert_eq!(
            LiveProbe
                .answer(&mounted("GET", "/healthz", "/"))
                .unwrap()
                .status,
            200
        );
    }

    #[test]
    fn readyz_before_php_only_while_the_database_is_down() {
        let database = Rc::new(Database(Cell::new(true)));
        let probe = UnreadyProbe(database.clone());
        assert!(
            probe
                .answer(&mounted("GET", "/admin-api/readyz", "/admin-api/"))
                .is_none()
        );
        database.0.set(false);
        let down = probe
            .answer(&mounted("GET", "/admin-api/readyz", "/admin-api/"))
            .unwrap();
        assert_eq!(down.status, 503);
        assert_eq!(down.body, br#"{"status":"unavailable"}"#);
        assert!(down.headers.contains(&("Retry-After".into(), "5".into())));
        let head = probe.answer(&params("HEAD", "/readyz")).unwrap();
        assert_eq!((head.status, head.body.len()), (503, 0));
        // Other methods and paths: PHP's to answer.
        assert!(probe.answer(&params("POST", "/readyz")).is_none());
        assert!(probe.answer(&params("GET", "/healthz")).is_none());
        assert!(probe.answer(&params("GET", "/versionz")).is_none());
    }

    #[test]
    fn healthz_only() {
        let ok = LiveProbe.answer(&params("GET", "/healthz?x=1")).unwrap();
        assert_eq!(ok.status, 200);
        assert_eq!(ok.body, br#"{"status":"ok"}"#);
        assert!(
            ok.headers
                .contains(&("Cache-Control".into(), "no-store".into()))
        );
        let head = LiveProbe.answer(&params("HEAD", "/healthz/")).unwrap();
        assert_eq!((head.status, head.body.len()), (200, 0));
        let post = LiveProbe.answer(&params("POST", "/healthz")).unwrap();
        assert_eq!(post.status, 405);
        assert!(post.headers.contains(&("Allow".into(), "GET, HEAD".into())));
        for uri in [
            "/readyz",
            "/versionz",
            "/HEALTHZ",
            "//healthz",
            "/wp-json/healthz",
            "/healthz//",
        ] {
            assert!(LiveProbe.answer(&params("GET", uri)).is_none(), "{uri}");
        }
    }

    fn member(prefix: Option<&str>) -> MemberOnlyAdmin {
        let env: Vec<(String, String)> = prefix
            .map(|p| vec![("SPEEDYSPEC_REST_PREFIX".to_string(), p.to_string())])
            .unwrap_or_default();
        MemberOnlyAdmin::from_env(&env)
    }

    fn with_query(method: &str, uri: &str, query: &str) -> Vec<(String, String)> {
        let mut params = params(method, uri);
        params.push(("QUERY_STRING".into(), query.into()));
        params
    }

    #[test]
    fn a_member_worker_answers_only_admin_api_rest_paths() {
        let link = member(None);
        for (method, uri) in [
            ("GET", "/wp-json/ss-admin-api/v1/router"),
            ("GET", "/wp-json/ss-admin-api/v1"),
            ("POST", "/wp-json/ss-admin-api/v1/settings/general?x=1"),
            ("GET", "/wp-json/SS-Admin-API/v1/router"),
        ] {
            assert!(link.answer(&params(method, uri)).is_none(), "{uri}");
        }
        // `?rest_route=`, as PHP's `$_GET` reads it.
        for query in [
            "rest_route=/ss-admin-api/v1/router",
            "rest_route=%2Fss-admin-api%2Fv1%2Fsites",
            "x=1&rest.route=/ss-admin-api/v1/router",
        ] {
            let uri = format!("/index.php?{query}");
            assert!(
                link.answer(&with_query("GET", &uri, query)).is_none(),
                "{query}"
            );
        }
        // Everything else: 404 before PHP, the front end first of all.
        for uri in [
            "/",
            "/index.php",
            "/healthz",
            "/readyz",
            "/ss-admin-api/v1/gate/session",
            "/wp-admin/",
            "/wp-login.php",
            "/xmlrpc.php",
            "/wp-json/",
            "/wp-json/wp/v2/users",
            "/wp-json/ss-admin-api/v10/router",
            "/wp-json/ss-admin-api/v1x",
            "/wp-json/ss-admin-api/v1/../../wp/v2/users",
            "/wp-json/ss-admin-api/v1/%2e%2e/wp/v2/users",
            "/wp-json/ss-admin-api/v1%2Frouter",
            "/x/wp-json/ss-admin-api/v1/router",
        ] {
            let answer = link.answer(&params("GET", uri)).expect(uri);
            assert_eq!(answer.status, 404, "{uri}");
            assert!(
                String::from_utf8_lossy(&answer.body).contains("rest_no_route"),
                "{uri}"
            );
        }
        for query in [
            "rest_route=/wp/v2/users",
            "rest_route=/ss-admin-api/v1/router&rest_route=/wp/v2/users",
            "rest_route=/ss-admin-api/v1/router&rest.route=/wp/v2/users",
            "rest_route[]=/ss-admin-api/v1/router",
            "rest_route=/ss-admin-api/v1/../../wp/v2/users",
        ] {
            let uri = format!("/index.php?{query}");
            assert_eq!(
                link.answer(&with_query("GET", &uri, query))
                    .map(|a| a.status),
                Some(404),
                "{query}"
            );
        }
        // An admin path with a `rest_route` that is not the admin's: WordPress would serve the query's route.
        let query = "rest_route=/wp/v2/users";
        let uri = format!("/wp-json/ss-admin-api/v1/router?{query}");
        assert_eq!(
            link.answer(&with_query("GET", &uri, query))
                .map(|a| a.status),
            Some(404)
        );
    }

    #[test]
    fn a_member_worker_reads_its_rest_prefix_and_mount() {
        let link = member(Some("/api/"));
        assert!(
            link.answer(&params("GET", "/api/ss-admin-api/v1/router"))
                .is_none()
        );
        assert!(
            link.answer(&params("GET", "/wp-json/ss-admin-api/v1/router"))
                .is_some()
        );
        let link = member(None);
        assert!(
            link.answer(&mounted(
                "GET",
                "/site/wp-json/ss-admin-api/v1/router",
                "/site/"
            ))
            .is_none()
        );
        assert!(
            link.answer(&mounted("GET", "/wp-json/ss-admin-api/v1/router", "/site/"))
                .is_some()
        );
    }
}
