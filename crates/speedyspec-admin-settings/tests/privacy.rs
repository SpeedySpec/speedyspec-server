//! `settings/privacy` and `settings/privacy/page` over fakes, named after the reference's
//! `WP_Test_REST_Admin_Privacy_Settings_Controller` cases.

mod support;

use std::cell::Cell;
use std::collections::BTreeMap;
use std::rc::Rc;

use speedyspec_admin::{MemoryPageRegistry, MemoryRouteRegistry};
use speedyspec_admin_contracts::{AdminCall, AdminReply, RouteHandler, RouteName, RouteRegistry};
use speedyspec_admin_settings::{
    SettingsPorts, SettingsPortsFactory, settings_operations, settings_registrar,
};
use speedyspec_operation_contracts::{SchemaKind, Value};
use speedyspec_rest_contracts::RestMethod;
use speedyspec_wp_hooks_contracts::HookValue;
use support::privacy::{Classic, DEFAULT_CONTENT, Inserts, Policy, postarr_text};
use support::reading::Pages;
use support::{World, map, s};

const READ: &str = "ss-admin-api/settings-privacy-read";
const UPDATE: &str = "ss-admin-api/settings-privacy-update";
const CREATE: &str = "ss-admin-api/settings-privacy-page-create";

const OPTION: &str = "wp_page_for_privacy_policy";

const FORBIDDEN: &str = "Sorry, you are not allowed to manage privacy options on this site.";

/// A site with the Privacy Settings screen: the world, the pages the select lists, the insert port, and which areas
/// are bound.
struct Site {
    world: Rc<World>,
    pages: Rc<Pages>,
    inserts: Rc<Inserts>,
    posts: Cell<bool>,
    inserts_bound: Cell<bool>,
    privacy: Cell<bool>,
}

impl Site {
    /// A single site with no Privacy Policy page set, no pages, and an administrator (user 1).
    fn new() -> Rc<Site> {
        let world = World::new();
        *world.caps.borrow_mut() = vec![
            "manage_options".into(),
            "manage_privacy_options".into(),
            "edit_theme_options".into(),
        ];
        let pages = Rc::new(Pages::new(world.log.clone()));
        let inserts = Rc::new(Inserts::new(world.clone()));
        Rc::new(Site {
            world,
            pages,
            inserts,
            posts: Cell::new(true),
            inserts_bound: Cell::new(true),
            privacy: Cell::new(true),
        })
    }

    fn ports(&self) -> SettingsPorts {
        let mut p = self.world.ports();
        p.shell.classic_admin = Rc::new(Classic(self.world.clone()));
        if self.posts.get() {
            p.pages = Some(self.pages.clone());
        }
        if self.inserts_bound.get() {
            p.post_writes = Some(self.inserts.clone());
        }
        if self.privacy.get() {
            p.privacy = Some(Rc::new(Policy(self.world.clone())));
        }
        p
    }

    fn factory(self: &Rc<Self>) -> SettingsPortsFactory {
        let site = self.clone();
        Rc::new(move || site.ports())
    }

    /// A page of the world (`get_post()` finds it) with its status column.
    fn post(&self, id: u64, status: &str) {
        self.world.posts.borrow_mut().insert(id, status.into());
    }

    fn option(&self, value: i64) {
        self.world
            .options
            .borrow_mut()
            .insert(OPTION.into(), HookValue::Int(value));
    }

    fn stored(&self) -> Option<HookValue> {
        self.world.options.borrow().get(OPTION).cloned()
    }

    /// Operation `name` called as `user` with `body`.
    fn run(
        self: &Rc<Self>,
        name: &str,
        method: RestMethod,
        user: Option<u64>,
        body: Value,
    ) -> AdminReply {
        let operations = settings_operations(self.factory());
        let operation = operations
            .iter()
            .find(|o| o.route.as_str() == name)
            .expect("the operation");
        operation
            .handler
            .handle(&call(name, method, user, body))
            .expect("an answer")
    }

    fn read_as(self: &Rc<Self>, user: Option<u64>) -> AdminReply {
        self.run(READ, RestMethod::Get, user, map(&[]))
    }

