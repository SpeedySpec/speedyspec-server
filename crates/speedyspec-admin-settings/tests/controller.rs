//! The settings controller over a fake page: the reference's permission checks, `update_item`'s flow (unavailable
//! fields, the values kept, the `legacy` controls, the answer after the save) and the write pipeline it runs in.

mod support;

use std::rc::Rc;

use indexmap::IndexMap;
use speedyspec_admin_contracts::AdminReply;
use speedyspec_admin_settings::{
    SettingsController, SettingsPage, parse_legacy_names, parse_legacy_values,
};
use speedyspec_operation_contracts::Value;
use speedyspec_rest_contracts::RestMethod;
use speedyspec_wp_hooks_contracts::{HookValue, Key};
use support::{FakePage, World, call, map, s, settings_error};

const FORBIDDEN: &str = "Sorry, you are not allowed to manage options for this site.";

fn screen(world: &Rc<World>, page: FakePage) -> (SettingsController, Rc<FakePage>) {
    let page = Rc::new(page);
    let controller = SettingsController {
        page: page.clone() as Rc<dyn SettingsPage>,
        ports: world.factory(),
    };
    (controller, page)
}

fn update(controller: &SettingsController, user: Option<u64>, body: Value) -> AdminReply {
    controller
        .update(&call(RestMethod::Post, user, body))
        .expect("an answer")
}

fn code(reply: &AdminReply) -> Option<&Value> {
    reply.body.get("code")
}

fn data<'a>(reply: &'a AdminReply, key: &str) -> Option<&'a Value> {
    reply.body.get("data").and_then(|d| d.get(key))
}

#[test]
fn read_forbidden_for_editor_401_403() {
    let world = World::new();
    let (controller, _) = screen(&world, world.page(&["blogname"]));

    let signed_out = controller
        .read(&call(RestMethod::Get, None, Value::Null))
        .unwrap();
    assert_eq!(signed_out.status, 401);
    assert_eq!(code(&signed_out), Some(&s("rest_forbidden")));
    assert_eq!(signed_out.body.get("message"), Some(&s(FORBIDDEN)));
    assert_eq!(data(&signed_out, "status"), Some(&Value::Int(401)));

    // User 2 is an editor: no manage_options.
    let editor = controller
        .read(&call(RestMethod::Get, Some(2), Value::Null))
        .unwrap();
    assert_eq!(editor.status, 403);
    assert_eq!(code(&editor), Some(&s("rest_forbidden")));
    assert_eq!(data(&editor, "status"), Some(&Value::Int(403)));

    let admin = controller
        .read(&call(RestMethod::Get, Some(1), Value::Null))
        .unwrap();
    assert_eq!(admin.status, 200);
    assert_eq!(
        admin.body,
        map(&[
            ("blogname", s("My Site")),
            ("multisite", Value::Bool(false))
        ])
    );
}

#[test]
fn update_uses_option_page_capability_filter() {
    let world = World::new();
    let (controller, page) = screen(&world, world.page(&["blogname"]));
    world
        .filters
        .borrow_mut()
        .insert("option_page_capability_general".into(), s("manage_network"));

    let reply = update(&controller, Some(1), map(&[("blogname", s("New"))]));
    assert_eq!(reply.status, 403);
    assert_eq!(code(&reply), Some(&s("rest_forbidden")));
    assert_eq!(reply.body.get("message"), Some(&s(FORBIDDEN)));
    assert_eq!(world.log(), ["filter option_page_capability_general"]);
    assert!(page.saved.borrow().is_empty());

    let signed_out = update(&controller, None, map(&[("blogname", s("New"))]));
    assert_eq!(signed_out.status, 401);
}

#[test]
fn unavailable_field_400_lists_params() {
    let world = World::new();
    let mut page = world.page(&["blogname"]);
    page.unavailable = vec!["siteurl", "home", "blogname"];
    let (controller, page) = screen(&world, page);

    let reply = update(
        &controller,
        Some(1),
        map(&[
            ("blogname", s("New")),
            ("home", s("https://h.test")),
            ("siteurl", s("https://s.test")),
        ]),
    );
    assert_eq!(reply.status, 400);
    assert_eq!(code(&reply), Some(&s("rest_invalid_param")));
    // In the order of the unavailable fields; a field the site has is never refused.
    assert_eq!(
        reply.body.get("message"),
        Some(&s("Invalid parameter(s): siteurl, home"))
    );
    let why = s("This setting is not available on this site.");
    assert_eq!(
        reply.body.get("data"),
        Some(&map(&[
            ("status", Value::Int(400)),
            ("params", map(&[("siteurl", why.clone()), ("home", why)])),
        ]))
    );
    assert!(page.saved.borrow().is_empty());
    assert!(!world.log().contains(&"fill_post".to_owned()));
}

