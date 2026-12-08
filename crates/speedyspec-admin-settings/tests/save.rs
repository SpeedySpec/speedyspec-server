//! `save_settings_page()` over fakes, named after the reference's `wp_admin_save_settings_page()` and
//! `_wp_update_options_page()` cases: the values as the classic form posts them, the plugins' controls (`legacy`),
//! the allowed options read after `admin_init`, the settings errors, and the `general` group's branch.

mod support;

use std::rc::Rc;

use indexmap::IndexMap;
use speedyspec_admin_contracts::AdminError;
use speedyspec_admin_settings::{
    SettingsController, SettingsPage, SettingsPorts, SubmittedValues, save_settings_page,
};
use speedyspec_admin_shell::{SettingsError, ShellFailure};
use speedyspec_operation_contracts::Value;
use speedyspec_rest_contracts::RestMethod;
use speedyspec_wp_hooks_contracts::HookValue;
use support::{World, call, map, s, settings_error};

const INVALID_ZONE: &str =
    "The timezone you have entered is not valid. Please select a valid timezone.";

fn str(text: &str) -> HookValue {
    HookValue::Str(text.into())
}

fn values(fields: &[(&str, Value)]) -> SubmittedValues {
    SubmittedValues {
        values: fields
            .iter()
            .map(|(k, v)| ((*k).to_owned(), v.clone()))
            .collect(),
        legacy: None,
        legacy_names: Vec::new(),
        user: Some(1),
    }
}

fn group(world: &World, name: &str, options: &[&str]) {
    *world.allowed.borrow_mut() = vec![(
        name.into(),
        options.iter().map(|o| (*o).to_owned()).collect(),
    )];
}

fn written(world: &World) -> Vec<(String, HookValue)> {
    world.written.borrow().clone()
}

fn saved() -> SettingsError {
    settings_error("general", "settings_updated", "Settings saved.", "success")
}

fn save(
    world: &Rc<World>,
    page: &str,
    fields: &[&str],
    submitted: SubmittedValues,
    checkboxes: &[(&str, &str, Option<&str>)],
) -> Vec<SettingsError> {
    save_settings_page(&world.ports(), page, fields, submitted, checkboxes).expect("saved")
}

#[test]
fn checkbox_true_posts_on_value_false_posts_nothing() {
    let world = World::new();
    let fields = [
        "on_off",
        "on_only",
        "plain_on",
        "plain_off",
        "on_off_unchecked",
    ];
    group(&world, "discussion", &fields);
    let errors = save(
        &world,
        "discussion",
        &fields,
        values(&[
            ("on_off", Value::Bool(true)),
            ("on_only", Value::Bool(false)),
            ("plain_on", Value::Bool(true)),
            ("plain_off", Value::Bool(false)),
            ("on_off_unchecked", Value::Bool(false)),
        ]),
        &[
            ("on_off", "open", Some("closed")),
            ("on_only", "yes", None),
            ("on_off_unchecked", "open", Some("closed")),
        ],
    );
    assert_eq!(errors, [saved()]);
    assert_eq!(
        written(&world),
        [
            ("on_off".to_owned(), str("open")),
            // Its off-value is nothing: saved as an unchecked box saves, null.
            ("on_only".to_owned(), HookValue::Null),
            ("plain_on".to_owned(), str("1")),
            ("plain_off".to_owned(), HookValue::Null),
            ("on_off_unchecked".to_owned(), str("closed")),
        ]
    );
}

#[test]
fn legacy_value_saved_for_allowed_non_field() {
    let world = World::new();
    group(&world, "general", &["blogname", "acme_extra"]);
    let mut submitted = values(&[("blogname", s("Mine"))]);
    submitted.legacy = Some(IndexMap::from([(
        "acme_extra".to_owned(),
        map(&[("color", s(" red "))]),
    )]));
    save(&world, "general", &["blogname"], submitted, &[]);
    assert_eq!(
        written(&world),
        [
            ("blogname".to_owned(), str("Mine")),
            // An array is saved as given: not trimmed.
            (
                "acme_extra".to_owned(),
                HookValue::Array(vec![(
                    speedyspec_wp_hooks_contracts::Key::Str("color".into()),
                    str(" red ")
                )])
            ),
        ]
    );
}

