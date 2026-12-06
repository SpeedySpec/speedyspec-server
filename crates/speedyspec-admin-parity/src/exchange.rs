//! One scenario sent to one side and its answer observed: the request a scenario makes of stock WordPress or of
//! SpeedySpec, and the [`Recorded`] answer read back from the response and the recorder's trace.
//!
//! Patterns: Builder ([`build_request`]); Adapter ([`observe`]: a raw response and trace as a [`Recorded`]).

use std::path::Path;
use std::sync::OnceLock;

use regex::Regex;
use serde_json::Value;

use crate::scenario::{
    ADMIN_NAMESPACE, Mount, Projection, REFERENCE_NAMESPACE, Recorded, Scenario, fill_route,
};
use crate::transport::{Request, Response};

/// Which implementation a request goes to.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Side {
    /// Stock WordPress with `wp-admin/v1`.
    Reference,
    /// SpeedySpec's admin API worker, `ss-admin-api/v1`.
    Admin,
}

/// A signed-in user's credentials for requests: cookies, and the REST nonce.
#[derive(Clone, Debug, Default)]
pub struct Session {
    pub cookies: Vec<(String, String)>,
    pub rest_nonce: Option<String>,
}

impl Session {
    pub fn cookie_header(&self) -> Option<String> {
        (!self.cookies.is_empty()).then(|| {
            self.cookies
                .iter()
                .map(|(k, v)| format!("{k}={v}"))
                .collect::<Vec<_>>()
                .join("; ")
        })
    }
}

