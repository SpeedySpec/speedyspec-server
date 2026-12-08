//! `settings/all` over fakes, named after the reference's `WP_Test_REST_Admin_All_Settings_Controller` cases.

mod support;

use std::cell::Cell;
use std::rc::Rc;

use speedyspec_admin_contracts::AdminReply;
use speedyspec_admin_settings::{
    AllSettings, SettingsController, SettingsPorts, SettingsPortsFactory, settings_operations,
};
use speedyspec_operation_contracts::{SchemaKind, Value};
use speedyspec_rest_contracts::RestMethod;
use speedyspec_wp_hooks_contracts::HookValue;
use support::all::Rows;
use support::{World, call, map, s};

const FORBIDDEN: &str = "Sorry, you are not allowed to manage options for this site.";
const UNREGISTERED: &str =
    "Sorry, you are not allowed to modify unregistered settings for this site.";
const CANNOT_CHANGE: &str = "This setting cannot be changed on this screen.";
const BULLET: &str = "\u{2022}";

/// A site with the All Settings screen: the world, the options table, whether it is a network and whether the table
/// is bound.
struct Site {
    world: Rc<World>,
    rows: Rc<Rows>,
    multisite: Cell<bool>,
    rows_bound: Cell<bool>,
}

impl Site {
    /// A single site whose `options` group is allowed, with `blogname` and two plain rows.
    fn new() -> Rc<Site> {
        let world = World::new();
        *world.allowed.borrow_mut() = vec![("options".into(), vec![String::new()])];
        let rows = Rc::new(Rows::new(world.clone()));
        rows.store("all_settings_a", "one");
        rows.store("all_settings_b", "two");
        rows.store("blogname", "My Site");
        Rc::new(Site {
            world,
            rows,
            multisite: Cell::new(false),
            rows_bound: Cell::new(true),
        })
    }

    fn ports(&self) -> SettingsPorts {
        let mut p = self.world.ports();
        p.shell.multisite = self.multisite.get();
        if self.rows_bound.get() {
            p.rows = Some(self.rows.clone());
        }
        p
    }

    fn controller(self: &Rc<Self>) -> SettingsController {
        let site = self.clone();
        let ports: SettingsPortsFactory = Rc::new(move || site.ports());
        SettingsController {
            page: Rc::new(AllSettings),
            ports,
        }
    }

    fn read_as(self: &Rc<Self>, user: Option<u64>) -> AdminReply {
        self.controller()
            .read(&call(RestMethod::Get, user, Value::Null))
            .expect("an answer")
    }

    fn read(self: &Rc<Self>) -> AdminReply {
        self.read_as(Some(1))
    }

    fn update_as(self: &Rc<Self>, user: Option<u64>, body: Value) -> AdminReply {
        self.controller()
            .update(&call(RestMethod::Post, user, body))
            .expect("an answer")
    }

    /// Saves `changed` as user 1.
    fn save(self: &Rc<Self>, changed: &[(&str, Value)]) -> AdminReply {
        self.update_as(Some(1), map(&[("changed", map(changed))]))
    }

    /// The row named `name` of a read.
    fn row(self: &Rc<Self>, name: &str) -> Value {
        let reply = self.read();
        rows_of(&reply.body)
            .iter()
            .find(|row| row.get("name") == Some(&s(name)))
            .cloned()
            .unwrap_or_else(|| panic!("no row {name}: {:?}", reply.body))
    }

    fn written(&self) -> Vec<(String, HookValue)> {
        self.world.written.borrow().clone()
    }

    fn stored(&self, name: &str) -> Option<HookValue> {
        self.world.options.borrow().get(name).cloned()
    }

    fn count(&self, entry: &str) -> usize {
        self.world.log().iter().filter(|e| *e == entry).count()
    }
}

fn rows_of(body: &Value) -> &[Value] {
    match body.get("rows") {
        Some(Value::List(rows)) => rows,
        other => panic!("no rows: {other:?}"),
    }
}

