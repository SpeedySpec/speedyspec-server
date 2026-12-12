//! The `plugins` and `themes` parts: the Plugins list and Themes read again after a write.

mod support;

use std::collections::BTreeMap;
use std::rc::Rc;

use indexmap::IndexMap;
use speedyspec_admin_extensions::{plugins_part, themes_part};
use speedyspec_operation_contracts::Value;
use speedyspec_php_serialize::PhpValue;
use speedyspec_wp_themes_contracts::{ThemeData, ThemeError};
use support::{
    FakeAutoUpdates, FakeClassic, FakeHelpers, FakePlugins, FakeThemes, FakeUpdateChecks, World,
    hook_list, s,
};

const USER: u64 = 7;

fn world() -> World {
    let mut world = World::new();
    world.helpers = Rc::new(FakeHelpers {
        user: USER,
        ..FakeHelpers::default()
    });
    world.classic = Some(Rc::new(FakeClassic::new(world.hooks.clone())));
    world
}

/// The value at a dotted path of keys (list indexes as numbers); `null` when missing.
fn at(value: &Value, path: &str) -> Value {
    static NULL: Value = Value::Null;
    path.split('.')
        .fold(value, |value, key| match value {
            Value::Map(map) => map.get(key).unwrap_or(&NULL),
            Value::List(items) => key
                .parse::<usize>()
                .ok()
                .and_then(|i| items.get(i))
                .unwrap_or(&NULL),
            _ => &NULL,
        })
        .clone()
}

fn no_query() -> BTreeMap<String, String> {
    BTreeMap::new()
}

/// Two plugins, Akismet active and Hello Dolly not.
fn two_plugins(world: &World) -> Rc<FakePlugins> {
    world.identity.grant(USER, "activate_plugins");
    world
        .options
        .values
        .borrow_mut()
        .insert("recently_activated".into(), hook_list(&[]));
    let plugins = Rc::new(FakePlugins::default());
    plugins.install("akismet/akismet.php", "Akismet");
    plugins.install("hello.php", "Hello Dolly");
    plugins
        .active
        .borrow_mut()
        .push("akismet/akismet.php".into());
    plugins
}

fn counts(part: &IndexMap<String, Value>) -> Value {
    part["counts"].clone()
}

#[test]
fn plugins_row_for_the_written_file() {
    let world = world();
    let plugins = two_plugins(&world);
    world.identity.grant(USER, "activate_plugin");
    world.identity.grant(USER, "delete_plugins");
    let mut p = world.ports();
    p.plugins = Some(plugins.clone());

    let part = plugins_part(&p, "hello.php", &no_query()).expect("the part");

    assert_eq!(part["row"].get("file"), Some(&s("hello.php")));
    assert_eq!(part["row"].get("slug"), Some(&s("hello")));
    assert_eq!(part["row"].get("name"), Some(&s("Hello Dolly")));
    assert_eq!(
        counts(&part),
        Value::map([
            ("all", Value::Int(2)),
            ("active", Value::Int(1)),
            ("inactive", Value::Int(1)),
        ])
    );
    assert_eq!(part["title"], s("Plugins"));
    // No `updates` area: no bubble, and the part says so.
    assert_eq!(
        part["menuCounts"],
        Value::map([("plugins.php", Value::Int(0))])
    );
    assert_eq!(part["unavailable"], Value::List(vec![s("updates")]));
    // The plugins as the write left them, read in the entered Plugins screen.
    assert_eq!(plugins.calls.borrow()[0], "clean_cache false");
    assert_eq!(
        *world.classic.as_ref().unwrap().entered.borrow(),
        vec!["plugins".to_owned()]
    );
    let views: Vec<Value> = match &part["views"] {
        Value::List(views) => views.iter().map(|v| at(v, "key")).collect(),
        other => panic!("views: {other:?}"),
    };
    assert_eq!(views, vec![s("all"), s("active"), s("inactive")]);
    // No plugin column: `$cells = array()` stays empty, `[]` (an array to a hook), not `{}`.
    assert_eq!(at(&part["row"], "cells"), Value::List(Vec::new()));
    // Hello Dolly is inactive: Activate, then Delete with its question.
    let actions: Vec<Value> = match &at(&part["row"], "actions") {
        Value::List(actions) => actions.iter().map(|a| at(a, "action")).collect(),
        other => panic!("actions: {other:?}"),
    };
    assert_eq!(actions, vec![s("activate"), s("delete")]);
    assert_eq!(
        at(&part["row"], "actions.1.confirm"),
        s("Are you sure you want to delete Hello Dolly?")
    );
}

