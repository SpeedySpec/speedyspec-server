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