fn keys(value: &Value) -> Vec<&str> {
    match value {
        Value::Map(entries) => entries.keys().map(String::as_str).collect(),
        other => panic!("not a map: {other:?}"),
    }
}

fn get<'a>(value: &'a Value, path: &[&str]) -> &'a Value {
    path.iter().fold(value, |value, key| {
        value
            .get(key)
            .unwrap_or_else(|| panic!("no {key} in {value:?}"))
    })
}

fn row(name: &str, value: &str, editable: bool, multiline: bool, reason: Option<&str>) -> Value {
    map(&[
        ("name", s(name)),
        ("value", s(value)),
        ("editable", Value::Bool(editable)),
        ("multiline", Value::Bool(multiline)),
        ("reason", reason.map_or(Value::Null, s)),
    ])
}

fn str(text: &str) -> HookValue {
    HookValue::Str(text.into())
}

/// Everything a reply says, as text: nothing in it may hold a secret.
fn said(reply: &AdminReply) -> String {
    format!("{:?}", reply.body)
}

fn assert_error(reply: &AdminReply, status: u16, code: &str) {
    assert_eq!(reply.status, status, "{:?}", reply.body);
    assert_eq!(reply.body.get("code"), Some(&s(code)), "{:?}", reply.body);
}

// ---- Reads ------------------------------------------------------------------------------------------------------

#[test]
fn rows() {
    let site = Site::new();
    let bullets = |n: usize| BULLET.repeat(n);
    let cases: Vec<(&str, &str, Value)> = vec![
        (
            "all_settings_plain",
            "abc",
            row("all_settings_plain", "abc", true, false, None),
        ),
        (
            "all_settings_empty",
            "",
            row("all_settings_empty", "", true, false, None),
        ),
        (
            "all_settings_lines",
            "one\ntwo",
            row("all_settings_lines", "one\ntwo", true, true, None),
        ),
        (
            "all_settings_d",
            "a:2:{i:0;i:1;i:1;i:2;}",
            row(
                "all_settings_d",
                "SERIALIZED DATA",
                false,
                false,
                Some("serialized"),
            ),
        ),
        (
            "all_settings_e",
            "O:8:\"stdClass\":1:{s:1:\"a\";i:1;}",
            row(
                "all_settings_e",
                "SERIALIZED DATA",
                false,
                false,
                Some("serialized"),
            ),
        ),
        (
            "all_settings_f",
            "i:5;",
            row(
                "all_settings_f",
                "SERIALIZED DATA",
                false,
                false,
                Some("serialized"),
            ),
        ),
        (
            "all_settings_g",
            "s:5:\"shown\";",
            row("all_settings_g", "shown", true, false, None),
        ),
        (
            "all_settings_h",
            "s:3:\"a\nb\";",
            row("all_settings_h", "a\nb", true, true, None),
        ),
        (
            "connectors_spam_acme_api_key",
            "sk-0123456789abcdef",
            row(
                "connectors_spam_acme_api_key",
                &(bullets(15) + "cdef"),
                false,
                false,
                Some("masked"),
            ),
        ),
        (
            "connectors_ai_acme_api_key",
            &*Box::leak((("x".repeat(40)) + "WXYZ").into_boxed_str()),
            row(
                "connectors_ai_acme_api_key",
                &(bullets(16) + "WXYZ"),
                false,
                false,
                Some("masked"),
            ),
        ),
        (
            "connectors_ai_short_api_key",
            "abcd",
            row(
                "connectors_ai_short_api_key",
                &bullets(4),
                false,
                false,
                Some("masked"),
            ),
        ),
        (
            "connectors_ai_wrapped_api_key",
            "s:19:\"sk-0123456789abcdef\";",
            row(
                "connectors_ai_wrapped_api_key",
                &(bullets(15) + "cdef"),
                false,
                false,
                Some("masked"),
            ),
        ),
        (
            "connectors_ai_list_api_key",
            "a:1:{i:0;s:1:\"k\";}",
            row(
                "connectors_ai_list_api_key",
                "SERIALIZED DATA",
                false,
                false,
                Some("serialized"),
            ),
        ),
        (
            "acme_connectors_x_api_key",
            "visible",
            row("acme_connectors_x_api_key", "visible", true, false, None),
        ),
        (
            "connectors_x_api_key_old",
            "visible",
            row("connectors_x_api_key_old", "visible", true, false, None),
        ),
    ];
    for (name, raw, _) in &cases {
        site.rows.store(name, raw);
    }
    // A row without a name is not shown.
    site.rows.store("", "nameless");

    let reply = site.read();
    assert_eq!(reply.status, 200, "{:?}", reply.body);
    assert_eq!(keys(&reply.body), ["rows"]);
    let shown = rows_of(&reply.body);
    for row in shown {
        assert_eq!(
            keys(row),
            ["name", "value", "editable", "multiline", "reason"]
        );
    }
    // Every row, in the order the table gives them (never sorted here), the nameless one skipped.
    let names: Vec<&Value> = shown.iter().map(|row| row.get("name").unwrap()).collect();
    let mut expected = vec![s("all_settings_a"), s("all_settings_b"), s("blogname")];
    expected.extend(cases.iter().map(|(name, _, _)| s(name)));
    assert_eq!(names, expected.iter().collect::<Vec<_>>());
    for (name, _, expected) in &cases {
        assert_eq!(&site.row(name), expected, "{name}");
    }
    // The capability's filter, then `_wp_admin_settings_page_load()`, then the table, once.
    let log = site.world.log();
    let first: Vec<&str> = log.iter().take(3).map(String::as_str).collect();
    assert_eq!(
        first,
        [
            "filter option_page_capability_options",
            "menu Some(1)",
            "rows"
        ]
    );
}

