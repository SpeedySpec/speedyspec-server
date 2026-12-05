//! `settings/reading` over fakes, named after the reference's `WP_Test_REST_Admin_Reading_Settings_Controller` cases.

mod support;

use std::cell::Cell;
use std::collections::BTreeMap;
use std::rc::Rc;

use speedyspec_admin_contracts::{AdminCall, AdminReply, RouteName};
use speedyspec_admin_settings::{
    ReadingSettings, SettingsController, SettingsPorts, SettingsPortsFactory,
};
use speedyspec_operation_contracts::Value;
use speedyspec_rest_contracts::RestMethod;
use speedyspec_wp_hooks_contracts::HookValue;
use support::classic::{Classic, Registrations, Screen};
use support::reading::Pages;
use support::{World, map, s};

/// The `reading` group of the classic allowed options on a UTF-8 site (no `blog_charset`, and never
/// `wp_page_for_privacy_policy`).
const READING_GROUP: [&str; 7] = [
    "posts_per_page",
    "posts_per_rss",
    "rss_use_excerpt",
    "show_on_front",
    "page_on_front",
    "page_for_posts",
    "blog_public",
];

/// A radio button a privacy plugin prints on `blog_privacy_selector`.
const PLUGIN_RADIO: &str = "<input id=\"blog-norobots\" type=\"radio\" name=\"blog_public\" value=\"-1\"  checked='checked' /><label for=\"blog-norobots\">Members only</label>";

/// A site with the Reading Settings screen: the world, the classic screen, the registrations, the pages, and whether
/// the `posts` area is bound.
struct Site {
    world: Rc<World>,
    screen: Rc<Screen>,
    registrations: Rc<Registrations>,
    pages: Rc<Pages>,
    posts: Cell<bool>,
    page: Rc<ReadingSettings>,
}

impl Site {
    /// A UTF-8 single site showing the latest posts, with one page (`Home`, 7) and an administrator.
    fn new() -> Rc<Site> {
        let world = World::new();
        let screen = Screen::new(world.log.clone());
        let registrations = Registrations::new(
            world.log.clone(),
            screen.current.clone(),
            screen.exiting.clone(),
        );
        let pages = Rc::new(Pages::new(world.log.clone()));
        pages.set(&[(7, "Home", 0)]);
        for (name, value) in [
            ("show_on_front", "posts"),
            ("page_on_front", "0"),
            ("page_for_posts", "0"),
            ("posts_per_page", "12"),
            ("posts_per_rss", "7"),
            ("rss_use_excerpt", "1"),
            ("blog_public", "1"),
            ("blog_charset", "UTF-8"),
            ("wp_page_for_privacy_policy", "0"),
        ] {
            world
                .options
                .borrow_mut()
                .insert(name.into(), HookValue::Str(value.into()));
        }
        *world.allowed.borrow_mut() = vec![(
            "reading".into(),
            READING_GROUP.iter().map(|o| (*o).to_owned()).collect(),
        )];
        Rc::new(Site {
            world,
            screen,
            registrations,
            pages,
            posts: Cell::new(true),
            page: Rc::new(ReadingSettings),
        })
    }

    fn ports(&self) -> SettingsPorts {
        let mut p = self.world.ports();
        p.shell.classic = Rc::new(Classic(self.screen.clone()));
        p.sections = Some(self.registrations.clone());
        if self.posts.get() {
            p.pages = Some(self.pages.clone());
        }
        p
    }

    fn factory(self: &Rc<Self>) -> SettingsPortsFactory {
        let site = self.clone();
        Rc::new(move || site.ports())
    }

    fn controller(self: &Rc<Self>) -> SettingsController {
        SettingsController {
            page: self.page.clone(),
            ports: self.factory(),
        }
    }

    fn option(&self, name: &str, value: &str) {
        self.world
            .options
            .borrow_mut()
            .insert(name.into(), HookValue::Str(value.into()));
    }

    fn stored(&self, name: &str) -> Option<HookValue> {
        self.world.options.borrow().get(name).cloned()
    }

    /// Each `update_option()` of `name`: the value it was given.
    fn writes(&self, name: &str) -> Vec<HookValue> {
        self.world
            .written
            .borrow()
            .iter()
            .filter(|(written, _)| written == name)
            .map(|(_, value)| value.clone())
            .collect()
    }

    fn written(&self) -> Vec<String> {
        self.world
            .written
            .borrow()
            .iter()
            .map(|(name, _)| name.clone())
            .collect()
    }

