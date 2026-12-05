//! `capture_settings_sections()` over fakes, named after the reference's `wpAdminCaptureSettingsSections` cases: the
//! screen it enters, the actions it runs there, the table sections and the registered sections it captures, and what
//! a failed screen or an unbound `settings` area leaves.

mod support;

use std::rc::Rc;

use speedyspec_admin_contracts::{AdminError, Interrupted};
use speedyspec_admin_settings::{LegacySections, SettingsPorts, capture_settings_sections};
use speedyspec_operation_contracts::Value;
use speedyspec_wp_settings_contracts::{RenderedPart, SettingsSection};
use support::classic::{Classic, Registrations, Screen, section};
use support::{World, map, s};

/// A world with a classic screen and the Settings API's registrations bound.
struct Fixture {
    world: Rc<World>,
    screen: Rc<Screen>,
    registrations: Rc<Registrations>,
}

impl Fixture {
    fn new() -> Fixture {
        let world = World::new();
        let screen = Screen::new(world.log.clone());
        let registrations = Registrations::new(
            world.log.clone(),
            screen.current.clone(),
            screen.exiting.clone(),
        );
        Fixture {
            world,
            screen,
            registrations,
        }
    }

    fn ports(&self) -> SettingsPorts {
        let mut ports = self.world.ports();
        ports.shell.classic = Rc::new(Classic(self.screen.clone()));
        ports.sections = Some(self.registrations.clone());
        ports
    }

    fn capture(
        &self,
        page: &str,
        tables: &[&str],
        actions: &[&str],
    ) -> (LegacySections, Vec<&'static str>) {
        capture_settings_sections(&self.ports(), page, tables, actions)
    }

    /// The log, without the helper calls.
    fn steps(&self) -> Vec<String> {
        self.world
            .log()
            .into_iter()
            .filter(|l| {
                !["kses_post ", "esc_attr ", "sprintf "]
                    .iter()
                    .any(|p| l.starts_with(p))
            })
            .collect()
    }
}

fn find<'a>(captured: &'a LegacySections, id: &str) -> Option<&'a Value> {
    captured
        .sections
        .iter()
        .find(|section| section.get("id") == Some(&s(id)))
}

fn ids(list: Option<&Value>) -> Vec<String> {
    match list {
        Some(Value::List(items)) => items
            .iter()
            .map(|item| match item.get("id") {
                Some(Value::String(id)) => id.clone(),
                other => panic!("no id: {other:?}"),
            })
            .collect(),
        other => panic!("not a list: {other:?}"),
    }
}

fn field(id: &str, html: &str, error: bool) -> Value {
    map(&[
        ("id", s(id)),
        ("title", s(&id.to_uppercase())),
        ("html", s(html)),
        ("labelFor", s("")),
        ("class", s("")),
        ("error", Value::Bool(error)),
    ])
}

fn action(hooked: bool, html: &str, error: bool) -> Value {
    map(&[
        ("hooked", Value::Bool(hooked)),
        ("html", s(html)),
        ("error", Value::Bool(error)),
    ])
}

fn keys(value: &Value) -> Vec<String> {
    match value {
        Value::Map(map) => map.keys().cloned().collect(),
        other => panic!("not a map: {other:?}"),
    }
}

#[test]
fn fields_registered_on_current_screen_are_captured() {
    let f = Fixture::new();
    f.registrations
        .late_field("general", "default", "acme_late");

    let (captured, unavailable) = f.capture("general", &["default"], &[]);

    let section = find(&captured, "default").expect("the default section is captured");
    assert_eq!(section.get("position"), Some(&s("form-table")));
    assert_eq!(
        section.get("fields"),
        Some(&Value::List(vec![field(
            "acme_late",
            "<input name=\"acme_late\" />",
            false
        )]))
    );
    assert_eq!(
        section,
        &map(&[
            ("id", s("default")),
            ("position", s("form-table")),
            ("title", s("")),
            ("before", s("")),
            ("html", s("")),
            ("after", s("")),
            ("error", Value::Bool(false)),
            (
                "fields",
                Value::List(vec![field(
                    "acme_late",
                    "<input name=\"acme_late\" />",
                    false
                )])
            ),
        ])
    );
    assert!(unavailable.is_empty());
    // The fields are read once the screen is current, and everything runs inside the asset capture.
    assert_eq!(
        f.steps(),
        [
            "enter options-general",
            "assets begin",
            "set_screen",
            "fields general default",
            "render_field general default acme_late",
            "sections general",
            "assets end",
            "leave",
        ]
    );
}

