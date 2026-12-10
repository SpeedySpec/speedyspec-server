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
    "post-editing",
    "media",
    "uploads",
    "screen",
    "terms",
    "comments",
    "links",
    // No note starts with it yet: the terms list-table notes read `terms (…); then list-tables: …` until the terms
    // lane binds Terms, when they are re-headed `list-tables: …`.
    "list-tables",
    "dashboard",
    "community-events",
    "feeds",
    // A gap in the replay's stand-in app (`fixtures/apps/admin-api`), not an unbound area.
    "stand-in",
];

/// The scenario folders held to an enabled scenario per method and area-named notes (phase 2's shell, phase 8's people,
/// phase 7's content).
const STRICT_AREAS: &[&str] = &[
    "scenarios/shell",
    "scenarios/people",
    "scenarios/people/network",
    "scenarios/content/posts",
    "scenarios/content/media",
    "scenarios/content/terms",
    "scenarios/content/comments",
    "scenarios/content/links",
    "scenarios/content/dashboard",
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

/// Every scenario under `scenarios/<area>/` and `scenarios/<area>/<part>/`, for every area.
fn every_area_scenario(root: &Path) -> Vec<speedyspec_admin_parity::scenario::ScenarioFile> {
    let dirs = |dir: &Path| -> Vec<std::path::PathBuf> {
        let mut dirs: Vec<_> = std::fs::read_dir(dir)
            .unwrap()
            .map(|e| e.unwrap().path())
            .filter(|p| p.is_dir())
            .collect();
        dirs.sort();
        dirs
    };
    let areas: Vec<_> = dirs(&root.join("scenarios"))
        .into_iter()
        .flat_map(|area| std::iter::once(area.clone()).chain(dirs(&area)))
        .collect();
    assert!(!areas.is_empty());
    areas
        .iter()
        .flat_map(|dir| load_dir(dir).unwrap())
        .collect()
}

/// Every route the inventory marks ported has its scenarios, in whichever area's folder: for each of its methods, one
/// signed out and one as an administrator. Every scenario file holds an expectation, and a disabled one says
/// why. The shell and people scenarios hold to more: each of their routes' methods has an enabled scenario, and a
/// disabled one's note starts with what it waits for ([`names_an_area`]). Their signed-in scenario may be any user.
#[test]
fn scenarios_cover_the_ported_routes() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let files = every_area_scenario(root);
    let strict = |file: &speedyspec_admin_parity::scenario::ScenarioFile| {
        STRICT_AREAS
            .iter()
            .any(|area| file.path.parent().is_some_and(|dir| dir.ends_with(area)))
    };
    for file in &files {
        let s = &file.scenario;
        assert_ne!(s.expect.status, 0, "{}: nothing recorded", s.name);
        assert!(
            !strict(file) || s.enabled || names_an_area(s.note.as_deref()),
            "{}: disabled without a note naming an area: {:?}",
            s.name,
            s.note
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
        let of = |method: &str| -> Vec<&Scenario> {
            files
                .iter()
                .filter(|f| strict(f))
                .map(|f| &f.scenario)
                .filter(|s| s.route == route.path && s.method == method)
                .collect()
        };
        let held = route.methods.iter().any(|m| !of(m).is_empty());
        for method in &route.methods {
            assert!(
                !held || of(method).iter().any(|s| s.enabled),
                "{method} {} has no enabled scenario",
                route.path
            );
            // A people route any signed-in user may use is recorded as its least role (a subscriber), not as an
            // administrator.
            for user in [None, Some("administrator")] {
                let signed_in_will_do = held && user.is_some();
                assert!(
                    files.iter().any(|f| f.scenario.route == route.path
                        && &f.scenario.method == method
                        && (f.scenario.user.as_deref() == user
                            || signed_in_will_do && f.scenario.user.is_some())),
                    "{} has no {method} scenario for {user:?}",
                    route.path
                );
            }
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