    /// How many times the log has `entry`.
    fn count(&self, entry: &str) -> usize {
        self.world.log().iter().filter(|e| *e == entry).count()
    }

    /// The position of the first `entry` in the log.
    fn at(&self, entry: &str) -> usize {
        let log = self.world.log();
        log.iter()
            .position(|e| e == entry)
            .unwrap_or_else(|| panic!("no {entry} in {log:?}"))
    }

    /// A `blog_privacy_selector` callback printing `html`.
    fn privacy_selector(&self, html: &str) {
        self.world
            .hooked
            .borrow_mut()
            .insert("blog_privacy_selector".into());
        self.screen
            .actions
            .borrow_mut()
            .insert("blog_privacy_selector".into(), Ok(html.to_owned()));
    }

    fn read(self: &Rc<Self>) -> AdminReply {
        self.controller()
            .read(&call(RestMethod::Get, Value::Map(Default::default())))
            .expect("an answer")
    }

    fn save(self: &Rc<Self>, body: Value) -> AdminReply {
        self.controller()
            .update(&call(RestMethod::Post, body))
            .expect("an answer")
    }
}

fn call(method: RestMethod, body: Value) -> AdminCall {
    let name = if method == RestMethod::Get {
        "ss-admin-api/settings-reading-read"
    } else {
        "ss-admin-api/settings-reading-update"
    };
    AdminCall {
        route: RouteName::new(name).unwrap(),
        method,
        path_params: BTreeMap::new(),
        query: BTreeMap::new(),
        body,
        user: Some(1),
        headers: BTreeMap::new(),
        raw_body: Vec::new(),
    }
}

fn str(text: &str) -> HookValue {
    HookValue::Str(text.into())
}

fn get<'a>(value: &'a Value, path: &[&str]) -> &'a Value {
    path.iter().fold(value, |value, key| match value {
        Value::List(items) => &items[key.parse::<usize>().expect("an index")],
        value => value
            .get(key)
            .unwrap_or_else(|| panic!("no {key} in {value:?}")),
    })
}

fn keys(value: &Value) -> Vec<&str> {
    match value {
        Value::Map(entries) => entries.keys().map(String::as_str).collect(),
        other => panic!("not a map: {other:?}"),
    }
}

fn strings(values: &[&str]) -> Value {
    Value::List(values.iter().map(|v| s(v)).collect())
}

fn choice(value: i64, label: &str, depth: i64) -> Value {
    map(&[
        ("value", Value::Int(value)),
        ("label", s(label)),
        ("depth", Value::Int(depth)),
    ])
}

#[test]
fn get_item() {
    let site = Site::new();
    let reply = site.read();
    assert_eq!(reply.status, 200, "{:?}", reply.body);
    let data = &reply.body;
    assert_eq!(
        keys(data),
        [
            "show_on_front",
            "page_on_front",
            "page_for_posts",
            "posts_per_page",
            "posts_per_rss",
            "rss_use_excerpt",
            "blog_public",
            "unshown",
            "choices",
            "flags",
            "warnings",
            "locked",
            "multisite",
            "legacySections",
        ]
    );
    assert_eq!(get(data, &["show_on_front"]), &s("posts"));
    assert_eq!(get(data, &["page_on_front"]), &Value::Int(0));
    assert_eq!(get(data, &["posts_per_page"]), &Value::Int(12));
    assert_eq!(get(data, &["posts_per_rss"]), &Value::Int(7));
    assert_eq!(get(data, &["rss_use_excerpt"]), &s("1"));
    assert_eq!(
        get(data, &["blog_public"]),
        &Value::Bool(false),
        "the checkbox, unchecked over 1"
    );
    assert_eq!(get(data, &["unshown"]), &strings(&[]));
    assert_eq!(
        get(data, &["choices"]),
        &map(&[
            ("pageOnFront", Value::List(vec![choice(7, "Home", 0)])),
            ("pageForPosts", Value::List(vec![choice(7, "Home", 0)])),
        ])
    );
    assert_eq!(
        get(data, &["flags"]),
        &map(&[
            ("pages", Value::Bool(true)),
            ("privacySelector", Value::Bool(false)),
            ("blogCharset", Value::Bool(false)),
        ])
    );
    assert_eq!(
        get(data, &["warnings"]),
        &map(&[
            ("frontPage", Value::Bool(false)),
            ("privacyPolicy", Value::Bool(false)),
        ])
    );
    assert_eq!(get(data, &["locked"]), &strings(&[]));
    assert_eq!(get(data, &["multisite"]), &Value::Bool(false));
    assert_eq!(
        get(data, &["legacySections", "actions"]),
        &map(&[(
            "blog_privacy_selector",
            map(&[
                ("hooked", Value::Bool(false)),
                ("html", s("")),
                ("error", Value::Bool(false)),
            ])
        )])
    );
    assert!(site.written().is_empty(), "nothing to fix");
}