#[test]
fn row_is_null_after_delete() {
    let world = world();
    let plugins = two_plugins(&world);
    let mut p = world.ports();
    p.plugins = Some(plugins.clone());

    let part = plugins_part(&p, "gone/gone.php", &no_query()).expect("the part");

    assert_eq!(part["row"], Value::Null);
    assert_eq!(
        counts(&part),
        Value::map([
            ("all", Value::Int(2)),
            ("active", Value::Int(1)),
            ("inactive", Value::Int(1)),
        ])
    );
}

#[test]
fn list_table_hooks_fire_in_order() {
    let world = world();
    let plugins = Rc::new(FakePlugins::default());
    plugins.install("hello.php", "Hello Dolly");
    world.identity.grant(USER, "activate_plugins");
    world.identity.grant(USER, "update_plugins");
    world.identity.grant(USER, "activate_plugin");
    for hook in [
        "views_plugins",
        "plugin_action_links",
        "plugin_action_links_hello.php",
        "plugin_row_meta",
        "plugin_auto_update_setting_html",
    ] {
        world.helpers.filters.borrow_mut().push(hook.into());
    }
    // A plugin's column, which the row's cell prints.
    world.hooks.answers.borrow_mut().insert(
        "manage_plugins_columns".into(),
        Value::map([
            ("cb", s("<input type=\"checkbox\" />")),
            ("name", s("Plugin")),
            ("description", s("Description")),
            ("auto-updates", s("Automatic Updates")),
            ("acme", s("Acme")),
        ]),
    );
    world
        .classic
        .as_ref()
        .unwrap()
        .printed
        .borrow_mut()
        .insert("manage_plugins_custom_column".into(), "<b>acme</b>".into());
    let mut p = world.ports();
    p.plugins = Some(plugins);
    p.update_checks = Some(Rc::new(FakeUpdateChecks::default()));
    p.auto_updates = Some(Rc::new(FakeAutoUpdates { enabled: true }));

    let part = plugins_part(&p, "hello.php", &no_query()).expect("the part");

    let listed = [
        "all_plugins",
        "show_advanced_plugins",
        "plugins_list",
        "views_plugins",
        "plugin_action_links",
        "plugin_action_links_hello.php",
        "plugin_row_meta",
        "plugin_auto_update_setting_html",
        "manage_plugins_custom_column",
    ];
    let fired: Vec<String> = world
        .hooks
        .fired
        .borrow()
        .iter()
        .map(|(hook, _)| hook.clone())
        .filter(|hook| listed.contains(&hook.as_str()))
        .collect();
    assert_eq!(
        fired,
        vec![
            "all_plugins",
            "show_advanced_plugins",
            "show_advanced_plugins",
            "plugins_list",
            "views_plugins",
            "plugin_action_links",
            "plugin_action_links_hello.php",
            "plugin_row_meta",
            "plugin_auto_update_setting_html",
            "manage_plugins_custom_column",
        ]
    );
    // Each with the list table's arguments.
    assert_eq!(
        world.hooks.args_of("show_advanced_plugins"),
        vec![
            vec![Value::Bool(true), s("mustuse")],
            vec![Value::Bool(true), s("dropins")],
        ]
    );
    let links = world.hooks.args_of("plugin_action_links");
    assert_eq!(links[0][1], s("hello.php"));
    assert_eq!(links[0][3], s("all"));
    assert_eq!(
        world.hooks.args_of("manage_plugins_custom_column")[0][..2],
        [s("acme"), s("hello.php")]
    );
    let row = &part["row"];
    assert_eq!(
        at(row, "cells.acme"),
        Value::map([("html", s("<b>acme</b>")), ("error", Value::Bool(false))])
    );
    assert_eq!(at(row, "autoUpdate.enabled"), Value::Bool(false));
    assert_eq!(
        at(row, "actionsHtml"),
        s(
            "<span class='activate'><a href=\"plugins.php?action=activate&amp;plugin=hello.php&amp;plugin_status=all&amp;paged=1&amp;s=&_wpnonce=nonce-activate-plugin_hello.php\" id=\"activate-hello-dolly\" class=\"edit\" aria-label=\"Activate Hello Dolly\">Activate</a></span>"
        )
    );
    assert!(matches!(at(row, "metaHtml"), Value::String(_)));
    assert!(matches!(at(row, "autoUpdate.html"), Value::String(_)));
    assert!(!part.contains_key("unavailable"));
}