#[test]
fn null_and_absent_params_dropped() {
    let world = World::new();
    let (controller, page) = screen(
        &world,
        world.page(&["blogname", "blogdescription", "date_format"]),
    );

    let reply = update(
        &controller,
        Some(1),
        map(&[
            ("blogdescription", Value::Null),
            ("date_format", s("Y-m-d")),
            ("unknown", s("ignored")),
        ]),
    );
    assert_eq!(reply.status, 200);
    let saved = page.saved.borrow();
    assert_eq!(saved.len(), 1);
    assert_eq!(saved[0].values, [("date_format".to_owned(), s("Y-m-d"))]);
    assert_eq!(saved[0].legacy, None);
    assert!(saved[0].legacy_names.is_empty());
}

#[test]
fn error_item_answers_admin_settings_errors_with_settings() {
    let world = World::new();
    let mut page = world.page(&["blogname", "new_admin_email"]);
    page.errors = vec![
        settings_error("general", "settings_updated", "Settings saved.", "updated"),
        settings_error(
            "new_admin_email",
            "invalid_new_admin_email",
            "The email address entered did not appear to be a valid email address. <strong>Please enter a valid email address.</strong>",
            "error",
        ),
    ];
    let (controller, _) = screen(&world, page);

    let reply = update(
        &controller,
        Some(1),
        map(&[("blogname", s("New")), ("new_admin_email", s("nope"))]),
    );
    assert_eq!(reply.status, 400);
    assert_eq!(code(&reply), Some(&s("admin_settings_errors")));
    assert_eq!(
        reply.body.get("message"),
        Some(&s(
            "The email address entered did not appear to be a valid email address. Please enter a valid email address."
        ))
    );
    let errors = data(&reply, "errors").expect("errors");
    assert_eq!(
        errors,
        &Value::List(vec![
            map(&[
                ("setting", s("general")),
                ("code", s("settings_updated")),
                ("message", s("Settings saved.")),
                ("type", s("success")),
                ("field", Value::Null),
            ]),
            map(&[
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
                (
                    "markup",
                    s(
                        "The email address entered did not appear to be a valid email address. <strong>Please enter a valid email address.</strong>"
                    )
                ),
            ]),
        ])
    );
    let keys: Vec<&str> = match reply.body.get("data") {
        Some(Value::Map(data)) => data.keys().map(String::as_str).collect(),
        other => panic!("{other:?}"),
    };
    assert_eq!(keys, ["status", "errors", "settings"]);
    assert_eq!(
        data(&reply, "settings"),
        Some(&map(&[
            ("blogname", s("My Site")),
            ("multisite", Value::Bool(false))
        ]))
    );
}

#[test]
fn success_answers_fresh_settings_and_notices() {
    let world = World::new();
    let mut page = world.page(&["blogname"]);
    page.errors = vec![settings_error(
        "general",
        "settings_updated",
        "Settings saved.",
        "updated",
    )];
    let (controller, _) = screen(&world, page);

    let reply = update(&controller, Some(1), map(&[("blogname", s("New"))]));
    assert_eq!(reply.status, 200);
    assert_eq!(
        reply.body,
        map(&[
            ("blogname", s("My Site")),
            ("multisite", Value::Bool(false)),
            (
                "notices",
                Value::List(vec![map(&[
                    ("type", s("success")),
                    ("message", s("Settings saved.")),
                ])])
            ),
        ])
    );
    // The fresh settings are read after the save.
    let log = world.log();
    let save = log.iter().position(|l| l == "save").unwrap();
    let settings = log.iter().position(|l| l == "settings").unwrap();
    assert!(save < settings, "{log:?}");
}

