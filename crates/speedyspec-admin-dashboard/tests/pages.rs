//! The Dashboard pages: the registrar registers `index.php`, `network/index.php` and `user/index.php` as
//! `_wp_admin_register_core_pages()` does (core-pages.php), so `check_dashboard()` finds them in the worker, and each
//! page's data is `_wp_admin_dashboard_page_data()`: the Dashboard of the request's context and path.

mod support;

use std::rc::Rc;

use speedyspec_admin::MemoryRouteRegistry;
use speedyspec_admin_contracts::{AdminPath, PageData, PageRegistry};
use speedyspec_admin_dashboard::dashboard_registrar;
use speedyspec_operation_contracts::Value;
use support::fakes::{World, call, s};

fn page_of(world: &World, path: &str) -> speedyspec_admin_contracts::AdminPage {
    world
        .pages
        .get(&AdminPath::new(path).unwrap())
        .unwrap_or_else(|| panic!("{path} is not registered"))
}

fn registered(world: &Rc<World>) {
    dashboard_registrar(world.factory())(world.pages.as_ref(), &MemoryRouteRegistry::new());
}

#[test]
fn the_three_dashboards_are_registered() {
    let world = Rc::new(World::with_types());
    registered(&world);
    let parts = |page: &speedyspec_admin_contracts::AdminPage| -> Vec<String> {
        page.parts.iter().map(|p| p.as_str().to_owned()).collect()
    };
    let site = page_of(&world, "index.php");
    assert_eq!(site.capability, "read");
    assert_eq!(site.component.as_str(), "core/dashboard");
    assert_eq!(site.title, "Dashboard");
    assert_eq!(site.text_domains, ["default"]);
    assert_eq!(
        site.script_translations,
        ["postbox", "dashboard", "site-health"]
    );
    assert_eq!(site.legacy_queries, [("edit".to_owned(), None)]);
    assert_eq!(
        parts(&site),
        [
            "core/dashboard-welcome",
            "core/dashboard-browser-nag",
            "core/dashboard-php-nag",
            "core/dashboard-site-health",
            "core/dashboard-at-a-glance",
            "core/dashboard-activity",
            "core/dashboard-recent-comments",
            "core/dashboard-quick-draft",
            "core/dashboard-events-news",
        ]
    );
    assert!(matches!(site.data, PageData::Source(_)));
    let network = page_of(&world, "network/index.php");
    assert_eq!(network.capability, "manage_network");
    assert_eq!(
        parts(&network).last().map(String::as_str),
        Some("core/dashboard-network-right-now")
    );
    assert_eq!(network.parts.len(), 10);
    assert_eq!(page_of(&world, "user/index.php").capability, "exist");
}

/// A Dashboard PHP unregistered (`unregister_admin_page()`) stays unregistered, as core skips it.
#[test]
fn an_unregistered_dashboard_is_skipped() {
    let world = Rc::new(World::with_types());
    world
        .pages
        .unregister(&AdminPath::new("user/index.php").unwrap());
    registered(&world);
    assert!(
        world
            .pages
            .get(&AdminPath::new("user/index.php").unwrap())
            .is_none()
    );
    assert_eq!(page_of(&world, "index.php").capability, "read");
}

/// The page's data is the Dashboard of the request's `context`, `site` when it is not one.
#[test]
fn page_data_is_the_dashboard_of_the_context() {
    let world = World::with_types();
    world.multisite.set(true);
    world.identity.allow(&["read", "manage_network", "exist"]);
    world.bind(&["dashboard"]);
    let world = Rc::new(world);
    registered(&world);
    let data = |path: &str, query: &[(&str, Value)]| {
        let PageData::Source(source) = page_of(&world, path).data else {
            panic!("no data source")
        };
        let reply = source
            .data(&call(Value::map(Vec::<(&str, Value)>::new()), query, &[]))
            .expect("the page data");
        assert_eq!(reply.status, 200);
        reply.body
    };
    let field = |body: &Value, key: &str| match body {
        Value::Map(map) => map.get(key).cloned(),
        other => panic!("not a map: {other:?}"),
    };
    let site = data("index.php", &[("path", s("index.php"))]);
    assert_eq!(field(&site, "context"), Some(s("site")));
    assert_eq!(field(&site, "screen"), Some(s("dashboard")));
    let network = data("network/index.php", &[("context", s("network"))]);
    assert_eq!(field(&network, "screen"), Some(s("dashboard-network")));
    let unknown = data("index.php", &[("context", Value::Int(3))]);
    assert_eq!(field(&unknown, "context"), Some(s("site")));
}