#[test]
fn without_pages_show_on_front_is_set_to_posts() {
    let site = Site::new();
    site.pages.set(&[]);
    site.option("show_on_front", "page");
    site.option("page_on_front", "5");

    let data = site.read().body;
    assert_eq!(
        site.writes("show_on_front"),
        [str("posts")],
        "written on read"
    );
    assert_eq!(get(&data, &["show_on_front"]), &s("posts"));
    assert_eq!(get(&data, &["flags", "pages"]), &Value::Bool(false));
    assert_eq!(
        get(&data, &["choices", "pageOnFront"]),
        &Value::List(Vec::new())
    );
    assert_eq!(
        get(&data, &["choices", "pageForPosts"]),
        &Value::List(Vec::new())
    );
    assert_eq!(get(&data, &["warnings", "frontPage"]), &Value::Bool(false));
    // Without selectors the stored page is kept as it is.
    assert_eq!(get(&data, &["page_on_front"]), &Value::Int(5));
    assert!(site.world.log().iter().all(|e| !e.starts_with("dropdown")));
    // The fix comes first: before the screen is entered.
    assert!(site.at("update_option show_on_front") < site.at("enter options-reading"));

    // Already `posts`: nothing is written.
    site.read();
    assert_eq!(site.writes("show_on_front").len(), 1);

    // A plugin's `update_option` hook that dies is answered on the read, and nothing runs after it.
    let site = Site::new();
    site.pages.set(&[]);
    site.option("show_on_front", "page");
    site.world
        .dying_updates
        .borrow_mut()
        .insert("show_on_front".into());
    let reply = site.read();
    assert_eq!(reply.status, 500);
    assert_eq!(get(&reply.body, &["code"]), &s("wp_die"));
    assert_eq!(site.count("is_utf8_charset"), 0);
    assert_eq!(site.count("enter options-reading"), 0);

    // With `posts` unbound, whether the site has pages is not known: nothing is read or written.
    let site = Site::new();
    site.posts.set(false);
    site.option("show_on_front", "page");
    site.option("page_on_front", "5");
    let data = site.read().body;
    assert!(site.written().is_empty());
    assert_eq!(site.count("has_pages"), 0);
    assert_eq!(get(&data, &["show_on_front"]), &s("page"));
    assert_eq!(get(&data, &["page_on_front"]), &Value::Int(5));
    assert_eq!(get(&data, &["flags", "pages"]), &Value::Bool(false));
    assert_eq!(get(&data, &["unavailable"]), &strings(&["posts"]));
}

#[test]
fn static_homepage_without_pages_is_fixed_on_read() {
    for (on_front, for_posts, expected) in [
        (false, false, "posts"),
        (true, false, "page"),
        (false, true, "page"),
        (true, true, "page"),
    ] {
        let site = Site::new();
        site.option("show_on_front", "page");
        site.option("page_on_front", if on_front { "7" } else { "0" });
        site.option("page_for_posts", if for_posts { "7" } else { "0" });

        let data = site.read().body;
        assert_eq!(
            get(&data, &["show_on_front"]),
            &s(expected),
            "{on_front} {for_posts}"
        );
        assert_eq!(site.stored("show_on_front"), Some(str(expected)));
        assert_eq!(
            site.writes("show_on_front").len(),
            usize::from(expected == "posts"),
            "{on_front} {for_posts}"
        );
    }
}

#[test]
fn page_choices_are_the_classic_tree() {
    let site = Site::new();
    // The port walks the published pages as the classic selector does and applies `list_pages`; the labels are
    // made text here.
    site.pages.set(&[
        (11, "Alpha &amp; Co", 0),
        (12, "Child", 1),
        (13, "#13 (no title)", 2),
        (10, "<em>Zeta</em> page", 0),
    ]);
    site.option("show_on_front", "page");
    site.option("page_on_front", "12");
    site.option("page_for_posts", "99");

    let data = site.read().body;
    let expected = Value::List(vec![
        choice(11, "Alpha & Co", 0),
        choice(12, "Child", 1),
        choice(13, "#13 (no title)", 2),
        choice(10, "Zeta page", 0),
    ]);
    assert_eq!(get(&data, &["choices", "pageOnFront"]), &expected);
    assert_eq!(get(&data, &["choices", "pageForPosts"]), &expected);
    assert_eq!(
        site.count("dropdown publish"),
        2,
        "one get_pages() per selector, published pages only"
    );
    assert_eq!(get(&data, &["page_on_front"]), &Value::Int(12));
    assert_eq!(
        get(&data, &["page_for_posts"]),
        &Value::Int(0),
        "a page that is not a choice shows \"Select\""
    );
    assert_eq!(get(&data, &["unshown"]), &strings(&["page_for_posts"]));
}

