//! `settings/writing` over fakes, named after the reference's `WP_Test_REST_Admin_Writing_Settings_Controller` cases.

mod support;

use std::cell::Cell;
use std::collections::BTreeMap;
use std::rc::Rc;

use speedyspec_admin_contracts::{AdminCall, AdminReply, RouteName};
use speedyspec_admin_settings::{
    SettingsController, SettingsPorts, SettingsPortsFactory, WritingSettings,
};
use speedyspec_operation_contracts::Value;
use speedyspec_rest_contracts::RestMethod;
use speedyspec_wp_hooks_contracts::HookValue;
use support::classic::{Classic, Registrations, Screen};
use support::writing::{Formats, Terms};
use support::{World, map, s};

/// The `writing` group of the allowed options with every part.
const WRITING_GROUP: [&str; 12] = [
    "use_smilies",
    "use_balanceTags",
    "default_category",
    "default_post_format",
    "default_link_category",
    "mailserver_url",
    "mailserver_port",
    "mailserver_login",
    "mailserver_pass",
    "default_email_category",
    "default_pingback_flag",
    "ping_sites",
];

const MAIL_FIELDS: [&str; 5] = [
    "mailserver_url",
    "mailserver_port",
    "mailserver_login",
    "mailserver_pass",
    "default_email_category",
];

/// A site with the Writing Settings screen: the world, the classic screen, the registrations, the term dropdowns, and
/// which areas are bound.
struct Site {
    world: Rc<World>,
    screen: Rc<Screen>,
    registrations: Rc<Registrations>,
    terms: Rc<Terms>,
    multisite: Cell<bool>,
    taxonomy: Cell<bool>,
    posts: Cell<bool>,
    /// The page, shared by every call as the operation shares it.
    page: Rc<WritingSettings>,
}

impl Site {
    /// A public single site installed with a current version, without the Link Manager, with two categories and an
    /// administrator.
    fn new() -> Rc<Site> {
        let world = World::new();
        let screen = Screen::new(world.log.clone());
        let registrations = Registrations::new(
            world.log.clone(),
            screen.current.clone(),
            screen.exiting.clone(),
        );
        let terms = Rc::new(Terms::new(world.log.clone()));
        terms.set("category", &[(1, "Uncategorized", 0), (5, "Notes", 0)]);
        terms.set("link_category", &[(2, "Blogroll", 0)]);
        world
            .site_options
            .borrow_mut()
            .insert("initial_db_version".into(), HookValue::Int(60000));
        for (name, value) in [
            ("blog_public", "1"),
            ("link_manager_enabled", "0"),
            ("use_smilies", "1"),
            ("use_balanceTags", "0"),
            ("default_category", "1"),
            ("default_post_format", "aside"),
            ("default_link_category", "2"),
            ("mailserver_url", "mail.example.com"),
            ("mailserver_port", "110"),
            ("mailserver_login", "login@example.com"),
            ("mailserver_pass", "password"),
            ("default_email_category", "1"),
            ("ping_sites", "https://rpc.pingomatic.com/"),
        ] {
            world
                .options
                .borrow_mut()
                .insert(name.into(), HookValue::Str(value.into()));
        }
        *world.allowed.borrow_mut() = vec![(
            "writing".into(),
            WRITING_GROUP.iter().map(|o| (*o).to_owned()).collect(),
        )];
        Rc::new(Site {
            world,
            screen,
            registrations,
            terms,
            multisite: Cell::new(false),
            taxonomy: Cell::new(true),
            posts: Cell::new(true),
            page: Rc::new(WritingSettings::default()),
        })
    }

    /// Every part of the screen: the Formatting checkboxes (an install older than WordPress 4.3), the Link Manager,
    /// post by email and the update services.
    fn every_part(&self) {
        self.site_option("initial_db_version", HookValue::Int(30000));
        self.option("link_manager_enabled", "1");
    }

    /// A filter answering `value`.
    fn filter(&self, hook: &str, value: Value) {
        self.world.filters.borrow_mut().insert(hook.into(), value);
    }