#[test]
fn named_table_section_without_add_settings_section() {
    let f = Fixture::new();
    f.registrations.field("media", "uploads", "x");

    let (captured, _) = f.capture("media", &["default", "embeds", "uploads"], &[]);

    let section = find(&captured, "uploads").expect("the uploads section is captured");
    assert_eq!(section.get("position"), Some(&s("form-table")));
    assert_eq!(ids(section.get("fields")), ["x"]);
    assert!(
        find(&captured, "embeds").is_none(),
        "A table section without fields is left out."
    );
    assert!(find(&captured, "default").is_none());
    assert_eq!(captured.sections.len(), 1);
}

#[test]
fn registered_section_after_tables() {
    let f = Fixture::new();
    f.registrations.field("media", "default", "d");
    f.registrations.section(
        "media",
        SettingsSection {
            title: "Acme <em>tools</em>".into(),
            before_section: "<div class=\"%s\"><script>x</script>".into(),
            after_section: "</div><script>y</script>".into(),
            section_class: "acme \"wide\"".into(),
            has_callback: true,
            ..section("acme")
        },
    );
    f.registrations.section(
        "media",
        SettingsSection {
            before_section: "<p>plain %s</p>".into(),
            ..section("plain")
        },
    );
    f.registrations.field("media", "acme", "y");
    f.registrations.renders.borrow_mut().insert(
        "acme".into(),
        RenderedPart {
            html: "<p>About Acme</p>".into(),
            error: false,
        },
    );

    let (captured, _) = f.capture("media", &["default", "embeds", "uploads"], &[]);

    assert_eq!(
        captured
            .sections
            .iter()
            .map(|section| (
                section.get("id").cloned().unwrap(),
                section.get("position").cloned().unwrap()
            ))
            .collect::<Vec<_>>(),
        [
            (s("default"), s("form-table")),
            (s("acme"), s("section")),
            (s("plain"), s("section")),
        ],
        "The table sections come first, then the registered ones in order."
    );
    assert_eq!(
        find(&captured, "acme").unwrap(),
        &map(&[
            ("id", s("acme")),
            ("position", s("section")),
            ("title", s("Acme <em>tools</em>")),
            ("before", s("<div class=\"acme &quot;wide&quot;\">x")),
            ("html", s("<p>About Acme</p>")),
            ("after", s("</div>y")),
            ("error", Value::Bool(false)),
            (
                "fields",
                Value::List(vec![field("y", "<input name=\"y\" />", false)])
            ),
        ])
    );
    // Without a class the markup is not formatted; without a callback nothing is rendered; without fields, none.
    let plain = find(&captured, "plain").unwrap();
    assert_eq!(plain.get("before"), Some(&s("<p>plain %s</p>")));
    assert_eq!(plain.get("html"), Some(&s("")));
    assert_eq!(plain.get("after"), Some(&s("")));
    assert_eq!(plain.get("fields"), Some(&Value::List(Vec::new())));
    let log = f.world.log();
    assert!(log.contains(&"esc_attr acme \"wide\"".to_owned()));
    assert!(log.contains(&"sprintf <div class=\"%s\"><script>x</script>".to_owned()));
    assert!(!log.iter().any(|l| l == "sprintf <p>plain %s</p>"));
    assert!(!log.iter().any(|l| l == "render_section media plain"));
    assert!(
        !log.iter().any(|l| l == "kses_post "),
        "An empty after is not filtered."
    );
}

