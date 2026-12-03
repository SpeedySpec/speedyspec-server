//! The gate's endpoints and the public probes, at the admin API app's root: `/ss-admin-api/v1/gate/{site,session,
//! changes}`, `/healthz`, `/readyz` and `/versionz`. They are not REST routes: nothing under the REST root
//! (`/wp-json/`, `?rest_route=`) is the gate, so a front only has to block the root paths.
//!
//! - `site`: whether WordPress is installed and in maintenance, for the server's gate.
//! - `session`: the visitor's JWT session token, from the carrier cookie only (`ss_admin_session_{COOKIEHASH}`), and
//!   the pages they can open. No cookie, any refused token, or `Authentication`/`SessionTokens` unbound: 401.
//! - `changes`: the users whose sessions changed since a cursor; only the server's own calls (no client address) get
//!   an answer, anyone else 404.
//! - `healthz` (live), `readyz` (the database answers) and `versionz` (the runtime's version through the
//!   `speedyspec_versionz` filter): public, `GET` and `HEAD` only.
//!
//! Every answer is JSON with `Cache-Control: no-store`; errors are WordPress's REST error shape.
//!
//! Patterns: Ports and Adapters (every read goes through [`ShellPorts`]; the dispatch in front of WordPress's REST
//! server, a Chain of Responsibility link, lives in `speedyspec-admin-php`).

use speedyspec_admin_contracts::{AdminError, AdminReply};
use speedyspec_operation_contracts::Value;
use speedyspec_wp_users_contracts::ChangeSet;

use crate::errors::{error, error_reply, failed, internal, not_logged_in};
use crate::session::carrier_cookie_name;
use crate::value::{hook_truthy, truthy};
use crate::{ShellPorts, page_components};

/// The gate protocol version the manifest names (`php.gate.version`).
pub const GATE_VERSION: u32 = 1;
/// The gate's site state.
pub const GATE_SITE_PATH: &str = "/ss-admin-api/v1/gate/site";
/// The gate's session check.
pub const GATE_SESSION_PATH: &str = "/ss-admin-api/v1/gate/session";
/// The gate's session changes (internal: the server's own calls only).
pub const GATE_CHANGES_PATH: &str = "/ss-admin-api/v1/gate/changes";
/// The liveness probe, answered by the worker before PHP.
pub const HEALTHZ_PATH: &str = "/healthz";
/// The readiness probe.
pub const READYZ_PATH: &str = "/readyz";
/// The version probe.
pub const VERSIONZ_PATH: &str = "/versionz";
/// The filter `/versionz`'s answer goes through (`apply_filters( 'speedyspec_versionz', $versions )`).
pub const VERSIONZ_FILTER: &str = "speedyspec_versionz";
/// How long after `$upgrading` maintenance lasts (`wp_is_maintenance_mode()`'s ten minutes).
pub const MAINTENANCE_WINDOW: i64 = 600;

/// One of the gate's endpoints.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GateEndpoint {
    Site,
    Session,
    Changes,
}

/// One of the public probes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Probe {
    Live,
    Ready,
    Version,
}

/// What the gate reads from its request.
#[derive(Clone, Copy, Debug)]
pub struct GateRequest<'a> {
    /// The request method, as sent.
    pub method: &'a str,
    /// The `Cookie` header.
    pub cookie: Option<&'a str>,
    /// `changes`' `since` query argument.
    pub since: Option<&'a str>,
    /// The request came from the server itself: `REMOTE_ADDR` is empty.
    pub from_server: bool,
}

/// `raw` is `path`, or `path` with one trailing `/`: exact and case-sensitive, never decoded or slash-merged.
fn is_path(raw: &str, path: &str) -> bool {
    raw == path || raw.strip_suffix('/') == Some(path)
}

/// The gate endpoint at `raw_path` (a request path, query cut off, as sent).
pub fn match_gate_path(raw_path: &str) -> Option<GateEndpoint> {
    [
        (GATE_SITE_PATH, GateEndpoint::Site),
        (GATE_SESSION_PATH, GateEndpoint::Session),
        (GATE_CHANGES_PATH, GateEndpoint::Changes),
    ]
    .into_iter()
    .find_map(|(path, endpoint)| is_path(raw_path, path).then_some(endpoint))
}

/// The probe at `raw_path`, matched as [`match_gate_path`] matches.
pub fn match_probe_path(raw_path: &str) -> Option<Probe> {
    [
        (HEALTHZ_PATH, Probe::Live),
        (READYZ_PATH, Probe::Ready),
        (VERSIONZ_PATH, Probe::Version),
    ]
    .into_iter()
    .find_map(|(path, probe)| is_path(raw_path, path).then_some(probe))
}