/// `%XX` for everything but unreserved characters, as forms and query strings are sent.
pub fn encode(text: &str) -> String {
    let mut out = String::new();
    for b in text.bytes() {
        if b.is_ascii_alphanumeric() || b"-_.~".contains(&b) {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

/// `pairs` as `a=1&b=2`.
pub fn encode_pairs(pairs: &[(String, String)]) -> String {
    pairs
        .iter()
        .map(|(k, v)| format!("{}={}", encode(k), encode(v)))
        .collect::<Vec<_>>()
        .join("&")
}

fn scalar(value: &Value) -> String {
    match value {
        Value::String(s) => s.clone(),
        Value::Null => String::new(),
        Value::Bool(true) => "1".into(),
        Value::Bool(false) => String::new(),
        other => other.to_string(),
    }
}

/// A form body from a JSON object (arrays as `name[]`).
fn form_pairs(body: &Value) -> Vec<(String, String)> {
    let mut pairs = Vec::new();
    if let Value::Object(fields) = body {
        for (name, value) in fields {
            match value {
                Value::Array(items) => {
                    pairs.extend(items.iter().map(|v| (format!("{name}[]"), scalar(v))))
                }
                other => pairs.push((name.clone(), scalar(other))),
            }
        }
    }
    pairs
}

/// The request `scenario` makes of `side`, with `id` as its trace id.
pub fn build_request(
    scenario: &Scenario,
    side: Side,
    id: &str,
    session: Option<&Session>,
) -> Result<Request, String> {
    let reference = scenario
        .reference
        .as_ref()
        .filter(|_| side == Side::Reference);
    let (method, path, query, body, rest) = match reference {
        Some(r) => (
            r.method.clone().unwrap_or_else(|| scenario.method.clone()),
            r.path.clone(),
            r.query.clone(),
            r.body.clone().or_else(|| scenario.body.clone()),
            false,
        ),
        None => {
            let namespace = match side {
                Side::Reference => REFERENCE_NAMESPACE,
                Side::Admin => ADMIN_NAMESPACE,
            };
            let route = fill_route(&scenario.route, &scenario.path_params)?;
            let path = match scenario.mount {
                Mount::Rest => format!("/wp-json/{namespace}{route}"),
                Mount::Root => format!("/{namespace}{route}"),
            };
            (
                scenario.method.clone(),
                path,
                scenario.query.clone(),
                scenario.body.clone(),
                scenario.mount == Mount::Rest,
            )
        }
    };
    let mut headers = scenario.headers.clone();
    headers.push(("X-Parity-Request".into(), id.to_owned()));
    for (name, list) in [
        ("X-Parity-Watch-Hooks", &scenario.watch.hooks),
        ("X-Parity-Watch-Options", &scenario.watch.options),
        ("X-Parity-Plugins", &scenario.plugins),
    ] {
        if !list.is_empty() {
            headers.push((name.into(), list.join(",")));
        }
    }
    if !scenario.setup.is_empty() {
        headers.push((
            "X-Parity-Setup".into(),
            serde_json::to_string(&scenario.setup).map_err(|e| e.to_string())?,
        ));
    }
    if let Some(session) = session {
        if let Some(cookie) = session.cookie_header() {
            headers.push(("Cookie".into(), cookie));
        }
        if let (true, Some(nonce)) = (rest, &session.rest_nonce) {
            headers.push(("X-WP-Nonce".into(), nonce.clone()));
        }
    }
    let body = match body {
        None => Vec::new(),
        Some(body) if scenario.form => {
            headers.push((
                "Content-Type".into(),
                "application/x-www-form-urlencoded".into(),
            ));
            encode_pairs(&form_pairs(&body)).into_bytes()
        }
        Some(body) => {
            headers.push(("Content-Type".into(), "application/json".into()));
            serde_json::to_vec(&body).map_err(|e| e.to_string())?
        }
    };
    Ok(Request {
        method,
        path,
        query: encode_pairs(&query),
        headers,
        body,
    })
}

/// What the recorder wrote for one request.
#[derive(Clone, Debug, Default, serde::Deserialize)]
pub struct Trace {
    #[serde(default)]
    pub hooks: Vec<String>,
    #[serde(default)]
    pub db_changes: Vec<String>,
    #[serde(default)]
    pub screen: Option<Value>,
}

/// The trace `id` in `dir`, removed once read; empty when there is none.
pub fn take_trace(dir: Option<&Path>, id: &str) -> Trace {
    let Some(dir) = dir else {
        return Trace::default();
    };
    let path = dir.join(format!("{id}.json"));
    let trace = std::fs::read_to_string(&path)
        .ok()
        .and_then(|t| serde_json::from_str(&t).ok())
        .unwrap_or_default();
    std::fs::remove_file(&path).ok();
    trace
}

/// `body` as JSON, or as a string when it is not JSON.
pub fn body_value(body: &[u8]) -> Value {
    serde_json::from_slice(body)
        .unwrap_or_else(|_| Value::String(String::from_utf8_lossy(body).into_owned()))
}

/// Nonces in printed forms (`name="_wpnonce" value="…"`) masked, since every request makes new ones.
fn mask_nonces(html: &str) -> String {
    static NONCE: OnceLock<Regex> = OnceLock::new();
    NONCE
        .get_or_init(|| {
            Regex::new(r#"(name="_wpnonce" value=")[0-9a-f]{10}(")"#).expect("a valid pattern")
        })
        .replace_all(html, "${1}{nonce}${2}")
        .into_owned()
}

fn handles(list: Option<&Value>, key: Option<&str>) -> Value {
    let items = list.and_then(Value::as_array).cloned().unwrap_or_default();
    Value::Array(
        items
            .into_iter()
            .map(|item| match key {
                Some(key) => item.get(key).cloned().unwrap_or(Value::Null),
                None => item,
            })
            .collect(),
    )
}

/// The path of an absolute `location` under the site's `wp-admin/`, else `location` unchanged.
fn admin_relative(location: &str) -> String {
    match location.find("/wp-admin/") {
        Some(at) => location[at + "/wp-admin/".len()..].to_owned(),
        None => location.to_owned(),
    }
}

/// The body as the scenario's projection reduces it.
fn project(scenario: &Scenario, side: Side, response: &Response, trace: &Trace) -> Value {
    let body = body_value(&response.body);
    match (scenario.project, side) {
        (Projection::None, _) => body,
        (Projection::Screen, Side::Reference) => {
            let screen = trace.screen.clone().unwrap_or(Value::Null);
            serde_json::json!({
                "body": mask_nonces(screen.get("body").and_then(Value::as_str).unwrap_or_default()),
                "scripts": handles(screen.get("scripts"), None),
                "styles": handles(screen.get("styles"), None),
            })
        }
        (Projection::Screen, Side::Admin) => serde_json::json!({
            "body": mask_nonces(body.get("body").and_then(Value::as_str).unwrap_or_default()),
            "scripts": handles(body.get("scripts"), Some("handle")),
            "styles": handles(body.get("styles"), Some("handle")),
        }),
        (Projection::Redirect, Side::Reference) => serde_json::json!({
            "redirect": response.header("Location").map(admin_relative),
        }),
        (Projection::Redirect, Side::Admin) => serde_json::json!({
            "redirect": body.get("redirect").cloned().unwrap_or(Value::Null),
        }),
    }
}

/// `response` (with `trace`) as the scenario records it. A projected answer records status 200 for a redirect, as
/// the admin API answers the redirect's target with 200.
pub fn observe(scenario: &Scenario, side: Side, response: &Response, trace: &Trace) -> Recorded {
    let status = match (scenario.project, side) {
        (Projection::Redirect, Side::Reference) if (300..400).contains(&response.status) => 200,
        _ => response.status,
    };
    Recorded {
        status,
        body: project(scenario, side, response, trace),
        headers: scenario
            .watch
            .headers
            .iter()
            .filter_map(|name| response.header(name).map(|v| (name.clone(), v.to_owned())))
            .collect(),
        hooks: trace.hooks.clone(),
        db_changes: trace.db_changes.clone(),
    }
}
