//! The menu builder: registered pages and classic sources merge by path (later wins) as the router's
//! `merge_pages_into_menu()` merges them, entries the user lacks the capability for are pruned, and the classic order
//! is kept.

use std::rc::Rc;

use speedyspec_admin::{MemoryPageRegistry, MenuBuilder, PagesMenuSource};
use speedyspec_admin_contracts::{
    AdminError, AdminPage, AdminPath, ContractId, MenuEntry, MenuPlacement, MenuSource, PageData,
    PageRegistry,
};
use speedyspec_operation::identity::MemoryIdentity;

fn path(p: &str) -> AdminPath {
    AdminPath::new(p).unwrap()
}

fn identity() -> Rc<MemoryIdentity> {
    Rc::new(
        MemoryIdentity::new()
            .grant(1, "read")
            .grant(1, "manage_options"),
    )
}

fn page(p: &str, cap: &str, parent: Option<&str>, position: Option<f64>) -> AdminPage {
    AdminPage {
        path: path(p),
        title: p.into(),
        capability: cap.into(),
        capability_filter: None,
        component: ContractId::new("core/x").unwrap(),
        module: None,
        menu: Some(MenuPlacement {
            parent: parent.map(path),
            label: p.into(),
            icon: None,
            position,
            current: None,
        }),
        text_domains: vec![],
        script_translations: vec![],
        parts: vec![],
        data: PageData::None,
        writes: vec![],
        legacy_queries: vec![],
        screen_setup: None,
        screen_scripts: None,
    }
}

fn entry(
    p: &str,
    label: &str,
    cap: &str,
    position: Option<f64>,
    children: Vec<MenuEntry>,
) -> MenuEntry {
    MenuEntry {
        path: path(p),
        label: label.into(),
        icon: None,
        count: None,
        capability: cap.into(),
        position,
        children,
    }
}

struct Fixed(Vec<MenuEntry>);
impl MenuSource for Fixed {
    fn entries(&self, _: Option<u64>) -> Result<Vec<MenuEntry>, AdminError> {
        Ok(self.0.clone())
    }
}

fn paths(entries: &[MenuEntry]) -> Vec<&str> {
    entries.iter().map(|e| e.path.as_str()).collect()
}

#[test]
fn pages_become_menu() {
    let pages = Rc::new(MemoryPageRegistry::new());
    pages
        .register(page("index.php", "read", None, Some(2.0)))
        .unwrap();
    pages
        .register(page(
            "options-general.php",
            "manage_options",
            None,
            Some(80.0),
        ))
        .unwrap();
    pages
        .register(page(
            "options-writing.php",
            "manage_options",
            Some("options-general.php"),
            None,
        ))
        .unwrap();
    pages
        .register({
            let mut p = page("hidden.php", "read", None, None);
            p.menu = None;
            p
        })
        .unwrap();
    let menu = MenuBuilder::new(vec![Rc::new(PagesMenuSource::new(pages))], identity())
        .build(Some(1))
        .unwrap();
    assert_eq!(paths(&menu.0), ["index.php", "options-general.php"]);
    assert_eq!(paths(&menu.0[1].children), ["options-writing.php"]);
}

#[test]
fn later_source_wins() {
    let classic = Fixed(vec![entry(
        "upload.php",
        "Media (classic)",
        "read",
        Some(10.0),
        vec![],
    )]);
    let native = Fixed(vec![entry(
        "upload.php",
        "Media",
        "read",
        Some(10.0),
        vec![],
    )]);
    let menu = MenuBuilder::new(vec![Rc::new(classic), Rc::new(native)], identity())
        .build(Some(1))
        .unwrap();
    assert_eq!(menu.0.len(), 1);
    assert_eq!(menu.0[0].label, "Media");
}

#[test]
fn children_merge_by_path() {
    let classic = Fixed(vec![entry(
        "tools.php",
        "Tools",
        "read",
        None,
        vec![
            entry("import.php", "Import", "read", None, vec![]),
            entry("admin.php?page=acme", "Acme", "read", None, vec![]),
        ],
    )]);
    let native = Fixed(vec![entry(
        "tools.php",
        "Tools",
        "read",
        None,
        vec![entry("import.php", "Import (native)", "read", None, vec![])],
    )]);
    let menu = MenuBuilder::new(vec![Rc::new(classic), Rc::new(native)], identity())
        .build(Some(1))
        .unwrap();
    let children = &menu.0[0].children;
    assert_eq!(paths(children), ["import.php", "admin.php?page=acme"]);
    assert_eq!(children[0].label, "Import (native)");
}

#[test]
fn prunes_without_capability() {
    let source = Fixed(vec![
        entry("index.php", "Dashboard", "read", None, vec![]),
        entry(
            "users.php",
            "Users",
            "edit_users",
            None,
            vec![
                entry("user-new.php", "Add New", "create_users", None, vec![]),
                entry("profile.php", "Profile", "read", None, vec![]),
            ],
        ),
    ]);
    let menu = MenuBuilder::new(vec![Rc::new(source)], identity())
        .build(Some(1))
        .unwrap();
    assert_eq!(paths(&menu.0), ["index.php", "profile.php"]);
}

