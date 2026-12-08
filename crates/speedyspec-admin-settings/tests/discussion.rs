//! `settings/discussion` over fakes, named after the reference's `WP_Test_REST_Admin_Discussion_Settings_Controller`
//! cases.

mod support;

use std::cell::Cell;
use std::collections::BTreeMap;
use std::rc::Rc;

use speedyspec_admin_contracts::{AdminCall, AdminReply, RouteName};
use speedyspec_admin_settings::{
    DiscussionSettings, SettingsController, SettingsPorts, SettingsPortsFactory,
};
use speedyspec_operation_contracts::Value;
use speedyspec_rest_contracts::RestMethod;
use speedyspec_wp_hooks_contracts::HookValue;
use support::classic::{Classic, Registrations, Screen};
use support::discussion::{Accounts, Images};
use support::{World, map, s};

/// The fields, in screen order, with WordPress's default values.
const DEFAULTS: [(&str, &str); 25] = [
    ("default_pingback_flag", "1"),
    ("default_ping_status", "open"),
    ("default_comment_status", "open"),
    ("require_name_email", "1"),
    ("comment_registration", ""),
    ("close_comments_for_old_posts", ""),
    ("close_comments_days_old", "14"),
    ("show_comments_cookies_opt_in", "1"),
    ("thread_comments", "1"),
    ("thread_comments_depth", "5"),
    ("page_comments", ""),
    ("comments_per_page", "50"),
    ("default_comments_page", "newest"),
    ("comment_order", "asc"),
    ("comments_notify", "1"),
    ("moderation_notify", "1"),
    ("wp_notes_notify", "1"),
    ("comment_moderation", ""),
    ("comment_previously_approved", "1"),
    ("comment_max_links", "2"),
    ("moderation_keys", ""),
    ("disallowed_keys", ""),
    ("show_avatars", "1"),
    ("avatar_rating", "G"),
    ("avatar_default", "mystery"),
];

/// The classic avatar list's action.
const AVATAR_LIST: &str = "_wp_admin_discussion_avatar_list";

/// The default avatars' labels, in screen order.
const AVATAR_LABELS: [&str; 10] = [
    "Mystery Person",
    "Blank",
    "Gravatar Logo",
    "Identicon (Generated)",
    "Wavatar (Generated)",
    "MonsterID (Generated)",
    "Retro (Generated)",
    "RoboHash (Generated)",
    "Initials (Generated)",
    "Color (Generated)",
];

/// The default avatars' values, in screen order.
const AVATAR_VALUES: [&str; 10] = [
    "mystery",
    "blank",
    "gravatar_default",
    "identicon",
    "wavatar",
    "monsterid",
    "retro",
    "robohash",
    "initials",
    "color",
];

/// A site with the Discussion Settings screen: the world, the classic screen, the registrations, the avatars, and
/// which areas are bound.
struct Site {
    world: Rc<World>,
    screen: Rc<Screen>,
    registrations: Rc<Registrations>,
    images: Rc<Images>,
    avatars: Cell<bool>,
    users: Cell<bool>,
    multisite: Cell<bool>,
    page: Rc<DiscussionSettings>,
}

impl Site {
    /// A single site with WordPress's default discussion settings and an administrator, `admin@example.org`.
    fn new() -> Rc<Site> {
        let world = World::new();
        let screen = Screen::new(world.log.clone());
        *screen.printers.borrow_mut() = Some(world.printers.clone());
        let registrations = Registrations::new(
            world.log.clone(),
            screen.current.clone(),
            screen.exiting.clone(),
        );
        let images = Rc::new(Images::new(world.clone()));
        for (name, value) in DEFAULTS {
            world
                .options
                .borrow_mut()
                .insert(name.into(), HookValue::Str(value.into()));
        }
        *world.allowed.borrow_mut() = vec![(
            "discussion".into(),
            DEFAULTS.iter().map(|(o, _)| (*o).to_owned()).collect(),
        )];
        Rc::new(Site {
            world,
            screen,
            registrations,
            images,
            avatars: Cell::new(true),
            users: Cell::new(true),
            multisite: Cell::new(false),
            page: Rc::new(DiscussionSettings),
        })
    }

