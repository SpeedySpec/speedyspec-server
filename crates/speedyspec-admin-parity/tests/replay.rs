//! Replaying recorded scenarios against a site over HTTP: a scenario whose answer matches passes (its ignored
//! pointers aside), and one that differs fails with a report naming the JSON pointer that differs.

use std::io::{Read, Write};
use std::net::TcpListener;
use std::path::Path;
use std::sync::{Arc, Mutex};
use std::thread;

use speedyspec_admin_parity::replay::{Outcome, replay};
use speedyspec_admin_parity::scenario::{Mismatch, load_dir};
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

/// Every scenario under `scenarios/<area>/`, for every area.
fn every_area_scenario(root: &Path) -> Vec<speedyspec_admin_parity::scenario::ScenarioFile> {
    let mut areas: Vec<_> = std::fs::read_dir(root.join("scenarios"))
        .unwrap()
        .map(|e| e.unwrap().path())
        .filter(|p| p.is_dir())
        .collect();
    areas.sort();
    assert!(!areas.is_empty());
    areas
        .iter()
        .flat_map(|dir| load_dir(dir).unwrap())
        .collect()
}

/// Every route the inventory marks ported has its scenarios, in whichever area's folder: one for each of its methods,
/// and one signed out and one as an administrator. Every scenario file holds an expectation, and a disabled one says
/// why.
#[test]
fn scenarios_cover_the_ported_routes() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let files = every_area_scenario(root);
    for file in &files {
        assert_ne!(
            file.scenario.expect.status, 0,
            "{}: nothing recorded",
            file.scenario.name
        );
        if !file.scenario.enabled {
            assert!(
                file.scenario.note.as_deref().is_some_and(|n| !n.is_empty()),
                "{}: disabled with no note",
                file.scenario.name
            );
        }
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
        for method in &route.methods {
            assert!(
                files
                    .iter()
                    .any(|f| f.scenario.route == route.path && &f.scenario.method == method),
                "{} has no scenario for {method}",
                route.path
            );
        }
        for user in [None, Some("administrator")] {
            assert!(
                files
                    .iter()
                    .any(|f| f.scenario.route == route.path && f.scenario.user.as_deref() == user),
                "{} has no scenario for {user:?}",
                route.path
            );
        }
    }
}