#[test]
fn actions_captured_on_screen() {
    let f = Fixture::new();
    f.registrations.field("general", "default", "acme_field");
    f.world
        .hooked
        .borrow_mut()
        .insert("acme_screen_action".into());
    f.screen.actions.borrow_mut().insert(
        "acme_screen_action".into(),
        Ok("<input name=\"acme_choice\" type=\"radio\" value=\"x\" />options-general".into()),
    );
    *f.screen.scripts.borrow_mut() = vec!["acme-action".into()];

    let (without, _) = f.capture("general", &["default"], &[]);
    assert!(without.actions.is_none(), "Only when actions are named.");
    assert_eq!(
        keys(&without.to_value()),
        ["sections", "scripts", "styles", "ajaxurl"]
    );
    f.world.log.borrow_mut().clear();

    let (captured, _) = f.capture(
        "general",
        &["default"],
        &[
            "acme_screen_action",
            "acme_unhooked_action",
            "acme_screen_action",
        ],
    );

    let actions = captured.actions.clone().expect("actions were named");
    assert_eq!(
        actions.into_iter().collect::<Vec<_>>(),
        [
            (
                "acme_screen_action".to_owned(),
                action(
                    true,
                    "<input name=\"acme_choice\" type=\"radio\" value=\"x\" />options-general",
                    false
                )
            ),
            ("acme_unhooked_action".to_owned(), action(false, "", false)),
        ]
    );
    // The actions run on the screen, each once, before the fields; an unhooked one is not run.
    assert_eq!(
        f.steps(),
        [
            "enter options-general",
            "assets begin",
            "set_screen",
            "do_action acme_screen_action",
            "fields general default",
            "render_field general default acme_field",
            "sections general",
            "assets end",
            "leave",
        ]
    );
    let value = captured.to_value();
    assert_eq!(
        keys(&value),
        ["sections", "actions", "scripts", "styles", "ajaxurl"]
    );
    assert_eq!(
        ids(value
            .get("scripts")
            .map(|scripts| match scripts {
                Value::List(items) => Value::List(
                    items
                        .iter()
                        .map(|i| map(&[("id", i.get("handle").cloned().unwrap())]))
                        .collect()
                ),
                other => other.clone(),
            })
            .as_ref()),
        ["acme-action"]
    );
    assert_eq!(value.get("ajaxurl"), Some(&s("/wp-admin/admin-ajax.php")));
}

/// An action whose callback dies or redirects (the screen intercepts both; a throw reaches the capture the same way,
/// as an interruption) is reported as an error, and the rest is still captured.
#[test]
fn failing_action_reported() {
    let f = Fixture::new();
    f.registrations.field("general", "default", "acme_field");
    f.world.hooked.borrow_mut().extend([
        "acme_dying_action".to_owned(),
        "acme_redirecting_action".into(),
        "acme_after_action".into(),
    ]);
    f.screen.actions.borrow_mut().insert(
        "acme_dying_action".into(),
        Err(Interrupted::Died {
            message: "Acme died.".into(),
            status: 403,
        }),
    );
    f.screen.actions.borrow_mut().insert(
        "acme_redirecting_action".into(),
        Err(Interrupted::Redirect {
            location: "/wp-admin/".into(),
            status: 302,
        }),
    );
    f.screen
        .actions
        .borrow_mut()
        .insert("acme_after_action".into(), Ok("after".into()));

    let (captured, _) = f.capture(
        "general",
        &["default"],
        &[
            "acme_dying_action",
            "acme_redirecting_action",
            "acme_after_action",
        ],
    );

    let actions = captured.actions.clone().unwrap();
    assert_eq!(actions["acme_dying_action"], action(true, "", true));
    assert_eq!(actions["acme_redirecting_action"], action(true, "", true));
    assert_eq!(actions["acme_after_action"], action(true, "after", false));
    assert_eq!(
        find(&captured, "default").unwrap().get("fields"),
        Some(&Value::List(vec![field(
            "acme_field",
            "<input name=\"acme_field\" />",
            false
        )])),
        "The rest is captured."
    );
}