#[test]
fn warnings() {
    // show_on_front, homepage, posts page, privacy policy page, then the two warnings.
    let cases = [
        ("page", "11", "12", "0", false, false),
        ("page", "11", "11", "0", true, false),
        ("posts", "11", "11", "0", false, false),
        ("page", "11", "12", "11", false, true),
        ("page", "11", "12", "12", false, true),
        ("posts", "0", "12", "12", false, true),
    ];
    for (show_on_front, on_front, for_posts, privacy, front_page, privacy_page) in cases {
        let site = Site::new();
        site.pages.set(&[(11, "A", 0), (12, "B", 0)]);
        site.option("show_on_front", show_on_front);
        site.option("page_on_front", on_front);
        site.option("page_for_posts", for_posts);
        site.option("wp_page_for_privacy_policy", privacy);
        assert_eq!(
            get(&site.read().body, &["warnings"]),
            &map(&[
                ("frontPage", Value::Bool(front_page)),
                ("privacyPolicy", Value::Bool(privacy_page)),
            ]),
            "{show_on_front} {on_front} {for_posts} {privacy}"
        );
    }

    // Compared as text: after a save the options may be numbers.
    let site = Site::new();
    site.option("show_on_front", "page");
    site.world
        .options
        .borrow_mut()
        .insert("page_on_front".into(), HookValue::Int(7));
    site.option("page_for_posts", "7");
    site.world
        .options
        .borrow_mut()
        .insert("wp_page_for_privacy_policy".into(), HookValue::Int(7));
    assert_eq!(
        get(&site.read().body, &["warnings"]),
        &map(&[
            ("frontPage", Value::Bool(true)),
            ("privacyPolicy", Value::Bool(true)),
        ])
    );

    // Without pages, none.
    let site = Site::new();
    site.pages.set(&[]);
    site.option("page_on_front", "7");
    site.option("page_for_posts", "7");
    site.option("wp_page_for_privacy_policy", "7");
    assert_eq!(
        get(&site.read().body, &["warnings"]),
        &map(&[
            ("frontPage", Value::Bool(false)),
            ("privacyPolicy", Value::Bool(false)),
        ])
    );
}

/// A stored `show_on_front`, a save's body, and what each page option is given (`None`: not written).
type SelectorCase = (&'static str, Vec<(&'static str, Value)>, Option<HookValue>);

#[test]
fn page_selectors_post_only_with_a_static_page() {
    let page = Value::Int(7);
    let cases: [SelectorCase; 5] = [
        (
            "page",
            vec![("show_on_front", s("posts"))],
            Some(HookValue::Null),
        ),
        (
            "page",
            vec![
                ("show_on_front", s("posts")),
                ("page_on_front", page.clone()),
                ("page_for_posts", page.clone()),
            ],
            Some(HookValue::Null),
        ),
        (
            "posts",
            vec![("posts_per_rss", Value::Int(4))],
            Some(HookValue::Null),
        ),
        ("page", vec![("posts_per_rss", Value::Int(4))], None),
        ("posts", vec![("show_on_front", s("page"))], None),
    ];
    for (stored, body, expected) in cases {
        let site = Site::new();
        site.option("show_on_front", stored);
        site.option("page_on_front", "7");
        site.option("page_for_posts", "7");
        let reply = site.save(map(&body));
        assert_eq!(reply.status, 200, "{:?}", reply.body);
        for field in ["page_on_front", "page_for_posts"] {
            assert_eq!(
                site.writes(field).first().cloned(),
                expected,
                "{stored} {body:?} {field}"
            );
        }
    }

    // A static page given with its pages saves them.
    let site = Site::new();
    let reply = site.save(map(&[
        ("show_on_front", s("page")),
        ("page_on_front", Value::Int(7)),
        ("page_for_posts", Value::Int(0)),
    ]));
    assert_eq!(reply.status, 200, "{:?}", reply.body);
    assert_eq!(site.writes("page_on_front"), [str("7")]);
    assert_eq!(site.writes("page_for_posts"), [str("0")]);
}

