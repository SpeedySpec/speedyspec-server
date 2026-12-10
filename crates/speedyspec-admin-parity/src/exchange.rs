//! One scenario sent to one side and its answer observed: the request a scenario makes of stock WordPress or of
//! SpeedySpec, and the [`Recorded`] answer read back from the response and the recorder's trace.
//!
//! Patterns: Builder ([`build_request`]); Adapter ([`observe`]: a raw response and trace as a [`Recorded`], the
//! watched rows' snapshots diffed by [`row_changes`]).

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;
use std::sync::OnceLock;

use regex::Regex;
use serde_json::Value;

use crate::scenario::{
    ADMIN_NAMESPACE, MASKED, Mount, Projection, REFERENCE_NAMESPACE, Recorded, RowWatch, Scenario,
    fill_route,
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
    if !scenario.watch.rows.is_empty() {
        headers.push((
            "X-Parity-Watch-Rows".into(),
            serde_json::to_string(&scenario.watch.rows).map_err(|e| e.to_string())?,
        ));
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
        _ if !scenario.files.is_empty() => {
            let (content_type, bytes) = multipart(
                &body.map(|b| form_pairs(&b)).unwrap_or_default(),
                scenario,
                id,
            )?;
            headers.push(("Content-Type".into(), content_type));
            bytes
        }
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

/// A `multipart/form-data` body of `fields` and the scenario's files: its `Content-Type` and bytes. The boundary
/// holds the request id, which no part's bytes are expected to.
fn multipart(
    fields: &[(String, String)],
    scenario: &Scenario,
    id: &str,
) -> Result<(String, Vec<u8>), String> {
    let boundary = format!("parity-{id}");
    let mut out = Vec::new();
    for (name, value) in fields {
        out.extend_from_slice(
            format!(
                "--{boundary}\r\nContent-Disposition: form-data; name=\"{name}\"\r\n\r\n{value}\r\n"
            )
            .as_bytes(),
        );
    }
    for file in &scenario.files {
        out.extend_from_slice(
            format!(
                "--{boundary}\r\nContent-Disposition: form-data; name=\"{}\"; filename=\"{}\"\r\nContent-Type: {}\r\n\r\n",
                file.field, file.name, file.media_type
            )
            .as_bytes(),
        );
        out.extend_from_slice(&file.bytes()?);
        out.extend_from_slice(b"\r\n");
    }
    out.extend_from_slice(format!("--{boundary}--\r\n").as_bytes());
    Ok((format!("multipart/form-data; boundary={boundary}"), out))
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
    /// Each watched table's rows before the request and after it.
    #[serde(default)]
    pub rows: Vec<RowTrace>,
}

/// One watched table's rows as the recorder read them, before the request and after it.
#[derive(Clone, Debug, Default, serde::Deserialize)]
pub struct RowTrace {
    pub table: String,
    pub key: String,
    #[serde(default)]
    pub before: Vec<serde_json::Map<String, Value>>,
    #[serde(default)]
    pub after: Vec<serde_json::Map<String, Value>>,
}

/// The rows' changes the scenario watches, as sorted `row …` lines. A table the scenario does not watch is skipped.
pub fn row_changes(watch: &[RowWatch], rows: &[RowTrace]) -> Vec<String> {
    let mut lines = Vec::new();
    for trace in rows {
        let Some(watch) = watch
            .iter()
            .find(|w| w.table == trace.table && w.key == trace.key)
        else {
            continue;
        };
        let index = |rows: &[serde_json::Map<String, Value>]| -> BTreeMap<String, serde_json::Map<String, Value>> {
            rows.iter()
                .map(|row| (scalar(row.get(&trace.key).unwrap_or(&Value::Null)), row.clone()))
                .collect()
        };
        let (before, after) = (index(&trace.before), index(&trace.after));
        let value = |column: &str, value: &Value| -> String {
            if watch.masks(column) {
                Value::from(MASKED).to_string()
            } else {
                value.to_string()
            }
        };
        let ids: BTreeSet<&String> = before.keys().chain(after.keys()).collect();
        for id in ids {
            let row = format!("row {} {}={id}", trace.table, trace.key);
            match (before.get(id), after.get(id)) {
                (None, Some(new)) => {
                    lines.push(format!("{row} inserted"));
                    for (column, v) in new
                        .iter()
                        .filter(|(c, _)| **c != trace.key && watch.records(c))
                    {
                        lines.push(format!("{row} {column} = {}", value(column, v)));
                    }
                }
                (Some(_), None) => lines.push(format!("{row} deleted")),
                (Some(old), Some(new)) => {
                    let columns: BTreeSet<&String> = old
                        .keys()
                        .chain(new.keys())
                        .filter(|c| watch.records(c))
                        .collect();
                    for column in columns {
                        let now = new.get(column).unwrap_or(&Value::Null);
                        if old.get(column).unwrap_or(&Value::Null) != now {
                            lines.push(format!("{row} {column} = {}", value(column, now)));
                        }
                    }
                }
                (None, None) => {}
            }
        }
    }
    lines.sort();
    lines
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
        db_changes: trace
            .db_changes
            .iter()
            .cloned()
            .chain(row_changes(&scenario.watch.rows, &trace.rows))
            .collect(),
    }
}