#[test]
fn constant_rows() {
    let site = Site::new();
    site.rows.store("home", "http://stored.example.org");
    site.rows.store("siteurl", "http://stored.example.org/wp");
    site.world
        .constants
        .borrow_mut()
        .insert("WP_HOME".into(), str("http://constant.example.org"));

    assert_eq!(
        site.row("home"),
        row(
            "home",
            "http://stored.example.org",
            false,
            false,
            Some("constant")
        )
    );
    assert_eq!(
        site.row("siteurl"),
        row("siteurl", "http://stored.example.org/wp", true, false, None),
        "WP_SITEURL is not defined."
    );

    let reply = site.save(&[("home", s("http://other.example.org"))]);
    assert_error(&reply, 400, "rest_invalid_param");
    assert_eq!(keys(get(&reply.body, &["data", "params"])), ["home"]);
    assert!(site.written().is_empty());
}

#[test]
fn rows_not_valid_utf8_cannot_be_changed() {
    // The options table's mapper decodes a name or value that is not valid UTF-8 with U+FFFD: shown, but never
    // editable, so a lossy value is never posted back over the stored bytes.
    let site = Site::new();
    site.rows.store("all_settings_bytes", "caf\u{FFFD}");
    site.rows.store("all_settings_\u{FFFD}", "plain");

    assert_eq!(
        site.row("all_settings_bytes"),
        row(
            "all_settings_bytes",
            "caf\u{FFFD}",
            false,
            false,
            Some("not_utf8")
        )
    );
    assert_eq!(
        site.row("all_settings_\u{FFFD}"),
        row(
            "all_settings_\u{FFFD}",
            "plain",
            false,
            false,
            Some("not_utf8")
        )
    );

    for name in ["all_settings_bytes", "all_settings_\u{FFFD}"] {
        let reply = site.save(&[(name, s("caf\u{e9}"))]);
        assert_error(&reply, 400, "rest_invalid_param");
        assert_eq!(keys(get(&reply.body, &["data", "params"])), [name]);
        assert!(site.written().is_empty(), "{name}");
    }
}