#[test]
fn radio_form_without_a_checked_radio_saves_1() {
    let site = Site::new();
    site.privacy_selector(
        "<input id=\"blog-empty\" type=\"radio\" name=\"blog_public\" value=\"\" /><label for=\"blog-empty\">Empty</label>",
    );
    site.option("blog_public", "-2");

    let data = site.read().body;
    assert_eq!(
        get(&data, &["blog_public"]),
        &Value::Bool(false),
        "no radio button has -2"
    );
    assert_eq!(get(&data, &["unshown"]), &strings(&["blog_public"]));

    // None checked posts nothing (which WordPress saves as 1).
    assert_eq!(
        site.save(map(&[("blog_public", Value::Bool(false))]))
            .status,
        200
    );
    assert_eq!(site.writes("blog_public"), [HookValue::Null]);

    // An empty value is a radio button's value: posted as it is.
    assert_eq!(site.save(map(&[("blog_public", s(""))])).status, 200);
    assert_eq!(site.writes("blog_public")[1], str(""));
}

#[test]
fn blog_public_checkbox_matches_classic() {
    for (checked, posted) in [(true, Some(str("0"))), (false, None)] {
        let site = Site::new();
        let reply = site.save(map(&[("blog_public", Value::Bool(checked))]));
        assert_eq!(reply.status, 200, "{:?}", reply.body);
        // As the classic form posts it: `0` when checked, nothing when unchecked (WordPress saves 1).
        assert_eq!(
            site.writes("blog_public"),
            [posted.clone().unwrap_or(HookValue::Null)],
            "{checked}"
        );
        let filled = site.world.filled.borrow()[0].0.clone();
        assert_eq!(
            filled
                .iter()
                .find(|(name, _)| name == "blog_public")
                .map(|(_, v)| v.clone()),
            posted,
            "the bridge's $_POST, {checked}"
        );
    }

    // Shown checked only over a stored 0; a value other than 0 and 1 is unshown.
    for (stored, shown, unshown) in [("0", true, false), ("1", false, false), ("2", false, true)] {
        let site = Site::new();
        site.option("blog_public", stored);
        let data = site.read().body;
        assert_eq!(
            get(&data, &["blog_public"]),
            &Value::Bool(shown),
            "{stored}"
        );
        assert_eq!(
            get(&data, &["unshown"]),
            &strings(if unshown { &["blog_public"] } else { &[] }),
            "{stored}"
        );
    }

    // A list is refused.
    let site = Site::new();
    let reply = site.save(map(&[("blog_public", Value::List(vec![s("1")]))]));
    assert_eq!(reply.status, 400);
    assert_eq!(
        get(&reply.body, &["data", "params", "blog_public"]),
        &s("blog_public is not of type string,integer,boolean.")
    );
    assert!(site.written().is_empty());
}

#[test]
fn privacy_selector_output_and_plugin_radio() {
    let site = Site::new();
    site.option("blog_public", "-1");
    site.privacy_selector(PLUGIN_RADIO);

    let data = site.read().body;
    assert_eq!(
        get(&data, &["flags", "privacySelector"]),
        &Value::Bool(true)
    );
    assert_eq!(get(&data, &["blog_public"]), &s("-1"));
    assert_eq!(get(&data, &["unshown"]), &strings(&[]));
    let action = get(
        &data,
        &["legacySections", "actions", "blog_privacy_selector"],
    );
    assert_eq!(get(action, &["hooked"]), &Value::Bool(true));
    assert_eq!(get(action, &["error"]), &Value::Bool(false));
    assert_eq!(get(action, &["html"]), &s(PLUGIN_RADIO));
    // The radio values are read from the action's output, after it ran.
    assert!(site.at("do_action blog_privacy_selector") < site.at("html_tag_attributes INPUT"));

    for value in ["1", "-1"] {
        let reply = site.save(map(&[("blog_public", s(value))]));
        assert_eq!(reply.status, 200, "{:?}", reply.body);
        assert_eq!(site.writes("blog_public").last(), Some(&str(value)));
    }

    // Only radio buttons named blog_public count: any case of `radio`, `on` without a value; others are not values.
    let site = Site::new();
    site.privacy_selector(concat!(
        "<input type=\"RADIO\" name=\"blog_public\" />",
        "<input type=\"checkbox\" name=\"blog_public\" value=\"-3\" />",
        "<input type=\"radio\" name=\"other\" value=\"-4\" />",
        "<inputx type=\"radio\" name=\"blog_public\" value=\"-5\" />",
    ));
    for (stored, shown) in [
        ("on", s("on")),
        ("-3", Value::Bool(false)),
        ("-4", Value::Bool(false)),
        ("-5", Value::Bool(false)),
        ("0", s("0")),
    ] {
        site.option("blog_public", stored);
        assert_eq!(get(&site.read().body, &["blog_public"]), &shown, "{stored}");
    }
}

