//! `settings/general`, `…/preview` and `…/pending-admin-email` over fakes, named after the reference's
//! `WP_Test_REST_Admin_General_Settings_Controller` cases (and its `-locked` sibling).

mod support;

use std::cell::{Cell, RefCell};
use std::collections::BTreeMap;
use std::rc::Rc;

use speedyspec_admin::{MemoryPageRegistry, MemoryRouteRegistry};
use speedyspec_admin_contracts::{AdminCall, AdminReply, RouteHandler, RouteName, RouteRegistry};
use speedyspec_admin_settings::{
    GeneralSettings, SettingsController, SettingsPage, SettingsPorts, SettingsPortsFactory,
    TimezoneTransition, settings_operations, settings_registrar,
};
use speedyspec_operation_contracts::{SchemaKind, Value};
use speedyspec_rest_contracts::RestMethod;
use speedyspec_wp_hooks_contracts::{HookValue, Key};
use support::general::{Icons, Installed, Network, Offered, Roles};
use support::{World, map, s};

const INVALID_ZONE: &str =
    "The timezone you have entered is not valid. Please select a valid timezone.";

const GENERAL_GROUP: [&str; 14] = [
    "blogname",
    "blogdescription",
    "site_icon",
    "gmt_offset",
    "date_format",
    "time_format",
    "start_of_week",
    "timezone_string",
    "WPLANG",
    "new_admin_email",
    "siteurl",
    "home",
    "users_can_register",
    "default_role",
];

/// A site: the world, and which of the general screen's areas are bound.
struct Site {
    world: Rc<World>,
    multisite: Cell<bool>,
    users: Cell<bool>,
    locales: Cell<bool>,
    translations: RefCell<Option<Offered>>,
    icons: Cell<bool>,
    network: Cell<bool>,
}

impl Site {
    /// A single site with every area bound, WordPress's general options and an administrator (user 1).
    fn new() -> Rc<Site> {
        let mut world = Rc::into_inner(World::new()).expect("unshared");
        world.zones = vec![
            "America/New_York".into(),
            "Asia/Tokyo".into(),
            "Europe/Lisbon".into(),
            "Europe/Paris".into(),
            "Mars/Base".into(),
            "US/Eastern".into(),
            "UTC".into(),
        ];
        let world = Rc::new(world);
        world.caps.borrow_mut().extend(["upload_files".to_owned()]);
        *world.allowed.borrow_mut() = vec![(
            "general".into(),
            GENERAL_GROUP.iter().map(|o| (*o).to_owned()).collect(),
        )];
        for (name, value) in [
            ("blogname", "Tom &amp; Jerry"),
            ("blogdescription", "Untouched"),
            ("site_icon", "0"),
            ("siteurl", "https://site.test"),
            ("home", "https://site.test"),
            ("admin_email", "admin@example.org"),
            ("users_can_register", "0"),
            ("default_role", "subscriber"),
            ("timezone_string", "Europe/Paris"),
            ("gmt_offset", "0"),
            ("date_format", "F j, Y"),
            ("time_format", "g:i a"),
            ("start_of_week", "1"),
        ] {
            world
                .options
                .borrow_mut()
                .insert(name.into(), HookValue::Str(value.into()));
        }
        Rc::new(Site {
            world,
            multisite: Cell::new(false),
            users: Cell::new(true),
            locales: Cell::new(true),
            translations: RefCell::new(Some(Offered::three())),
            icons: Cell::new(true),
            network: Cell::new(true),
        })
    }

    fn ports(&self) -> SettingsPorts {
        let mut p = self.world.ports();
        p.shell.multisite = self.multisite.get();
        if self.network.get() {
            p.shell.sites = Some(Rc::new(Network("Tom &amp; Jerry Network")));
        }
        if self.users.get() {
            p.user_writes = Some(Rc::new(Roles));
        }
        if self.locales.get() {
            p.locales = Some(Rc::new(Installed(vec!["de_DE"])));
        }
        if let Some(offered) = &*self.translations.borrow() {
            p.translations = Some(Rc::new(Offered(offered.0.clone())));
        }
        if self.icons.get() {
            p.site_icons = Some(Rc::new(Icons));
        }
        p
    }

    fn factory(self: &Rc<Self>) -> SettingsPortsFactory {
        let site = self.clone();
        Rc::new(move || site.ports())
    }

    fn controller(self: &Rc<Self>) -> SettingsController {
        SettingsController {
            page: Rc::new(GeneralSettings),
            ports: self.factory(),
        }
    }

