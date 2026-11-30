//! The route inventory reads wp-admin/v1's controllers: literal and rest_base routes, route maps, inherited settings
//! routes, WordPress's method constants; merging keeps what is ported and adds what is new.

use std::path::Path;

use speedyspec_admin_parity::{Inventory, InventoryRoute, RouteState, merge, scan_files};

fn fixtures() -> Vec<(String, String)> {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures");
    let mut files: Vec<(String, String)> = std::fs::read_dir(&dir)
        .unwrap()
        .map(|e| e.unwrap().path())
        .map(|p| {
            (
                p.file_name().unwrap().to_string_lossy().into_owned(),
                std::fs::read_to_string(&p).unwrap(),
            )
        })
        .collect();
    files.sort();
    files
}

fn find<'a>(inventory: &'a Inventory, path: &str) -> &'a InventoryRoute {
    inventory
        .routes
        .iter()
        .find(|r| r.path == path)
        .unwrap_or_else(|| panic!("no {path} in {:#?}", inventory.routes))
}

fn methods(route: &InventoryRoute) -> Vec<&str> {
    route.methods.iter().map(String::as_str).collect()
}

#[test]
fn rest_base_concat_and_constants() {
    let inventory = scan_files("abc123", &fixtures());
    assert_eq!(inventory.reference_commit, "abc123");
    let things = find(&inventory, "/things");
    assert_eq!(things.controller, "things");
    assert_eq!(methods(things), ["GET", "POST"]);
    assert_eq!(
        methods(find(&inventory, r"/things/(?P<id>[\d]+)")),
        ["POST", "PUT", "PATCH", "DELETE"]
    );
}

#[test]
fn literal_route_and_method_string() {
    let inventory = scan_files("abc123", &fixtures());
    assert_eq!(methods(find(&inventory, "/literal")), ["GET", "POST"]);
}

#[test]
fn route_map_array() {
    let inventory = scan_files("abc123", &fixtures());
    assert_eq!(methods(find(&inventory, "/plugins/activate")), ["POST"]);
    assert_eq!(methods(find(&inventory, "/plugins/recent")), ["DELETE"]);
}

#[test]
fn settings_routes_inherited() {
    let inventory = scan_files("abc123", &fixtures());
    assert_eq!(
        methods(find(&inventory, "/settings/general")),
        ["GET", "POST", "PUT", "PATCH"]
    );
    assert_eq!(
        methods(find(&inventory, "/settings/general/preview")),
        ["GET"]
    );
    assert_eq!(
        methods(find(&inventory, "/settings/all")),
        ["GET", "POST", "PUT", "PATCH"]
    );
    assert!(
        inventory.routes.iter().all(|r| !r.path.contains("{")),
        "abstract base routes listed: {:#?}",
        inventory.routes
    );
}

#[test]
fn everything_starts_pending() {
    let inventory = scan_files("abc123", &fixtures());
    assert!(
        inventory
            .routes
            .iter()
            .all(|r| r.state == RouteState::Pending)
    );
    assert_eq!(inventory.routes.len(), 14, "{:#?}", inventory.routes);
}

#[test]
fn merge_keeps_ported_and_adds_pending() {
    let mut previous = scan_files("old", &fixtures());
    previous.routes.retain(|r| r.path != "/literal");
    previous
        .routes
        .iter_mut()
        .find(|r| r.path == "/things")
        .unwrap()
        .state = RouteState::Ported {
        route: "ss-admin-api/things".into(),
    };
    previous.routes.push(InventoryRoute {
        controller: "gone".into(),
        path: "/gone".into(),
        methods: vec!["GET".into()],
        state: RouteState::Pending,
    });
    let merged = merge(&previous, scan_files("new", &fixtures()));
    assert_eq!(merged.reference_commit, "new");
    assert_eq!(
        find(&merged, "/things").state,
        RouteState::Ported {
            route: "ss-admin-api/things".into()
        }
    );
    assert_eq!(find(&merged, "/literal").state, RouteState::Pending);
    assert_eq!(find(&merged, "/gone").state, RouteState::Removed);
}

#[test]
fn json_round_trip() {
    let inventory = scan_files("abc123", &fixtures());
    let text = serde_json::to_string_pretty(&inventory).unwrap();
    let back: Inventory = serde_json::from_str(&text).unwrap();
    assert_eq!(back, inventory);
}

#[test]
fn helper_methods_and_local_path_variable() {
    let inventory = scan_files("abc123", &fixtures());
    assert_eq!(methods(find(&inventory, "/people/bulk")), ["POST"]);
    assert_eq!(
        methods(find(&inventory, r"/people/(?P<id>[\d]+)")),
        ["POST"]
    );
    assert_eq!(
        methods(find(&inventory, r"/people/(?P<id>[\d]+)/sessions")),
        ["DELETE"]
    );
    assert_eq!(
        methods(find(&inventory, "/application-passwords/authorize")),
        ["POST"]
    );
}

#[test]
fn map_with_methods_in_definition() {
    let inventory = scan_files("abc123", &fixtures());
    assert_eq!(methods(find(&inventory, "/themes/activate")), ["POST"]);
    assert_eq!(methods(find(&inventory, "/themes/delete")), ["POST"]);
}