    fn read(self: &Rc<Self>) -> AdminReply {
        self.read_as(Some(1))
    }

    fn set_as(self: &Rc<Self>, user: Option<u64>, body: Value) -> AdminReply {
        self.run(UPDATE, RestMethod::Post, user, body)
    }

    fn set(self: &Rc<Self>, page: i64) -> AdminReply {
        self.set_as(Some(1), map(&[("page", Value::Int(page))]))
    }

    fn create_as(self: &Rc<Self>, user: Option<u64>) -> AdminReply {
        self.run(CREATE, RestMethod::Post, user, map(&[]))
    }

    fn create(self: &Rc<Self>) -> AdminReply {
        self.create_as(Some(1))
    }
}

fn call(name: &str, method: RestMethod, user: Option<u64>, body: Value) -> AdminCall {
    AdminCall {
        route: RouteName::new(name).unwrap(),
        method,
        path_params: BTreeMap::new(),
        query: BTreeMap::new(),
        body,
        user,
        headers: BTreeMap::new(),
        raw_body: Vec::new(),
    }
}

fn get<'a>(body: &'a Value, path: &[&str]) -> &'a Value {
    path.iter().fold(body, |value, key| {
        value
            .get(key)
            .unwrap_or_else(|| panic!("{key} in {value:?}"))
    })
}

fn keys(body: &Value) -> Vec<String> {
    match body {
        Value::Map(entries) => entries.keys().cloned().collect(),
        other => panic!("a map, not {other:?}"),
    }
}

fn choice(value: &str, label: &str) -> Value {
    map(&[("value", s(value)), ("label", s(label))])
}

fn notice(kind: &str, message: &str) -> Value {
    map(&[("type", s(kind)), ("message", s(message))])
}

const NONE: &str = "\u{2014} Select \u{2014}";

// ---- Reads ------------------------------------------------------------------------------------------------------

#[test]
fn get_item() {
    let site = Site::new();
    site.post(7, "publish");
    site.pages.set(&[(7, "Our Policy", 0)]);
    site.option(7);

    let reply = site.read();

    assert_eq!(reply.status, 200);
    assert_eq!(
        reply.body,
        map(&[
            ("page", Value::Int(7)),
            ("selected", s("7")),
            ("pageExists", Value::Bool(true)),
            ("pageStatus", s("publish")),
            ("editPath", s("post.php?post=7&action=edit")),
            ("viewUrl", s("https://site.test/?page_id=7")),
            ("guidePath", s("options-privacy.php?tab=policyguide")),
            ("hasPages", Value::Bool(true)),
            (
                "choices",
                map(&[(
                    "pages",
                    Value::List(vec![choice("0", NONE), choice("7", "Our Policy")]),
                )]),
            ),
            ("notices", Value::List(Vec::new())),
        ])
    );
}

/// "— Select —" first, then the select's pages (drafts and published, as the port lists them with `list_pages`
/// applied), children indented with three no-break spaces per depth and the labels decoded as text.
#[test]
fn page_choices_match_the_classic_select() {
    let site = Site::new();
    site.pages.set(&[
        (5, "Alpha &amp; Omega (filtered)", 0),
        (6, "Child Draft (filtered)", 1),
        (8, "Grandchild (filtered)", 2),
    ]);

    let reply = site.read();

    assert_eq!(
        get(&reply.body, &["choices", "pages"]),
        &Value::List(vec![
            choice("0", NONE),
            choice("5", "Alpha & Omega (filtered)"),
            choice("6", "\u{a0}\u{a0}\u{a0}Child Draft (filtered)"),
            choice(
                "8",
                "\u{a0}\u{a0}\u{a0}\u{a0}\u{a0}\u{a0}Grandchild (filtered)"
            ),
        ])
    );
    assert!(
        site.world
            .log()
            .contains(&"dropdown draft,publish".to_owned())
    );
}