/// A JSON reply no cache keeps.
fn json(status: u16, body: Value) -> AdminReply {
    AdminReply {
        status,
        body,
        headers: vec![
            (
                "Content-Type".into(),
                "application/json; charset=UTF-8".into(),
            ),
            ("Cache-Control".into(), "no-store".into()),
        ],
    }
}

/// An error in WordPress's REST shape, as JSON no cache keeps.
fn refused(error: AdminError) -> AdminReply {
    let reply = error_reply(error);
    let mut answer = json(reply.status, reply.body);
    answer.headers.extend(reply.headers);
    answer
}

/// 405, with `Allow`.
fn method_not_allowed(message: String, allow: &str) -> AdminReply {
    let mut reply = refused(error("ss_admin_method_not_allowed", message, 405));
    reply.headers.push(("Allow".into(), allow.into()));
    reply
}

/// The answer of one of the gate's endpoints.
pub fn answer(ports: &ShellPorts, endpoint: GateEndpoint, request: &GateRequest<'_>) -> AdminReply {
    // Only the server's own calls know `changes` exists.
    if endpoint == GateEndpoint::Changes && !request.from_server {
        return refused(error(
            "rest_no_route",
            ports
                .helpers
                .translate("No route was found matching the URL and request method."),
            404,
        ));
    }
    if request.method != "GET" {
        let message = ports.helpers.translate("Method not allowed.");
        return method_not_allowed(message, "GET");
    }
    let answered = match endpoint {
        GateEndpoint::Site => site(ports),
        GateEndpoint::Session => session(ports, request),
        GateEndpoint::Changes => Ok(changes(ports, request.since.unwrap_or(""))),
    };
    let answered = match ports.helpers.take_failure() {
        Some(failure) => Err(failed(ports, failure)),
        None => answered,
    };
    answered.unwrap_or_else(refused)
}

/// `{"installed", "maintenance"}`: installed as `is_blog_installed()` decides (a `siteurl`), maintenance as
/// `wp_is_maintenance_mode()` does.
fn site(ports: &ShellPorts) -> Result<AdminReply, AdminError> {
    let siteurl = ports
        .options
        .get_option("siteurl", None)
        .map_err(|_| internal(ports))?;
    let maintenance = maintenance(ports)?;
    Ok(json(
        200,
        Value::map([
            ("installed", Value::Bool(hook_truthy(&siteurl))),
            ("maintenance", Value::Bool(maintenance)),
        ]),
    ))
}

/// `wp_is_maintenance_mode()`: `ABSPATH/.maintenance` with `$upgrading` less than ten minutes ago, then the
/// `enable_maintenance_mode` filter.
fn maintenance(ports: &ShellPorts) -> Result<bool, AdminError> {
    let Some(upgrading) = ports.helpers.maintenance_started() else {
        return Ok(false);
    };
    if ports.helpers.now().saturating_sub(upgrading) >= MAINTENANCE_WINDOW {
        return Ok(false);
    }
    let enabled = ports
        .hooks
        .apply_filters(
            "enable_maintenance_mode",
            &[Value::Bool(true), Value::Int(upgrading)],
        )
        .map_err(|failure| failed(ports, failure))?;
    Ok(truthy(&enabled))
}

/// The value of the cookie `name` in a `Cookie` header (the first, when it is sent twice, as PHP keeps it).
fn cookie_value<'a>(header: &'a str, name: &str) -> Option<&'a str> {
    header.split(';').find_map(|pair| {
        let (key, value) = pair.split_once('=')?;
        (key.trim() == name).then(|| value.trim())
    })
}

/// `{"user": {"id"}, "pages"}` for the carrier cookie's verified token; 401 for anything else.
fn session(ports: &ShellPorts, request: &GateRequest<'_>) -> Result<AdminReply, AdminError> {
    // Fails closed: without `Authentication` no token's session can be vouched for.
    let (Some(_), Some(tokens)) = (&ports.auth, &ports.tokens) else {
        return Err(not_logged_in(ports));
    };
    let name = carrier_cookie_name(ports);
    let token = request
        .cookie
        .and_then(|header| cookie_value(header, &name))
        .filter(|token| !token.is_empty())
        .ok_or_else(|| not_logged_in(ports))?;
    let user = tokens
        .verify(token)
        .ok()
        .map(|claims| claims.user)
        .filter(|user| user.0 > 0)
        .ok_or_else(|| not_logged_in(ports))?;
    let pages = page_components(ports, user)
        .into_iter()
        .map(Value::from)
        .collect();
    Ok(json(
        200,
        Value::map([
            ("user", Value::map([("id", Value::Int(user.0))])),
            ("pages", Value::List(pages)),
        ]),
    ))
}

