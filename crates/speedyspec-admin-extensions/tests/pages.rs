//! The page data of Themes (`themes.php`) and Add Themes (`theme-install.php`), registered from Rust as the router
//! reads it (R12).

mod support;

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;

use speedyspec_admin::{MemoryPageRegistry, MemoryRouteRegistry};
use speedyspec_admin_contracts::{AdminCall, AdminPath, PageData, PageRegistry, RouteName};
use speedyspec_admin_extensions::{
    ExtensionPorts, ExtensionPortsFactory, SubmenuItem, extensions_registrar,
};
use speedyspec_operation_contracts::Value;
use speedyspec_php_serialize::PhpValue;
use speedyspec_rest_contracts::RestMethod;
use speedyspec_wp_meta_contracts::{
    Meta, MetaId, MetaKey, MetaType, Metadata, MetadataError, ObjectId, UpdateOutcome,
};
use speedyspec_wp_themes_contracts::ThemeError;
use support::{
    FakeAutoUpdates, FakeClassic, FakeHelpers, FakeScreens, FakeThemes, FakeUpdateChecks, World,
};

const USER: u64 = 7;

/// The keys of `_wp_admin_themes_build()`'s answer, in order.
const THEMES_KEYS: &[&str] = &[
    "context",
    "refusal",
    "title",
    "count",
    "bodyClasses",
    "heading",
    "messages",
    "currentActions",
    "themes",
    "broken",
    "open",
    "search",
    "labels",
];

/// The keys of `_wp_admin_theme_install_build()`'s answer, in order.
const THEME_INSTALL_KEYS: &[&str] = &[
    "context",
    "query",
    "refusal",
    "title",
    "bodyClasses",
    "upload",
    "tabs",
    "browse",
    "search",
    "features",
    "favorites",
    "labels",
    "open",
    "tabHtml",
];

/// The user's meta, by key; `get` is single.
#[derive(Default)]
struct FakeMeta {
    values: RefCell<HashMap<Vec<u8>, PhpValue>>,
}

impl Metadata for FakeMeta {
    fn add(
        &self,
        _: &MetaType,
        _: ObjectId,
        _: &MetaKey,
        _: PhpValue,
        _: bool,
    ) -> Result<Option<MetaId>, MetadataError> {
        unimplemented!()
    }
    fn update(
        &self,
        _: &MetaType,
        _: ObjectId,
        _: &MetaKey,
        _: PhpValue,
        _: Option<PhpValue>,
    ) -> Result<UpdateOutcome, MetadataError> {
        unimplemented!()
    }
    fn delete(
        &self,
        _: &MetaType,
        _: ObjectId,
        _: &MetaKey,
        _: Option<PhpValue>,
        _: bool,
    ) -> Result<bool, MetadataError> {
        unimplemented!()
    }
    fn get(
        &self,
        _: &MetaType,
        object: ObjectId,
        key: Option<&MetaKey>,
        _: bool,
    ) -> Result<PhpValue, MetadataError> {
        assert_eq!(object, ObjectId(USER));
        Ok(key
            .and_then(|key| self.values.borrow().get(key.as_bytes()).cloned())
            .unwrap_or(PhpValue::Str(Vec::new())))
    }
    fn get_raw(
        &self,
        _: &MetaType,
        _: ObjectId,
        _: Option<&MetaKey>,
        _: bool,
    ) -> Result<Option<PhpValue>, MetadataError> {
        unimplemented!()
    }
    fn get_default(
        &self,
        _: &MetaType,
        _: ObjectId,
        _: &MetaKey,
        _: bool,
    ) -> Result<PhpValue, MetadataError> {
        unimplemented!()
    }
    fn exists(&self, _: &MetaType, object: ObjectId, key: &MetaKey) -> Result<bool, MetadataError> {
        Ok(object == ObjectId(USER) && self.values.borrow().contains_key(key.as_bytes()))
    }
    fn get_by_mid(&self, _: &MetaType, _: MetaId) -> Result<Option<Meta>, MetadataError> {
        unimplemented!()
    }
    fn update_by_mid(
        &self,
        _: &MetaType,
        _: MetaId,
        _: PhpValue,
        _: Option<&MetaKey>,
    ) -> Result<bool, MetadataError> {
        unimplemented!()
    }
    fn delete_by_mid(&self, _: &MetaType, _: MetaId) -> Result<bool, MetadataError> {
        unimplemented!()
    }
    fn update_cache(
        &self,
        _: &MetaType,
        _: &[ObjectId],
    ) -> Result<Option<PhpValue>, MetadataError> {
        unimplemented!()
    }
}