/// A page the select does not list (a private one) shows "— Select —", as a browser shows the classic select.
#[test]
fn selected_page_not_in_the_choices_shows_none() {
    let site = Site::new();
    site.post(7, "publish");
    site.post(9, "private");
    site.pages.set(&[(7, "Home", 0)]);
    site.option(9);

    let body = site.read().body;

    assert_eq!(get(&body, &["page"]), &Value::Int(9));
    assert_eq!(get(&body, &["selected"]), &s("0"));
    assert_eq!(get(&body, &["pageExists"]), &Value::Bool(true));
    assert_eq!(get(&body, &["pageStatus"]), &s("private"));
}

/// Without draft or published pages there is no select.
#[test]
fn no_pages() {
    let site = Site::new();

    let body = site.read().body;

    assert_eq!(get(&body, &["hasPages"]), &Value::Bool(false));
    assert_eq!(get(&body, &["choices", "pages"]), &Value::List(Vec::new()));
    assert_eq!(get(&body, &["selected"]), &s(""));
    assert_eq!(get(&body, &["page"]), &Value::Int(0));
    assert_eq!(get(&body, &["pageExists"]), &Value::Bool(false));
    assert_eq!(get(&body, &["editPath"]), &Value::Null);
    assert_eq!(get(&body, &["viewUrl"]), &Value::Null);
    assert_eq!(get(&body, &["pageStatus"]), &Value::Null);
    assert!(!keys(&body).contains(&"unavailable".to_owned()));
    // `get_posts()` finds no page, so `wp_dropdown_pages()` is not called (its filters do not fire).
    let log = site.world.log();
    assert!(log.contains(&"has_pages_with_status draft,publish".to_owned()));
    assert!(!log.iter().any(|l| l.starts_with("dropdown")), "{log:?}");
}

/// A page the select leaves out (a draft child of a private page) still counts: there are pages, but no choices.
#[test]
fn orphan_page_has_pages_without_choices() {
    let site = Site::new();
    site.pages.orphan.set(true);

    let body = site.read().body;

    assert_eq!(get(&body, &["hasPages"]), &Value::Bool(true));
    assert_eq!(get(&body, &["choices", "pages"]), &Value::List(Vec::new()));
    assert_eq!(get(&body, &["selected"]), &s(""));
    assert!(
        site.world
            .log()
            .contains(&"dropdown draft,publish".to_owned())
    );
}

#[test]
fn missing_page_notice() {
    let site = Site::new();
    site.option(i64::MAX);

    let body = site.read().body;

    assert_eq!(get(&body, &["pageExists"]), &Value::Bool(false));
    assert_eq!(get(&body, &["editPath"]), &Value::Null);
    assert_eq!(
        get(&body, &["notices"]),
        &Value::List(vec![notice(
            "error",
            "The currently selected Privacy Policy page does not exist. Please create or select a new page."
        )])
    );
}

/// The Trash notice links to the pages in the Trash, relative to the admin as on the classic screen.
#[test]
fn trashed_page_notice() {
    let site = Site::new();
    site.post(7, "trash");
    site.option(7);

    let body = site.read().body;

    assert_eq!(get(&body, &["pageExists"]), &Value::Bool(false));
    assert_eq!(get(&body, &["pageStatus"]), &Value::Null);
    assert_eq!(
        get(&body, &["notices"]),
        &Value::List(vec![map(&[
            ("type", s("error")),
            (
                "message",
                s(
                    "The currently selected Privacy Policy page is in the Trash. Please create or select a new Privacy Policy page or restore the current page."
                )
            ),
            (
                "markup",
                s(
                    "The currently selected Privacy Policy page is in the Trash. Please create or select a new Privacy Policy page or <a href=\"edit.php?post_status=trash&post_type=page\">restore the current page</a>."
                )
            ),
        ])])
    );
}

/// The Policy Guide links lead where the user can open the guide: the tab for a user the classic screen admits, the
/// guide's own screen for a user granted only `manage_privacy_options`, in the answer to a change too.
#[test]
fn guide_path_is_one_the_user_can_open() {
    let site = Site::new();
    assert_eq!(
        get(&site.read().body, &["guidePath"]),
        &s("options-privacy.php?tab=policyguide")
    );
    assert!(
        site.world
            .log()
            .contains(&"resolve_legacy options-privacy.php".to_owned())
    );

    *site.world.caps.borrow_mut() = vec!["manage_privacy_options".into()];
    assert_eq!(
        get(&site.read().body, &["guidePath"]),
        &s("privacy-policy-guide.php")
    );
    site.post(7, "draft");
    assert_eq!(
        get(&site.set(7).body, &["guidePath"]),
        &s("privacy-policy-guide.php")
    );
}