/// `{"cursor", "users"}` or `{"cursor", "reset": true}`. An empty `since` is the current cursor and no users;
/// unbound, a reset at cursor `"0"` every time (the server then forgets every session).
fn changes(ports: &ShellPorts, since: &str) -> AdminReply {
    let Some(changes) = &ports.changes else {
        return json(
            200,
            Value::map([("cursor", Value::from("0")), ("reset", Value::Bool(true))]),
        );
    };
    let (cursor, set) = changes.since(since);
    let users = match set {
        _ if since.is_empty() => Vec::new(),
        ChangeSet::Reset => {
            return json(
                200,
                Value::map([
                    ("cursor", Value::from(cursor)),
                    ("reset", Value::Bool(true)),
                ]),
            );
        }
        ChangeSet::Users(users) => users.into_iter().map(|u| Value::Int(u.0)).collect(),
    };
    json(
        200,
        Value::map([
            ("cursor", Value::from(cursor)),
            ("users", Value::List(users)),
        ]),
    )
}

/// The answer of a probe: `GET` and `HEAD` only (the caller sends no body for `HEAD`).
pub fn probe(ports: &ShellPorts, probe: Probe, method: &str) -> AdminReply {
    if method != "GET" && method != "HEAD" {
        return method_not_allowed(ports.helpers.translate("Method not allowed."), "GET, HEAD");
    }
    match probe {
        Probe::Live => live(),
        Probe::Ready => ready(ports),
        Probe::Version => version(ports),
    }
}

/// `/healthz`: `{"status": "ok"}`.
pub fn live() -> AdminReply {
    json(200, Value::map([("status", Value::from("ok"))]))
}

/// `/readyz`: `{"status": "ok"}` when the database answers (`siteurl` reads without error, installed or not), else
/// 503 `{"status": "unavailable"}` with `Retry-After: 5`. Never a reason: the probe is public.
pub fn ready(ports: &ShellPorts) -> AdminReply {
    // The database itself, not a value WordPress may have cached or swallowed an error for.
    if ports.database.answers() && ports.options.get_option("siteurl", None).is_ok() {
        return live();
    }
    unready()
}

/// `/readyz`'s 503: `{"status": "unavailable"}`, `Retry-After: 5`, no reason.
pub fn unready() -> AdminReply {
    let mut reply = json(503, Value::map([("status", Value::from("unavailable"))]));
    reply.headers.push(("Retry-After".into(), "5".into()));
    reply
}

/// `raw_path` relative to the app's mount (`SPEEDYSPEC_MOUNT`, as speedyspec-server sends it: `/` or `/admin-api/`):
/// the mount's path, exactly and case-sensitively, removed from its start. `None` when the path is not under the
/// mount. An empty mount or `/` is the root: the path as it is.
pub fn mount_path<'a>(raw_path: &'a str, mount: &str) -> Option<&'a str> {
    let mount = mount.trim_end_matches('/');
    if mount.is_empty() {
        return Some(raw_path);
    }
    raw_path
        .strip_prefix(mount)
        .filter(|rest| rest.is_empty() || rest.starts_with('/'))
}

/// `/versionz`: `{"speedyspec": runtime_version}` through [`VERSIONZ_FILTER`]. A non-empty map of scalars answers
/// 200 with it; anything else (empty, `false`, `null`, a list, a nested value) 204 with no body.
pub fn version(ports: &ShellPorts) -> AdminReply {
    let versions = Value::map([("speedyspec", Value::from(ports.runtime_version))]);
    let filtered = match ports.hooks.apply_filters(VERSIONZ_FILTER, &[versions]) {
        Ok(filtered) => filtered,
        Err(failure) => return refused(failed(ports, failure)),
    };
    match filtered {
        Value::Map(map) if !map.is_empty() && map.values().all(scalar) => {
            json(200, Value::Map(map))
        }
        _ => AdminReply {
            status: 204,
            body: Value::Null,
            headers: vec![("Cache-Control".into(), "no-store".into())],
        },
    }
}

/// PHP's `is_scalar()`.
fn scalar(value: &Value) -> bool {
    matches!(
        value,
        Value::Bool(_) | Value::Int(_) | Value::Float(_) | Value::String(_)
    )
}

#[cfg(test)]
mod tests {
    use super::cookie_value;

    #[test]
    fn cookies() {
        assert_eq!(cookie_value("a=1; b=2", "b"), Some("2"));
        assert_eq!(cookie_value("a=1;b=2 ", "b"), Some("2"));
        assert_eq!(cookie_value("b=1; b=2", "b"), Some("1"));
        assert_eq!(cookie_value("ab=1", "b"), None);
        assert_eq!(cookie_value("b", "b"), None);
        assert_eq!(cookie_value("b=x=y", "b"), Some("x=y"));
    }
}