#[test]
fn plugins_part_with_plugins_unbound_is_empty() {
    let world = world();
    world.identity.grant(USER, "activate_plugins");
    let p = world.ports();

    let part = plugins_part(&p, "hello.php", &no_query()).expect("the part");

    assert_eq!(part["row"], Value::Null);
    assert_eq!(part["views"], Value::List(Vec::new()));
    // `wp_list_pluck()` of no views: PHP's empty `array()`, `[]` (an array to a hook), not `{}`.
    assert_eq!(part["counts"], Value::List(Vec::new()));
    assert_eq!(
        part["unavailable"],
        Value::List(vec![s("plugins"), s("updates")])
    );
}

#[test]
fn plugins_part_with_the_screen_unbound_is_empty() {
    let mut world = world();
    let plugins = two_plugins(&world);
    let mut classic = FakeClassic::new(world.hooks.clone());
    classic.unbound = true;
    world.classic = Some(Rc::new(classic));
    let mut p = world.ports();
    p.plugins = Some(plugins);

    let part = plugins_part(&p, "hello.php", &no_query()).expect("the part");

    assert_eq!(part["row"], Value::Null);
    assert_eq!(
        part["unavailable"],
        Value::List(vec![s("screen"), s("updates")])
    );
}

#[test]
fn a_failing_list_table_filter_leaves_the_part_empty() {
    let world = world();
    let plugins = two_plugins(&world);
    world.hooks.failing.borrow_mut().push("plugins_list".into());
    let mut p = world.ports();
    p.plugins = Some(plugins);

    // The write is done: the part is the reference's default, never an error.
    let part = plugins_part(&p, "hello.php", &no_query()).expect("the part");

    assert_eq!(part["row"], Value::Null);
    assert_eq!(part["views"], Value::List(Vec::new()));
    // `wp_list_pluck()` of no views: PHP's empty `array()`, `[]` (an array to a hook), not `{}`.
    assert_eq!(part["counts"], Value::List(Vec::new()));
    assert_eq!(part["title"], s("Plugins"));
}

#[test]
fn hostile_pages_do_not_overflow() {
    let world = world();
    let plugins = two_plugins(&world);
    // One plugin a page, so the page is sliced.
    world
        .hooks
        .answers
        .borrow_mut()
        .insert("plugins_per_page".into(), Value::Int(1));
    let mut p = world.ports();
    p.plugins = Some(plugins);

    for paged in [i64::MIN.to_string(), i64::MAX.to_string(), "9".repeat(40)] {
        let query = BTreeMap::from([("paged".to_owned(), paged.clone())]);
        let part = plugins_part(&p, "hello.php", &query).expect("the part");
        // A page past the last reads the last.
        assert_eq!(at(&part["row"], "file"), s("hello.php"), "paged {paged}");
    }
}

#[test]
fn the_bubble_counts_plugin_updates() {
    let world = world();
    let plugins = two_plugins(&world);
    world.identity.grant(USER, "update_plugins");
    let checks = Rc::new(FakeUpdateChecks::default());
    checks.counts.borrow_mut().plugins = 3;
    let mut p = world.ports();
    p.plugins = Some(plugins);
    p.update_checks = Some(checks);

    let part = plugins_part(&p, "hello.php", &no_query()).expect("the part");

    assert_eq!(
        part["menuCounts"],
        Value::map([("plugins.php", Value::Int(3))])
    );
}