#[test]
fn blog_charset_only_without_utf8() {
    let site = Site::new();
    let data = site.read().body;
    assert!(data.get("blog_charset").is_none());
    assert_eq!(get(&data, &["flags", "blogCharset"]), &Value::Bool(false));

    let reply = site.save(map(&[
        ("posts_per_rss", Value::Int(2)),
        ("blog_charset", s("ISO-8859-1")),
    ]));
    assert_eq!(reply.status, 400);
    assert_eq!(get(&reply.body, &["code"]), &s("rest_invalid_param"));
    assert_eq!(
        keys(get(&reply.body, &["data", "params"])),
        ["blog_charset"]
    );
    assert!(site.written().is_empty());

    let site = Site::new();
    site.world.utf8.set(false);
    site.option("blog_charset", "ISO-8859-1");
    site.world
        .allowed
        .borrow_mut()
        .first_mut()
        .unwrap()
        .1
        .push("blog_charset".into());
    let data = site.read().body;
    assert_eq!(get(&data, &["blog_charset"]), &s("ISO-8859-1"));
    assert_eq!(get(&data, &["flags", "blogCharset"]), &Value::Bool(true));
    let reply = site.save(map(&[("blog_charset", s("UTF-8"))]));
    assert_eq!(reply.status, 200, "{:?}", reply.body);
    assert_eq!(site.writes("blog_charset"), [str("UTF-8")]);

    // A save reads the fields as the reference's `update_item()` does: directly, through `get_unavailable_fields()`
    // and through `save()`; then `get_field_for_error()` for the save's one notice ("Settings saved."), and the fresh
    // body. The save's hooks reuse the fields authorization read.
    let site = Site::new();
    let reply = site.save(map(&[("posts_per_rss", Value::Int(2))]));
    assert_eq!(reply.status, 200, "{:?}", reply.body);
    assert!(matches!(get(&reply.body, &["notices"]), Value::List(notices) if notices.len() == 1));
    assert_eq!(site.count("is_utf8_charset"), 5);

    // A plugin failure in the charset's option filters is answered as it failed.
    let site = Site::new();
    *site.world.dying_helper.borrow_mut() = Some("is_utf8_charset");
    let reply = site.read();
    assert_eq!(reply.status, 500);
    assert_eq!(get(&reply.body, &["code"]), &s("wp_die"));
    assert_eq!(site.count("enter options-reading"), 0);
}

#[test]
fn privacy_policy_page_not_saved_from_legacy_values() {
    let site = Site::new();
    let reply = site.save(map(&[(
        "legacy",
        Value::List(vec![map(&[
            ("name", s("wp_page_for_privacy_policy")),
            ("value", s("7")),
        ])]),
    )]));
    assert_eq!(reply.status, 200, "{:?}", reply.body);
    assert!(site.writes("wp_page_for_privacy_policy").is_empty());
    assert_eq!(site.stored("wp_page_for_privacy_policy"), Some(str("0")));
}

#[test]
fn get_body_posted_back_changes_nothing() {
    for selector in [false, true] {
        let site = Site::new();
        site.option("show_on_front", "page");
        site.option("page_on_front", "7");
        if selector {
            site.option("blog_public", "-1");
            site.privacy_selector(PLUGIN_RADIO);
        }
        let body = site.read().body;
        let before: Vec<(String, Option<HookValue>)> = READING_GROUP
            .iter()
            .map(|name| ((*name).to_owned(), site.stored(name)))
            .collect();

        let reply = site.save(body);
        assert_eq!(reply.status, 200, "{:?}", reply.body);
        for (name, value) in before {
            let after = site.stored(&name);
            // `blog_public` unchecked posts nothing, which WordPress saves as the 1 it was.
            if name == "blog_public" && !selector {
                assert_eq!(after, Some(HookValue::Null));
                continue;
            }
            assert_eq!(after, value, "{name} (selector {selector})");
        }
    }
}
