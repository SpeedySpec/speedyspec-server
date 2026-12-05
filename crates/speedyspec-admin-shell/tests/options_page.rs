//! The Settings API's save over fakes: a plugin screen's form posted to `options.php` (`OptionsTarget`, the
//! reference's update branch), `_wp_update_options_page()` (`update_options_page`) and the form's values as `$_POST`
//! holds them (`form_values`).

#[path = "support/i18n.rs"]
mod i18n_support;
#[path = "support/meta.rs"]
mod meta_support;
#[path = "support/post.rs"]
mod post_support;

use std::cell::RefCell;
use std::collections::BTreeMap;

use post_support::{Callback, World, list, take_log, text};
use speedyspec_admin_contracts::FormPost;
use speedyspec_admin_shell::{
    OptionsPageArgs, OptionsPageSettings, SettingsError, ShellFailure, ShellPorts, form_values,
    update_options_page,
};
use speedyspec_operation_contracts::Value;
use speedyspec_wp_hooks_contracts::{HookValue, Key};

const REFERER: &str = "/wp-admin/options-general.php?page=acme";

/// A Settings API form for group `acme` (`settings_fields( 'acme' )`) with `fields`.
fn acme_form(fields: &str) -> String {
    format!(
        "option_page=acme&action=update&_wpnonce=nonce-acme-options&_wp_http_referer={}&{fields}",
        REFERER
            .replace('/', "%2F")
            .replace('?', "%3F")
            .replace('=', "%3D")
    )
}

fn saved(message: &str, kind: &str) -> SettingsError {
    SettingsError {
        setting: "general".into(),
        code: "settings_updated".into(),
        message: message.into(),
        kind: kind.into(),
    }
}

#[test]
fn options_target_saves_registered_setting_and_redirects() {
    let world = World::new();
    world.on("admin_init", vec![Callback::Prints("")]);
    let reply = world.post(
        "acme",
        Some(7),
        Some("options.php"),
        &[],
        &acme_form("acme_color=%23ABCDEF+&acme_list%5B%5D=a"),
    );
    assert_eq!(reply.status, 200, "{:?}", reply.body);
    // Trimmed, then sanitized by its sanitize callback.
    assert_eq!(
        world.options.stored("acme_color"),
        Some(HookValue::Str("#ABCDEF".into()))
    );
    assert_eq!(
        text(&reply.body, "redirect"),
        "options-general.php?page=acme&settings-updated=true"
    );
    assert_eq!(reply.body.get("location"), Some(&Value::Null));
    let transient = world.helpers.transients.borrow()["settings_errors"].clone();
    assert_eq!(
        transient,
        HookValue::Array(vec![(
            Key::Int(0),
            HookValue::Array(vec![
                (Key::Str("setting".into()), HookValue::Str("general".into())),
                (
                    Key::Str("code".into()),
                    HookValue::Str("settings_updated".into())
                ),
                (
                    Key::Str("message".into()),
                    HookValue::Str("Settings saved.".into())
                ),
                (Key::Str("type".into()), HookValue::Str("success".into())),
            ]),
        )])
    );
    let log = take_log();
    // As options.php runs: admin.php's admin_init and screen, the capability, the nonce, the allowed options, the
    // save, the transient.
    let at = |what: &str| {
        log.iter()
            .position(|l| l.starts_with(what))
            .unwrap_or_else(|| panic!("{what} in {log:?}"))
    };
    assert!(at("fire admin_init") < at("fire current_screen"));
    assert!(at("fire current_screen") < at("sanitize_text_field update"));
    assert!(at("sanitize_text_field acme") < at("filter option_page_capability_acme"));
    assert!(at("filter option_page_capability_acme") < at("can manage_options"));
    assert!(at("can manage_options") < at("verify nonce-acme-options acme-options"));
    assert!(at("verify") < at("fire check_admin_referer"));
    // The allowed options are read through the settings area, after the nonce and before the save.
    assert!(at("fire check_admin_referer") < at("allowed_options"));
    assert!(at("allowed_options") < at("update_option acme_color"));
    assert!(at("update_option acme_list") < at("set_transient settings_errors 30"));
    assert!(
        log.contains(&"fire check_admin_referer [String(\"acme-options\"), Int(1)]".to_owned())
    );
    assert!(log.contains(&"enter options".to_owned()));
}

#[test]
fn options_target_unchecked_checkbox_saves_null() {
    let world = World::new();
    world
        .options
        .stored
        .borrow_mut()
        .insert("acme_list".into(), list(&["a"]));
    let reply = world.post(
        "acme",
        Some(7),
        Some("options.php"),
        &[],
        &acme_form("acme_color=%23fff"),
    );
    assert_eq!(reply.status, 200, "{:?}", reply.body);
    // An unchecked checkbox is not posted: the option is saved as null.
    assert_eq!(world.options.stored("acme_list"), Some(HookValue::Null));
}