/// With the `posts` area unbound the read keeps its shape: no pages, no choices, and `posts` listed.
#[test]
fn read_without_posts_lists_the_area() {
    let site = Site::new();
    site.posts.set(false);
    site.pages.set(&[(7, "Home", 0)]);

    let body = site.read().body;

    assert_eq!(get(&body, &["hasPages"]), &Value::Bool(false));
    assert_eq!(get(&body, &["choices", "pages"]), &Value::List(Vec::new()));
    assert_eq!(get(&body, &["selected"]), &s(""));
    assert_eq!(get(&body, &["unavailable"]), &Value::List(vec![s("posts")]));
    assert!(!site.world.log().iter().any(|l| l.starts_with("dropdown")));
}

/// The page loads first (the menu, which fires `admin_menu` and `admin_init`), then the screen is read in the
/// reference's order: the option, `get_post()`, the select, the status, the permalink, the guide's path.
#[test]
fn read_loads_the_page_first() {
    let site = Site::new();
    site.post(7, "publish");
    site.pages.set(&[(7, "Home", 0)]);
    site.option(7);

    site.read();

    assert_eq!(
        site.world.log(),
        [
            "menu Some(1)",
            "get_post 7",
            "has_pages_with_status draft,publish",
            "dropdown draft,publish",
            "get_post_status 7",
            "get_permalink 7",
            "resolve_legacy options-privacy.php",
        ]
    );
}

/// A plugin's `wp_die()` while the page loads (`admin_init`) is the answer.
#[test]
fn read_answers_a_dying_admin_init() {
    let site = Site::new();
    site.world.menu_dies.set(true);

    let reply = site.read();

    assert_eq!(reply.status, 500);
    assert_eq!(get(&reply.body, &["code"]), &s("wp_die"));
}

// ---- Sets -------------------------------------------------------------------------------------------------------

/// Setting a draft page: the plain message, without the menus link, first; the page loads first.
#[test]
fn set_draft_page() {
    let site = Site::new();
    site.post(7, "draft");
    site.pages.set(&[(7, "Draft", 0)]);
    site.theme_supports_menus();

    let reply = site.set(7);

    assert_eq!(reply.status, 200);
    assert_eq!(site.stored(), Some(HookValue::Int(7)));
    assert_eq!(get(&reply.body, &["page"]), &Value::Int(7));
    assert_eq!(get(&reply.body, &["selected"]), &s("7"));
    assert_eq!(get(&reply.body, &["pageStatus"]), &s("draft"));
    assert_eq!(
        get(&reply.body, &["notices"]),
        &Value::List(vec![notice(
            "success",
            "Privacy Policy page updated successfully."
        )])
    );
    let log = site.world.log();
    assert_eq!(log[0], "menu Some(1)");
    assert_eq!(log[1], "update_option wp_page_for_privacy_policy");
    assert_eq!(log[2], "get_post_status 7");
    // A draft: neither the capability nor the theme is asked.
    assert!(!log.contains(&"current_theme_supports menus".to_owned()));
}

impl Site {
    fn theme_supports_menus(&self) {
        self.world
            .theme_supports
            .borrow_mut()
            .insert("menus".into());
    }
}

/// Setting a published page links to the Customizer's menus, relative to the admin, when the user may edit theme
/// options and the theme supports menus.
#[test]
fn set_published_page_links_to_the_menus() {
    let site = Site::new();
    site.post(7, "publish");
    site.theme_supports_menus();

    let notices = site.set(7).body;

    assert_eq!(
        get(&notices, &["notices"]),
        &Value::List(vec![map(&[
            ("type", s("success")),
            (
                "message",
                s(
                    "Privacy Policy page setting updated successfully. Remember to update your menus!"
                )
            ),
            (
                "markup",
                s(
                    "Privacy Policy page setting updated successfully. Remember to <a href=\"customize.php?autofocus[panel]=nav_menus\">update your menus</a>!"
                )
            ),
        ])])
    );
}