#[test]
fn connector_key_is_never_sent() {
    let site = Site::new();
    site.rows
        .store("connectors_spam_acme_api_key", "sk-live-SECRET-0123456789");
    site.rows.store("connectors_ai_tiny_api_key", "abc");

    let read = site.read();
    assert!(!said(&read).contains("SECRET"), "{}", said(&read));
    assert!(
        !said(&read).contains("\"abc\""),
        "a key of four characters or fewer is masked too"
    );

    let saved = site.save(&[("blogname", s("Saved"))]);
    assert_eq!(saved.status, 200, "{:?}", saved.body);
    assert!(!said(&saved).contains("SECRET"));

    let refused = site.save(&[("connectors_spam_acme_api_key", s("forged"))]);
    assert_error(&refused, 400, "rest_invalid_param");
    assert!(!said(&refused).contains("SECRET"));
    assert_eq!(
        site.stored("connectors_spam_acme_api_key"),
        Some(str("sk-live-SECRET-0123456789"))
    );
}

#[test]
fn serialized_connector_key_is_never_sent() {
    let site = Site::new();
    let wrapped = "s:26:\"sk-live-WRAPPED-0123456789\";";
    site.rows.store("connectors_spam_wrapped_api_key", wrapped);
    site.rows.store("new_admin_email", "admin@example.org");

    let key = site.row("connectors_spam_wrapped_api_key");
    assert_eq!(key.get("editable"), Some(&Value::Bool(false)));
    assert_eq!(key.get("reason"), Some(&s("masked")));
    assert!(!said(&site.read()).contains("WRAPPED"));

    let refused = site.save(&[("connectors_spam_wrapped_api_key", s("forged"))]);
    assert_error(&refused, 400, "rest_invalid_param");

    let saved = site.save(&[("blogname", s("Saved"))]);
    assert_eq!(saved.status, 200);
    assert!(!said(&saved).contains("WRAPPED"));

    let failed = site.save(&[("new_admin_email", s("not-an-email"))]);
    assert_error(&failed, 400, "admin_settings_errors");
    assert!(failed.body.get("data").unwrap().get("settings").is_some());
    assert!(!said(&failed).contains("WRAPPED"));

    assert_eq!(
        site.stored("connectors_spam_wrapped_api_key"),
        Some(str(wrapped)),
        "The key is kept."
    );
}

#[test]
fn masked_key_absent_from_400_settings() {
    let site = Site::new();
    site.rows
        .store("connectors_spam_acme_api_key", "sk-live-SECRET-0123456789");
    site.rows.store("new_admin_email", "admin@example.org");

    let failed = site.save(&[
        ("new_admin_email", s("not-an-email")),
        ("blogname", s("Saved anyway")),
    ]);

    assert_error(&failed, 400, "admin_settings_errors");
    let data = failed.body.get("data").unwrap();
    assert_eq!(keys(data), ["status", "errors", "settings"]);
    assert_eq!(keys(get(data, &["settings"])), ["rows"]);
    let key = rows_of(get(data, &["settings"]))
        .iter()
        .find(|row| row.get("name") == Some(&s("connectors_spam_acme_api_key")))
        .expect("the key's row");
    assert_eq!(key.get("value"), Some(&s(&(BULLET.repeat(16) + "6789"))));
    assert!(!said(&failed).contains("SECRET"), "{}", said(&failed));
    // The error names its row; the other row was saved.
    let error = &get(data, &["errors"]);
    let Value::List(errors) = error else {
        panic!("a list")
    };
    assert_eq!(errors[0].get("field"), Some(&s("new_admin_email")));
    assert_eq!(errors[0].get("type"), Some(&s("error")));
    assert_eq!(site.stored("blogname"), Some(str("Saved anyway")));
}

// ---- Saves ------------------------------------------------------------------------------------------------------

