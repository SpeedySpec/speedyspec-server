//! The page registry, as WordPress's detached admin registry behaves: registering replaces by path, unregistering is
//! remembered, a duplicate help tab is refused, help tabs sort by priority then registration order.

use speedyspec_admin::MemoryPageRegistry;
use speedyspec_admin_contracts::{
    AdminContext, AdminPage, AdminPath, ComponentId, HelpTab, PageData, PageRegistry,
};

fn path(p: &str) -> AdminPath {
    AdminPath::new(p).unwrap()
}

fn page(p: &str, title: &str) -> AdminPage {
    AdminPage {
        path: path(p),
        title: title.into(),
        capability: "read".into(),
        capability_filter: None,
        component: ComponentId::new("core/upload").unwrap(),
        module: None,
        menu: None,
        menu_current: None,
        text_domains: vec![],
        script_translations: vec![],
        parts: vec![],
        data: PageData::None,
        writes: vec![],
        legacy_queries: vec![],
        screen_setup: None,
        screen_scripts: None,
        screen_render: None,
    }
}

fn tab(id: &str, priority: i64) -> HelpTab {
    HelpTab {
        id: id.into(),
        title: id.into(),
        content: String::new(),
        priority,
        context: AdminContext::Site,
    }
}

#[test]
fn register_replaces_same_path() {
    let r = MemoryPageRegistry::new();
    r.register(page("upload.php", "A")).unwrap();
    r.register(page("upload.php", "B")).unwrap();
    assert_eq!(r.get(&path("upload.php")).unwrap().title, "B");
    assert_eq!(r.pages().len(), 1);
}

#[test]
fn pages_keep_registration_order() {
    let r = MemoryPageRegistry::new();
    r.register(page("b.php", "B")).unwrap();
    r.register(page("a.php", "A")).unwrap();
    let titles: Vec<String> = r.pages().into_iter().map(|p| p.title).collect();
    assert_eq!(titles, ["B", "A"]);
}

#[test]
fn unregister_returns_presence() {
    let r = MemoryPageRegistry::new();
    r.register(page("upload.php", "A")).unwrap();
    assert!(r.unregister(&path("upload.php")));
    assert!(!r.unregister(&path("upload.php")));
    assert!(r.get(&path("upload.php")).is_none());
}

#[test]
fn unregister_is_remembered_until_registered_again() {
    let r = MemoryPageRegistry::new();
    assert!(!r.unregister(&path("edit.php")));
    assert!(r.was_unregistered(&path("edit.php")));
    r.register(page("edit.php", "Posts")).unwrap();
    assert!(!r.was_unregistered(&path("edit.php")));
}

#[test]
fn help_tabs_sorted_and_duplicates_refused() {
    let r = MemoryPageRegistry::new();
    let p = path("upload.php");
    assert!(r.add_help_tab(&p, tab("late", 20)));
    assert!(r.add_help_tab(&p, tab("early", 10)));
    assert!(r.add_help_tab(&p, tab("same", 10)));
    assert!(!r.add_help_tab(&p, tab("late", 5)));
    let ids: Vec<String> = r
        .help_tabs(&p, AdminContext::Site)
        .into_iter()
        .map(|t| t.id)
        .collect();
    assert_eq!(ids, ["early", "same", "late"]);
    assert!(r.help_tabs(&p, AdminContext::Network).is_empty());
    assert!(r.remove_help_tab(&p, "late", AdminContext::Site));
    assert!(!r.remove_help_tab(&p, "late", AdminContext::Site));
}

#[test]
fn help_sidebar_per_context() {
    let r = MemoryPageRegistry::new();
    let p = path("upload.php");
    r.set_help_sidebar(&p, "site".into(), AdminContext::Site);
    assert_eq!(
        r.help_sidebar(&p, AdminContext::Site).as_deref(),
        Some("site")
    );
    assert_eq!(r.help_sidebar(&p, AdminContext::User), None);
}