#[test]
fn legacy_name_without_value_saves_null() {
    let world = World::new();
    group(
        &world,
        "general",
        &["blogname", "acme_extra", "acme_absent"],
    );
    let mut submitted = values(&[]);
    submitted.legacy = Some(IndexMap::new());
    submitted.legacy_names = vec!["acme_extra".into()];
    save(&world, "general", &["blogname"], submitted, &[]);
    // An unchecked control saves null; an option with no control on the page keeps its value.
    assert_eq!(
        written(&world),
        [("acme_extra".to_owned(), HookValue::Null)]
    );

    // Without `legacy`, the names alone save nothing.
    world.written.borrow_mut().clear();
    let mut submitted = values(&[]);
    submitted.legacy_names = vec!["acme_extra".into()];
    save(&world, "general", &["blogname"], submitted, &[]);
    assert!(written(&world).is_empty());
}

#[test]
fn legacy_cannot_write_other_group_or_field() {
    let world = World::new();
    group(&world, "general", &["blogname", "blogdescription"]);
    let mut submitted = values(&[("blogname", s("Mine"))]);
    submitted.legacy = Some(IndexMap::from([
        ("blogname".to_owned(), s("hijack")),
        ("blogdescription".to_owned(), s("hijack")),
        ("other_group_option".to_owned(), s("x")),
    ]));
    submitted.legacy_names = vec!["other_group_option".into()];
    save(
        &world,
        "general",
        &["blogname", "blogdescription"],
        submitted,
        &[],
    );
    // A field is saved from its own value (or kept when not given), never from `legacy`; another group's option
    // is never saved.
    assert_eq!(written(&world), [("blogname".to_owned(), str("Mine"))]);
}

#[test]
fn absent_options_unchanged() {
    let world = World::new();
    group(
        &world,
        "general",
        &["blogname", "blogdescription", "acme_extra"],
    );
    save(
        &world,
        "general",
        &["blogname", "blogdescription"],
        values(&[("blogname", s("  Mine \n"))]),
        &[],
    );
    assert_eq!(written(&world), [("blogname".to_owned(), str("Mine"))]);
}

#[test]
fn allowed_options_filter_removes_field() {
    let world = World::new();
    // A plugin's `allowed_options` filter removed `blogdescription` from the group.
    group(&world, "general", &["blogname"]);
    save(
        &world,
        "general",
        &["blogname", "blogdescription"],
        values(&[("blogname", s("Mine")), ("blogdescription", s("Tagline"))]),
        &[],
    );
    assert_eq!(written(&world), [("blogname".to_owned(), str("Mine"))]);
    // The group is read after `admin_init` (the pipeline's), through the classic list.
    assert!(world.log().contains(&"classic_allowed_options".to_owned()));
    assert!(!world.log().contains(&"allowed_options".to_owned()));
}

#[test]
fn allowed_options_failure_is_500() {
    let world = World::new();
    world.allowed_fails.set(true);
    let failed = save_settings_page(
        &world.ports(),
        "general",
        &["blogname"],
        values(&[("blogname", s("Mine"))]),
        &[],
    );
    assert!(matches!(
        failed,
        Err(AdminError::Handler { status: 500, .. })
    ));
    assert!(written(&world).is_empty());
}

#[test]
fn earlier_settings_errors_kept() {
    let world = World::new();
    let earlier = settings_error("acme", "bad", "Bad.", "warning");
    world.settings_errors.borrow_mut().push(earlier.clone());
    let errors = save(
        &world,
        "general",
        &["blogname"],
        values(&[("blogname", s("Mine"))]),
        &[],
    );
    // An error raised earlier in the request is kept, and "Settings saved." is not added after it.
    assert_eq!(errors, [earlier]);
}

#[test]
fn empty_allowed_list_fails() {
    let world = World::new();
    for allowed in [vec![], vec![("general".to_owned(), Vec::new())]] {
        *world.allowed.borrow_mut() = allowed;
        world.settings_errors.borrow_mut().clear();
        let errors = save(
            &world,
            "general",
            &["blogname"],
            values(&[("blogname", s("Mine"))]),
            &[],
        );
        assert_eq!(
            errors,
            [settings_error(
                "general",
                "settings_updated",
                "Settings save failed.",
                "error"
            )]
        );
    }
    assert!(written(&world).is_empty());
}