/// Without menu support, or without `edit_theme_options`, there is no menus link.
#[test]
fn set_published_page_without_menus() {
    let site = Site::new();
    site.post(7, "publish");
    let expected = Value::List(vec![notice(
        "success",
        "Privacy Policy page updated successfully.",
    )]);

    assert_eq!(get(&site.set(7).body, &["notices"]), &expected);
    assert!(
        site.world
            .log()
            .contains(&"current_theme_supports menus".to_owned())
    );

    site.theme_supports_menus();
    *site.world.caps.borrow_mut() = vec!["manage_privacy_options".into()];
    site.world.log.borrow_mut().clear();
    assert_eq!(get(&site.set(7).body, &["notices"]), &expected);
    // Without the capability the theme is not asked.
    assert!(
        !site
            .world
            .log()
            .contains(&"current_theme_supports menus".to_owned())
    );
}

/// Clearing a set page, and clearing when none is set.
#[test]
fn clear_page() {
    let site = Site::new();
    site.post(7, "publish");
    site.option(7);

    assert_eq!(
        get(&site.set(0).body, &["notices"]),
        &Value::List(vec![notice("success", "Privacy Policy page removed.")])
    );
    assert_eq!(site.stored(), Some(HookValue::Int(0)));

    assert_eq!(
        get(&site.set(0).body, &["notices"]),
        &Value::List(vec![notice(
            "info",
            "No Privacy Policy page is currently set."
        )])
    );
}

/// After the change, the notices the screen shows on load follow.
#[test]
fn set_trashed_page_notices_follow() {
    let site = Site::new();
    site.post(7, "trash");

    let notices = site.set(7).body;
    let Value::List(notices) = get(&notices, &["notices"]) else {
        panic!("a list");
    };

    let kinds: Vec<&Value> = notices.iter().map(|n| get(n, &["type"])).collect();
    assert_eq!(kinds, [&s("success"), &s("error")]);
    assert_eq!(
        get(&notices[0], &["message"]),
        &s("Privacy Policy page updated successfully.")
    );
}

/// The set request needs a non-negative integer, checked before anything else runs.
#[test]
fn set_invalid_param() {
    for (body, code, message) in [
        (
            map(&[("page", Value::Int(-1))]),
            "rest_invalid_param",
            "page must be greater than or equal to 0",
        ),
        (
            map(&[("page", s("abc"))]),
            "rest_invalid_param",
            "page is not of type integer.",
        ),
        (map(&[]), "rest_missing_callback_param", ""),
    ] {
        let site = Site::new();
        site.option(5);

        let reply = site.set_as(Some(1), body);

        assert_eq!(reply.status, 400);
        assert_eq!(get(&reply.body, &["code"]), &s(code));
        if code == "rest_invalid_param" {
            assert_eq!(get(&reply.body, &["data", "params", "page"]), &s(message));
        } else {
            assert_eq!(
                get(&reply.body, &["message"]),
                &s("Missing parameter(s): page")
            );
            assert_eq!(
                get(&reply.body, &["data", "params"]),
                &Value::List(vec![s("page")])
            );
        }
        assert_eq!(site.stored(), Some(HookValue::Int(5)));
        assert!(
            site.world.log().is_empty(),
            "nothing ran: {:?}",
            site.world.log()
        );
    }
}

/// A numeric string is the integer it names.
#[test]
fn set_numeric_string_page() {
    let site = Site::new();
    site.post(7, "draft");

    let reply = site.set_as(Some(1), map(&[("page", s("7"))]));

    assert_eq!(reply.status, 200);
    assert_eq!(site.stored(), Some(HookValue::Int(7)));
}

/// A plugin's `wp_die()` in a filter the set runs (`get_post_status`) is the answer.
#[test]
fn set_answers_a_dying_filter() {
    let site = Site::new();
    site.post(7, "publish");
    *site.world.dying_helper.borrow_mut() = Some("get_post_status");

    let reply = site.set(7);

    assert_eq!(reply.status, 500);
    assert!(!site.world.log().contains(&"get_permalink 7".to_owned()));
}