#[test]
fn options_target_array_values_not_trimmed() {
    let world = World::new();
    let reply = world.post(
        "acme",
        Some(7),
        Some("options.php"),
        &[],
        &acme_form("acme_list%5B%5D=+a+&acme_list%5Bk%5D=b+"),
    );
    assert_eq!(reply.status, 200, "{:?}", reply.body);
    assert_eq!(
        world.options.stored("acme_list"),
        Some(HookValue::Array(vec![
            (Key::Int(0), HookValue::Str(" a ".into())),
            (Key::Str("k".into()), HookValue::Str("b ".into())),
        ]))
    );
}

#[test]
fn options_target_capability_filter() {
    let world = World::new();
    world.filters.borrow_mut().insert(
        "option_page_capability_acme".into(),
        Value::from("acme_admin"),
    );
    let reply = world.post(
        "acme",
        Some(7),
        Some("options.php"),
        &[],
        &acme_form("acme_color=%23fff"),
    );
    assert_eq!(reply.status, 403, "{:?}", reply.body);
    assert_eq!(text(&reply.body, "code"), "wp_die");
    assert_eq!(
        text(&reply.body, "message"),
        "<h1>You need a higher level of permission.</h1><p>Sorry, you are not allowed to manage options for this site.</p>"
    );
    assert_eq!(world.options.stored("acme_color"), None);
    // With the filtered capability, it saves.
    world.caps.borrow_mut().push("acme_admin".into());
    let reply = world.post(
        "acme",
        Some(7),
        Some("options.php"),
        &[],
        &acme_form("acme_color=%23fff"),
    );
    assert_eq!(reply.status, 200, "{:?}", reply.body);
    assert!(world.options.stored("acme_color").is_some());
}

#[test]
fn options_target_bad_nonce_403() {
    let world = World::new();
    for nonce in ["_wpnonce=forged", "_wpnonce=nonce-update-options", ""] {
        let body = format!(
            "option_page=acme&action=update&{nonce}&_wp_http_referer=%2Fwp-admin%2Foptions-general.php%3Fpage%3Dacme&acme_color=%23fff"
        );
        let reply = world.post("acme", Some(7), Some("options.php"), &[], &body);
        assert_eq!(reply.status, 403, "{nonce}: {:?}", reply.body);
        assert_eq!(text(&reply.body, "code"), "wp_die");
        assert_eq!(
            text(&reply.body, "message"),
            "The link you followed has expired.</p><p><a href=\"/wp-admin/options-general.php?page=acme\">Please try again.</a>"
        );
    }
    assert_eq!(world.options.stored("acme_color"), None);
    // check_admin_referer fired with false.
    assert!(
        take_log().contains(
            &"fire check_admin_referer [String(\"acme-options\"), Bool(false)]".to_owned()
        )
    );
    // The deprecated `options` page without `option_page` checks `update-options`.
    let reply = world.post(
        "acme",
        Some(7),
        Some("options.php"),
        &[],
        "action=update&_wpnonce=nonce-update-options&page_options=blogdescription",
    );
    assert_eq!(reply.status, 200, "{:?}", reply.body);
    let log = take_log();
    assert!(
        log.contains(&"verify nonce-update-options update-options".to_owned()),
        "{log:?}"
    );
    assert!(
        log.iter()
            .any(|l| l.starts_with("_deprecated_argument options.php 2.7.0 The <code>blogdescription</code> setting is unregistered.")),
        "{log:?}"
    );
    // `option_page=options` posted is the registered form: `options-options`.
    world.post(
        "acme",
        Some(7),
        Some("options.php"),
        &[],
        "option_page=options&action=update&_wpnonce=nonce-update-options",
    );
    assert!(take_log().contains(&"verify nonce-update-options options-options".to_owned()));
}

#[test]
fn options_target_group_not_allowed() {
    let world = World::new();
    let reply = world.post(
        "acme",
        Some(7),
        Some("options.php"),
        &[],
        "option_page=other%3Cb%3E&action=update&_wpnonce=nonce-other%3Cb%3E-options",
    );
    assert_eq!(reply.status, 500, "{:?}", reply.body);
    assert_eq!(text(&reply.body, "code"), "wp_die");
    assert_eq!(
        text(&reply.body, "message"),
        "<strong>Error:</strong> The <code>other&lt;b&gt;</code> options page is not in the allowed options list."
    );
    assert!(world.options.stored.borrow().is_empty());
}