fn world() -> World {
    let mut world = World::new();
    world.helpers = Rc::new(FakeHelpers {
        user: USER,
        ..FakeHelpers::default()
    });
    world.classic = Some(Rc::new(FakeClassic::new(world.hooks.clone())));
    world
}

/// Every area these pages read bound: two themes (Twenty Twenty-Five active), the screen, the updates and the meta.
fn bound(world: &World) -> (ExtensionPorts, Rc<FakeThemes>, Rc<FakeMeta>) {
    let themes = Rc::new(FakeThemes::default());
    themes.install("twentytwentyfive", "Twenty Twenty-Five", true);
    themes.install("twentytwentyfour", "Twenty Twenty-Four", true);
    *themes.active.borrow_mut() = "twentytwentyfive".into();
    let meta = Rc::new(FakeMeta::default());
    let mut ports = world.ports();
    ports.themes = Some(themes.clone());
    ports.screens = Some(Rc::new(FakeScreens));
    ports.update_checks = Some(Rc::new(FakeUpdateChecks::default()));
    ports.auto_updates = Some(Rc::new(FakeAutoUpdates { enabled: true }));
    ports.meta = meta.clone();
    (ports, themes, meta)
}

fn admin_user(world: &World) {
    for cap in [
        "switch_themes",
        "edit_theme_options",
        "install_themes",
        "upload_themes",
        "customize",
    ] {
        world.identity.grant(USER, cap);
    }
}

/// The router's call for page `path` (with its query).
fn router_call(path: &str) -> AdminCall {
    AdminCall {
        route: RouteName::new("ss-admin-api/router").unwrap(),
        method: RestMethod::Get,
        path_params: Default::default(),
        query: [
            ("path".to_owned(), Value::from(path)),
            ("context".to_owned(), Value::from("site")),
        ]
        .into(),
        body: Value::Null,
        user: Some(USER),
        headers: Default::default(),
        raw_body: Vec::new(),
    }
}

/// The pages the extensions registrar registers over `ports`.
fn registered(ports: ExtensionPorts) -> MemoryPageRegistry {
    let factory: ExtensionPortsFactory = Rc::new(move || ports.clone());
    let pages = MemoryPageRegistry::new();
    extensions_registrar(factory)(&pages, &MemoryRouteRegistry::new());
    pages
}

/// What the router reads as the data of `path` (with its query): the reply's status and body.
fn page_data(ports: ExtensionPorts, path: &str) -> (u16, Value) {
    let pages = registered(ports);
    let file = path.split('?').next().unwrap();
    let page = pages
        .get(&AdminPath::new(file).unwrap())
        .unwrap_or_else(|| panic!("{file} is registered"));
    let PageData::Source(source) = page.data else {
        panic!("{file}'s data is a source");
    };
    let reply = source.data(&router_call(path)).expect("the data");
    (reply.status, reply.body)
}

fn keys(value: &Value) -> Vec<String> {
    match value {
        Value::Map(map) => map.keys().cloned().collect(),
        other => panic!("not a map: {other:?}"),
    }
}

/// The value at a dotted path of keys (list indexes as numbers); `null` when missing.
fn at(value: &Value, path: &str) -> Value {
    static NULL: Value = Value::Null;
    path.split('.')
        .fold(value, |value, key| match value {
            Value::Map(map) => map.get(key).unwrap_or(&NULL),
            Value::List(items) => key
                .parse::<usize>()
                .ok()
                .and_then(|i| items.get(i))
                .unwrap_or(&NULL),
            _ => &NULL,
        })
        .clone()
}

fn s(text: &str) -> Value {
    Value::from(text)
}

fn list(items: &[&str]) -> Value {
    Value::List(items.iter().map(|item| s(item)).collect())
}

fn len(value: &Value) -> usize {
    match value {
        Value::List(items) => items.len(),
        other => panic!("not a list: {other:?}"),
    }
}

// ---- Registration -----------------------------------------------------------------------------------------------

#[test]
fn only_the_themes_and_theme_install_pages_get_data() {
    let world = world();
    let pages = registered(world.ports());
    let paths: Vec<String> = pages
        .pages()
        .iter()
        .map(|page| page.path.as_str().to_owned())
        .collect();
    assert_eq!(paths, ["themes.php", "theme-install.php"]);
    for page in pages.pages() {
        assert!(matches!(page.data, PageData::Source(_)), "{page:?}");
    }
}

// ---- themes.php -------------------------------------------------------------------------------------------------