#[test]
fn general_custom_formats() {
    let world = World::new();
    let fields = [
        "date_format",
        "date_format_custom",
        "time_format",
        "time_format_custom",
    ];
    group(&world, "general", &["date_format", "time_format"]);
    save(
        &world,
        "general",
        &fields,
        values(&[
            ("date_format", s(r"\c\u\s\t\o\m")),
            ("date_format_custom", s("j F Y")),
            ("time_format", s("H:i")),
            ("time_format_custom", s("g:i a")),
        ]),
        &[],
    );
    // The custom radio takes the custom value; a preset keeps its own.
    assert_eq!(
        written(&world),
        [
            ("date_format".to_owned(), str("j F Y")),
            ("time_format".to_owned(), str("H:i")),
        ]
    );
}

#[test]
fn general_manual_offset() {
    let world = World::new();
    group(&world, "general", &["timezone_string", "gmt_offset"]);
    for (zone, offset) in [("UTC+5.5", "5.5"), ("UTC-3", "-3"), ("UTC+0", "0")] {
        world.written.borrow_mut().clear();
        let errors = save(
            &world,
            "general",
            &["timezone_string"],
            values(&[("timezone_string", s(zone))]),
            &[],
        );
        assert_eq!(errors, [saved()], "{zone}");
        world.settings_errors.borrow_mut().clear();
        assert_eq!(
            written(&world),
            [
                ("timezone_string".to_owned(), str("")),
                ("gmt_offset".to_owned(), str(offset)),
            ],
            "{zone}"
        );
    }
    // A known zone is kept, and the offset not touched.
    world.written.borrow_mut().clear();
    save(
        &world,
        "general",
        &["timezone_string"],
        values(&[("timezone_string", s("Europe/Paris"))]),
        &[],
    );
    assert_eq!(
        written(&world),
        [("timezone_string".to_owned(), str("Europe/Paris"))]
    );
}

#[test]
fn general_invalid_timezone() {
    let invalid = settings_error("general", "settings_updated", INVALID_ZONE, "error");
    for zone in ["", "0", "Barry/Gary"] {
        // A current zone: the zone is kept.
        let world = World::new();
        group(&world, "general", &["timezone_string", "gmt_offset"]);
        world
            .options
            .borrow_mut()
            .insert("timezone_string".into(), str("Europe/Paris"));
        let errors = save(
            &world,
            "general",
            &["timezone_string"],
            values(&[("timezone_string", s(zone))]),
            &[],
        );
        assert_eq!(errors, std::slice::from_ref(&invalid), "{zone:?}");
        assert_eq!(
            written(&world),
            [("timezone_string".to_owned(), str("Europe/Paris"))],
            "{zone:?}"
        );

        // No current zone: the current offset is kept.
        let world = World::new();
        group(&world, "general", &["timezone_string", "gmt_offset"]);
        world
            .options
            .borrow_mut()
            .insert("gmt_offset".into(), str("2"));
        let errors = save(
            &world,
            "general",
            &["timezone_string"],
            values(&[("timezone_string", s(zone))]),
            &[],
        );
        assert_eq!(errors, std::slice::from_ref(&invalid), "{zone:?}");
        assert_eq!(
            written(&world),
            [
                ("timezone_string".to_owned(), str("")),
                ("gmt_offset".to_owned(), str("2")),
            ],
            "{zone:?}"
        );
    }
}

#[test]
fn general_language_pack_unbound_skips() {
    let world = World::new();
    world.caps.borrow_mut().push("install_languages".into());
    group(&world, "general", &["WPLANG"]);
    let ports = world.ports();
    let errors = save_settings_page(
        &ports,
        "general",
        &["WPLANG"],
        values(&[("WPLANG", s("de_DE"))]),
        &[],
    )
    .unwrap();
    assert_eq!(errors, [saved()]);
    // The value is kept, and the download (the `i18n` area) is listed as skipped.
    assert_eq!(written(&world), [("WPLANG".to_owned(), str("de_DE"))]);
    assert_eq!(*ports.skipped.borrow(), ["i18n"]);

    // English (empty) needs no language pack.
    let ports = world.ports();
    save_settings_page(
        &ports,
        "general",
        &["WPLANG"],
        values(&[("WPLANG", s(""))]),
        &[],
    )
    .unwrap();
    assert!(ports.skipped.borrow().is_empty());

    // Another group has no language branch.
    let ports = world.ports();
    group(&world, "acme", &["WPLANG"]);
    save_settings_page(
        &ports,
        "acme",
        &["WPLANG"],
        values(&[("WPLANG", s("de_DE"))]),
        &[],
    )
    .unwrap();
    assert!(ports.skipped.borrow().is_empty());
}