/// A plugin's `wp_die()` in the menus link's `admin_url` or `clean_url` filter is the answer: nothing runs after it
/// (no option read, no `sprintf()`, no screen read).
#[test]
fn set_answers_a_dying_menus_link_filter() {
    for helper in ["admin_url", "esc_url"] {
        let site = Site::new();
        site.post(7, "publish");
        site.pages.set(&[(7, "Policy", 0)]);
        site.theme_supports_menus();
        *site.world.dying_helper.borrow_mut() = Some(helper);

        let reply = site.set(7);

        assert_eq!(reply.status, 500, "{helper}");
        let log = site.world.log();
        let at = log
            .iter()
            .position(|l| l == "admin_url customize.php")
            .expect("the link was built");
        let after: Vec<&String> = log[at + 1..].iter().collect();
        assert!(after.is_empty(), "{helper}: {after:?}");
        assert_eq!(
            site.world.option_reads.borrow().get(OPTION).copied(),
            Some(1),
            "{helper}: only the set's own read"
        );
    }
}

/// A plugin's `wp_die()` while the page loads stops the set before anything is written.
#[test]
fn set_answers_a_dying_admin_init() {
    let site = Site::new();
    site.world.menu_dies.set(true);

    let reply = site.set(7);

    assert_eq!(reply.status, 500);
    assert_eq!(site.stored(), None);
}

// ---- Creates ----------------------------------------------------------------------------------------------------

/// Creating: a draft "Privacy Policy" page with the suggested content, set as the Privacy Policy page; the answer
/// (201) has its editor's path. The page loads first.
#[test]
fn create_page() {
    let site = Site::new();

    let reply = site.create();

    assert_eq!(reply.status, 201);
    assert_eq!(
        reply.body,
        map(&[
            ("page", Value::Int(42)),
            ("editPath", s("post.php?post=42&action=edit")),
        ])
    );
    let inserted = site.inserts.inserted.borrow();
    let (postarr, wp_error, fire_after_hooks) = &inserted[0];
    assert_eq!(
        postarr_text(postarr, "post_title").as_deref(),
        Some("Privacy Policy")
    );
    assert_eq!(
        postarr_text(postarr, "post_status").as_deref(),
        Some("draft")
    );
    assert_eq!(postarr_text(postarr, "post_type").as_deref(), Some("page"));
    assert_eq!(
        postarr_text(postarr, "post_content").as_deref(),
        Some(DEFAULT_CONTENT)
    );
    assert!(*wp_error);
    assert!(*fire_after_hooks);
    assert_eq!(site.stored(), Some(HookValue::Int(42)));
    assert_eq!(
        site.world.log(),
        [
            "menu Some(1)",
            "default_content",
            "insert",
            "update_option wp_page_for_privacy_policy",
        ]
    );
}

/// A page that cannot be created is an error, and the setting is kept.
#[test]
fn create_page_failure() {
    let site = Site::new();
    site.option(7);
    site.inserts.fails.set(true);

    let reply = site.create();

    assert_eq!(reply.status, 500);
    assert_eq!(
        reply.body,
        map(&[
            ("code", s("privacy_page_not_created")),
            ("message", s("Unable to create a Privacy Policy page.")),
            ("data", map(&[("status", Value::Int(500))])),
        ])
    );
    assert_eq!(site.stored(), Some(HookValue::Int(7)));
}

/// With the privacy policy or the posts insert unbound, the create answers 501 before anything runs.
#[test]
fn create_unbound_501() {
    for (privacy, inserts, area) in [
        (false, true, "privacy"),
        (true, false, "posts"),
        (false, false, "privacy"),
    ] {
        let site = Site::new();
        site.privacy.set(privacy);
        site.inserts_bound.set(inserts);

        let reply = site.create();

        assert_eq!(reply.status, 501);
        assert_eq!(get(&reply.body, &["code"]), &s("ss_admin_unavailable"));
        assert_eq!(get(&reply.body, &["data", "area"]), &s(area));
        assert!(site.inserts.inserted.borrow().is_empty());
        assert_eq!(site.stored(), None);
        assert!(
            site.world.log().is_empty(),
            "nothing ran: {:?}",
            site.world.log()
        );
    }
}

