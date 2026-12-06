//! Replaying recorded scenarios against a site over HTTP: a scenario whose answer matches passes (its ignored
//! pointers aside), and one that differs fails with a report naming the JSON pointer that differs.

use std::io::{Read, Write};
use std::net::TcpListener;
use std::path::Path;
use std::sync::{Arc, Mutex};
use std::thread;

use speedyspec_admin_parity::replay::{Outcome, replay};
use speedyspec_admin_parity::scenario::{Mismatch, Scenario, load_dir};
use speedyspec_admin_parity::transport::HttpTarget;

/// A one-route admin API: `GET /wp-json/ss-admin-api/v1/session` answers 401 signed out (with a fresh nonce the
/// scenarios ignore); anything else 404. Serves `requests` connections, noting each request line.
fn serve(requests: usize) -> (String, Arc<Mutex<Vec<String>>>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap().to_string();
    let seen = Arc::new(Mutex::new(Vec::new()));
    let noted = Arc::clone(&seen);
    thread::spawn(move || {
        for stream in listener.incoming().take(requests) {
            let mut stream = stream.unwrap();
            let mut raw = Vec::new();
            let mut buf = [0u8; 4096];
            while !raw.windows(4).any(|w| w == b"\r\n\r\n") {
                let n = stream.read(&mut buf).unwrap();
                if n == 0 {
                    break;
                }
                raw.extend_from_slice(&buf[..n]);
            }
            let line = String::from_utf8_lossy(&raw)
                .lines()
                .next()
                .unwrap_or_default()
                .to_owned();
            let (status, body) = if line.starts_with("GET /wp-json/ss-admin-api/v1/session ") {
                (
                    "401 Unauthorized",
                    r#"{"code":"rest_not_logged_in","message":"You are not currently logged in.","data":{"status":401,"nonce":"fresh-nonce"}}"#,
                )
            } else {
                ("404 Not Found", r#"{"code":"rest_no_route"}"#)
            };
            noted.lock().unwrap().push(line);
            write!(
                stream,
                "HTTP/1.0 {status}\r\nContent-Type: application/json; charset=UTF-8\r\nContent-Length: {}\r\n\r\n{body}",
                body.len()
            )
            .unwrap();
        }
    });
    (format!("http://{addr}"), seen)
}

#[test]
fn match_passes_and_mismatch_names_the_pointer() {
    let files = load_dir(&Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/scenarios")).unwrap();
    assert_eq!(files.len(), 2);
    let (url, seen) = serve(files.len());
    let report = replay(&HttpTarget::new(&url).unwrap(), &files, None);

    let outcome = |name: &str| {
        report
            .outcomes
            .iter()
            .find(|o| o.name == name)
            .unwrap_or_else(|| panic!("no {name} in {report}"))
            .outcome
            .clone()
    };
    // The recorded nonce differs from the served one, but it is ignored.
    assert_eq!(
        outcome("session-get-signed-out"),
        Outcome::Passed,
        "{report}"
    );
    assert_eq!(
        outcome("session-get-wrong-code"),
        Outcome::Failed(vec![Mismatch {
            pointer: "/body/code".into(),
            expected: Some("rest_forbidden".into()),
            actual: Some("rest_not_logged_in".into()),
        }]),
        "{report}"
    );
    assert!(!report.passed());
    let text = report.to_string();
    assert!(
        text.contains(r#"/body/code: expected "rest_forbidden", got "rest_not_logged_in""#),
        "{text}"
    );
    // Both went to the admin API's namespace, not the reference's.
    let seen = seen.lock().unwrap();
    assert_eq!(seen.len(), 2);
    assert!(
        seen.iter()
            .all(|l| l == "GET /wp-json/ss-admin-api/v1/session HTTP/1.0"),
        "{seen:?}"
    );
}

#[test]
fn disabled_scenarios_are_skipped_with_their_note() {
    let mut files =
        load_dir(&Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/scenarios")).unwrap();
    for file in &mut files {
        file.scenario.enabled = false;
        file.scenario.note = Some("Authentication is not bound".into());
    }
    // Nothing is listening: a skipped scenario sends nothing.
    let report = replay(
        &HttpTarget::new("http://127.0.0.1:9").unwrap(),
        &files,
        None,
    );
    assert!(report.passed(), "{report}");
    assert!(
        report
            .outcomes
            .iter()
            .all(|o| o.outcome == Outcome::Skipped("Authentication is not bound".into()))
    );
}

/// Why a scenario may be disabled: an unbound area (phase 2's capitalised names, phase 8's lowercase ones), a gap of
/// the replay's stand-in app, or a network the stand-in is not.
const DISABLED_BECAUSE: &[&str] = &[
    "Authentication",
    "Screens",
    "Dependencies",
    "Nonces",
    "users",
    "membership",
    "signups",
    "sessions",
    "password-reset",
    "application-passwords",
    "passwords",
    "mail",
    "privacy",
    "language-packs",
    "posts",
    "screen",
    // A gap in the replay's stand-in app (`fixtures/apps/admin-api`), not an unbound area.
    "stand-in",
];

/// Whether a disabled scenario's note starts with what it waits for (`users: …`, `Authentication is not bound…`).
fn names_an_area(note: Option<&str>) -> bool {
    let first = note
        .unwrap_or_default()
        .split([':', ',', ' '])
        .next()
        .unwrap_or_default();
    DISABLED_BECAUSE.contains(&first)
}

/// Every route the inventory marks ported has its scenarios (shell, people), and every scenario file holds an
/// expectation. For each ported route and each of its methods:
/// - an enabled scenario, so the replay checks it;
/// - a signed-out and a signed-in scenario, each enabled or disabled with a note naming what it waits for.
///
/// No scenario is disabled without such a note.
#[test]
fn scenarios_cover_the_ported_routes() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let mut files = Vec::new();
    for dir in [
        "scenarios/shell",
        "scenarios/people",
        "scenarios/people/network",
    ] {
        files.extend(load_dir(&root.join(dir)).unwrap());
    }
    for file in &files {
        let s = &file.scenario;
        assert_ne!(s.expect.status, 0, "{}: nothing recorded", s.name);
        assert!(
            s.enabled || names_an_area(s.note.as_deref()),
            "{}: disabled without a note naming an area: {:?}",
            s.name,
            s.note
        );
    }
    let inventory: speedyspec_admin_parity::Inventory =
        serde_json::from_str(&std::fs::read_to_string(root.join("inventory.json")).unwrap())
            .unwrap();
    let ported: Vec<_> = inventory
        .routes
        .iter()
        .filter(|r| matches!(r.state, speedyspec_admin_parity::RouteState::Ported { .. }))
        .collect();
    assert!(!ported.is_empty());
    for route in ported {
        let of = |method: &str| -> Vec<&Scenario> {
            files
                .iter()
                .map(|f| &f.scenario)
                .filter(|s| s.route == route.path && s.method == method)
                .collect()
        };
        for method in &route.methods {
            assert!(
                of(method).iter().any(|s| s.enabled),
                "{method} {} has no enabled scenario",
                route.path
            );
        }
        // Signed in and out across the route's methods: a sign-in route (`POST /session`) has no signed-in POST.
        for signed_in in [false, true] {
            assert!(
                route
                    .methods
                    .iter()
                    .flat_map(|m| of(m))
                    .any(|s| s.user.is_some() == signed_in),
                "{} has no scenario {}",
                route.path,
                if signed_in { "signed in" } else { "signed out" }
            );
        }
    }
}

/// A scenario signed in as a user is sent with the user named in `X-Parity-User`, which the replay's admin API app
/// signs in; a signed-out one carries no such header.
#[test]
fn signed_in_scenarios_name_their_user() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    let seen = Arc::new(Mutex::new(Vec::new()));
    let noted = Arc::clone(&seen);
    thread::spawn(move || {
        for stream in listener.incoming().take(2) {
            let mut stream = stream.unwrap();
            let mut raw = Vec::new();
            let mut buf = [0u8; 4096];
            while !raw.windows(4).any(|w| w == b"\r\n\r\n") {
                let n = stream.read(&mut buf).unwrap();
                if n == 0 {
                    break;
                }
                raw.extend_from_slice(&buf[..n]);
            }
            let user = String::from_utf8_lossy(&raw)
                .lines()
                .find_map(|l| l.strip_prefix("X-Parity-User: ").map(str::to_owned));
            noted.lock().unwrap().push(user);
            let body = r#"{"code":"user_forbidden"}"#;
            write!(
                stream,
                "HTTP/1.0 403 Forbidden\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{body}",
                body.len()
            )
            .unwrap();
        }
    });
    let scenario =
        |name: &str, user: Option<&str>| speedyspec_admin_parity::scenario::ScenarioFile {
            path: format!("{name}.json").into(),
            scenario: serde_json::from_value(serde_json::json!({
                "name": name,
                "route": "/users/bulk",
                "method": "POST",
                "user": user,
                "expect": {"status": 403, "body": {"code": "user_forbidden"}}
            }))
            .unwrap(),
        };
    let files = [
        scenario("bulk-subscriber", Some("subscriber")),
        scenario("bulk-signed-out", None),
    ];
    let report = replay(&HttpTarget::new(&url).unwrap(), &files, None);
    assert!(report.passed(), "{report}");
    assert_eq!(
        *seen.lock().unwrap(),
        vec![Some("subscriber".to_owned()), None]
    );
}