#[test]
fn themes_data_keys_match_the_reference() {
    let world = world();
    admin_user(&world);
    let (ports, _, _) = bound(&world);
    let (status, data) = page_data(ports, "themes.php?theme=twentytwentyfour&search=%20blue%20");
    assert_eq!(status, 200);
    assert_eq!(keys(&data), THEMES_KEYS);
    assert_eq!(at(&data, "context"), s("site"));
    assert_eq!(at(&data, "refusal"), Value::Null);
    assert_eq!(at(&data, "title"), s("Themes"));
    assert_eq!(at(&data, "count"), Value::Int(2));
    assert_eq!(at(&data, "bodyClasses"), list(&["themes-php"]));
    assert_eq!(at(&data, "heading.addNew.path"), s("theme-install.php"));
    assert_eq!(at(&data, "themes.0.id"), s("twentytwentyfive"));
    assert_eq!(at(&data, "open"), s("twentytwentyfour"));
    assert_eq!(at(&data, "search"), s("blue"));
    assert_eq!(
        keys(&at(&data, "labels")),
        [
            "confirmDelete",
            "themesFound",
            "noThemesFound",
            "themeViewed",
            "autoUpdates"
        ]
    );
    assert_eq!(at(&data, "messages"), Value::List(Vec::new()));
}

#[test]
fn themes_runs_the_update_check_in_the_themes_screen() {
    let world = world();
    admin_user(&world);
    let (mut ports, _, _) = bound(&world);
    let checks = Rc::new(FakeUpdateChecks::default());
    ports.update_checks = Some(checks.clone());
    page_data(ports, "themes.php?activated=true&rest_route=/x");
    assert_eq!(
        checks.calls.borrow().first().map(String::as_str),
        Some("check_themes")
    );
    let classic = world.classic.as_ref().unwrap();
    assert_eq!(*classic.entered.borrow(), ["themes"]);
    let entry = classic.entries.borrow()[0].clone();
    assert_eq!(entry.pagenow.as_deref(), Some("themes.php"));
    assert_eq!(
        entry.query.into_iter().collect::<Vec<_>>(),
        [("activated".to_owned(), "true".to_owned())]
    );
}

#[test]
fn themes_unbound_areas_are_unavailable() {
    let world = world();
    admin_user(&world);
    let (mut ports, _, _) = bound(&world);
    ports.themes = None;
    ports.update_checks = None;
    let (_, data) = page_data(ports, "themes.php?activated=1");
    let mut want: Vec<&str> = THEMES_KEYS.to_vec();
    want.push("unavailable");
    assert_eq!(keys(&data), want);
    assert_eq!(at(&data, "unavailable"), list(&["themes", "updates"]));
    assert_eq!(at(&data, "themes"), Value::List(Vec::new()));
    assert_eq!(at(&data, "count"), Value::Int(0));
    assert_eq!(at(&data, "broken"), Value::Null);
    assert_eq!(at(&data, "messages"), Value::List(Vec::new()));

    // No screen either: nothing is read in it.
    let mut world = World::new();
    world.helpers = Rc::new(FakeHelpers {
        user: USER,
        ..FakeHelpers::default()
    });
    let classic = Rc::new(FakeClassic {
        unbound: true,
        ..FakeClassic::new(world.hooks.clone())
    });
    world.classic = Some(classic);
    admin_user(&world);
    let (mut ports, _, _) = bound(&world);
    ports.screens = None;
    let (_, data) = page_data(ports, "themes.php");
    assert_eq!(at(&data, "unavailable"), list(&["screen"]));
    assert_eq!(at(&data, "themes"), Value::List(Vec::new()));
    assert_eq!(at(&data, "currentActions"), Value::List(Vec::new()));
    assert_ne!(at(&data, "labels.confirmDelete"), Value::Null);
}

#[test]
fn themes_refuses_without_switch_themes_or_edit_theme_options() {
    let world = world();
    let (ports, _, _) = bound(&world);
    let (status, data) = page_data(ports, "themes.php");
    assert_eq!(status, 200);
    assert_eq!(keys(&data), ["context", "refusal", "title"]);
    assert_eq!(at(&data, "refusal.status"), Value::Int(403));
    assert_eq!(
        at(&data, "refusal.message"),
        s("Sorry, you are not allowed to edit theme options on this site.")
    );
    assert!(world.classic.as_ref().unwrap().entered.borrow().is_empty());
}