/// A plugin's `wp_die()` while the page loads stops the create before anything is inserted.
#[test]
fn create_answers_a_dying_admin_init() {
    let site = Site::new();
    site.world.menu_dies.set(true);

    let reply = site.create();

    assert_eq!(reply.status, 500);
    assert!(site.inserts.inserted.borrow().is_empty());
}

// ---- Capability -------------------------------------------------------------------------------------------------

/// A user granted `manage_privacy_options` without `manage_options` reads the screen and runs its actions.
#[test]
fn privacy_manager_without_manage_options() {
    let site = Site::new();
    site.post(7, "draft");
    *site.world.caps.borrow_mut() = vec!["manage_privacy_options".into()];

    assert_eq!(site.read().status, 200);
    assert_eq!(site.set(7).status, 200);
    assert_eq!(site.stored(), Some(HookValue::Int(7)));
    assert_eq!(site.create().status, 201);
}

/// An editor (403) and a signed-out visitor (401) are refused by all three, and nothing runs.
#[test]
fn forbidden_for_editor_and_logged_out() {
    for (caps, user, status) in [
        (vec!["edit_pages".to_owned()], Some(1), 403),
        (Vec::new(), None, 401),
    ] {
        let site = Site::new();
        *site.world.caps.borrow_mut() = caps;
        site.post(7, "publish");

        for reply in [
            site.read_as(user),
            site.set_as(user, map(&[("page", Value::Int(7))])),
            site.create_as(user),
        ] {
            assert_eq!(reply.status, status);
            assert_eq!(
                reply.body,
                map(&[
                    ("code", s("rest_forbidden")),
                    ("message", s(FORBIDDEN)),
                    ("data", map(&[("status", Value::Int(i64::from(status)))])),
                ])
            );
        }
        assert_eq!(site.stored(), None);
        assert!(site.inserts.inserted.borrow().is_empty());
        assert!(
            site.world.log().is_empty(),
            "nothing ran: {:?}",
            site.world.log()
        );
    }
}

// ---- Routes -----------------------------------------------------------------------------------------------------

#[test]
fn privacy_routes_and_operations() {
    let site = Site::new();
    let routes = MemoryRouteRegistry::new();
    settings_registrar(site.factory())(&MemoryPageRegistry::new(), &routes);
    let privacy: Vec<_> = routes
        .routes()
        .into_iter()
        .filter(|r| r.route.starts_with("/settings/privacy"))
        .collect();
    let shown: Vec<String> = privacy
        .iter()
        .map(|r| format!("{} {} {:?}", r.name.as_str(), r.route, r.methods))
        .collect();
    assert_eq!(
        shown,
        [
            format!("{READ} /settings/privacy [Get]"),
            format!("{UPDATE} /settings/privacy [Post]"),
            format!("{CREATE} /settings/privacy/page [Post]"),
        ]
    );
    for route in &privacy {
        assert!(
            matches!(&route.handler, RouteHandler::Operation(name) if name == route.name.as_str())
        );
        assert_eq!(route.capability, None);
    }
    let screen = [
        "admin_menu",
        "admin_init",
        "wp_dropdown_pages",
        "list_pages",
    ];
    assert_eq!(privacy[0].hooks, screen);
    assert_eq!(privacy[1].hooks, screen);
    assert_eq!(privacy[2].hooks, ["admin_menu", "admin_init"]);

    let operations = settings_operations(site.factory());
    let update = operations
        .iter()
        .find(|o| o.route.as_str() == UPDATE)
        .expect("the update operation");
    let SchemaKind::Object { properties, .. } = &update.spec.input.schema.kind else {
        panic!("an object");
    };
    assert_eq!(properties.keys().collect::<Vec<_>>(), ["page"]);
    assert_eq!(
        properties["page"].schema.description.as_deref(),
        Some("ID of the Privacy Policy page, 0 for none.")
    );
    for name in [READ, CREATE] {
        assert!(operations.iter().any(|o| o.route.as_str() == name));
    }
}
