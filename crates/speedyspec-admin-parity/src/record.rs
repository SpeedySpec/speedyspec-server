//! Recording: each scenario sent to stock WordPress with `wp-admin/v1` (at the pinned reference, in Docker), its
//! answer written back as the scenario's `expect`, scrubbed (see [`scrubbed`]). Scenarios written from the design (no
//! stock counterpart) are left as they are.
//!
//! The recording site loads `fixtures/mu-plugins/parity-recorder.php`, which writes each request's watched hooks,
//! option changes, rendered screen and watched tables' rows (before and after) to the trace directory; without one,
//! those record empty.

use std::path::{Path, PathBuf};
use std::sync::OnceLock;

use regex::Regex;
use serde_json::Value;

use crate::exchange::{Session, Side, build_request, encode_pairs, observe, take_trace};
use crate::scenario::{Origin, Scenario, load_dir, save, scrubbed};
use crate::transport::{Request, Response, Target};

/// The stock site's test user, signed in for scenarios with a `user`.
#[derive(Clone, Debug)]
pub struct Credentials {
    pub username: String,
    pub password: String,
}

impl Credentials {
    /// Who signs in for a scenario's `user`: `administrator` is this user; any other is the seeded user of that login
    /// (`editor`, `subscriber`), with the same password.
    pub fn of(&self, user: &str) -> Credentials {
        if user == "administrator" {
            return self.clone();
        }
        Credentials {
            username: user.to_owned(),
            password: self.password.clone(),
        }
    }
}

/// What a recording did with each scenario.
#[derive(Clone, Debug, Default)]
pub struct RecordReport {
    pub recorded: Vec<String>,
    /// Written from the design, not recorded.
    pub kept: Vec<String>,
}

/// Records every scenario in `dir` against `target`.
pub fn record_dir(
    target: &dyn Target,
    dir: &Path,
    trace_dir: Option<&Path>,
    credentials: &Credentials,
) -> Result<RecordReport, String> {
    let mut report = RecordReport::default();
    for (n, file) in load_dir(dir)?.into_iter().enumerate() {
        let mut scenario = file.scenario;
        if scenario.origin == Origin::Design {
            report.kept.push(scenario.name);
            continue;
        }
        // A session of its own for each scenario, so one that signs out leaves the others signed in.
        let session = match &scenario.user {
            None => None,
            Some(user) => Some(sign_in(target, &credentials.of(user))?),
        };
        let signed_in = session.as_ref();
        let id = format!("record-{n}-{}", std::process::id());
        let mut sendable = scenario.clone();
        if let Some(session) = signed_in {
            fill_nonces(target, session, &mut sendable)?;
        }
        let request = build_request(&sendable, Side::Reference, &id, signed_in)?;
        let response = target
            .send(&request)
            .map_err(|e| format!("{}: {e}", scenario.name))?;
        let trace = take_trace(trace_dir, &id);
        let observed = observe(&scenario, Side::Reference, &response, &trace);
        scenario.expect = scrubbed(&observed, &scenario.ignore, &scenario.mask)
            .map_err(|e| format!("{}: {e}", scenario.name))?;
        save(&file.path, &scenario)?;
        report.recorded.push(scenario.name);
    }
    Ok(report)
}

/// `name=value` of each `Set-Cookie` that sets a value.
fn set_cookies(response: &Response) -> Vec<(String, String)> {
    response
        .headers_named("Set-Cookie")
        .filter_map(|c| {
            let pair = c.split(';').next()?;
            let (k, v) = pair.split_once('=')?;
            (!v.is_empty() && v != "deleted").then(|| (k.trim().to_owned(), v.trim().to_owned()))
        })
        .collect()
}