fn broken_theme() -> ThemeData {
    ThemeData {
        stylesheet: "orphan".into(),
        template: "missing-parent".into(),
        name: "Orphan".into(),
        errors: Some(ThemeError {
            code: "theme_no_parent".into(),
            message: "The parent theme is missing.".into(),
            data: PhpValue::Null,
        }),
        ..ThemeData::default()
    }
}

#[test]
fn themes_card_and_count() {
    let world = world();
    world.identity.grant(USER, "switch_themes");
    world.identity.grant(USER, "delete_themes");
    let themes = Rc::new(FakeThemes::default());
    themes.install("twentytwentyfive", "Twenty Twenty-Five", true);
    themes.install("twentytwentyfour", "Twenty Twenty-Four", true);
    themes.install("classic", "Classic", false);
    themes.broken.borrow_mut().push(broken_theme());
    *themes.active.borrow_mut() = "twentytwentyfive".into();
    let mut p = world.ports();
    p.themes = Some(themes.clone());

    let part = themes_part(&p, "classic", &no_query()).expect("the part");

    assert_eq!(at(&part["card"], "id"), s("classic"));
    assert_eq!(at(&part["card"], "active"), Value::Bool(false));
    assert_eq!(
        at(&part["card"], "actions.activate.request"),
        Value::map([
            ("method", s("POST")),
            ("route", s("themes/activate")),
            ("body", Value::map([("stylesheet", s("classic"))])),
        ])
    );
    assert_eq!(part["count"], Value::Int(3));
    let Value::List(rows) = &at(&part["broken"], "rows") else {
        panic!("broken: {:?}", part["broken"]);
    };
    assert_eq!(rows.len(), 1);
    assert_eq!(at(&rows[0], "stylesheet"), s("orphan"));
    // A write's answer never asks WordPress.org about the missing parent.
    assert_eq!(at(&rows[0], "installParent"), Value::Null);
    assert_eq!(at(&rows[0], "installParentChecked"), Value::Bool(false));
    assert_eq!(
        part["menuCounts"],
        Value::map([("themes.php", Value::Int(0))])
    );
    assert_eq!(themes.calls.borrow()[0], "clean_cache false");
    assert_eq!(
        *world.classic.as_ref().unwrap().entered.borrow(),
        vec!["themes".to_owned()]
    );
    // The active theme first, then by name.
    let fired = world.hooks.args_of("wp_prepare_themes_for_js");
    let Value::Map(prepared) = &fired[0][0] else {
        panic!("prepared: {fired:?}");
    };
    assert_eq!(
        prepared.keys().collect::<Vec<_>>(),
        vec!["twentytwentyfive", "classic", "twentytwentyfour"]
    );
}

#[test]
fn themes_card_is_null_for_a_deleted_theme() {
    let world = world();
    world.identity.grant(USER, "switch_themes");
    let themes = Rc::new(FakeThemes::default());
    themes.install("twentytwentyfive", "Twenty Twenty-Five", true);
    *themes.active.borrow_mut() = "twentytwentyfive".into();
    let mut p = world.ports();
    p.themes = Some(themes);

    let part = themes_part(&p, "classic", &no_query()).expect("the part");

    assert_eq!(part["card"], Value::Null);
    assert_eq!(part["count"], Value::Int(1));
    assert_eq!(part["broken"], Value::Null);
}

#[test]
fn themes_part_with_themes_unbound_is_empty() {
    let world = world();
    let p = world.ports();

    let part = themes_part(&p, "classic", &no_query()).expect("the part");

    assert_eq!(part["card"], Value::Null);
    assert_eq!(part["count"], Value::Int(0));
    assert_eq!(part["broken"], Value::Null);
    assert_eq!(
        part["unavailable"],
        Value::List(vec![s("themes"), s("updates")])
    );
}