#[test]
fn save_writes_only_the_changed_rows() {
    let site = Site::new();

    let reply = site.save(&[("all_settings_a", s("  changed \\ value\n "))]);

    assert_eq!(reply.status, 200, "{:?}", reply.body);
    assert_eq!(
        site.written(),
        [("all_settings_a".to_owned(), str("changed \\ value"))],
        "Only the changed row is written, trimmed, backslashes kept."
    );
    assert_eq!(site.stored("all_settings_b"), Some(str("two")));
    assert_eq!(keys(&reply.body), ["rows", "notices"]);
    assert_eq!(
        reply.body.get("notices"),
        Some(&Value::List(vec![map(&[
            ("type", s("success")),
            ("message", s("Settings saved.")),
        ])]))
    );
    // The fresh rows; the table is read twice: to check the changed rows, then for the answer.
    assert_eq!(site.count("rows"), 2);
    assert_eq!(reply.body.get("rows"), site.read().body.get("rows"));
    // The bridge posted the changed row for the `options` page; the capability's filter ran once.
    let filled = site.world.filled.borrow().clone();
    assert_eq!(
        filled,
        [(
            vec![("all_settings_a".to_owned(), str("  changed \\ value\n "))],
            "options".to_owned()
        )]
    );
}

#[test]
fn save_hooks_are_the_changed_rows_sanitize_option() {
    // No callback anywhere: the fast path, no bridge.
    let site = Site::new();
    site.world.hooked.borrow_mut().clear();
    assert_eq!(site.save(&[("all_settings_a", s("x"))]).status, 200);
    assert!(!site.world.log().contains(&"fill_post".to_owned()));
    assert_eq!(site.written(), [("all_settings_a".to_owned(), str("x"))]);

    // A `sanitize_option_{option}` callback of a changed row keeps the bridge (and the classic environment).
    let site = Site::new();
    site.world.hooked.borrow_mut().clear();
    site.world
        .hooked
        .borrow_mut()
        .insert("sanitize_option_all_settings_a".into());
    assert_eq!(site.save(&[("all_settings_a", s("x"))]).status, 200);
    assert!(site.world.log().contains(&"fill_post".to_owned()));

    // One of a row that is not changed does not.
    let site = Site::new();
    site.world.hooked.borrow_mut().clear();
    site.world
        .hooked
        .borrow_mut()
        .insert("sanitize_option_all_settings_b".into());
    assert_eq!(site.save(&[("all_settings_a", s("x"))]).status, 200);
    assert!(!site.world.log().contains(&"fill_post".to_owned()));
}

#[test]
fn save_raises_no_unregistered_setting_notice() {
    let site = Site::new();

    assert_eq!(site.save(&[("blogname", s("No notice"))]).status, 200);

    assert!(
        !site
            .world
            .log()
            .iter()
            .any(|e| e.starts_with("_deprecated_argument")),
        "{:?}",
        site.world.log()
    );
    assert_eq!(site.stored("blogname"), Some(str("No notice")));
}

#[test]
fn save_refuses_rows_that_cannot_be_changed() {
    for name in [
        "all_settings_list",
        "connectors_spam_acme_api_key",
        "all_settings_missing",
        "",
    ] {
        let site = Site::new();
        site.rows.store("all_settings_list", "a:1:{i:0;i:1;}");
        site.rows
            .store("connectors_spam_acme_api_key", "sk-0123456789abcdef");

        let reply = site.save(&[("all_settings_a", s("changed")), (name, s("forged"))]);

        assert_error(&reply, 400, "rest_invalid_param");
        assert_eq!(
            reply.body.get("message"),
            Some(&s(&format!("Invalid parameter(s): {name}")))
        );
        let data = reply.body.get("data").unwrap();
        // As `wp_admin_save_all_settings()` gives it: no `details`.
        assert_eq!(keys(data), ["status", "params"], "{name}");
        assert_eq!(get(data, &["status"]), &Value::Int(400));
        assert_eq!(
            get(data, &["params"]),
            &map(&[(name, s(CANNOT_CHANGE))]),
            "{name}"
        );
        assert!(site.written().is_empty(), "Nothing is written: {name}");
        assert_eq!(site.stored("all_settings_a"), Some(str("one")));
    }
}