#[test]
fn themes_messages_follow_the_query_and_the_active_theme() {
    let world = world();
    admin_user(&world);
    let (ports, themes, _) = bound(&world);
    let (_, data) = page_data(ports.clone(), "themes.php?activated=true&previewed=1");
    assert_eq!(
        at(&data, "messages.0.markup"),
        s("Settings saved and theme activated. <a href=\"https://site.test/\">Visit site</a>")
    );
    assert_eq!(at(&data, "messages.0.type"), s("updated"));
    assert_eq!(at(&data, "messages.0.dismissible"), Value::Bool(true));

    let (_, data) = page_data(ports.clone(), "themes.php?error=resuming");
    assert_eq!(at(&data, "messages.0.type"), s("error"));
    assert_eq!(at(&data, "messages.0.dismissible"), Value::Bool(false));

    themes.themes.borrow_mut()[0].errors = Some(ThemeError {
        code: "theme_no_index".into(),
        message: "Template is missing.".into(),
        data: PhpValue::Null,
    });
    let (_, data) = page_data(ports.clone(), "themes.php?deleted=1");
    assert_eq!(len(&at(&data, "messages")), 2);
    assert_eq!(at(&data, "messages.0.markup"), s("Theme deleted."));
    assert_eq!(
        at(&data, "messages.1.markup"),
        s("<strong>Error:</strong> Template is missing.")
    );

    world.helpers.broken_theme.set(true);
    let (_, data) = page_data(ports, "themes.php?deleted=1");
    assert_eq!(
        at(&data, "messages.0.markup"),
        s("The active theme is broken. Reverting to the default theme.")
    );
}

#[test]
fn themes_current_actions_come_from_the_appearance_submenu() {
    let world = world();
    admin_user(&world);
    world.identity.grant(USER, "edit_theme_options");
    let item = |label: &str, capability: &str, file: &str| SubmenuItem {
        label: label.into(),
        capability: capability.into(),
        file: file.into(),
    };
    world.helpers.submenu.borrow_mut().insert(
        "themes.php".into(),
        vec![
            item(
                "Themes <span class=\"update-plugins count-1\">1</span>",
                "switch_themes",
                "themes.php",
            ),
            item("Customize", "customize", "customize.php?return=x"),
            item("Widgets", "edit_theme_options", "widgets.php"),
            item("Header", "edit_theme_options", "custom-header"),
            item("Acme", "manage_acme", "acme"),
            item("Theme File Editor", "edit_themes", "theme-editor.php"),
        ],
    );
    world
        .helpers
        .admin_files
        .borrow_mut()
        .push("widgets.php".into());
    let (ports, _, _) = bound(&world);
    let (_, data) = page_data(ports, "themes.php");
    let actions = at(&data, "currentActions");
    assert_eq!(len(&actions), 3, "{actions:?}");
    assert_eq!(at(&actions, "0.label"), s("Widgets"));
    assert_eq!(at(&actions, "0.path"), s("widgets.php"));
    assert_eq!(at(&actions, "0.current"), Value::Bool(false));
    assert_eq!(
        at(&actions, "1.path"),
        s("customize.php?autofocus[control]=header_image")
    );
    assert_eq!(at(&actions, "2.path"), s("themes.php?page=custom-header"));
    assert_eq!(world.hooks.args_of("parent_file"), [vec![s("themes.php")]]);
}

// ---- theme-install.php ------------------------------------------------------------------------------------------

#[test]
fn theme_install_data_keys_match_the_reference() {
    let world = world();
    admin_user(&world);
    let (ports, _, meta) = bound(&world);
    meta.values.borrow_mut().insert(
        b"wp_wporg_favorites".to_vec(),
        PhpValue::Str(b"jo".to_vec()),
    );
    let (status, data) = page_data(
        ports,
        "theme-install.php?browse=new&search=%20blue&theme=Twenty%21&upload&page=3",
    );
    assert_eq!(status, 200);
    assert_eq!(keys(&data), THEME_INSTALL_KEYS);
    assert_eq!(
        keys(&at(&data, "query")),
        ["browse", "search", "theme", "upload"]
    );
    assert_eq!(at(&data, "title"), s("Add Themes"));
    assert_eq!(at(&data, "refusal"), Value::Null);
    assert_eq!(at(&data, "bodyClasses"), list(&["theme-install-php"]));
    assert_eq!(at(&data, "upload.open"), Value::Bool(true));
    assert_eq!(len(&at(&data, "tabs")), 4);
    assert_eq!(at(&data, "tabs.2.key"), s("block-themes"));
    assert_eq!(at(&data, "browse"), s("new"));
    assert_eq!(at(&data, "search.term"), s("blue"));
    assert_eq!(at(&data, "features.0.group"), s("Subject"));
    assert_eq!(at(&data, "features.0.features.0.value"), s("blog"));
    assert_eq!(at(&data, "favorites.user"), s("jo"));
    assert_eq!(at(&data, "open"), s("twenty"));
    assert_eq!(at(&data, "tabHtml"), Value::Null);
    let classic = world.classic.as_ref().unwrap();
    assert_eq!(*classic.entered.borrow(), ["theme-install"]);
}