    fn option(&self, name: &str, value: HookValue) {
        self.world.options.borrow_mut().insert(name.into(), value);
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

    /// `GET settings/general` as `user`.
    fn read_as(self: &Rc<Self>, user: Option<u64>) -> AdminReply {
        self.controller()
            .read(&call(
                "ss-admin-api/settings-general-read",
                RestMethod::Get,
                user,
                &[],
                Value::Map(Default::default()),
            ))
            .expect("an answer")
    }

    fn read(self: &Rc<Self>) -> AdminReply {
        self.read_as(Some(1))
    }

    /// `POST settings/general` with `body`, as the administrator.
    fn save(self: &Rc<Self>, body: Value) -> AdminReply {
        self.controller()
            .update(&call(
                "ss-admin-api/settings-general-update",
                RestMethod::Post,
                Some(1),
                &[],
                body,
            ))
            .expect("an answer")
    }

    /// The plain route `name`, registered by the settings registrar, called with `method`, `query` and `user`.
    fn plain(
        self: &Rc<Self>,
        name: &str,
        method: RestMethod,
        user: Option<u64>,
        query: &[(&str, Value)],
    ) -> AdminReply {
        let routes = MemoryRouteRegistry::new();
        settings_registrar(self.factory())(&MemoryPageRegistry::new(), &routes);
        let route = routes
            .routes()
            .into_iter()
            .find(|r| r.name.as_str() == name)
            .expect("the route");
        assert_eq!(route.methods, [method]);
        assert!(route.hooks.is_empty(), "a plain route fires no hook");
        let RouteHandler::Plain(handler) = &route.handler else {
            panic!("a plain route");
        };
        handler
            .handle(&call(
                name,
                method,
                user,
                query,
                Value::Map(Default::default()),
            ))
            .expect("an answer")
    }

    fn preview(self: &Rc<Self>, query: &[(&str, Value)]) -> AdminReply {
        self.plain(
            "ss-admin-api/settings-general-preview",
            RestMethod::Get,
            Some(1),
            query,
        )
    }
}

fn call(
    name: &str,
    method: RestMethod,
    user: Option<u64>,
    query: &[(&str, Value)],
    body: Value,
) -> AdminCall {
    AdminCall {
        route: RouteName::new(name).unwrap(),
        method,
        path_params: BTreeMap::new(),
        query: query
            .iter()
            .map(|(k, v)| ((*k).to_owned(), v.clone()))
            .collect(),
        body,
        user,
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

fn list(value: &Value) -> &[Value] {
    match value {
        Value::List(items) => items,
        other => panic!("not a list: {other:?}"),
    }
}

fn keys(value: &Value) -> Vec<&str> {
    match value {
        Value::Map(entries) => entries.keys().map(String::as_str).collect(),
        other => panic!("not a map: {other:?}"),
    }
}

fn pluck(items: &Value, key: &str) -> Vec<Value> {
    list(items)
        .iter()
        .map(|item| get(item, &[key]).clone())
        .collect()
}

fn strings(values: &[&str]) -> Value {
    Value::List(values.iter().map(|v| s(v)).collect())
}

// ---- Reads ----------------------------------------------------------------------------------------------------

#[test]
fn get_item() {
    let site = Site::new();
    let reply = site.read();
    assert_eq!(reply.status, 200);
    let data = &reply.body;
    assert_eq!(
        keys(data),
        [
            "blogname",
            "blogdescription",
            "site_icon",
            "siteurl",
            "home",
            "new_admin_email",
            "pending_admin_email",
            "users_can_register",
            "default_role",
            "WPLANG",
            "timezone_string",
            "gmt_offset",
            "date_format",
            "time_format",
            "start_of_week",
            "unshown",
            "choices",
            "preview",
            "locked",
            "multisite",
            "legacySections",
            "unavailable",
        ]
    );
    assert_eq!(
        get(data, &["blogname"]),
        &s("Tom & Jerry"),
        "what the classic field shows"
    );
    assert_eq!(get(data, &["new_admin_email"]), &s("admin@example.org"));
    assert_eq!(get(data, &["pending_admin_email"]), &s(""));
    assert_eq!(get(data, &["users_can_register"]), &Value::Bool(false));
    assert_eq!(get(data, &["timezone_string"]), &s("Europe/Paris"));
    assert_eq!(get(data, &["gmt_offset"]), &Value::Float(0.0));
    assert_eq!(get(data, &["start_of_week"]), &Value::Int(1));
    assert_eq!(get(data, &["unshown"]), &Value::List(Vec::new()));
    assert_eq!(get(data, &["locked"]), &Value::List(Vec::new()));
    assert_eq!(get(data, &["multisite"]), &Value::Bool(false));
    assert_eq!(
        get(data, &["site_icon"]),
        &map(&[("id", Value::Int(0)), ("url", s("")), ("alt", s(""))])
    );
    assert_eq!(
        keys(get(data, &["preview"])),
        [
            "dateFormat",
            "timeFormat",
            "utcTime",
            "localTime",
            "timezoneAbbr",
            "dstNotice"
        ]
    );
    // The sections plugins added are read through the `settings` area, unbound here.
    assert_eq!(get(data, &["unavailable"]), &strings(&["settings"]));
    // The menu (`admin_init`) is loaded first.
    assert_eq!(
        site.world.log().first().map(String::as_str),
        Some("menu Some(1)")
    );
}

#[test]
fn get_item_forbidden_without_manage_options() {
    let site = Site::new();
    let reply = site.read_as(Some(2));
    assert_eq!(reply.status, 403);
    assert_eq!(get(&reply.body, &["code"]), &s("rest_forbidden"));
    assert_eq!(site.read_as(None).status, 401);
}

#[test]
fn get_item_choices() {
    let site = Site::new();
    let reply = site.read();
    let choices = get(&reply.body, &["choices"]);
    assert_eq!(
        keys(choices),
        [
            "roles",
            "languages",
            "languagesComplete",
            "languageSelector",
            "timezones",
            "dateFormats",
            "timeFormats",
            "weekdays",
        ]
    );

    let languages = get(choices, &["languages"]);
    assert_eq!(
        list(languages)[0],
        map(&[
            ("value", s("")),
            ("label", s("English (United States)")),
            ("lang", s("en")),
            ("installed", Value::Bool(true)),
        ]),
        "English (United States) comes first"
    );
    assert_eq!(
        list(languages)[1],
        map(&[
            ("value", s("de_DE")),
            ("label", s("Deutsch")),
            ("lang", s("de")),
            ("installed", Value::Bool(true)),
        ]),
        "the native name of an installed language"
    );
    assert_eq!(get(choices, &["languagesComplete"]), &Value::Bool(true));
    assert_eq!(get(choices, &["languageSelector"]), &Value::Bool(true));

    let groups = pluck(get(choices, &["timezones"]), "group");
    assert!(groups.contains(&s("Europe")));
    assert_eq!(groups.last(), Some(&s("Manual Offsets")));

    let dates = get(choices, &["dateFormats"]);
    assert_eq!(
        pluck(dates, "value"),
        ["F j, Y", "Y-m-d", "m/d/Y", "d/m/Y", "d.m.Y"].map(s)
    );
    assert_eq!(get(dates, &["1", "example"]), &s("Y-m-d@Europe/Paris"));
    assert_eq!(
        pluck(get(choices, &["timeFormats"]), "value"),
        ["g:i a", "g:i A", "H:i"].map(s)
    );

    let weekdays = get(choices, &["weekdays"]);
    assert_eq!(
        pluck(weekdays, "value"),
        (0..=6).map(Value::Int).collect::<Vec<_>>()
    );
    assert_eq!(get(weekdays, &["0", "label"]), &s("Sunday"));

    // The editable roles reversed, without administrator and editor unless one is the default role.
    let roles = get(choices, &["roles"]);
    assert_eq!(
        pluck(roles, "value"),
        ["subscriber", "contributor", "author"].map(s)
    );
    assert_eq!(get(roles, &["0", "label"]), &s("Subscriber (translated)"));

    // In the reference's order: the formats' filters, then the roles'.
    let filters: Vec<String> = site
        .world
        .log()
        .into_iter()
        .filter(|l| l.starts_with("filter "))
        .collect();
    assert_eq!(
        filters,
        [
            "filter date_formats",
            "filter time_formats",
            "filter default_role_dropdown_excluded_roles",
        ]
    );
}

#[test]
fn excluded_role_is_offered_when_it_is_the_default_role() {
    let site = Site::new();
    site.option("default_role", str("editor"));
    let reply = site.read();
    assert_eq!(
        pluck(get(&reply.body, &["choices", "roles"]), "value"),
        ["subscriber", "contributor", "author", "editor"].map(s)
    );
    assert_eq!(get(&reply.body, &["default_role"]), &s("editor"));
}

#[test]
fn get_item_without_available_translations() {
    // The list could not be fetched: only the installed languages, complete (no pack can be installed yet).
    let site = Site::new();
    *site.translations.borrow_mut() = Some(Offered(Vec::new()));
    let reply = site.read();
    let choices = get(&reply.body, &["choices"]);
    let values = pluck(get(choices, &["languages"]), "value");
    assert_eq!(values, [s(""), s("de_DE")]);
    assert_eq!(
        get(choices, &["languages", "1"]),
        &map(&[
            ("value", s("de_DE")),
            ("label", s("de_DE")),
            ("lang", s("")),
            ("installed", Value::Bool(true)),
        ])
    );
    assert_eq!(get(choices, &["languagesComplete"]), &Value::Bool(true));
    assert_eq!(get(&reply.body, &["unavailable"]), &strings(&["settings"]));

    // Unbound: the same, with `i18n` unavailable.
    *site.translations.borrow_mut() = None;
    let reply = site.read();
    let values = pluck(get(&reply.body, &["choices", "languages"]), "value");
    assert_eq!(values, [s(""), s("de_DE")]);
    assert_eq!(
        get(&reply.body, &["unavailable"]),
        &strings(&["i18n", "settings"])
    );
}

#[test]
fn get_item_available_languages_for_installers() {
    // A user who may install languages still gets the installed ones only: no language pack can be installed until
    // phase 8's `LanguagePacks`.
    let site = Site::new();
    site.world
        .caps
        .borrow_mut()
        .push("install_languages".into());
    let reply = site.read();
    let languages = get(&reply.body, &["choices", "languages"]);
    assert_eq!(pluck(languages, "value"), [s(""), s("de_DE")]);
    assert_eq!(get(languages, &["1", "installed"]), &Value::Bool(true));
    assert_eq!(
        get(&reply.body, &["choices", "languagesComplete"]),
        &Value::Bool(true)
    );
}

#[test]
fn wplang_shows_the_site_locale_when_it_is_installed() {
    let site = Site::new();
    *site.world.locale.borrow_mut() = "de_DE".into();
    assert_eq!(get(&site.read().body, &["WPLANG"]), &s("de_DE"));
    *site.world.locale.borrow_mut() = "fr_FR".into();
    assert_eq!(get(&site.read().body, &["WPLANG"]), &s(""));
    // A `WPLANG` constant counts as installed on a single site.
    site.world
        .constants
        .borrow_mut()
        .insert("WPLANG".into(), str("fr_FR"));
    let reply = site.read();
    assert_eq!(get(&reply.body, &["WPLANG"]), &s("fr_FR"));
    assert!(pluck(get(&reply.body, &["choices", "languages"]), "value").contains(&s("fr_FR")));
}

#[test]
fn membership_over_another_value_is_unshown() {
    let site = Site::new();
    site.option("users_can_register", str("2"));
    let data = site.read().body;
    assert_eq!(get(&data, &["users_can_register"]), &Value::Bool(false));
    assert_eq!(get(&data, &["unshown"]), &strings(&["users_can_register"]));

    let reply = site.save(map(&[("users_can_register", Value::Bool(false))]));
    assert_eq!(reply.status, 200);
    // Saved as a classic save saves it: the unchecked box posts nothing, which `sanitize_option()` (the options
    // API's, not faked here) stores as `0`.
    assert_eq!(site.stored("users_can_register"), Some(HookValue::Null));
    site.option("users_can_register", HookValue::Int(0));
    assert_eq!(
        get(&site.read().body, &["unshown"]),
        &Value::List(Vec::new())
    );

    site.option("users_can_register", str("1"));
    assert_eq!(
        get(&site.read().body, &["unshown"]),
        &Value::List(Vec::new())
    );
}

#[test]
fn selects_over_values_they_do_not_have_are_unshown() {
    let site = Site::new();
    site.option("default_role", str("gone"));
    site.option("start_of_week", str("9"));
    let data = site.read().body;
    assert_eq!(
        get(&data, &["default_role"]),
        get(&data, &["choices", "roles", "0", "value"])
    );
    assert_eq!(get(&data, &["start_of_week"]), &Value::Int(0));
    assert_eq!(
        get(&data, &["unshown"]),
        &strings(&["default_role", "start_of_week"])
    );

    site.option("default_role", str("author"));
    site.option("start_of_week", str("3"));
    let data = site.read().body;
    assert_eq!(get(&data, &["default_role"]), &s("author"));
    assert_eq!(get(&data, &["start_of_week"]), &Value::Int(3));
    assert_eq!(get(&data, &["unshown"]), &Value::List(Vec::new()));
}

#[test]
fn date_formats_filter() {
    let site = Site::new();
    site.world.filters.borrow_mut().insert(
        "date_formats".into(),
        strings(&["F j, Y", "Y-m-d", "m/d/Y", "d/m/Y", "d.m.Y", "l, j F"]),
    );
    let reply = site.read();
    let formats = list(get(&reply.body, &["choices", "dateFormats"]));
    let last = formats.last().unwrap();
    assert_eq!(get(last, &["value"]), &s("l, j F"));
    assert_eq!(get(last, &["example"]), &s("l, j F@Europe/Paris"));
}

#[test]
fn time_formats_filter() {
    let site = Site::new();
    site.world
        .filters
        .borrow_mut()
        .insert("time_formats".into(), strings(&["H:i", "H:i"]));
    let reply = site.read();
    assert_eq!(
        pluck(get(&reply.body, &["choices", "timeFormats"]), "value"),
        [s("H:i")],
        "duplicates are removed"
    );
}

#[test]
fn a_dying_formats_filter_is_answered_as_the_shell_answers_it() {
    let site = Site::new();
    site.world
        .dying_filters
        .borrow_mut()
        .insert("date_formats".into());
    let reply = site.read();
    assert_eq!(reply.status, 500);
    assert_eq!(get(&reply.body, &["code"]), &s("wp_die"));
    assert_eq!(get(&reply.body, &["message"]), &s("date_formats died"));

    // A filter that answers no array is `array_unique()`'s TypeError.
    let site = Site::new();
    site.world
        .filters
        .borrow_mut()
        .insert("time_formats".into(), s("H:i"));
    let reply = site.read();
    assert_eq!(reply.status, 500);
    assert_eq!(get(&reply.body, &["code"]), &s("internal_server_error"));
}

#[test]
fn a_helper_die_is_answered_as_the_shell_answers_it() {
    let site = Site::new();
    *site.world.dying_helper.borrow_mut() = Some("date_i18n");
    let reply = site.read();
    assert_eq!(reply.status, 500);
    assert_eq!(get(&reply.body, &["code"]), &s("wp_die"));
    assert_eq!(get(&reply.body, &["message"]), &s("date_i18n died"));
}

#[test]
fn deprecated_zone_is_listed_first() {
    let site = Site::new();
    site.option("timezone_string", str("US/Eastern"));
    let reply = site.read();
    let first = &list(get(&reply.body, &["choices", "timezones"]))[0];
    assert_eq!(
        first,
        &map(&[
            ("group", s("")),
            (
                "options",
                Value::List(vec![map(&[
                    ("value", s("US/Eastern")),
                    ("label", s("US/Eastern"))
                ])])
            ),
        ])
    );
}

#[test]
fn get_item_preview() {
    let site = Site::new();
    site.option("date_format", str("Y-m-d"));
    site.world
        .dst
        .borrow_mut()
        .insert("Europe/Paris".into(), true);
    site.world.transitions.borrow_mut().insert(
        "Europe/Paris".into(),
        TimezoneTransition {
            timestamp: 1_000,
            is_dst: false,
        },
    );
    let reply = site.read();
    let preview = get(&reply.body, &["preview"]);
    assert_eq!(get(preview, &["dateFormat"]), &s("Y-m-d@Europe/Paris"));
    assert_eq!(
        get(preview, &["utcTime"]),
        &map(&[
            ("format", s("Universal time is %s.")),
            ("value", s("Y-m-d H:i:s@UTC"))
        ])
    );
    assert_eq!(
        get(preview, &["localTime"]),
        &map(&[
            ("format", s("Local time is %s.")),
            ("value", s("Y-m-d H:i:s@Europe/Paris"))
        ])
    );
    assert_eq!(
        get(preview, &["timezoneAbbr"]),
        &s("wp_date(T,now)@Europe/Paris")
    );
    assert_eq!(
        get(preview, &["dstNotice"]),
        &Value::List(vec![
            map(&[
                (
                    "format",
                    s("This timezone is currently in daylight saving time.")
                ),
                ("value", Value::Null),
            ]),
            map(&[
                ("format", s("Standard time begins on: %s.")),
                ("value", s("wp_date(F j, Y g:i a,1000)@Europe/Paris")),
            ]),
        ])
    );
}

#[test]
fn get_item_preview_manual_offset() {
    // A manual offset shows no daylight saving information, and UTC+0 no local time.
    let site = Site::new();
    site.option("timezone_string", str(""));
    site.option("gmt_offset", HookValue::Int(0));
    let reply = site.read();
    assert_eq!(get(&reply.body, &["timezone_string"]), &s("UTC+0"));
    assert_eq!(get(&reply.body, &["preview", "localTime"]), &Value::Null);
    assert_eq!(get(&reply.body, &["preview", "dstNotice"]), &Value::Null);

    site.option("gmt_offset", str("-5.5"));
    assert_eq!(get(&site.read().body, &["timezone_string"]), &s("UTC-5.5"));
    // An old `Etc/GMT` mapping falls back to the offset.
    site.option("timezone_string", str("Etc/GMT+5"));
    site.option("gmt_offset", str("2"));
    assert_eq!(get(&site.read().body, &["timezone_string"]), &s("UTC+2"));
}

#[test]
fn site_icon_unbound_media_unavailable() {
    let site = Site::new();
    site.option("site_icon", str("5"));
    assert_eq!(
        get(&site.read().body, &["site_icon"]),
        &map(&[
            ("id", Value::Int(5)),
            ("url", s("https://site.test/icon-64.png")),
            ("alt", s("Logo 5")),
        ])
    );

    site.icons.set(false);
    // Unbound, even with no icon set: the field is shown, so the area is listed; nothing is called for id 0.
    site.option("site_icon", str("0"));
    let data = site.read().body;
    assert_eq!(
        get(&data, &["site_icon"]),
        &map(&[("id", Value::Int(0)), ("url", s("")), ("alt", s(""))])
    );
    assert_eq!(
        get(&data, &["unavailable"]),
        &strings(&["media", "settings"])
    );

    site.option("site_icon", str("5"));
    let data = site.read().body;
    assert_eq!(
        get(&data, &["site_icon"]),
        &map(&[("id", Value::Int(5)), ("url", s("")), ("alt", s(""))])
    );
    assert_eq!(
        get(&data, &["unavailable"]),
        &strings(&["media", "settings"])
    );

    // Without `upload_files` the field is not there, and neither is the area.
    site.world.caps.borrow_mut().retain(|c| c != "upload_files");
    let data = site.read().body;
    assert!(data.get("site_icon").is_none());
    assert_eq!(get(&data, &["unavailable"]), &strings(&["settings"]));
}

#[test]
fn unbound_users_and_locales_leave_their_choices_empty() {
    let site = Site::new();
    site.users.set(false);
    site.locales.set(false);
    let reply = site.read();
    assert_eq!(reply.status, 200);
    assert_eq!(
        get(&reply.body, &["choices", "roles"]),
        &Value::List(Vec::new())
    );
    assert_eq!(
        get(&reply.body, &["choices", "languages"]),
        &Value::List(Vec::new())
    );
    // The site locale (`en_US` as empty): posted back, it keeps the site language.
    assert_eq!(get(&reply.body, &["WPLANG"]), &s(""));
    // No language to choose from, though translations are offered.
    assert_eq!(
        get(&reply.body, &["choices", "languageSelector"]),
        &Value::Bool(false)
    );
    assert_eq!(
        get(&reply.body, &["unavailable"]),
        &strings(&["i18n", "users", "settings"])
    );
    // Nothing of the users area is called: not even its filter.
    assert!(
        !site
            .world
            .log()
            .contains(&"filter default_role_dropdown_excluded_roles".to_owned())
    );
}

// ---- Saves ----------------------------------------------------------------------------------------------------

#[test]
fn update_each_field() {
    let cases: [(&str, Value, HookValue); 14] = [
        ("blogname", s("Tom & Jerry"), str("Tom & Jerry")),
        (
            "blogdescription",
            s("  Just a tagline  "),
            str("Just a tagline"),
        ),
        (
            "siteurl",
            s("http://example.org/wp"),
            str("http://example.org/wp"),
        ),
        (
            "home",
            s("http://example.org/home"),
            str("http://example.org/home"),
        ),
        ("users_can_register", Value::Bool(true), str("1")),
        ("users_can_register", s("true"), str("1")),
        ("users_can_register", Value::Bool(false), HookValue::Null),
        ("default_role", s("author"), str("author")),
        ("WPLANG", s("de_DE"), str("de_DE")),
        ("WPLANG", s(""), str("")),
        ("timezone_string", s("Europe/Lisbon"), str("Europe/Lisbon")),
        ("date_format", s("j F Y"), str("j F Y")),
        ("time_format", s("H:i:s"), str("H:i:s")),
        ("start_of_week", Value::Int(3), str("3")),
    ];
    for (field, value, expected) in cases {
        let site = Site::new();
        let reply = site.save(map(&[(field, value.clone())]));
        assert_eq!(reply.status, 200, "{field} = {value:?}: {:?}", reply.body);
        assert_eq!(site.stored(field), Some(expected), "{field} = {value:?}");
        assert_eq!(site.written(), [field], "only {field} is written");
        if field != "blogdescription" {
            assert_eq!(site.stored("blogdescription"), Some(str("Untouched")));
        }
        assert_eq!(
            get(&reply.body, &["notices"]),
            &Value::List(vec![map(&[
                ("type", s("success")),
                ("message", s("Settings saved."))
            ])])
        );
    }
}

#[test]
fn update_custom_date_format() {
    // The custom format reaches `_wp_update_options_page()`, which stores it when its radio is chosen.
    let site = Site::new();
    let reply = site.save(map(&[
        ("date_format", s(r"\c\u\s\t\o\m")),
        ("date_format_custom", s("l jS")),
        ("time_format", s("H:i")),
        ("time_format_custom", s("G")),
    ]));
    assert_eq!(reply.status, 200, "{:?}", reply.body);
    assert_eq!(site.stored("date_format"), Some(str("l jS")));
    assert_eq!(
        site.stored("time_format"),
        Some(str("H:i")),
        "its radio is not chosen"
    );
    assert_eq!(site.written(), ["date_format", "time_format"]);
    assert_eq!(site.stored("date_format_custom"), None, "never an option");
    // The bridge posts them as the classic form does.
    let filled = site.world.filled.borrow();
    let posted: Vec<&str> = filled[0].0.iter().map(|(name, _)| name.as_str()).collect();
    assert_eq!(
        posted,
        [
            "date_format",
            "time_format",
            "date_format_custom",
            "time_format_custom"
        ]
    );
    // The read body does not carry them.
    assert!(reply.body.get("date_format_custom").is_none());
}

#[test]
fn update_custom_format_without_a_value_keeps_the_radio_value() {
    let site = Site::new();
    let reply = site.save(map(&[("date_format", s(r"\c\u\s\t\o\m"))]));
    assert_eq!(reply.status, 200);
    assert_eq!(site.stored("date_format"), Some(str(r"\c\u\s\t\o\m")));
}

#[test]
fn update_invalid_admin_email() {
    let site = Site::new();
    let reply = site.save(map(&[
        ("blogname", s("Saved anyway")),
        ("new_admin_email", s("not-an-email")),
    ]));
    assert_eq!(reply.status, 400);
    assert_eq!(get(&reply.body, &["code"]), &s("admin_settings_errors"));
    assert_eq!(
        get(&reply.body, &["data", "errors", "0"]),
        &map(&[
            ("setting", s("new_admin_email")),
            ("code", s("invalid_new_admin_email")),
            (
                "message",
                s(
                    "The email address entered did not appear to be a valid email address. Please enter a valid email address."
                )
            ),
            ("type", s("error")),
            ("field", s("new_admin_email")),
        ])
    );
    assert_eq!(site.stored("admin_email"), Some(str("admin@example.org")));
    assert_eq!(site.stored("new_admin_email"), None);
    assert_eq!(site.stored("blogname"), Some(str("Saved anyway")));
    assert_eq!(
        get(&reply.body, &["data", "settings", "blogname"]),
        &s("Saved anyway"),
        "the saved settings come with the errors"
    );
}

#[test]
fn update_admin_email_starts_confirmation() {
    let site = Site::new();
    let reply = site.save(map(&[("new_admin_email", s("new-admin@example.org"))]));
    assert_eq!(reply.status, 200);
    assert_eq!(site.stored("admin_email"), Some(str("admin@example.org")));
    assert_eq!(
        site.stored("new_admin_email"),
        Some(str("new-admin@example.org"))
    );
    assert_eq!(
        get(&reply.body, &["pending_admin_email"]),
        &s("new-admin@example.org")
    );
    assert_eq!(
        get(&reply.body, &["new_admin_email"]),
        &s("admin@example.org"),
        "the field still shows the current address"
    );
}

#[test]
fn update_invalid_timezone() {
    let site = Site::new();
    let reply = site.save(map(&[
        ("timezone_string", s("Barry/Gary")),
        ("blogdescription", s("Saved with an invalid timezone")),
    ]));
    assert_eq!(reply.status, 400);
    let error = get(&reply.body, &["data", "errors", "0"]);
    assert_eq!(get(error, &["message"]), &s(INVALID_ZONE));
    assert_eq!(get(error, &["setting"]), &s("general"));
    assert_eq!(get(error, &["code"]), &s("settings_updated"));
    assert_eq!(get(error, &["field"]), &s("timezone_string"));
    assert_eq!(site.stored("timezone_string"), Some(str("Europe/Paris")));
    assert_eq!(
        site.stored("blogdescription"),
        Some(str("Saved with an invalid timezone"))
    );
}

#[test]
fn update_manual_offset() {
    let site = Site::new();
    let reply = site.save(map(&[("timezone_string", s("UTC+2"))]));
    assert_eq!(reply.status, 200);
    assert_eq!(site.stored("timezone_string"), Some(str("")));
    assert_eq!(site.stored("gmt_offset"), Some(str("2")));
    assert_eq!(get(&reply.body, &["timezone_string"]), &s("UTC+2"));

    site.save(map(&[("timezone_string", s("UTC-3.5"))]));
    assert_eq!(site.stored("gmt_offset"), Some(str("-3.5")));
}

#[test]
fn update_city_clears_offset() {
    // The zone is saved alone: its offset is the options API's (`update_option_timezone_string`), not the save's.
    let site = Site::new();
    site.option("timezone_string", str(""));
    site.option("gmt_offset", str("3"));
    let reply = site.save(map(&[("timezone_string", s("Asia/Tokyo"))]));
    assert_eq!(reply.status, 200);
    assert_eq!(site.stored("timezone_string"), Some(str("Asia/Tokyo")));
    assert_eq!(site.written(), ["timezone_string"]);
    assert_eq!(get(&reply.body, &["timezone_string"]), &s("Asia/Tokyo"));
}

#[test]
fn save_refuses_long_format() {
    let site = Site::new();
    let reply = site.save(map(&[("time_format", s(&"H".repeat(101)))]));
    assert_eq!(reply.status, 400);
    assert_eq!(get(&reply.body, &["code"]), &s("rest_invalid_param"));
    assert_eq!(
        get(&reply.body, &["data", "params", "time_format"]),
        &s("time_format must be at most 100 characters long.")
    );
    assert_eq!(
        get(&reply.body, &["data", "details", "time_format", "code"]),
        &s("rest_too_long")
    );
    assert!(site.written().is_empty());
    assert!(
        site.world.filled.borrow().is_empty(),
        "refused before the bridge"
    );
}

#[test]
fn update_item_invalid_param() {
    let site = Site::new();
    let reply = site.save(map(&[
        ("blogname", s("Not saved")),
        ("start_of_week", Value::Int(9)),
        ("users_can_register", s("maybe")),
        ("site_icon", Value::Float(1.5)),
    ]));
    assert_eq!(reply.status, 400);
    assert_eq!(get(&reply.body, &["code"]), &s("rest_invalid_param"));
    let params = get(&reply.body, &["data", "params"]);
    assert_eq!(
        keys(params),
        ["start_of_week", "users_can_register", "site_icon"]
    );
    assert_eq!(
        get(params, &["start_of_week"]),
        &s("start_of_week must be between 0 (inclusive) and 6 (inclusive)")
    );
    assert_eq!(
        get(params, &["users_can_register"]),
        &s("users_can_register is not of type boolean.")
    );
    assert_eq!(
        get(params, &["site_icon"]),
        &s("site_icon is not of type integer.")
    );
    assert!(site.written().is_empty());
}

#[test]
fn null_field_is_refused_by_its_type() {
    let site = Site::new();
    let reply = site.save(map(&[("blogname", Value::Null)]));
    assert_eq!(reply.status, 400);
    assert_eq!(
        get(&reply.body, &["data", "params", "blogname"]),
        &s("blogname is not of type string.")
    );
}

// ---- Multisite and locks --------------------------------------------------------------------------------------

#[test]
fn multisite_reduced_fields() {
    let site = Site::new();
    site.multisite.set(true);
    let reply = site.read();
    let data = &reply.body;
    for field in ["siteurl", "home", "users_can_register", "default_role"] {
        assert!(
            data.get(field).is_none(),
            "{field} is not a field on a network"
        );
    }
    assert_eq!(get(data, &["multisite"]), &Value::Bool(true));
    assert_eq!(get(data, &["networkName"]), &s("Tom & Jerry Network"));
    assert!(get(data, &["choices"]).get("roles").is_none());
    assert_eq!(
        &keys(data)[keys(data).len() - 4..],
        ["multisite", "networkName", "legacySections", "unavailable"]
    );

    let reply = site.save(map(&[
        ("blogname", s("Not saved")),
        ("siteurl", s("http://elsewhere.example.org")),
    ]));
    assert_eq!(reply.status, 400);
    assert_eq!(get(&reply.body, &["code"]), &s("rest_invalid_param"));
    assert_eq!(
        get(&reply.body, &["data", "params", "siteurl"]),
        &s("This setting is not available on this site.")
    );
    assert!(site.written().is_empty());

    // The network's name through an unbound `sites` area.
    site.network.set(false);
    let data = site.read().body;
    assert_eq!(get(&data, &["networkName"]), &s(""));
    assert_eq!(
        get(&data, &["unavailable"]),
        &strings(&["sites", "settings"])
    );
}

#[test]
fn siteurl_locked_by_constant() {
    let site = Site::new();
    site.world
        .constants
        .borrow_mut()
        .insert("WP_SITEURL".into(), str("https://site.test"));
    // `wp_get_allowed_options()` leaves `siteurl` out under the constant.
    site.world.allowed.borrow_mut()[0]
        .1
        .retain(|option| option != "siteurl");
    assert_eq!(get(&site.read().body, &["locked"]), &strings(&["siteurl"]));

    let reply = site.save(map(&[("siteurl", s("http://elsewhere.example.org"))]));
    assert_eq!(
        reply.status, 200,
        "ignored, as the classic screen ignores it"
    );
    assert_eq!(
        get(&reply.body, &["notices", "0", "message"]),
        &s("Settings saved.")
    );
    assert_eq!(site.stored("siteurl"), Some(str("https://site.test")));

    site.world
        .constants
        .borrow_mut()
        .insert("WP_HOME".into(), str("https://site.test"));
    assert_eq!(
        get(&site.read().body, &["locked"]),
        &strings(&["siteurl", "home"])
    );
    // Never on a network.
    site.multisite.set(true);
    assert_eq!(
        get(&site.read().body, &["locked"]),
        &Value::List(Vec::new())
    );
}

// ---- Preview --------------------------------------------------------------------------------------------------

#[test]
fn preview_does_not_save() {
    let site = Site::new();
    let reply = site.preview(&[
        ("date_format", s("<i>Y</i>/m")),
        ("time_format", s("H")),
        ("timezone_string", s("UTC+2")),
    ]);
    assert_eq!(reply.status, 200, "{:?}", reply.body);
    let preview = &reply.body;
    assert_eq!(
        get(preview, &["dateFormat"]),
        &s("Y/m@UTC+2"),
        "sanitized as saving sanitizes"
    );
    assert_eq!(
        get(preview, &["timeFormat"]),
        &s("H@UTC+2"),
        "in the timezone previewed"
    );
    assert_eq!(
        get(preview, &["dstNotice"]),
        &Value::Null,
        "a manual offset has no daylight saving"
    );
    assert_eq!(
        get(preview, &["localTime", "value"]),
        &s("Y-m-d H:i:s@UTC+2")
    );

    assert!(site.written().is_empty());
    assert_eq!(site.stored("date_format"), Some(str("F j, Y")));
    assert_eq!(
        site.world.zone(),
        "Europe/Paris",
        "the timezone in effect is restored"
    );
    let log = site.world.log();
    let applied = log
        .iter()
        .position(|l| l.starts_with("preview_timezone \"\" "))
        .expect("applied");
    let removed = log.iter().position(|l| l == "unpreview").expect("removed");
    assert!(applied < removed);
    assert!(
        !log.iter().any(|l| l.starts_with("menu")),
        "a plain route loads no menu"
    );
}

#[test]
fn preview_city() {
    let site = Site::new();
    site.option("timezone_string", str(""));
    site.world
        .dst
        .borrow_mut()
        .insert("Asia/Tokyo".into(), false);
    let reply = site.preview(&[("timezone_string", s("Asia/Tokyo"))]);
    assert_eq!(reply.status, 200);
    assert_eq!(
        get(&reply.body, &["localTime", "value"]),
        &s("Y-m-d H:i:s@Asia/Tokyo")
    );
    assert_eq!(
        pluck(get(&reply.body, &["dstNotice"]), "format"),
        [
            s("This timezone is currently in standard time."),
            s("This timezone does not observe daylight saving time."),
        ]
    );
    assert_eq!(
        get(&reply.body, &["timezoneAbbr"]),
        &s("wp_date(T,now)@Asia/Tokyo")
    );
}

#[test]
fn preview_refuses_invalid_values() {
    for zone in ["UTC+1e3", "UTC+15", "Barry/Gary", ""] {
        let site = Site::new();
        let reply = site.preview(&[("timezone_string", s(zone))]);
        assert_eq!(reply.status, 400, "{zone}");
        assert_eq!(get(&reply.body, &["code"]), &s("rest_invalid_param"));
        assert_eq!(
            get(&reply.body, &["message"]),
            &s("Invalid parameter(s): timezone_string")
        );
        assert_eq!(
            get(&reply.body, &["data"]),
            &map(&[
                ("status", Value::Int(400)),
                ("params", map(&[("timezone_string", s(INVALID_ZONE))])),
            ])
        );
        assert!(
            !site
                .world
                .log()
                .iter()
                .any(|l| l.starts_with("preview_timezone"))
        );
    }

    let site = Site::new();
    let reply = site.preview(&[("date_format", s(&"Y".repeat(101)))]);
    assert_eq!(reply.status, 400);
    assert_eq!(get(&reply.body, &["code"]), &s("rest_invalid_param"));
    assert_eq!(
        get(&reply.body, &["data", "details", "date_format", "code"]),
        &s("rest_too_long")
    );
}

#[test]
fn preview_removes_its_filters_on_every_path() {
    // A zone PHP refuses after all (it throws): the invalid timezone error, the filters removed.
    let site = Site::new();
    let reply = site.preview(&[("timezone_string", s("Mars/Base"))]);
    assert_eq!(reply.status, 400);
    assert_eq!(
        get(&reply.body, &["data", "params", "timezone_string"]),
        &s(INVALID_ZONE)
    );
    assert!(site.world.previewed.borrow().is_none());
    assert_eq!(
        site.world.log().last().map(String::as_str),
        Some("unpreview")
    );

    // A plugin's `wp_die()` while the texts are built: answered as the shell answers it, the filters removed.
    let site = Site::new();
    *site.world.dying_helper.borrow_mut() = Some("date_i18n");
    let reply = site.preview(&[("timezone_string", s("UTC+2"))]);
    assert_eq!(reply.status, 500);
    assert_eq!(get(&reply.body, &["code"]), &s("wp_die"));
    assert!(site.world.previewed.borrow().is_none());
    assert!(site.world.log().contains(&"unpreview".to_owned()));
}

#[test]
fn preview_forbidden_without_manage_options() {
    let site = Site::new();
    let reply = site.plain(
        "ss-admin-api/settings-general-preview",
        RestMethod::Get,
        Some(2),
        &[],
    );
    assert_eq!(reply.status, 403);
    assert_eq!(get(&reply.body, &["code"]), &s("rest_forbidden"));
}

// ---- Pending admin email --------------------------------------------------------------------------------------

#[test]
fn dismiss_pending_admin_email() {
    let site = Site::new();
    site.option("new_admin_email", str("pending@example.org"));
    site.option(
        "adminhash",
        HookValue::Array(vec![(
            Key::Str("newemail".into()),
            str("pending@example.org"),
        )]),
    );
    assert_eq!(
        get(&site.read().body, &["pending_admin_email"]),
        &s("pending@example.org")
    );

    let reply = site.plain(
        "ss-admin-api/settings-general-pending-admin-email",
        RestMethod::Delete,
        Some(1),
        &[],
    );
    assert_eq!(reply.status, 200);
    assert_eq!(get(&reply.body, &["pending_admin_email"]), &s(""));
    assert_eq!(
        get(&reply.body, &["blogname"]),
        &s("Tom & Jerry"),
        "the full settings"
    );
    assert_eq!(site.stored("adminhash"), None);
    assert_eq!(site.stored("new_admin_email"), None);

    let refused = site.plain(
        "ss-admin-api/settings-general-pending-admin-email",
        RestMethod::Delete,
        Some(2),
        &[],
    );
    assert_eq!(refused.status, 403);
}

// ---- Routes ---------------------------------------------------------------------------------------------------

#[test]
fn general_routes_and_operations() {
    let site = Site::new();
    let routes = MemoryRouteRegistry::new();
    settings_registrar(site.factory())(&MemoryPageRegistry::new(), &routes);
    let names: Vec<String> = routes
        .routes()
        .iter()
        .map(|r| format!("{} {}", r.name.as_str(), r.route))
        .collect();
    assert_eq!(
        names,
        [
            "ss-admin-api/settings-general-read /settings/general",
            "ss-admin-api/settings-general-update /settings/general",
            "ss-admin-api/settings-media-read /settings/media",
            "ss-admin-api/settings-media-update /settings/media",
            "ss-admin-api/settings-writing-read /settings/writing",
            "ss-admin-api/settings-writing-update /settings/writing",
            "ss-admin-api/settings-reading-read /settings/reading",
            "ss-admin-api/settings-reading-update /settings/reading",
            "ss-admin-api/settings-discussion-read /settings/discussion",
            "ss-admin-api/settings-discussion-update /settings/discussion",
            "ss-admin-api/settings-all-read /settings/all",
            "ss-admin-api/settings-all-update /settings/all",
            "ss-admin-api/settings-privacy-read /settings/privacy",
            "ss-admin-api/settings-privacy-update /settings/privacy",
            "ss-admin-api/settings-privacy-page-create /settings/privacy/page",
            "ss-admin-api/settings-general-preview /settings/general/preview",
            "ss-admin-api/settings-general-pending-admin-email /settings/general/pending-admin-email",
        ]
    );

    let operations = settings_operations(site.factory());
    let names: Vec<&str> = operations.iter().map(|o| o.route.as_str()).collect();
    assert_eq!(
        names,
        [
            "ss-admin-api/settings-general-read",
            "ss-admin-api/settings-general-update",
            "ss-admin-api/settings-media-read",
            "ss-admin-api/settings-media-update",
            "ss-admin-api/settings-writing-read",
            "ss-admin-api/settings-writing-update",
            "ss-admin-api/settings-reading-read",
            "ss-admin-api/settings-reading-update",
            "ss-admin-api/settings-discussion-read",
            "ss-admin-api/settings-discussion-update",
            "ss-admin-api/settings-all-read",
            "ss-admin-api/settings-all-update",
            "ss-admin-api/settings-privacy-read",
            "ss-admin-api/settings-privacy-update",
            "ss-admin-api/settings-privacy-page-create",
        ]
    );
    let SchemaKind::Object { properties, .. } = &operations[1].spec.input.schema.kind else {
        panic!("an object");
    };
    let mut expected: Vec<&str> = GeneralSettings
        .value_properties()
        .iter()
        .map(|(name, _)| *name)
        .collect();
    expected.extend(["legacy", "legacyNames"]);
    assert_eq!(
        properties.keys().map(String::as_str).collect::<Vec<_>>(),
        expected
    );
    assert_eq!(
        properties["time_format"].schema.description.as_deref(),
        Some("Time format.")
    );
}

#[test]
fn wplang_keeps_the_site_locale_when_locales_are_unbound() {
    let site = Site::new();
    site.locales.set(false);
    *site.world.locale.borrow_mut() = "de_DE".into();
    let reply = site.read();
    assert_eq!(get(&reply.body, &["WPLANG"]), &s("de_DE"));
    assert_eq!(
        get(&reply.body, &["choices", "languages"]),
        &Value::List(Vec::new())
    );
    assert_eq!(
        get(&reply.body, &["choices", "languageSelector"]),
        &Value::Bool(false)
    );
    assert_eq!(
        get(&reply.body, &["unavailable"]),
        &strings(&["i18n", "settings"])
    );

    // Posted back, it is what is stored.
    let reply = site.save(map(&[("WPLANG", get(&reply.body, &["WPLANG"]).clone())]));
    assert_eq!(reply.status, 200);
    assert_eq!(site.stored("WPLANG"), Some(str("de_DE")));
}