#[test]
fn lowered_capability_gets_notices_only() {
    let world = World::new();
    *world.caps.borrow_mut() = vec!["edit_posts".into()];
    world
        .filters
        .borrow_mut()
        .insert("option_page_capability_general".into(), s("edit_posts"));
    let mut page = world.page(&["blogname"]);
    page.errors = vec![settings_error(
        "general",
        "settings_updated",
        "Settings saved.",
        "updated",
    )];
    let (controller, saved) = screen(&world, page);

    let reply = update(&controller, Some(1), map(&[("blogname", s("New"))]));
    assert_eq!(reply.status, 200);
    assert_eq!(
        reply.body,
        map(&[(
            "notices",
            Value::List(vec![map(&[
                ("type", s("success")),
                ("message", s("Settings saved.")),
            ])])
        )])
    );
    assert_eq!(saved.saved.borrow().len(), 1);
    assert!(!world.log().contains(&"settings".to_owned()));

    // An error, too, carries no settings.
    let world = World::new();
    *world.caps.borrow_mut() = vec!["edit_posts".into()];
    world
        .filters
        .borrow_mut()
        .insert("option_page_capability_general".into(), s("edit_posts"));
    let mut page = world.page(&["blogname"]);
    page.errors = vec![settings_error("blogname", "bad", "Bad.", "error")];
    let (controller, _) = screen(&world, page);
    let reply = update(&controller, Some(1), map(&[("blogname", s("New"))]));
    assert_eq!(reply.status, 400);
    assert_eq!(data(&reply, "settings"), None);
}

#[test]
fn settings_unbound_save_501_nothing_written() {
    let world = World::unbound();
    let (controller, page) = screen(&world, world.page(&["blogname"]));

    let reply = update(&controller, Some(1), map(&[("blogname", s("New"))]));
    assert_eq!(reply.status, 501);
    assert_eq!(code(&reply), Some(&s("ss_admin_unavailable")));
    assert_eq!(data(&reply, "area"), Some(&s("settings")));
    assert!(page.saved.borrow().is_empty());
    // Refused right after the capability: no bridge, no admin_init.
    assert_eq!(world.log(), ["filter option_page_capability_general"]);

    // The capability is still checked first.
    let reply = update(&controller, Some(2), map(&[("blogname", s("New"))]));
    assert_eq!(reply.status, 403);
}

#[test]
fn update_runs_fill_post_then_enter_classic() {
    let world = World::new();
    let mut page = world.page(&["blogname", "users_can_register"]);
    page.checkboxes = &[("users_can_register", "yes", Some("no"))];
    let (controller, _) = screen(&world, page);

    let reply = update(
        &controller,
        Some(1),
        map(&[
            ("blogname", s("New")),
            ("users_can_register", Value::Bool(true)),
            (
                "legacy",
                Value::List(vec![
                    map(&[("name", s("acme[color]")), ("value", s("red"))]),
                    map(&[("name", s("other_group_option")), ("value", s("x"))]),
                ]),
            ),
            ("legacyNames", Value::List(vec![s("acme[color]")])),
        ]),
    );
    assert_eq!(reply.status, 200);
    assert_eq!(
        world.log(),
        [
            "filter option_page_capability_general",
            "fill_post",
            "menu Some(1)",
            "save",
            "settings",
            "restore",
        ]
    );
    // The bridge's `$_POST`: the core fields as the form posts them, then every legacy control.
    let filled = world.filled.borrow();
    assert_eq!(filled.len(), 1);
    let (values, option_page) = &filled[0];
    assert_eq!(option_page, "general");
    assert_eq!(
        *values,
        [
            ("blogname".to_owned(), HookValue::Str("New".into())),
            (
                "users_can_register".to_owned(),
                HookValue::Str("yes".into())
            ),
            (
                "acme".to_owned(),
                HookValue::Array(vec![(
                    Key::Str("color".into()),
                    HookValue::Str("red".into())
                )])
            ),
            ("other_group_option".to_owned(), HookValue::Str("x".into())),
        ]
    );
}

#[test]
fn unchecked_checkbox_without_off_value_is_not_posted() {
    let world = World::new();
    let (controller, page) = screen(&world, world.page(&["users_can_register"]));
    update(
        &controller,
        Some(1),
        map(&[("users_can_register", Value::Bool(false))]),
    );
    assert_eq!(world.filled.borrow()[0].0, []);
    // The page still gets the value: its save maps it.
    assert_eq!(
        page.saved.borrow()[0].values,
        [("users_can_register".to_owned(), Value::Bool(false))]
    );
}

#[test]
fn no_callbacks_takes_the_fast_path() {
    let world = World::new();
    world.hooked.borrow_mut().clear();
    let (controller, page) = screen(&world, world.page(&["blogname"]));

    let reply = update(&controller, Some(1), map(&[("blogname", s("New"))]));
    assert_eq!(reply.status, 200);
    assert_eq!(
        world.log(),
        ["filter option_page_capability_general", "save", "settings"]
    );
    assert_eq!(page.saved.borrow().len(), 1);
}

