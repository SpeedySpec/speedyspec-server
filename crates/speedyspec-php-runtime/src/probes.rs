//! The worker's pre-PHP chain (Chain of Responsibility): each link may answer a request before PHP starts, so the
//! answer never boots WordPress or touches the database; the first link that answers wins, and a request no link
//! answers goes to PHP. The admin API app's links: its CORS preflight ([`crate::preflight::PreflightChain`]), the
//! liveness probe ([`LiveProbe`], `/healthz`) and, with a native database, [`UnreadyProbe`] (`/readyz` while the
//! database does not answer). A public WordPress worker has no links: `/healthz` is WordPress's.
//!
//! Paths are matched relative to the app's mount (`SPEEDYSPEC_MOUNT`, which speedyspec-server sends; the root when
//! none is sent), as the server builds its probe calls (mount + path).

use std::rc::Rc;

use speedyspec_admin_contracts::AdminReply;
use speedyspec_admin_shell::DatabaseHealth;
use speedyspec_admin_shell::gate::{Probe, live, match_probe_path, mount_path, unready};
use speedyspec_operation_contracts::Value;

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

    use super::{BeforePhp, LiveProbe, UnreadyProbe};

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
}