/// Signs in on `wp-login.php` and asks for a REST nonce.
pub fn sign_in(target: &dyn Target, credentials: &Credentials) -> Result<Session, String> {
    let test_cookie = (
        "wordpress_test_cookie".to_owned(),
        "WP%20Cookie%20check".to_owned(),
    );
    let body = encode_pairs(&[
        ("log".into(), credentials.username.clone()),
        ("pwd".into(), credentials.password.clone()),
        ("testcookie".into(), "1".into()),
    ]);
    let response = target.send(&Request {
        method: "POST".into(),
        path: "/wp-login.php".into(),
        query: String::new(),
        headers: vec![
            (
                "Content-Type".into(),
                "application/x-www-form-urlencoded".into(),
            ),
            (
                "Cookie".into(),
                format!("{}={}", test_cookie.0, test_cookie.1),
            ),
        ],
        body: body.into_bytes(),
    })?;
    let mut cookies = vec![test_cookie];
    cookies.extend(set_cookies(&response));
    if !cookies
        .iter()
        .any(|(k, _)| k.starts_with("wordpress_logged_in_"))
    {
        return Err(format!(
            "signing in as {} failed: {} with no sign-in cookie",
            credentials.username, response.status
        ));
    }
    let mut session = Session {
        cookies,
        rest_nonce: None,
    };
    let nonce = get_text(
        target,
        &session,
        "/wp-admin/admin-ajax.php",
        "action=rest-nonce",
    )?;
    session.rest_nonce = Some(nonce);
    Ok(session)
}

fn get_text(
    target: &dyn Target,
    session: &Session,
    path: &str,
    query: &str,
) -> Result<String, String> {
    let response = target.send(&Request {
        method: "GET".into(),
        path: path.into(),
        query: query.into(),
        headers: session
            .cookie_header()
            .map(|c| vec![("Cookie".into(), c)])
            .unwrap_or_default(),
        body: Vec::new(),
    })?;
    let text = String::from_utf8_lossy(&response.body).trim().to_owned();
    if response.status != 200 || text.is_empty() || text.len() > 64 {
        return Err(format!("{path}?{query}: {} {text:.200}", response.status));
    }
    Ok(text)
}

/// Replaces each `"{nonce:<action>}"` string in the bodies with a nonce for `<action>`, from the recorder's
/// `?parity_nonce=` answer.
fn fill_nonces(
    target: &dyn Target,
    session: &Session,
    scenario: &mut Scenario,
) -> Result<(), String> {
    let fill = |value: &mut Value| -> Result<(), String> { fill_value(target, session, value) };
    if let Some(body) = scenario.body.as_mut() {
        fill(body)?;
    }
    if let Some(body) = scenario.reference.as_mut().and_then(|r| r.body.as_mut()) {
        fill(body)?;
    }
    Ok(())
}

fn fill_value(target: &dyn Target, session: &Session, value: &mut Value) -> Result<(), String> {
    // The action travels in the recorder's query unencoded, so it is kept to `[A-Za-z0-9_-]`: `.` and `/` are written
    // `-DOT-` and `-SLASH-`, and the recorder maps them back (see `Scenario::body`).
    static NONCE: OnceLock<Regex> = OnceLock::new();
    let re =
        NONCE.get_or_init(|| Regex::new(r"^\{nonce:([A-Za-z0-9_-]+)\}$").expect("a valid pattern"));
    match value {
        Value::String(text) => {
            if let Some(c) = re.captures(text) {
                let query = format!("parity_nonce={}", &c[1]);
                *text = get_text(target, session, "/", &query)?;
            }
        }
        Value::Array(items) => {
            for item in items {
                fill_value(target, session, item)?;
            }
        }
        Value::Object(fields) => {
            for item in fields.values_mut() {
                fill_value(target, session, item)?;
            }
        }
        _ => {}
    }
    Ok(())
}

/// The trace directory from `PARITY_TRACE_DIR`, when set.
pub fn trace_dir_from_env() -> Option<PathBuf> {
    std::env::var_os("PARITY_TRACE_DIR")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
}