#[test]
fn theme_install_unbound_areas_are_unavailable() {
    let mut world = World::new();
    world.helpers = Rc::new(FakeHelpers {
        user: USER,
        ..FakeHelpers::default()
    });
    world.classic = Some(Rc::new(FakeClassic {
        unbound: true,
        ..FakeClassic::new(world.hooks.clone())
    }));
    admin_user(&world);
    world
        .helpers
        .filters
        .borrow_mut()
        .push("install_themes_acme".into());
    let (mut ports, _, _) = bound(&world);
    ports.screens = None;
    let (_, data) = page_data(ports, "theme-install.php?tab=acme");
    let mut want: Vec<&str> = THEME_INSTALL_KEYS.to_vec();
    want.push("unavailable");
    assert_eq!(keys(&data), want);
    assert_eq!(at(&data, "unavailable"), list(&["screen"]));
    assert_eq!(at(&data, "upload"), Value::Null);
    assert_eq!(at(&data, "tabHtml"), Value::Null);
    assert!(world.hooks.args_of("install_themes_tabs").is_empty());
}

#[test]
fn theme_install_refuses_without_install_themes() {
    let world = world();
    let (ports, _, _) = bound(&world);
    let (_, data) = page_data(ports, "theme-install.php?tab=upload&x=1");
    assert_eq!(keys(&data), ["context", "query", "refusal", "title"]);
    assert_eq!(keys(&at(&data, "query")), ["tab"]);
    assert_eq!(at(&data, "refusal.heading"), Value::Null);
    assert_eq!(
        at(&data, "refusal.message"),
        s("Sorry, you are not allowed to install themes on this site.")
    );
}

#[test]
fn theme_install_upload_follows_its_tab_and_capability() {
    let world = world();
    admin_user(&world);
    let (ports, _, _) = bound(&world);
    let (_, data) = page_data(ports.clone(), "theme-install.php");
    assert_eq!(at(&data, "upload.open"), Value::Bool(false));
    assert_eq!(at(&data, "upload.submitLabel"), s("Install Now"));
    let (_, data) = page_data(ports.clone(), "theme-install.php?tab=upload");
    assert_eq!(at(&data, "upload.open"), Value::Bool(true));
    world.hooks.answers.borrow_mut().insert(
        "install_themes_tabs".into(),
        Value::map([("upload", s(""))]),
    );
    let (_, data) = page_data(ports, "theme-install.php");
    assert_eq!(at(&data, "upload"), Value::Null);
}

#[test]
fn theme_install_tab_html_is_the_captured_tab_action() {
    let world = world();
    admin_user(&world);
    world
        .helpers
        .filters
        .borrow_mut()
        .push("install_themes_acme".into());
    world
        .classic
        .as_ref()
        .unwrap()
        .printed
        .borrow_mut()
        .insert("install_themes_acme".into(), "<p>Acme</p>".into());
    let (ports, _, _) = bound(&world);
    let (_, data) = page_data(ports.clone(), "theme-install.php?tab=acme");
    assert_eq!(at(&data, "tabHtml"), s("<p>Acme</p>"));
    assert_eq!(
        world.hooks.args_of("install_themes_acme"),
        [vec![Value::Null]]
    );
    // The theme information's tab never runs.
    let (_, data) = page_data(ports, "theme-install.php?tab=theme-information");
    assert_eq!(at(&data, "tabHtml"), Value::Null);
    assert_eq!(
        world
            .hooks
            .args_of("install_themes_theme-information")
            .len(),
        0
    );
}

#[test]
fn theme_install_on_a_network_goes_to_the_network_admin() {
    let mut world = world();
    world.multisite = true;
    admin_user(&world);
    let (ports, _, _) = bound(&world);
    let (status, data) = page_data(ports, "theme-install.php");
    assert_eq!(status, 303);
    assert_eq!(
        data,
        Value::map([
            ("redirect", s("network/theme-install.php")),
            ("location", Value::Null),
        ])
    );
}