/// An action that `exit`s ends the request: nothing after it runs, and the screen is still left.
#[test]
fn exiting_action_stops_the_capture() {
    let f = Fixture::new();
    f.registrations.field("general", "default", "acme_field");
    f.registrations.section("general", section("acme"));
    f.world
        .hooked
        .borrow_mut()
        .extend(["acme_exiting_action".to_owned(), "acme_later_action".into()]);
    f.screen
        .exits_on
        .borrow_mut()
        .insert("acme_exiting_action".into());

    let (captured, _) = f.capture(
        "general",
        &["default"],
        &["acme_exiting_action", "acme_later_action"],
    );

    assert_eq!(
        f.steps(),
        [
            "enter options-general",
            "assets begin",
            "set_screen",
            "do_action acme_exiting_action",
            "assets end",
            "leave",
        ]
    );
    assert!(captured.sections.is_empty());
    assert_eq!(
        captured.actions.unwrap().get("acme_exiting_action"),
        Some(&action(true, "", true))
    );
}

/// A field callback that `exit`s ends the request: no later field or section is read or rendered.
#[test]
fn exiting_field_stops_the_capture() {
    let f = Fixture::new();
    f.registrations.field("general", "default", "acme_exits");
    f.registrations.field("general", "default", "acme_later");
    f.registrations.field("general", "other", "acme_other");
    f.registrations.section(
        "general",
        SettingsSection {
            has_callback: true,
            ..section("acme")
        },
    );
    f.registrations
        .exits_on
        .borrow_mut()
        .insert("acme_exits".into());

    f.capture("general", &["default", "other"], &[]);

    assert_eq!(
        f.steps(),
        [
            "enter options-general",
            "assets begin",
            "set_screen",
            "fields general default",
            "render_field general default acme_exits",
            "assets end",
            "leave",
        ]
    );
}

/// A screen that cannot be entered is a failed entry: an unbound area it names is unavailable, and any other fault
/// (not plugin code's) is logged.
#[test]
fn screen_entry_fault_reported() {
    for (err, unavailable, logged) in [
        (
            AdminError::Unavailable {
                area: "posts".into(),
            },
            vec!["posts"],
            false,
        ),
        (
            AdminError::Handler {
                code: "ss_admin_screen_failed".into(),
                message: "Could not enter the screen.".into(),
                status: 500,
            },
            Vec::new(),
            true,
        ),
        (
            AdminError::Unavailable {
                area: "acme".into(),
            },
            Vec::new(),
            true,
        ),
    ] {
        let f = Fixture::new();
        f.registrations.field("general", "default", "acme_field");
        f.world.hooked.borrow_mut().insert("acme_action".into());
        *f.screen.enter_error.borrow_mut() = Some(err.clone());

        let (captured, got) = f.capture("general", &["default"], &["acme_action"]);

        assert_eq!(got, unavailable, "{err:?}");
        assert!(captured.sections.is_empty());
        assert_eq!(
            captured.actions.unwrap().get("acme_action"),
            Some(&action(true, "", true)),
            "{err:?}"
        );
        let mut steps = vec!["enter options-general".to_owned()];
        if logged {
            steps.push(format!(
                "error_log speedyspec admin settings: entering the settings screen options-general failed: {err}"
            ));
        }
        assert_eq!(f.steps(), steps, "Nothing else runs, and nothing is left.");
    }
}

/// A screen made current fails on an area it names: that area is unavailable; a `current_screen` callback's own
/// failure is logged by the screen, not here.
#[test]
fn screen_fault_area_reported() {
    let f = Fixture::new();
    f.screen.screen_unbound.set(true);
    let (_, unavailable) = f.capture("general", &["default"], &[]);
    assert_eq!(unavailable, ["screen"]);

    let f = Fixture::new();
    f.screen.screen_fails.set(true);
    let (_, unavailable) = f.capture("general", &["default"], &[]);
    assert!(unavailable.is_empty());
    assert!(!f.steps().iter().any(|l| l.starts_with("error_log")));
}

#[test]
fn failing_field_callback_error_true() {
    let f = Fixture::new();
    f.registrations.field("general", "default", "broken");
    f.registrations.field("general", "default", "after");
    f.registrations.section(
        "general",
        SettingsSection {
            has_callback: true,
            ..section("acme")
        },
    );
    for id in ["broken", "acme"] {
        f.registrations.renders.borrow_mut().insert(
            id.into(),
            RenderedPart {
                html: String::new(),
                error: true,
            },
        );
    }

    let (captured, _) = f.capture("general", &["default"], &[]);

    assert_eq!(
        find(&captured, "default").unwrap().get("fields"),
        Some(&Value::List(vec![
            field("broken", "", true),
            field("after", "<input name=\"after\" />", false),
        ]))
    );
    let acme = find(&captured, "acme").unwrap();
    assert_eq!(acme.get("error"), Some(&Value::Bool(true)));
    assert_eq!(acme.get("html"), Some(&s("")));
}

