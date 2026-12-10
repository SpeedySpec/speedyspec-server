//! The connected-installations scenarios (`ss-admin-api/v1` only, written from the design and the Task 12-15 tests):
//! a member in My Sites, the admit route without a front proof, member addressing and read-only members. Replay
//! drives one hub worker with no front and no members, so each is recorded disabled with the reason.

use std::path::Path;

use speedyspec_admin_parity::scenario::{Origin, load_dir};

const NAMES: [&str; 13] = [
    "sites-member-installation-read-only",
    "sites-member-network-read-write",
    "member-admit-no-proof",
    "member-admit-no-proof-upper",
    "member-admit-no-proof-mixed",
    "member-addressing-member-path",
    "member-addressing-hub-blog",
    "member-addressing-hub-blog-cannot-address-a-blog",
    "member-addressing-network-blog",
    "member-network-blogs-admin-roots",
    "member-read-only-write-refused",
    "member-read-only-router",
    "member-read-only-no-grant-forbidden",
];

#[test]
fn connected_scenarios_are_recorded_design_scenarios() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let files = load_dir(&root.join("scenarios/members")).unwrap();
    for name in NAMES {
        let s = &files
            .iter()
            .find(|f| f.scenario.name == name)
            .unwrap_or_else(|| panic!("no scenario {name}"))
            .scenario;
        assert_eq!(s.origin, Origin::Design, "{name}");
        assert!(!s.enabled, "{name}: needs a front with members to replay");
        assert!(
            s.note.as_deref().is_some_and(|n| n.contains("Source:")),
            "{name}: no source in the note"
        );
    }
}

#[test]
fn admit_without_a_proof_is_a_plain_no_route_in_every_case() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let files = load_dir(&root.join("scenarios/members")).unwrap();
    let routes: Vec<&str> = files
        .iter()
        .filter(|f| f.scenario.name.starts_with("member-admit-no-proof"))
        .map(|f| f.scenario.route.as_str())
        .collect();
    for spelling in ["/sites/", "/SITES/", "/Sites/"] {
        assert!(routes.iter().any(|r| r.starts_with(spelling)), "{spelling}");
    }
    for file in files
        .iter()
        .filter(|f| f.scenario.name.starts_with("member-admit-no-proof"))
    {
        assert_eq!(file.scenario.expect.status, 404);
        assert_eq!(file.scenario.expect.body["code"], "rest_no_route");
    }
}

#[test]
fn routes_unbound_is_enabled_signed_out_and_replays_against_the_unbound_answer() {
    use std::io::{Read, Write};
    use std::net::TcpListener;
    use std::thread;

    use speedyspec_admin_parity::replay::{Outcome, replay};
    use speedyspec_admin_parity::transport::HttpTarget;

    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let files = load_dir(&root.join("scenarios/members")).unwrap();
    let file = files
        .into_iter()
        .find(|f| f.scenario.name == "member-routes-unbound")
        .unwrap();
    assert!(file.scenario.enabled && file.scenario.user.is_none());

    // A stand-in worker with no front key, answering as case_no_front says.
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    let server = thread::spawn(move || {
        let (mut stream, _) = listener.accept().unwrap();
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
            .unwrap()
            .to_owned();
        let body = r#"{"code":"rest_no_route","message":"No route was found matching the URL and request method.","data":{"status":404},"unavailable":["members"]}"#;
        write!(
            stream,
            "HTTP/1.0 404 Not Found\r\nContent-Type: application/json; charset=UTF-8\r\nContent-Length: {}\r\n\r\n{body}",
            body.len()
        )
        .unwrap();
        line
    });
    let report = replay(&HttpTarget::new(&url).unwrap(), &[file], None);
    assert_eq!(report.outcomes[0].outcome, Outcome::Passed, "{report}");
    assert_eq!(
        server.join().unwrap(),
        "GET /wp-json/ss-admin-api/v1/sites/12/posts HTTP/1.0"
    );
}

#[test]
fn token_scenarios_never_carry_a_secret_and_say_where_they_come_from() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let files = load_dir(&root.join("scenarios/members")).unwrap();
    let tokens: Vec<_> = files
        .iter()
        .filter(|f| f.scenario.name.starts_with("token"))
        .collect();
    assert!(tokens.len() >= 10, "{}", tokens.len());
    for file in tokens {
        let s = &file.scenario;
        let text = serde_json::to_string(s).unwrap();
        assert!(!text.contains("sst_"), "{}: holds a token secret", s.name);
        assert!(!s.enabled || s.user.is_none(), "{}", s.name);
        assert!(
            s.user.is_none() || s.note.as_deref().is_some_and(|n| n.contains("Source:")),
            "{}: no source in the note",
            s.name
        );
    }
}