    fn ports(&self) -> SettingsPorts {
        let mut p = self.world.ports();
        p.shell.multisite = self.multisite.get();
        p.shell.classic = Rc::new(Classic(self.screen.clone()));
        if self.users.get() {
            p.shell.users = Some(Rc::new(Accounts));
        }
        p.sections = Some(self.registrations.clone());
        if self.avatars.get() {
            p.avatars = Some(self.images.clone());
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

    fn option(&self, name: &str, value: HookValue) {
        self.world.options.borrow_mut().insert(name.into(), value);
    }

    fn hook(&self, hook: &str) {
        self.world.hooked.borrow_mut().insert(hook.into());
    }

    /// A filter answering `value`.
    fn filter(&self, hook: &str, value: Value) {
        self.hook(hook);
        self.world.filters.borrow_mut().insert(hook.into(), value);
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
        "ss-admin-api/settings-discussion-read"
    } else {
        "ss-admin-api/settings-discussion-update"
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

/// `field` of each item of a list.
fn pluck(list: &Value, field: &str) -> Vec<Value> {
    match list {
        Value::List(items) => items
            .iter()
            .map(|item| get(item, &[field]).clone())
            .collect(),
        other => panic!("not a list: {other:?}"),
    }
}

fn unshown(data: &Value) -> Vec<&str> {
    match get(data, &["unshown"]) {
        Value::List(items) => items
            .iter()
            .map(|item| match item {
                Value::String(s) => s.as_str(),
                other => panic!("not a string: {other:?}"),
            })
            .collect(),
        other => panic!("not a list: {other:?}"),
    }
}

/// The URL the avatars fake gives the administrator's avatar with `default`.
fn avatar_url(default: &str) -> String {
    format!("https://avatar.test/admin@example.org?s=32&d={default}&f=y")
}

#[test]
fn get_item() {
    let site = Site::new();
    let reply = site.read();
    assert_eq!(reply.status, 200, "{:?}", reply.body);
    let data = &reply.body;
    let mut expected: Vec<&str> = DEFAULTS.iter().map(|(name, _)| *name).collect();
    expected.extend([
        "unshown",
        "choices",
        "avatarHtml",
        "flags",
        "locked",
        "multisite",
        "legacySections",
    ]);
    assert_eq!(keys(data), expected);
    assert_eq!(get(data, &["default_ping_status"]), &Value::Bool(true));
    assert_eq!(get(data, &["comment_registration"]), &Value::Bool(false));
    assert_eq!(get(data, &["close_comments_days_old"]), &Value::Int(14));
    assert_eq!(get(data, &["thread_comments_depth"]), &Value::Int(5));
    assert_eq!(get(data, &["comment_order"]), &s("asc"));
    assert_eq!(get(data, &["avatar_rating"]), &s("G"));
    assert_eq!(get(data, &["avatar_default"]), &s("mystery"));
    assert_eq!(unshown(data), Vec::<&str>::new());
    assert_eq!(
        keys(get(data, &["choices"])),
        ["threadCommentsDepth", "avatarRating", "avatarDefault"]
    );
    assert_eq!(
        get(data, &["choices", "avatarRating"]),
        &Value::List(
            [
                ("G", "G — Suitable for all audiences"),
                (
                    "PG",
                    "PG — Possibly offensive, usually for audiences 13 and above"
                ),
                ("R", "R — Intended for adult audiences above 17"),
                ("X", "X — Even more mature than above"),
            ]
            .iter()
            .map(|(value, label)| map(&[("value", s(value)), ("label", s(label))]))
            .collect()
        ),
        "the descriptions as text"
    );
    assert_eq!(get(data, &["avatarHtml"]), &Value::Null);
    assert_eq!(
        get(data, &["flags"]),
        &map(&[("signupDisabled", Value::Bool(false))])
    );
    assert_eq!(get(data, &["locked"]), &strings(&[]));
    assert!(data.get("unavailable").is_none());
    // The avatar list's action is captured (unhooked) with the screen's two tables.
    assert_eq!(
        get(data, &["legacySections", "actions", AVATAR_LIST, "hooked"]),
        &Value::Bool(false)
    );
    assert!(
        site.count("fields discussion default") == 1
            && site.count("fields discussion avatars") == 1
    );
}

#[test]
fn avatar_choices() {
    let site = Site::new();
    site.option("show_avatars", str(""));
    let data = site.read().body;
    let choices = get(&data, &["choices", "avatarDefault"]);

    assert_eq!(
        pluck(choices, "label"),
        AVATAR_LABELS.iter().map(|l| s(l)).collect::<Vec<_>>()
    );
    assert_eq!(
        pluck(choices, "value"),
        AVATAR_VALUES.iter().map(|v| s(v)).collect::<Vec<_>>()
    );
    for value in AVATAR_VALUES {
        let index = AVATAR_VALUES.iter().position(|v| *v == value).unwrap();
        assert_eq!(
            get(choices, &[&index.to_string(), "url"]),
            &s(&avatar_url(value)),
            "the current user's avatar, 32 pixels, the default forced"
        );
    }
    // Avatars are forced on only while the choices are listed.
    let forced = site.at("force_show_avatars");
    let unforced = site.at("unforce_show_avatars");
    let urls: Vec<usize> = AVATAR_VALUES
        .iter()
        .map(|v| site.at(&format!("avatar_url {v}")))
        .collect();
    assert!(urls.iter().all(|at| forced < *at && *at < unforced));
    assert_eq!(site.count("force_show_avatars"), 1);
    assert_eq!(site.count("unforce_show_avatars"), 1);
    assert_eq!(site.count("filter avatar_defaults"), 1);
    // Without a filter, the classic list is not printed.
    assert_eq!(get(&data, &["avatarHtml"]), &Value::Null);
    assert!(
        site.world
            .log()
            .iter()
            .all(|e| !e.starts_with("print_on_action"))
    );

    // A dying avatar filter is answered as the shell answers it, and nothing runs after it.
    let site = Site::new();
    *site.images.dies_on.borrow_mut() = Some("blank".into());
    let reply = site.read();
    assert_eq!(reply.status, 500);
    assert_eq!(get(&reply.body, &["code"]), &s("wp_die"));
    assert_eq!(site.count("avatar_url gravatar_default"), 0);
    assert_eq!(
        site.count("unforce_show_avatars"),
        1,
        "the filter is removed"
    );
}

#[test]
fn avatar_list_is_legacy_when_filtered() {
    for filter in ["avatar_defaults", "default_avatar_select"] {
        let site = Site::new();
        site.world.options.borrow_mut().remove("avatar_default");
        if filter == "avatar_defaults" {
            let mut defaults: Vec<(&str, Value)> = AVATAR_VALUES
                .iter()
                .zip(AVATAR_LABELS)
                .map(|(value, label)| (*value, s(label)))
                .collect();
            defaults.push(("https://example.org/acme.png", s("Acme <em>avatar</em>")));
            site.filter("avatar_defaults", map(&defaults));
        } else {
            site.hook("default_avatar_select");
        }

        let data = site.read().body;
        let Value::String(html) = get(&data, &["avatarHtml"]) else {
            panic!("the classic list, with {filter}");
        };
        assert!(
            html.contains(
                "<input type='radio' name='avatar_default' id='avatar_mystery' value='mystery' checked=\"checked\" />"
            ),
            "{html}"
        );
        assert!(html.contains("class='avatar avatar-32 photo avatar-default"));
        assert!(html.contains(" Mystery Person</label><br />"));
        let action = get(&data, &["legacySections", "actions", AVATAR_LIST]);
        assert_eq!(get(action, &["hooked"]), &Value::Bool(true));
        assert_eq!(get(action, &["error"]), &Value::Bool(false));
        assert_eq!(get(action, &["html"]), &s(html));
        // Printed only while capturing, on the classic screen.
        assert!(site.world.printers.borrow().is_empty());
        assert!(
            // Under the reference's callback name, so a plugin's `remove_action()` by name finds it.
            site.at(&format!(
                "print_on_action {AVATAR_LIST} _wp_admin_discussion_settings_print_avatar_list"
            )) < site.at("enter options-discussion")
        );
        assert!(site.at(&format!("do_action {AVATAR_LIST}")) < site.at("avatar_html mystery"));
        assert!(site.at("leave") < site.at(&format!("remove_action {AVATAR_LIST}")));
        // The missing default avatar is read as `mystery`.
        assert_eq!(get(&data, &["avatar_default"]), &s("mystery"));
        assert_eq!(
            site.count("filter avatar_defaults"),
            2,
            "the choices and the list"
        );

        if filter == "avatar_defaults" {
            assert!(html.contains(" Acme <em>avatar</em></label>"));
            let choices = get(&data, &["choices", "avatarDefault"]);
            assert_eq!(
                get(choices, &["10", "value"]),
                &s("https://example.org/acme.png")
            );
            assert_eq!(get(choices, &["10", "label"]), &s("Acme avatar"));
        } else {
            assert_eq!(site.count("filter default_avatar_select"), 1);
        }
    }
}

#[test]
fn failing_avatar_list_keeps_the_default_avatar() {
    let site = Site::new();
    site.option("avatar_default", str("gone"));
    site.hook("default_avatar_select");
    site.world
        .dying_filters
        .borrow_mut()
        .insert("default_avatar_select".into());

    let reply = site.read();
    assert_eq!(reply.status, 200, "a failing list does not fail the read");
    let data = reply.body;
    assert_eq!(
        get(&data, &["legacySections", "actions", AVATAR_LIST, "error"]),
        &Value::Bool(true)
    );
    assert_eq!(get(&data, &["avatarHtml"]), &s(""));
    assert!(!unshown(&data).contains(&"avatar_default"));
    assert!(site.world.printers.borrow().is_empty());

    // Over a value no avatar has, with the list printed, the default avatar is unshown.
    let site = Site::new();
    site.option("avatar_default", str("gone"));
    site.hook("default_avatar_select");
    let data = site.read().body;
    assert!(
        unshown(&data).contains(&"avatar_default"),
        "over a value no avatar has"
    );

    // A `get_avatar` filter dying in the list stops the list where it died: the read answers, the list is an error.
    *site.images.html_dies_on.borrow_mut() = Some("blank".into());
    let printed = site.count("avatar_html gravatar_default");
    let reply = site.read();
    assert_eq!(reply.status, 200);
    let data = reply.body;
    assert_eq!(
        get(&data, &["legacySections", "actions", AVATAR_LIST, "error"]),
        &Value::Bool(true)
    );
    assert_eq!(get(&data, &["avatarHtml"]), &s(""));
    assert!(!unshown(&data).contains(&"avatar_default"));
    assert_eq!(
        site.count("avatar_html gravatar_default"),
        printed,
        "nothing after the die"
    );
    assert_eq!(
        site.count("filter default_avatar_select"),
        1,
        "the earlier read's only"
    );

    // The same filter dying while the choices are read fails the read.
    *site.images.dies_on.borrow_mut() = Some("blank".into());
    assert_eq!(site.read().status, 500);
}

#[test]
fn thread_depth_max_filter() {
    let site = Site::new();
    site.filter("thread_comments_depth_max", Value::Int(4));

    let data = site.read().body;
    assert_eq!(
        pluck(get(&data, &["choices", "threadCommentsDepth"]), "value"),
        [Value::Int(2), Value::Int(3), Value::Int(4)]
    );
    assert_eq!(
        pluck(get(&data, &["choices", "threadCommentsDepth"]), "label"),
        [s("2"), s("3"), s("4")]
    );
    assert_eq!(
        get(&data, &["thread_comments_depth"]),
        &Value::Int(2),
        "stored 5 is not among the options: a browser shows the first"
    );
    assert!(unshown(&data).contains(&"thread_comments_depth"));
    assert_eq!(
        site.count("filter thread_comments_depth_max"),
        2,
        "the shown values and the choices, as the reference reads it"
    );

    // A filter answering a numeric string is cast as PHP casts it.
    site.filter("thread_comments_depth_max", s("3"));
    assert_eq!(
        pluck(
            get(&site.read().body, &["choices", "threadCommentsDepth"]),
            "value"
        ),
        [Value::Int(2), Value::Int(3)]
    );
}

#[test]
fn thread_depth_without_levels_matches_classic() {
    let site = Site::new();
    site.filter("thread_comments_depth_max", Value::Int(1));

    let data = site.read().body;
    assert_eq!(get(&data, &["thread_comments_depth"]), &s(""));
    assert!(unshown(&data).contains(&"thread_comments_depth"));
    assert_eq!(
        get(&data, &["choices", "threadCommentsDepth"]),
        &Value::List(Vec::new()),
        "no levels to offer"
    );

    // The empty value posts nothing, as the classic select without options.
    let reply = site.save(map(&[("thread_comments_depth", s(""))]));
    assert_eq!(reply.status, 200, "{:?}", reply.body);
    assert_eq!(site.writes("thread_comments_depth"), [HookValue::Null]);

    // Stored 0 is what the classic form saves again.
    site.option("thread_comments_depth", str("0"));
    assert!(!unshown(&site.read().body).contains(&"thread_comments_depth"));
}

#[test]
fn unshown_values() {
    let missing = HookValue::Bool(false);
    let cases: [(&str, HookValue, Value, bool); 29] = [
        ("comment_moderation", str("1"), Value::Bool(true), false),
        ("comment_moderation", str(""), Value::Bool(false), false),
        ("comment_moderation", str("0"), Value::Bool(false), true),
        (
            "default_comment_status",
            str("open"),
            Value::Bool(true),
            false,
        ),
        (
            "default_comment_status",
            str("closed"),
            Value::Bool(false),
            true,
        ),
        ("default_comment_status", str("1"), Value::Bool(false), true),
        ("wp_notes_notify", missing.clone(), Value::Bool(true), true),
        ("wp_notes_notify", str(""), Value::Bool(false), false),
        ("comments_per_page", str("20"), Value::Int(20), false),
        ("comments_per_page", str(""), s(""), true),
        ("comment_max_links", str("many"), s(""), true),
        ("comment_max_links", str("05"), Value::Int(5), true),
        ("thread_comments_depth", str("10"), Value::Int(10), false),
        ("thread_comments_depth", str("15"), Value::Int(2), true),
        ("thread_comments_depth", str("1"), Value::Int(2), true),
        ("thread_comments_depth", str("05"), Value::Int(5), true),
        ("thread_comments_depth", str("5 "), Value::Int(5), true),
        ("default_comments_page", str("oldest"), s("oldest"), false),
        ("default_comments_page", str("middle"), s("newest"), true),
        ("comment_order", str("random"), s("asc"), true),
        ("avatar_rating", str("X"), s("X"), false),
        ("avatar_rating", str("NC-17"), s(""), true),
        ("avatar_rating", str(""), s(""), false),
        ("avatar_default", str("acme-removed"), s(""), true),
        ("avatar_default", str(""), s(""), false),
        ("avatar_default", missing, s("mystery"), true),
        ("avatar_default", str("robohash"), s("robohash"), false),
        ("moderation_keys", str("a\nb"), s("a\nb"), false),
        ("disallowed_keys", str("  x "), s("  x "), false),
    ];
    for (field, stored, shown, listed) in cases {
        let site = Site::new();
        if stored == HookValue::Bool(false) {
            site.world.options.borrow_mut().remove(field);
        } else {
            site.option(field, stored.clone());
        }
        let data = site.read().body;
        assert_eq!(get(&data, &[field]), &shown, "{field} {stored:?}");
        assert_eq!(
            unshown(&data).contains(&field),
            listed,
            "{field} {stored:?}"
        );
    }
}

#[test]
fn status_checkboxes_match_classic() {
    for field in ["default_comment_status", "default_ping_status"] {
        for (checked, posted) in [(true, Some(str("open"))), (false, None)] {
            let site = Site::new();
            site.option(field, str(if checked { "closed" } else { "open" }));
            let reply = site.save(map(&[(field, Value::Bool(checked))]));
            assert_eq!(reply.status, 200, "{:?}", reply.body);
            // `open` when checked; nothing when unchecked, which WordPress saves empty.
            assert_eq!(
                site.writes(field),
                [posted.clone().unwrap_or(HookValue::Null)],
                "{field} {checked}"
            );
            let filled = site.world.filled.borrow()[0].0.clone();
            assert_eq!(
                filled
                    .iter()
                    .find(|(name, _)| name == field)
                    .map(|(_, v)| v.clone()),
                posted,
                "the bridge's $_POST, {field} {checked}"
            );
        }
    }

    // A status that is not a boolean is refused.
    let site = Site::new();
    let reply = site.save(map(&[("default_comment_status", s("sometimes"))]));
    assert_eq!(reply.status, 400);
    assert!(site.world.written.borrow().is_empty());
}

#[test]
fn signup_disabled_on_a_network() {
    let site = Site::new();
    site.multisite.set(true);
    site.option("users_can_register", str("0"));
    let data = site.read().body;
    assert_eq!(get(&data, &["multisite"]), &Value::Bool(true));
    assert_eq!(get(&data, &["flags", "signupDisabled"]), &Value::Bool(true));

    site.option("users_can_register", str("1"));
    assert_eq!(
        get(&site.read().body, &["flags", "signupDisabled"]),
        &Value::Bool(false)
    );

    // On a single site there is no signup note, and the option is not read.
    let site = Site::new();
    site.option("users_can_register", str("0"));
    let data = site.read().body;
    assert_eq!(
        get(&data, &["flags", "signupDisabled"]),
        &Value::Bool(false)
    );
    assert_eq!(
        site.world.option_reads.borrow().get("users_can_register"),
        None
    );
}

#[test]
fn avatars_unbound_unavailable() {
    let site = Site::new();
    site.avatars.set(false);
    site.hook("default_avatar_select");

    let reply = site.read();
    assert_eq!(reply.status, 200, "{:?}", reply.body);
    let data = reply.body;
    let choices = get(&data, &["choices", "avatarDefault"]);
    assert_eq!(
        pluck(choices, "url"),
        vec![s(""); 10],
        "no image without the avatars area"
    );
    assert_eq!(
        pluck(choices, "label").len(),
        10,
        "the choices are still named"
    );
    assert_eq!(get(&data, &["avatarHtml"]), &Value::Null);
    assert_eq!(get(&data, &["unavailable"]), &strings(&["avatars"]));
    assert!(site.world.log().iter().all(|e| !e.starts_with("avatar_")
        && !e.starts_with("print_on_action")
        && e.as_str() != "force_show_avatars"));
    // The stored default avatar is still one of the choices.
    assert_eq!(get(&data, &["avatar_default"]), &s("mystery"));

    // Without the users area the avatars are the empty email's, and `users` is unavailable.
    let site = Site::new();
    site.users.set(false);
    let data = site.read().body;
    assert_eq!(
        get(&data, &["choices", "avatarDefault", "0", "url"]),
        &s("https://avatar.test/?s=32&d=mystery&f=y")
    );
    assert_eq!(get(&data, &["unavailable"]), &strings(&["users"]));
}

#[test]
fn get_body_posted_back_changes_nothing() {
    let site = Site::new();
    let body = site.read().body;
    let reply = site.save(body);
    assert_eq!(reply.status, 200, "{:?}", reply.body);
    let text_fields = ["moderation_keys", "disallowed_keys"];
    for (name, value) in DEFAULTS {
        let written = site.writes(name);
        let expected = if value.is_empty() && !text_fields.contains(&name) {
            // An unchecked box posts nothing, which WordPress saves empty, as it was.
            HookValue::Null
        } else {
            str(value)
        };
        assert_eq!(written, [expected], "{name}");
    }
}