#[test]
fn save_refuses_values_that_are_not_strings() {
    for value in [
        Value::Int(5),
        Value::List(vec![s("a")]),
        Value::Null,
        Value::Bool(true),
    ] {
        let site = Site::new();

        let reply = site.save(&[("all_settings_a", value.clone())]);

        assert_error(&reply, 400, "rest_invalid_param");
        let message = "changed[all_settings_a] is not of type string.";
        assert_eq!(
            reply.body.get("message"),
            Some(&s("Invalid parameter(s): changed"))
        );
        assert_eq!(
            get(&reply.body, &["data", "params"]),
            &map(&[("changed", s(message))])
        );
        assert_eq!(
            get(&reply.body, &["data", "details", "changed"]),
            &map(&[
                ("code", s("rest_invalid_type")),
                ("message", s(message)),
                ("data", map(&[("param", s("changed[all_settings_a]"))])),
            ])
        );
        assert!(site.written().is_empty(), "{value:?}");
        // Refused before the permission check, as the REST server checks the arguments first.
        assert!(site.world.log().is_empty(), "{:?}", site.world.log());
    }

    // `changed` must be an object.
    let site = Site::new();
    let reply = site.update_as(Some(1), map(&[("changed", s("blogname"))]));
    assert_error(&reply, 400, "rest_invalid_param");
    assert_eq!(
        get(&reply.body, &["data", "params", "changed"]),
        &s("changed is not of type object.")
    );
}

#[test]
fn save_refuses_a_request_without_changed() {
    for body in [map(&[]), map(&[("changed", Value::Null)])] {
        let site = Site::new();

        let reply = site.update_as(Some(1), body);

        assert_error(&reply, 400, "rest_missing_callback_param");
        assert_eq!(
            reply.body.get("message"),
            Some(&s("Missing parameter(s): changed"))
        );
        assert_eq!(
            get(&reply.body, &["data", "params"]),
            &Value::List(vec![s("changed")])
        );
        assert!(site.world.log().is_empty());
    }

    // `legacy` is not an argument of this route: it is neither checked nor posted.
    let site = Site::new();
    let reply = site.update_as(
        Some(1),
        map(&[("changed", map(&[])), ("legacy", s("not a list"))]),
    );
    assert_eq!(reply.status, 200, "{:?}", reply.body);
    assert_eq!(site.world.filled.borrow()[0].0, Vec::new());
}

#[test]
fn save_refuses_padded_names() {
    for name in [
        " all_settings_padded",
        "all_settings_a ",
        "\tall_settings_a",
    ] {
        let site = Site::new();
        site.rows.store(" all_settings_padded", "stored");

        let reply = site.save(&[(name, s("changed"))]);

        assert_error(&reply, 400, "rest_invalid_param");
        assert_eq!(keys(get(&reply.body, &["data", "params"])), [name]);
        assert!(site.written().is_empty(), "Nothing is written: {name:?}");
        assert_eq!(site.stored("all_settings_a"), Some(str("one")));
    }
}

#[test]
fn save_refuses_an_options_page_not_allowed() {
    let site = Site::new();
    *site.world.allowed.borrow_mut() = vec![("general".into(), vec!["blogname".into()])];

    let reply = site.save(&[("blogname", s("x"))]);

    assert_error(&reply, 403, "admin_options_page_not_allowed");
    assert_eq!(
        reply.body.get("message"),
        Some(&s(
            "Error: The options options page is not in the allowed options list."
        ))
    );
    assert!(site.written().is_empty());
}

// ---- Capability -------------------------------------------------------------------------------------------------