#[test]
fn options_target_core_group_400() {
    let world = World::new();
    for group in [
        "general",
        "discussion",
        "media",
        "reading",
        "writing",
        "permalink",
        "privacy",
    ] {
        let body =
            format!("option_page={group}&action=update&_wpnonce=nonce-{group}-options&blogname=x");
        let reply = world.post("acme", Some(7), Some("options.php"), &[], &body);
        assert_eq!(reply.status, 400, "{group}: {:?}", reply.body);
        assert_eq!(text(&reply.body, "code"), "ss_admin_core_option_page");
    }
    assert!(world.options.stored.borrow().is_empty());
    assert!(!take_log().iter().any(|l| l.starts_with("verify")));
}

#[test]
fn options_target_action_must_be_update() {
    let world = World::new();
    let reply = world.post(
        "acme",
        Some(7),
        Some("options.php"),
        &[],
        "option_page=acme&action=delete&_wpnonce=nonce-acme-options",
    );
    assert_eq!(reply.status, 400, "{:?}", reply.body);
    assert_eq!(text(&reply.body, "code"), "ss_admin_invalid_action");
}

#[test]
fn options_target_unregistered_refused_on_multisite_without_network_caps() {
    let world = World::new();
    world.multisite.set(true);
    let reply = world.post(
        "acme",
        Some(7),
        Some("options.php"),
        &[],
        "action=update&_wpnonce=nonce-update-options&page_options=blogdescription",
    );
    assert_eq!(reply.status, 500, "{:?}", reply.body);
    assert_eq!(
        text(&reply.body, "message"),
        "Sorry, you are not allowed to modify unregistered settings for this site."
    );
}

#[test]
fn form_values_nest_like_parse_str() {
    let post = FormPost {
        fields: [
            ("a[b][]", "1"),
            ("a[b][]", "2"),
            ("a[c]", "3"),
            (" sp ace.d", "4"),
            ("x[", "5"),
            ("y[a]tail", "6"),
            ("z[0][1]", "7"),
            ("z[]", "8"),
            ("[noname]", "9"),
            ("a[c]", "10"),
            ("s", "11"),
            ("s[k]", "12"),
        ]
        .iter()
        .map(|(k, v)| ((*k).to_owned(), (*v).to_owned()))
        .collect(),
        query: BTreeMap::new(),
    };
    let str = |s: &str| HookValue::Str(s.into());
    assert_eq!(
        form_values(&post),
        vec![
            (
                "a".to_owned(),
                HookValue::Array(vec![
                    (
                        Key::Str("b".into()),
                        HookValue::Array(vec![(Key::Int(0), str("1")), (Key::Int(1), str("2"))])
                    ),
                    (Key::Str("c".into()), str("10")),
                ])
            ),
            ("sp_ace_d".to_owned(), str("4")),
            ("x_".to_owned(), str("5")),
            (
                "y".to_owned(),
                HookValue::Array(vec![(Key::Str("a".into()), str("6"))])
            ),
            (
                "z".to_owned(),
                HookValue::Array(vec![
                    (Key::Int(0), HookValue::Array(vec![(Key::Int(1), str("7"))])),
                    (Key::Int(1), str("8")),
                ])
            ),
            (
                "s".to_owned(),
                HookValue::Array(vec![(Key::Str("k".into()), str("12"))])
            ),
        ]
    );
    // Deeper than max_input_nesting_level (64): dropped.
    let deep = |levels: usize| FormPost {
        fields: vec![(format!("d{}", "[k]".repeat(levels)), "v".into())],
        query: BTreeMap::new(),
    };
    assert_eq!(form_values(&deep(64)).len(), 1);
    assert!(form_values(&deep(65)).is_empty());
}

/// `_wp_update_options_page()`'s arguments over the world's settings area, as `options.php` passes them.
fn update(
    world: &World,
    ports: &ShellPorts,
    options: Option<&[String]>,
    values: &mut Vec<(String, HookValue)>,
) -> Vec<SettingsError> {
    let skipped = RefCell::new(Vec::new());
    let no_zones = Vec::new;
    let settings = OptionsPageSettings {
        errors: world.settings.as_ref(),
        timezone_ids: &no_zones,
        can_install_languages: &|| unreachable!("no general group"),
        skipped: &skipped,
    };
    let errors = update_options_page(
        ports,
        &settings,
        "acme",
        options,
        values,
        OptionsPageArgs::default(),
    )
    .unwrap();
    assert!(skipped.borrow().is_empty());
    errors
}