#[test]
fn screen_entered_with_classic_title() {
    for (page, title) in [
        ("general", "General Settings"),
        ("writing", "Writing Settings"),
        ("reading", "Reading Settings"),
        ("discussion", "Discussion Settings"),
        ("media", "Media Settings"),
        ("privacy", "Privacy"),
        ("permalink", "Permalink Settings"),
        ("acme", "Settings"),
    ] {
        let f = Fixture::new();
        f.capture(page, &["default"], &[]);

        let entered = f.screen.entered.borrow();
        assert_eq!(entered.len(), 1, "{page}");
        let entry = &entered[0].0;
        assert_eq!(entry.screen_id, format!("options-{page}"));
        assert_eq!(entry.title.as_deref(), Some(title), "{page}");
        assert_eq!(entry.parent_file.as_deref(), Some("options-general.php"));
    }
}

#[test]
fn capture_hides_request_data_and_runs_as_get() {
    let f = Fixture::new();

    f.capture("general", &["default"], &[]);

    let entered = f.screen.entered.borrow();
    let (entry, post) = &entered[0];
    assert!(
        post.is_none(),
        "No form: the screen's GET, with the request's data hidden."
    );
    assert!(entry.query.is_empty(), "The classic screen's own query.");
    assert_eq!(entry.pagenow, None);
    assert_eq!(entry.hook_suffix, None);
    assert_eq!(entry.plugin_page, None);
    assert_eq!(entry.submenu_file, None);
    assert_eq!(entry.typenow, None);
    assert_eq!(entry.page_hook, None);
}

#[test]
fn failing_current_screen_leaves_no_trace() {
    for unbound in [false, true] {
        let f = Fixture::new();
        f.registrations.field("general", "default", "acme_field");
        f.registrations.section("general", section("acme"));
        f.world.hooked.borrow_mut().insert("acme_action".into());
        if unbound {
            f.screen.screen_unbound.set(true);
        } else {
            f.screen.screen_fails.set(true);
        }

        let (captured, unavailable) = f.capture("general", &["default"], &["acme_action"]);

        assert!(captured.sections.is_empty());
        assert_eq!(
            captured
                .actions
                .clone()
                .unwrap()
                .into_iter()
                .collect::<Vec<_>>(),
            [("acme_action".to_owned(), action(true, "", true))],
            "Every action is an error."
        );
        // Nothing runs on a screen that failed, and it is left at once.
        assert_eq!(
            f.steps(),
            [
                "enter options-general",
                "assets begin",
                "set_screen",
                "assets end",
                "leave",
            ]
        );
        assert_eq!(
            unavailable,
            if unbound { vec!["screen"] } else { Vec::new() }
        );
    }
}

#[test]
fn sections_unbound_unavailable() {
    let f = Fixture::new();
    f.world.hooked.borrow_mut().insert("acme_action".into());
    let mut ports = f.ports();
    ports.sections = None;

    let (captured, unavailable) =
        capture_settings_sections(&ports, "general", &["default"], &["acme_action"]);

    assert_eq!(unavailable, ["settings"]);
    assert!(captured.sections.is_empty());
    assert_eq!(
        captured
            .actions
            .clone()
            .unwrap()
            .into_iter()
            .collect::<Vec<_>>(),
        [("acme_action".to_owned(), action(false, "", false))],
        "No action runs, and its hooks are not read off the screen."
    );
    assert!(f.screen.entered.borrow().is_empty(), "Nothing is entered.");
    assert!(f.steps().is_empty(), "Nothing is called.");
    assert_eq!(
        captured.to_value(),
        map(&[
            ("sections", Value::List(Vec::new())),
            ("actions", map(&[("acme_action", action(false, "", false))])),
            ("scripts", Value::List(Vec::new())),
            ("styles", Value::List(Vec::new())),
            ("ajaxurl", s("/wp-admin/admin-ajax.php")),
        ])
    );
}