#[test]
fn capability_filter_is_applied() {
    let site = Site::new();
    site.world.filters.borrow_mut().insert(
        "option_page_capability_options".into(),
        s("manage_network_options"),
    );

    let read = site.read();
    assert_error(&read, 403, "rest_forbidden");
    assert_eq!(read.body.get("message"), Some(&s(FORBIDDEN)));
    let save = site.save(&[]);
    assert_error(&save, 403, "rest_forbidden");
    assert_eq!(site.count("filter option_page_capability_options"), 2);
    assert!(site.written().is_empty());

    // Signed out: 401.
    assert_error(&site.read_as(None), 401, "rest_forbidden");

    // A plugin's filter that dies is answered as it died.
    let site = Site::new();
    site.world
        .dying_filters
        .borrow_mut()
        .insert("option_page_capability_options".into());
    let read = site.read();
    assert_error(&read, 500, "wp_die");
    assert_eq!(
        read.body.get("message"),
        Some(&s("option_page_capability_options died"))
    );
    assert_error(&site.save(&[]), 500, "wp_die");
}

#[test]
fn site_administrator_is_forbidden_on_a_network() {
    let site = Site::new();
    site.multisite.set(true);

    let read = site.read();
    assert_error(&read, 403, "rest_forbidden");
    assert_eq!(read.body.get("message"), Some(&s(FORBIDDEN)));
    // The capability is `manage_network_options` itself: the filter does not run.
    assert_eq!(site.count("filter option_page_capability_options"), 0);

    let save = site.save(&[("all_settings_a", s("x"))]);
    assert_error(&save, 403, "rest_forbidden");
    assert_eq!(save.body.get("message"), Some(&s(UNREGISTERED)));
    assert!(site.written().is_empty());
    assert_eq!(site.stored("all_settings_a"), Some(str("one")));

    // A super admin may.
    site.world
        .caps
        .borrow_mut()
        .push("manage_network_options".into());
    assert_eq!(site.read().status, 200);
    assert_eq!(site.save(&[("all_settings_a", s("x"))]).status, 200);
}

// ---- Unbound areas ----------------------------------------------------------------------------------------------

#[test]
fn unbound_rows() {
    let site = Site::new();
    site.rows_bound.set(false);

    let read = site.read();
    assert_eq!(read.status, 200);
    assert_eq!(
        read.body,
        map(&[
            ("rows", Value::List(Vec::new())),
            ("unavailable", Value::List(vec![s("settings")]))
        ])
    );

    let save = site.save(&[("all_settings_a", s("x"))]);
    assert_error(&save, 501, "ss_admin_unavailable");
    assert_eq!(get(&save.body, &["data", "area"]), &s("settings"));
    assert!(site.written().is_empty());
    assert!(!site.world.log().contains(&"rows".to_owned()));
}

#[test]
fn unbound_settings() {
    let world = World::unbound();
    let rows = Rc::new(Rows::new(world.clone()));
    rows.store("all_settings_a", "one");
    let factory: SettingsPortsFactory = {
        let (world, rows) = (world.clone(), rows.clone());
        Rc::new(move || {
            let mut p = world.ports();
            p.rows = Some(rows.clone());
            p
        })
    };
    let controller = SettingsController {
        page: Rc::new(AllSettings),
        ports: factory,
    };

    let save = controller
        .update(&call(
            RestMethod::Post,
            Some(1),
            map(&[("changed", map(&[("all_settings_a", s("x"))]))]),
        ))
        .unwrap();

    assert_error(&save, 501, "ss_admin_unavailable");
    assert!(world.written.borrow().is_empty());
}

// ---- Operations -------------------------------------------------------------------------------------------------

#[test]
fn update_operation_takes_changed_only() {
    let site = Site::new();
    let site2 = site.clone();
    let operations = settings_operations(Rc::new(move || site2.ports()));
    let update = operations
        .iter()
        .find(|o| o.route.as_str() == "ss-admin-api/settings-all-update")
        .expect("the update operation");
    let SchemaKind::Object { properties, .. } = &update.spec.input.schema.kind else {
        panic!("an object");
    };
    assert_eq!(
        properties.keys().map(String::as_str).collect::<Vec<_>>(),
        ["changed"]
    );
    assert!(
        operations
            .iter()
            .any(|o| o.route.as_str() == "ss-admin-api/settings-all-read")
    );
}