#[test]
fn update_options_page_saves_and_reports() {
    let world = World::new();
    world.profiles_bound.set(true);
    let ports = world.ports();
    let mut values = vec![
        ("acme_color".to_owned(), HookValue::Str("  #abc\n".into())),
        ("WPLANG".to_owned(), HookValue::Str("de_DE".into())),
    ];
    let options = [
        " acme_color ".to_owned(),
        "WPLANG".to_owned(),
        "gone".to_owned(),
    ];
    let errors = update(&world, &ports, Some(&options[..]), &mut values);
    assert_eq!(errors, [saved("Settings saved.", "success")]);
    assert_eq!(
        world.options.stored("acme_color"),
        Some(HookValue::Str("#abc".into()))
    );
    assert_eq!(world.options.stored("gone"), Some(HookValue::Null));
    let log = take_log();
    // The user's locale changed: the default text domain reloaded in it.
    assert!(
        log.contains(&"load_default_textdomain de_DE".to_owned()),
        "{log:?}"
    );
    assert!(!log.iter().any(|l| l.starts_with("_deprecated_argument")));

    // No options: "Settings save failed." alone.
    world.settings.errors.borrow_mut().clear();
    let errors = update(&world, &ports, Some(&[][..]), &mut values);
    assert_eq!(errors, [saved("Settings save failed.", "error")]);
    world.settings.errors.borrow_mut().clear();
    let errors = update(&world, &ports, None, &mut values);
    assert_eq!(errors, [saved("Settings save failed.", "error")]);

    // The same locale: nothing reloaded.
    world.settings.errors.borrow_mut().clear();
    update(&world, &ports, Some(&options[..]), &mut values);
    assert!(
        !take_log()
            .iter()
            .any(|l| l.starts_with("load_default_textdomain"))
    );
}

#[test]
fn options_target_settings_unbound_501() {
    let world = World::new();
    world.settings_bound.set(false);
    world.on("admin_init", vec![Callback::Prints("")]);
    let reply = world.post(
        "acme",
        Some(7),
        Some("options.php"),
        &[],
        &acme_form("acme_color=%23fff"),
    );
    assert_eq!(reply.status, 501, "{:?}", reply.body);
    assert_eq!(text(&reply.body, "code"), "ss_admin_unavailable");
    assert_eq!(text(reply.body.get("data").unwrap(), "area"), "settings");
    // Nothing ran, nothing was written.
    assert!(world.classic.entered.borrow().is_empty());
    assert!(World::fired(&take_log()).is_empty());
    assert!(world.options.stored.borrow().is_empty());
}

#[test]
fn options_target_unchanged_otherwise() {
    let world = World::new();
    world
        .settings
        .errors
        .borrow_mut()
        .push(saved("Earlier.", "warning"));
    world.on("admin_init", vec![Callback::Prints("")]);
    let reply = world.post(
        "acme",
        Some(7),
        Some("options.php"),
        &[],
        &acme_form("acme_color=%23abc"),
    );
    assert_eq!(reply.status, 200, "{:?}", reply.body);
    assert_eq!(
        world.options.stored("acme_color"),
        Some(HookValue::Str("#abc".into()))
    );
    // An option the form did not post is saved as null (options.php has no absent_unchanged).
    assert_eq!(world.options.stored("acme_list"), Some(HookValue::Null));
    // The errors are the settings area's: the earlier one kept, no "Settings saved." after it.
    let transient = world.helpers.transients.borrow()["settings_errors"].clone();
    let HookValue::Array(entries) = transient else {
        panic!("an array");
    };
    assert_eq!(entries.len(), 1);
    assert_eq!(
        world.settings.errors.borrow().clone(),
        [saved("Earlier.", "warning")]
    );
}

#[test]
fn options_target_dying_allowed_options_filter() {
    let world = World::new();
    world.on("admin_init", vec![Callback::Prints("")]);
    world.settings.fails.set(true);
    // A plugin's allowed_options filter called wp_die(): answered as its die, as phase 2 answered it.
    *world.helpers.failure.borrow_mut() = Some(ShellFailure::Died {
        message: "Not today.".into(),
        status: 403,
    });
    let reply = world.post(
        "acme",
        Some(7),
        Some("options.php"),
        &[],
        &acme_form("acme_color=%23fff"),
    );
    assert_eq!(reply.status, 403, "{:?}", reply.body);
    assert_eq!(text(&reply.body, "code"), "wp_die");
    assert_eq!(text(&reply.body, "message"), "Not today.");
    assert!(world.options.stored.borrow().is_empty());

    // Nothing captured: the save's failure, 500.
    let reply = world.post(
        "acme",
        Some(7),
        Some("options.php"),
        &[],
        &acme_form("acme_color=%23fff"),
    );
    assert_eq!(reply.status, 500, "{:?}", reply.body);
    assert_eq!(text(&reply.body, "code"), "ss_admin_error");
    assert!(world.options.stored.borrow().is_empty());
}
