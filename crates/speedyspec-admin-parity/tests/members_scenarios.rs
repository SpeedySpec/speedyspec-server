//! The members scenarios (`ss-admin-api/v1` only, written from the design): each is a design scenario, signed-out ones
//! are replayed, and the signed-in ones are recorded disabled with the reason until the harness can sign users in.

use std::path::Path;

use speedyspec_admin_parity::scenario::{Origin, load_dir};

#[test]
fn members_scenarios_are_design_scenarios() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let files = load_dir(&root.join("scenarios/members")).unwrap();
    assert!(files.len() >= 8);
    for file in &files {
        let s = &file.scenario;
        assert_eq!(s.origin, Origin::Design, "{}", s.name);
        assert_ne!(s.expect.status, 0, "{}", s.name);
        // Signed-in scenarios cannot be replayed yet: they say why.
        assert_eq!(
            s.enabled,
            s.user.is_none(),
            "{}: enabled only when signed out",
            s.name
        );
        assert!(
            s.enabled || s.note.is_some(),
            "{}: disabled, no note",
            s.name
        );
    }
    // Every management route has a signed-out scenario.
    for route in [
        ("/members", "GET"),
        ("/members", "POST"),
        ("/members/(?P<member>[1-9][0-9]*)", "GET"),
        ("/members/(?P<member>[1-9][0-9]*)", "PUT"),
        ("/members/(?P<member>[1-9][0-9]*)", "DELETE"),
        ("/members/(?P<member>[1-9][0-9]*)/grants", "GET"),
        (
            "/members/(?P<member>[1-9][0-9]*)/grants/(?P<user>[1-9][0-9]*)",
            "PUT",
        ),
        (
            "/members/(?P<member>[1-9][0-9]*)/grants/(?P<user>[1-9][0-9]*)",
            "DELETE",
        ),
    ] {
        assert!(
            files.iter().any(|f| f.scenario.route == route.0
                && f.scenario.method == route.1
                && f.scenario.user.is_none()
                && f.scenario.expect.status == 401),
            "no signed-out scenario for {route:?}"
        );
    }
}