#[test]
fn parent_without_capability_takes_child_path() {
    let source = Fixed(vec![entry(
        "edit.php",
        "Posts",
        "edit_posts",
        None,
        vec![
            entry("post-new.php", "Add New", "edit_posts", None, vec![]),
            entry("edit.php?post_type=page", "Pages", "read", None, vec![]),
        ],
    )]);
    let menu = MenuBuilder::new(vec![Rc::new(source)], identity())
        .build(Some(1))
        .unwrap();
    assert_eq!(paths(&menu.0), ["edit.php?post_type=page"]);
    assert_eq!(menu.0[0].label, "Posts");
    assert_eq!(paths(&menu.0[0].children), ["edit.php?post_type=page"]);
}

#[test]
fn new_entries_go_before_the_first_added_with_a_greater_position() {
    let source = Fixed(vec![
        entry("a.php", "A", "read", Some(80.0), vec![]),
        entry("b.php", "B", "read", Some(2.0), vec![]),
        entry("c.php", "C", "read", None, vec![]),
        entry("d.php", "D", "read", Some(20.0), vec![]),
    ]);
    let menu = MenuBuilder::new(vec![Rc::new(source)], identity())
        .build(Some(1))
        .unwrap();
    assert_eq!(paths(&menu.0), ["b.php", "d.php", "a.php", "c.php"]);
}

#[test]
fn source_order_is_kept_and_pages_placed_among_added_entries() {
    // The classic tree comes in WordPress's order (no positions); a registered page is placed only relative to the
    // entries added with a position, else at the end; a registered child goes at its index.
    let classic = Fixed(vec![
        entry("z.php", "Z", "read", None, vec![]),
        entry(
            "a.php",
            "A",
            "read",
            None,
            vec![
                entry("a1.php", "A1", "read", None, vec![]),
                entry("a2.php", "A2", "read", None, vec![]),
            ],
        ),
    ]);
    let pages = Rc::new(MemoryPageRegistry::new());
    pages
        .register(page("late.php", "read", None, Some(90.0)))
        .unwrap();
    pages
        .register(page("early.php", "read", None, Some(5.0)))
        .unwrap();
    pages
        .register(page("a0.php", "read", Some("a.php"), Some(0.0)))
        .unwrap();
    let menu = MenuBuilder::new(
        vec![Rc::new(classic), Rc::new(PagesMenuSource::new(pages))],
        identity(),
    )
    .build(Some(1))
    .unwrap();
    assert_eq!(paths(&menu.0), ["z.php", "a.php", "early.php", "late.php"]);
    assert_eq!(paths(&menu.0[1].children), ["a0.php", "a1.php", "a2.php"]);
}

#[test]
fn signed_out_sees_nothing() {
    let source = Fixed(vec![entry("index.php", "Dashboard", "read", None, vec![])]);
    let menu = MenuBuilder::new(vec![Rc::new(source)], identity())
        .build(None)
        .unwrap();
    assert!(menu.0.is_empty());
}

#[test]
fn page_parent_stub_keeps_classic_capability() {
    // add_menu_page('Acme', 'Acme', 'manage_options', 'acme', cb), then a registered child a subscriber may open.
    let classic = Fixed(vec![entry(
        "admin.php?page=acme",
        "Acme",
        "manage_options",
        Some(80.0),
        vec![],
    )]);
    let pages = Rc::new(MemoryPageRegistry::new());
    pages
        .register(page(
            "acme-reports",
            "read",
            Some("admin.php?page=acme"),
            None,
        ))
        .unwrap();
    let subscriber = Rc::new(MemoryIdentity::new().grant(2, "read"));
    let builder = MenuBuilder::new(
        vec![Rc::new(classic), Rc::new(PagesMenuSource::new(pages))],
        subscriber,
    );
    let menu = builder.build(Some(2)).unwrap();
    // The parent keeps manage_options, so the subscriber's link is the first child they may open.
    assert_eq!(paths(&menu.0), vec!["acme-reports"]);
    assert_eq!(menu.0[0].capability, "read");
    assert_eq!(menu.0[0].position, Some(80.0));
}

#[test]
fn unlabeled_parent_stub_is_not_shown() {
    // WordPress never shows a submenu whose parent is not in the menu.
    let pages = Rc::new(MemoryPageRegistry::new());
    pages
        .register(page(
            "acme-settings",
            "read",
            Some("options-general.php"),
            None,
        ))
        .unwrap();
    let builder = MenuBuilder::new(vec![Rc::new(PagesMenuSource::new(pages))], identity());
    assert!(builder.build(Some(1)).unwrap().0.is_empty());
}

#[test]
fn unlabeled_stub_merges_under_labeled_parent() {
    // A classic orphan submenu (stub) merges under the registered page that later fills the parent.
    let classic = Fixed(vec![entry(
        "options-general.php",
        "",
        "manage_options",
        None,
        vec![entry(
            "options-general.php?page=acme",
            "Acme",
            "manage_options",
            None,
            vec![],
        )],
    )]);
    let pages = Rc::new(MemoryPageRegistry::new());
    pages
        .register(page(
            "options-general.php",
            "manage_options",
            None,
            Some(80.0),
        ))
        .unwrap();
    let builder = MenuBuilder::new(
        vec![Rc::new(classic), Rc::new(PagesMenuSource::new(pages))],
        identity(),
    );
    let menu = builder.build(Some(1)).unwrap();
    assert_eq!(paths(&menu.0), vec!["options-general.php"]);
    assert_eq!(menu.0[0].label, "options-general.php");
    assert_eq!(
        paths(&menu.0[0].children),
        vec!["options-general.php?page=acme"]
    );
}