#[test]
fn a_sanitize_option_callback_keeps_the_bridge() {
    for hooked in ["sanitize_option_blogname", "sanitize_option_acme_extra"] {
        let world = World::new();
        world.hooked.borrow_mut().clear();
        world.hooked.borrow_mut().insert(hooked.to_owned());
        let (controller, _) = screen(&world, world.page(&["blogname"]));

        update(&controller, Some(1), map(&[("blogname", s("New"))]));
        assert!(world.log().contains(&"fill_post".to_owned()), "{hooked}");
        assert!(world.log().contains(&"menu Some(1)".to_owned()), "{hooked}");
    }
}

#[test]
fn write_steps_list_sanitize_option_for_every_option_of_the_group() {
    let world = World::new();
    let (controller, _) = screen(&world, world.page(&["blogname", "date_format"]));

    let steps = controller.write_steps(&world.ports());
    assert!(steps.classic && steps.legacy);
    for hook in [
        "admin_init",
        "option_page_capability_general",
        "sanitize_option_blogname",
        "sanitize_option_date_format",
        // Registered in the group, not a field of the screen.
        "sanitize_option_acme_extra",
    ] {
        assert!(steps.hooks.contains(&hook.to_owned()), "{hook}: {steps:?}");
    }
    // Each once.
    let blogname = steps
        .hooks
        .iter()
        .filter(|h| *h == "sanitize_option_blogname")
        .count();
    assert_eq!(blogname, 1);
}

#[test]
fn legacy_pairs_nest_like_parse_str() {
    let pair = |name: Value, value: Value| Value::map([("name", name), ("value", value)]);
    let parsed = parse_legacy_values(&[
        pair(s("acme[color]"), s("red")),
        pair(s("acme[size]"), s("L")),
        pair(s("list[]"), s("a")),
        pair(s("list[]"), s("b")),
        pair(s("a.b c"), s("dots")),
        pair(s("deep[x][y]"), Value::Int(5)),
        pair(s("plain"), s("first")),
        pair(s("plain"), s("second")),
        // Skipped: not a pair, an empty or non-string name, no value.
        s("acme[color]=blue"),
        pair(s(""), s("x")),
        pair(Value::Int(1), s("x")),
        pair(s("novalue"), Value::Null),
        Value::map([("name", s("missing"))]),
    ]);
    let expected: IndexMap<String, Value> = IndexMap::from([
        (
            "acme".to_owned(),
            map(&[("color", s("red")), ("size", s("L"))]),
        ),
        ("list".to_owned(), Value::List(vec![s("a"), s("b")])),
        ("a_b_c".to_owned(), s("dots")),
        ("deep".to_owned(), map(&[("x", map(&[("y", s("5"))]))])),
        ("plain".to_owned(), s("second")),
    ]);
    assert_eq!(parsed, expected);

    assert_eq!(
        parse_legacy_names(&[
            s("acme[color]"),
            s("acme[]"),
            s("other"),
            s("x.y"),
            s(""),
            Value::Int(3),
            s("123"),
        ]),
        ["acme", "other", "x_y", "123"]
    );
}

#[test]
fn legacy_values_reach_the_save() {
    let world = World::new();
    let (controller, page) = screen(&world, world.page(&["blogname"]));
    update(
        &controller,
        Some(1),
        map(&[
            (
                "legacy",
                Value::List(vec![map(&[("name", s("acme[]")), ("value", s("1"))])]),
            ),
            (
                "legacyNames",
                Value::List(vec![s("acme[]"), s("unchecked")]),
            ),
        ]),
    );
    let saved = page.saved.borrow();
    assert_eq!(
        saved[0].legacy,
        Some(IndexMap::from([(
            "acme".to_owned(),
            Value::List(vec![s("1")])
        )]))
    );
    assert_eq!(saved[0].legacy_names, ["acme", "unchecked"]);
}

#[test]
fn field_for_error_defaults_to_a_field_of_the_screen() {
    let world = World::new();
    let page = world.page(&["blogname"]);
    let ports = world.ports();
    assert_eq!(
        page.field_for_error(&ports, &settings_error("blogname", "c", "m", "error")),
        Some("blogname".to_owned())
    );
    assert_eq!(
        page.field_for_error(&ports, &settings_error("general", "c", "m", "error")),
        None
    );
}