    fn ports(&self) -> SettingsPorts {
        let mut p = self.world.ports();
        p.shell.multisite = self.multisite.get();
        p.shell.classic = Rc::new(Classic(self.screen.clone()));
        p.sections = Some(self.registrations.clone());
        if self.taxonomy.get() {
            p.terms = Some(self.terms.clone());
        }
        if self.posts.get() {
            p.formats = Some(Rc::new(Formats));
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

    fn site_option(&self, name: &str, value: HookValue) {
        self.world
            .site_options
            .borrow_mut()
            .insert(name.into(), value);
    }

    fn stored(&self, name: &str) -> Option<HookValue> {
        self.world.options.borrow().get(name).cloned()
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
        "ss-admin-api/settings-writing-read"
    } else {
        "ss-admin-api/settings-writing-update"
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

fn category(value: i64, label: &str, depth: i64) -> Value {
    map(&[
        ("value", Value::Int(value)),
        ("label", s(label)),
        ("depth", Value::Int(depth)),
    ])
}

/// Every part off: a current install, no Link Manager, both configuration filters false, a private site.
fn parts_off(site: &Site) {
    site.filter("enable_post_by_email_configuration", Value::Bool(false));
    site.filter("enable_update_services_configuration", Value::Bool(false));
    site.option("blog_public", "0");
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
            "default_category",
            "default_post_format",
            "mailserver_url",
            "mailserver_port",
            "mailserver_login",
            "mailserver_pass",
            "default_email_category",
            "ping_sites",
            "unshown",
            "choices",
            "flags",
            "randomStrings",
            "locked",
            "multisite",
            "legacySections",
        ]
    );
    assert_eq!(get(data, &["default_category"]), &Value::Int(1));
    assert_eq!(get(data, &["default_post_format"]), &s("aside"));
    assert_eq!(get(data, &["mailserver_port"]), &s("110"));
    assert_eq!(get(data, &["unshown"]), &strings(&[]));
    assert_eq!(get(data, &["locked"]), &strings(&[]));
    assert_eq!(keys(get(data, &["choices"])), ["categories", "postFormats"]);
    assert_eq!(
        get(data, &["flags"]),
        &map(&[
            ("formatting", Value::Bool(false)),
            ("linkManager", Value::Bool(false)),
            ("postByEmail", Value::Bool(true)),
            ("updateServices", Value::Bool(true)),
            ("blogPublic", Value::Bool(true)),
        ])
    );
}

#[test]
fn parts_follow_the_classic_conditions() {
    type Enable = fn(&Site);
    let cases: [(&str, Enable, &[&str]); 5] = [
        (
            "formatting",
            |site| site.site_option("initial_db_version", HookValue::Int(32452)),
            &["use_smilies", "use_balanceTags"],
        ),
        (
            "linkManager",
            |site| site.option("link_manager_enabled", "1"),
            &["default_link_category"],
        ),
        (
            "postByEmail",
            |site| site.filter("enable_post_by_email_configuration", Value::Bool(true)),
            &MAIL_FIELDS,
        ),
        (
            "updateServices",
            |site| site.filter("enable_update_services_configuration", Value::Bool(true)),
            &[],
        ),
        ("blogPublic", |site| site.option("blog_public", "1"), &[]),
    ];
    for (flag, enable, fields) in cases {
        let site = Site::new();
        parts_off(&site);
        let data = site.read().body;
        assert_eq!(
            get(&data, &["flags", flag]),
            &Value::Bool(false),
            "{flag} off"
        );
        for field in fields {
            assert!(data.get(field).is_none(), "{field} without {flag}");
        }
        assert!(data.get("ping_sites").is_none());

        enable(&site);
        let data = site.read().body;
        assert_eq!(
            get(&data, &["flags", flag]),
            &Value::Bool(true),
            "{flag} on"
        );
        for field in fields {
            assert!(data.get(field).is_some(), "{field} with {flag}");
        }
        // The mail table and its section only with post by email.
        let mail = flag == "postByEmail";
        assert_eq!(
            site.world
                .log()
                .contains(&"fields writing post_via_email".to_owned()),
            mail,
            "{flag}"
        );
    }

    // An install whose version is not known is an old one, as PHP compares `false < 32453`.
    let site = Site::new();
    site.world.site_options.borrow_mut().clear();
    assert_eq!(
        get(&site.read().body, &["flags", "formatting"]),
        &Value::Bool(true)
    );
}

#[test]
fn ping_sites_condition() {
    for (enabled, public, field) in [
        (true, "1", true),
        (true, "0", false),
        (false, "1", false),
        (false, "0", false),
    ] {
        let site = Site::new();
        site.filter("enable_update_services_configuration", Value::Bool(enabled));
        site.option("blog_public", public);
        let data = site.read().body;
        assert_eq!(
            data.get("ping_sites").is_some(),
            field,
            "{enabled} {public}"
        );
        assert_eq!(
            get(&data, &["flags", "updateServices"]),
            &Value::Bool(enabled)
        );
        assert_eq!(
            get(&data, &["flags", "blogPublic"]),
            &Value::Bool(public == "1")
        );
    }

    // `blog_public` is compared with `'1'` strictly, as the classic screen compares it.
    let site = Site::new();
    site.world
        .options
        .borrow_mut()
        .insert("blog_public".into(), HookValue::Int(1));
    let data = site.read().body;
    assert_eq!(get(&data, &["flags", "blogPublic"]), &Value::Bool(false));
    assert!(data.get("ping_sites").is_none());
}

#[test]
fn configuration_filters_run_once_per_call() {
    let site = Site::new();
    let post_by_email = "filter enable_post_by_email_configuration";
    let update_services = "filter enable_update_services_configuration";
    let version = "get_site_option initial_db_version";

    site.read();
    assert_eq!(site.count(post_by_email), 1, "one read");
    assert_eq!(site.count(update_services), 1, "one read");
    assert_eq!(site.count(version), 1, "one read");

    let reply = site.save(map(&[("default_post_format", s("quote"))]));
    assert_eq!(reply.status, 200, "{:?}", reply.body);
    assert_eq!(site.stored("default_post_format"), Some(str("quote")));
    assert_eq!(
        site.count(update_services),
        3,
        "the save request: once for the save, once for the settings it returns"
    );
    assert_eq!(site.count(post_by_email), 3);
    assert_eq!(site.count(version), 3);

    // The save's conditions end with it: the next read computes its own.
    site.filter("enable_post_by_email_configuration", Value::Bool(false));
    assert!(site.read().body.get("mailserver_url").is_none());
    assert_eq!(site.count(post_by_email), 4);
}

#[test]
fn category_choices_are_a_tree_by_name() {
    let site = Site::new();
    site.terms.set(
        "category",
        &[
            (11, "Alpha & Co", 0),
            (10, "Zeta", 0),
            (12, "Beta child", 1),
            (13, "Gamma grandchild", 2),
        ],
    );
    site.option("default_category", "12");
    let data = site.read().body;
    assert_eq!(
        get(&data, &["choices", "categories"]),
        &Value::List(vec![
            category(11, "Alpha & Co", 0),
            category(10, "Zeta", 0),
            category(12, "Beta child", 1),
            category(13, "Gamma grandchild", 2),
        ]),
        "the classic selector's order, with each depth"
    );
    assert_eq!(get(&data, &["default_category"]), &Value::Int(12));
    assert_eq!(
        get(&data, &["default_email_category"]),
        &Value::Int(11),
        "a category that is not a choice shows the first"
    );
    assert_eq!(
        get(&data, &["unshown"]),
        &strings(&["default_email_category"])
    );
    assert_eq!(
        site.count("dropdown category"),
        1,
        "read once for both selects"
    );
}

#[test]
fn category_labels_follow_list_cats() {
    // The port applies `list_cats` (markup removed, references decoded): its labels are shown as they are.
    let site = Site::new();
    site.terms.set(
        "category",
        &[(1, "Uncategorized", 0), (7, "Filtered & Plain", 0)],
    );
    let data = site.read().body;
    assert_eq!(
        get(&data, &["choices", "categories", "1", "label"]),
        &s("Filtered & Plain")
    );

    // With the Link Manager, the link categories are choices too, read from their own taxonomy.
    site.option("link_manager_enabled", "1");
    let data = site.read().body;
    assert_eq!(
        keys(get(&data, &["choices"])),
        ["categories", "postFormats", "linkCategories"]
    );
    assert_eq!(
        get(&data, &["choices", "linkCategories"]),
        &Value::List(vec![category(2, "Blogroll", 0)])
    );
    assert_eq!(get(&data, &["default_link_category"]), &Value::Int(2));
    assert_eq!(site.count("dropdown link_category"), 1);
}

#[test]
fn post_format_choices() {
    let site = Site::new();
    let data = site.read().body;
    let expected: Vec<Value> = [
        ("0", "Standard"),
        ("aside", "Aside"),
        ("chat", "Chat"),
        ("gallery", "Gallery"),
        ("link", "Link"),
        ("image", "Image"),
        ("quote", "Quote"),
        ("status", "Status"),
        ("video", "Video"),
        ("audio", "Audio"),
    ]
    .iter()
    .map(|(value, label)| map(&[("value", s(value)), ("label", s(label))]))
    .collect();
    assert_eq!(
        get(&data, &["choices", "postFormats"]),
        &Value::List(expected)
    );

    // A format that is not offered shows the standard one.
    site.option("default_post_format", "unknown");
    let data = site.read().body;
    assert_eq!(get(&data, &["default_post_format"]), &s("0"));
    assert_eq!(get(&data, &["unshown"]), &strings(&["default_post_format"]));

    // Only the formats the selector lists are saved.
    let reply = site.save(map(&[("default_post_format", s("novel"))]));
    assert_eq!(reply.status, 400);
    assert_eq!(
        get(&reply.body, &["data", "params", "default_post_format"]),
        &s(
            "default_post_format is not one of 0, aside, chat, gallery, link, image, quote, status, video, and audio."
        )
    );
    assert!(site.written().is_empty());
}

#[test]
fn random_strings() {
    let site = Site::new();
    let data = site.read().body;
    assert_eq!(
        get(&data, &["randomStrings"]),
        &strings(&["pw000001", "pw000002", "pw000003"])
    );
    assert_eq!(site.count("wp_generate_password 8 false"), 3);

    // Without post by email, none.
    site.filter("enable_post_by_email_configuration", Value::Bool(false));
    assert_eq!(get(&site.read().body, &["randomStrings"]), &strings(&[]));
    assert_eq!(site.count("wp_generate_password 8 false"), 3);

    // A `random_password` filter that dies is answered as the shell answers it, and nothing runs after it.
    let site = Site::new();
    *site.world.dying_helper.borrow_mut() = Some("wp_generate_password");
    let reply = site.read();
    assert_eq!(reply.status, 500);
    assert_eq!(get(&reply.body, &["code"]), &s("wp_die"));
    assert_eq!(site.count("wp_generate_password 8 false"), 1);
    assert!(
        !site
            .world
            .log()
            .contains(&"enter options-writing".to_owned())
    );
}

#[test]
fn unavailable_field_refused() {
    let cases = [
        ("use_smilies", Value::Bool(true)),
        ("default_link_category", Value::Int(2)),
        ("mailserver_url", s("mail.example.org")),
        ("default_email_category", Value::Int(1)),
        ("ping_sites", s("https://rpc.example.org/")),
    ];
    for (field, value) in cases {
        let site = Site::new();
        site.filter("enable_post_by_email_configuration", Value::Bool(false));
        site.option("blog_public", "0");
        let reply = site.save(map(&[
            ("default_post_format", s("quote")),
            (field, value.clone()),
        ]));
        assert_eq!(reply.status, 400, "{field}");
        assert_eq!(get(&reply.body, &["code"]), &s("rest_invalid_param"));
        assert_eq!(keys(get(&reply.body, &["data", "params"])), [field]);
        assert_eq!(site.stored("default_post_format"), Some(str("aside")));
        assert!(site.written().is_empty(), "{field}");
    }

    // A dying configuration filter is answered as the shell answers it, before anything is read or written.
    let site = Site::new();
    site.world
        .dying_filters
        .borrow_mut()
        .insert("enable_post_by_email_configuration".into());
    let reply = site.save(map(&[("default_post_format", s("quote"))]));
    assert_eq!(reply.status, 500);
    assert_eq!(get(&reply.body, &["code"]), &s("wp_die"));
    assert!(site.written().is_empty());
    assert_eq!(site.count("filter enable_update_services_configuration"), 0);
}

#[test]
fn multisite_update_services_have_no_field() {
    let site = Site::new();
    site.multisite.set(true);
    site.filter("enable_update_services_configuration", Value::Bool(true));
    let data = site.read().body;
    assert_eq!(get(&data, &["flags", "updateServices"]), &Value::Bool(true));
    assert!(data.get("ping_sites").is_none());
    assert_eq!(get(&data, &["multisite"]), &Value::Bool(true));

    let reply = site.save(map(&[("ping_sites", s("https://elsewhere.example.org/"))]));
    assert_eq!(reply.status, 400);
    assert_eq!(keys(get(&reply.body, &["data", "params"])), ["ping_sites"]);
    assert!(site.written().is_empty());
}

#[test]
fn taxonomy_unbound_unavailable() {
    let site = Site::new();
    site.every_part();
    site.taxonomy.set(false);
    site.option("default_category", "9999");
    let reply = site.read();
    assert_eq!(reply.status, 200);
    let data = &reply.body;
    assert_eq!(
        get(data, &["choices", "categories"]),
        &Value::List(Vec::new())
    );
    assert_eq!(
        get(data, &["choices", "linkCategories"]),
        &Value::List(Vec::new())
    );
    // The stored values are shown as they are, so a save that posts them back keeps them.
    assert_eq!(get(data, &["default_category"]), &Value::Int(9999));
    assert_eq!(get(data, &["default_link_category"]), &Value::Int(2));
    assert_eq!(get(data, &["default_email_category"]), &Value::Int(1));
    assert_eq!(
        get(data, &["unshown"]),
        &strings(&[]),
        "no select is unshown"
    );
    assert_eq!(get(data, &["unavailable"]), &strings(&["taxonomy"]));
    assert!(site.world.log().iter().all(|e| !e.starts_with("dropdown")));

    // The post formats through an unbound `posts` area.
    site.posts.set(false);
    site.option("default_post_format", "unknown");
    let data = site.read().body;
    assert_eq!(
        get(&data, &["choices", "postFormats"]),
        &Value::List(Vec::new())
    );
    assert_eq!(get(&data, &["default_post_format"]), &s("unknown"));
    assert_eq!(
        get(&data, &["unavailable"]),
        &strings(&["taxonomy", "posts"])
    );
}