#[test]
fn general_language_pack_needs_install_languages() {
    // `! empty( $values['WPLANG'] ) && current_user_can( 'install_languages' )`: without the capability there is
    // nothing to download, so nothing is skipped; the value is still saved.
    let world = World::new();
    group(&world, "general", &["WPLANG"]);
    let ports = world.ports();
    save_settings_page(
        &ports,
        "general",
        &["WPLANG"],
        values(&[("WPLANG", s("de_DE"))]),
        &[],
    )
    .unwrap();
    assert_eq!(written(&world), [("WPLANG".to_owned(), str("de_DE"))]);
    assert!(ports.skipped.borrow().is_empty());

    // The capability is the saving user's: another user's does not count.
    world.caps.borrow_mut().push("install_languages".into());
    let ports = world.ports();
    let mut submitted = values(&[("WPLANG", s("de_DE"))]);
    submitted.user = Some(2);
    save_settings_page(&ports, "general", &["WPLANG"], submitted, &[]).unwrap();
    assert!(ports.skipped.borrow().is_empty());
}

#[test]
fn general_custom_format_without_custom_value_keeps_it() {
    let world = World::new();
    group(&world, "general", &["date_format"]);
    save(
        &world,
        "general",
        &["date_format", "date_format_custom"],
        values(&[("date_format", s(r"\c\u\s\t\o\m"))]),
        &[],
    );
    assert_eq!(
        written(&world),
        [("date_format".to_owned(), str(r"\c\u\s\t\o\m"))]
    );
}

#[test]
fn allowed_options_failure_answers_the_captured_die() {
    let world = World::new();
    world.allowed_fails.set(true);
    *world.failure.borrow_mut() = Some(ShellFailure::Died {
        message: "Not today.".into(),
        status: 403,
    });
    let failed = save_settings_page(
        &world.ports(),
        "general",
        &["blogname"],
        values(&[("blogname", s("Mine"))]),
        &[],
    );
    assert!(
        matches!(&failed, Err(AdminError::Handler { code, message, status: 403 })
            if code == "wp_die" && message == "Not today."),
        "{failed:?}"
    );
    assert!(written(&world).is_empty());
}

/// A screen that saves through `save_settings_page()`, as each screen does.
struct Saving {
    fields: Vec<&'static str>,
}

impl SettingsPage for Saving {
    fn page(&self) -> &'static str {
        "general"
    }
    fn fields(&self, _: &SettingsPorts) -> Result<Vec<&'static str>, AdminError> {
        Ok(self.fields.clone())
    }
    fn unavailable_fields(&self, _: &SettingsPorts) -> Result<Vec<&'static str>, AdminError> {
        Ok(Vec::new())
    }
    fn checkbox_values(&self) -> &'static [(&'static str, &'static str, Option<&'static str>)] {
        &[]
    }
    fn settings(
        &self,
        _: &SettingsPorts,
        _: Option<u64>,
    ) -> Result<IndexMap<String, Value>, AdminError> {
        Ok(IndexMap::from([("WPLANG".to_owned(), s("de_DE"))]))
    }
    fn save(
        &self,
        p: &SettingsPorts,
        values: SubmittedValues,
    ) -> Result<Vec<SettingsError>, AdminError> {
        save_settings_page(p, self.page(), &self.fields, values, self.checkbox_values())
    }
}

#[test]
fn update_saves_after_the_bridge_and_lists_skipped_areas() {
    let world = World::new();
    world.caps.borrow_mut().push("install_languages".into());
    group(&world, "general", &["blogname", "WPLANG"]);
    let controller = SettingsController {
        page: Rc::new(Saving {
            fields: vec!["blogname", "WPLANG"],
        }),
        ports: world.factory(),
    };
    let reply = controller
        .update(&call(
            RestMethod::Post,
            Some(1),
            map(&[("blogname", s("Mine")), ("WPLANG", s("de_DE"))]),
        ))
        .unwrap();
    assert_eq!(reply.status, 200, "{:?}", reply.body);
    // The bridge fills `$_POST` before the menu (`admin_init`); the group is read after it; the bridge is restored
    // last.
    let log = world.log();
    let at = |what: &str| {
        log.iter()
            .position(|l| l == what)
            .unwrap_or_else(|| panic!("{what} in {log:?}"))
    };
    assert!(at("fill_post") < at("menu Some(1)"));
    assert!(at("menu Some(1)") < at("classic_allowed_options"));
    assert!(at("classic_allowed_options") < at("update_option blogname"));
    assert!(at("update_option WPLANG") < at("restore"));
    // A partial write: what was saved, plus the skipped area.
    assert_eq!(reply.body.get("WPLANG"), Some(&s("de_DE")));
    assert_eq!(
        reply.body.get("unavailable"),
        Some(&Value::List(vec![s("i18n")]))
    );
    assert!(reply.body.get("notices").is_some());
}

#[test]
fn a_save_reads_the_allowed_options_once() {
    // The reference reads the classic list once, after `admin_init`. With nothing hooked (the fast path) the stage
    // reads it while authorizing and the save uses that read; with `admin_init` hooked (the classic path) only the save
    // reads it, after the menu.
    for classic in [false, true] {
        let world = World::new();
        world.hooked.borrow_mut().clear();
        if classic {
            world.hooked.borrow_mut().insert("admin_init".into());
        }
        group(&world, "general", &["blogname"]);
        let controller = SettingsController {
            page: Rc::new(Saving {
                fields: vec!["blogname"],
            }),
            ports: world.factory(),
        };
        let reply = controller
            .update(&call(
                RestMethod::Post,
                Some(1),
                map(&[("blogname", s("Mine"))]),
            ))
            .unwrap();
        assert_eq!(reply.status, 200, "{:?}", reply.body);
        let log = world.log();
        let reads: Vec<&String> = log
            .iter()
            .filter(|l| *l == "allowed_options" || *l == "classic_allowed_options")
            .collect();
        assert_eq!(
            reads,
            ["classic_allowed_options"],
            "classic {classic}: {log:?}"
        );
        let at = |what: &str| log.iter().position(|l| l == what);
        assert!(at("classic_allowed_options") < at("update_option blogname"));
        if classic {
            assert!(
                at("menu Some(1)") < at("classic_allowed_options"),
                "{log:?}"
            );
        } else {
            assert_eq!(at("menu Some(1)"), None, "{log:?}");
        }
        assert_eq!(written(&world), [("blogname".to_owned(), str("Mine"))]);
    }
}

#[test]
fn update_with_errors_still_lists_skipped_areas() {
    let world = World::new();
    world.caps.borrow_mut().push("install_languages".into());
    group(
        &world,
        "general",
        &["WPLANG", "timezone_string", "gmt_offset"],
    );
    let controller = SettingsController {
        page: Rc::new(Saving {
            fields: vec!["WPLANG", "timezone_string"],
        }),
        ports: world.factory(),
    };
    let body = map(&[("WPLANG", s("de_DE")), ("timezone_string", s("Barry/Gary"))]);
    let reply = controller
        .update(&call(RestMethod::Post, Some(1), body.clone()))
        .unwrap();
    // WordPress saves with errors raised: WPLANG is written, the download skipped, and the answer says so.
    assert_eq!(reply.status, 400, "{:?}", reply.body);
    assert_eq!(reply.body.get("code"), Some(&s("admin_settings_errors")));
    assert!(written(&world).contains(&("WPLANG".to_owned(), str("de_DE"))));
    let data = reply.body.get("data").expect("data");
    let settings = data.get("settings").expect("settings");
    assert_eq!(
        settings.get("unavailable"),
        Some(&Value::List(vec![s("i18n")]))
    );

    // A user who may save but not read: no settings, the areas beside the errors.
    let world = World::new();
    *world.caps.borrow_mut() = vec!["edit_posts".into(), "install_languages".into()];
    world
        .filters
        .borrow_mut()
        .insert("option_page_capability_general".into(), s("edit_posts"));
    group(
        &world,
        "general",
        &["WPLANG", "timezone_string", "gmt_offset"],
    );
    let controller = SettingsController {
        page: Rc::new(Saving {
            fields: vec!["WPLANG", "timezone_string"],
        }),
        ports: world.factory(),
    };
    let reply = controller
        .update(&call(RestMethod::Post, Some(1), body))
        .unwrap();
    assert_eq!(reply.status, 400, "{:?}", reply.body);
    let data = reply.body.get("data").expect("data");
    assert_eq!(data.get("settings"), None);
    assert_eq!(data.get("unavailable"), Some(&Value::List(vec![s("i18n")])));
}
