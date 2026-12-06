//! The overwrite comparisons and the install actions of the package uploads (`AD/package-uploads.php`).

mod support;

use std::rc::Rc;

use speedyspec_admin_extensions::{
    ExtensionPorts, plugin_comparison, plugin_install_actions, theme_comparison,
    theme_install_actions,
};
use speedyspec_operation_contracts::Value;
use speedyspec_wp_hooks_contracts::HookValue;
use speedyspec_wp_plugins_contracts::PluginData;
use speedyspec_wp_themes_contracts::ThemeData;

use support::{FakeHelpers, FakePlugins, FakeThemes, World, s};

const USER: u64 = 7;
const PLUGIN_URL: &str = "update.php?action=upload-plugin&package=5";
const THEME_URL: &str = "update.php?action=upload-theme&package=5";
const BACKUP: &str = "https://developer.wordpress.org/advanced-administration/security/backup/";

struct Setup {
    world: World,
    plugins: Rc<FakePlugins>,
    themes: Rc<FakeThemes>,
}

impl Setup {
    fn new() -> Setup {
        let mut world = World::new();
        world.helpers = Rc::new(FakeHelpers {
            user: USER,
            ..FakeHelpers::default()
        });
        for cap in [
            "activate_plugin",
            "switch_themes",
            "edit_theme_options",
            "customize",
        ] {
            world.identity.grant(USER, cap);
        }
        let themes = Rc::new(FakeThemes::default());
        themes.install("twentyfive", "Twenty Five", false);
        let plugins = Rc::new(FakePlugins::default());
        plugins.install("hello/hello.php", "Hello");
        Setup {
            world,
            plugins,
            themes,
        }
    }

    fn ports(&self) -> ExtensionPorts {
        ExtensionPorts {
            plugins: Some(self.plugins.clone()),
            themes: Some(self.themes.clone()),
            ..self.world.ports()
        }
    }

    fn filters(&self, hooks: &[&str]) {
        self.world
            .helpers
            .filters
            .borrow_mut()
            .extend(hooks.iter().map(|h| (*h).to_owned()));
    }

    fn fired(&self) -> Vec<String> {
        self.world
            .hooks
            .fired
            .borrow()
            .iter()
            .map(|(hook, _)| hook.clone())
            .collect()
    }
}

fn installed_plugin(version: &str) -> PluginData {
    PluginData {
        file: "hello/hello.php".into(),
        name: "Hello".into(),
        version: version.into(),
        author: "Acme".into(),
        ..PluginData::default()
    }
}

fn uploaded(entries: &[(&str, &str)]) -> Value {
    Value::map(entries.iter().map(|(k, v)| (*k, s(v))))
}

fn installed_theme(version: &str) -> ThemeData {
    ThemeData {
        stylesheet: "twentyfive".into(),
        template: "twentyfive".into(),
        name: "Twenty Five".into(),
        version: version.into(),
        author: "WordPress".into(),
        is_allowed: true,
        ..ThemeData::default()
    }
}

/// `(label, current, uploaded, differs)` of each row.
fn rows(
    c: &speedyspec_admin_extensions::OverwriteComparison,
) -> Vec<(String, String, String, bool)> {
    c.rows
        .iter()
        .map(|r| {
            (
                r.label.clone(),
                r.current.clone(),
                r.uploaded.clone(),
                r.differs,
            )
        })
        .collect()
}

fn row(
    label: &str,
    current: &str,
    uploaded: &str,
    differs: bool,
) -> (String, String, String, bool) {
    (label.into(), current.into(), uploaded.into(), differs)
}

fn keys(actions: &[Value]) -> Vec<String> {
    actions
        .iter()
        .map(|a| match a.get("key") {
            Some(Value::String(key)) => key.clone(),
            other => panic!("an action without a key: {other:?}"),
        })
        .collect()
}

#[test]
fn same_version_upgrade_is_update_plugin() {
    let setup = Setup::new();
    let new = uploaded(&[("Name", "Hello"), ("Version", "1.0"), ("Author", "Acme")]);
    let c = plugin_comparison(&setup.ports(), &installed_plugin("1.0"), &new, PLUGIN_URL)
        .expect("no callback failed");

    assert_eq!(c.heading, "This plugin is already installed.");
    assert_eq!(c.columns, ("Current".to_owned(), "Uploaded".to_owned()));
    assert_eq!(
        rows(&c),
        vec![
            row("Plugin name", "Hello", "Hello", false),
            row("Version", "1.0", "1.0", false),
            row("Author", "Acme", "Acme", false),
            row("Required WordPress version", "-", "-", false),
            row("Required PHP version", "-", "-", false),
        ]
    );
    assert!(!c.blocked);
    assert_eq!(
        c.blocked_intro,
        "The plugin cannot be updated due to the following:"
    );
    assert_eq!(
        c.warnings,
        vec![format!(
            "You are updating a plugin. Be sure to <a href=\"{BACKUP}\">back up your database and files</a> first."
        )]
    );
    assert_eq!(c.action, "update-plugin");
    assert_eq!(c.label, "Replace current with uploaded");
    assert_eq!(c.cancel_label, "Cancel and go back");
    assert_eq!(
        c.expired,
        "The uploaded file has expired. Please go back and upload it again."
    );
    assert_eq!((c.table_html.clone(), c.actions_html.clone()), (None, None));

    // The answer's keys, in the reference's order.
    let Value::Map(answer) = c.to_value() else {
        panic!("the comparison is a map");
    };
    assert_eq!(
        answer.keys().map(String::as_str).collect::<Vec<_>>(),
        vec![
            "heading",
            "columns",
            "rows",
            "blocked",
            "blockedIntro",
            "warnings",
            "action",
            "label",
            "cancelLabel",
            "expired",
            "tableHtml",
            "actionsHtml",
        ]
    );
    assert_eq!(
        answer["columns"],
        Value::map([("current", s("Current")), ("uploaded", s("Uploaded"))])
    );
    assert_eq!(answer["rows"].get("1"), None, "rows are a list, not a map");
    assert_eq!(answer["tableHtml"], Value::Null);
}

#[test]
fn older_upload_is_downgrade_with_backup_notice() {
    let setup = Setup::new();
    let new = uploaded(&[("Name", "Hello"), ("Version", "1.0"), ("Author", "Acme")]);
    let c = plugin_comparison(&setup.ports(), &installed_plugin("2.0"), &new, PLUGIN_URL)
        .expect("no callback failed");

    assert_eq!(c.action, "downgrade-plugin");
    assert_eq!(
        c.rows[1],
        speedyspec_admin_extensions::ComparisonRow {
            label: "Version".into(),
            current: "2.0".into(),
            uploaded: "1.0".into(),
            differs: true,
        }
    );
    assert_eq!(
        c.warnings,
        vec![format!(
            "You are uploading an older version of a current plugin. You can continue to install the older version, but be sure to <a href=\"{BACKUP}\">back up your database and files</a> first."
        )]
    );
    // Not blocked: the notice is markup, through the inline markup kses.
    assert!(
        setup
            .world
            .helpers
            .kses_calls
            .borrow()
            .iter()
            .any(|(html, _)| *html == c.warnings[0])
    );

    // A newer upload is an update, its version not marked.
    let newer = uploaded(&[("Name", "Hello"), ("Version", "3.0"), ("Author", "Acme")]);
    let c = plugin_comparison(&setup.ports(), &installed_plugin("2.0"), &newer, PLUGIN_URL)
        .expect("no callback failed");
    assert_eq!(
        (c.action.as_str(), c.rows[1].differs),
        ("update-plugin", false)
    );

    // The theme's notices.
    let theme = uploaded(&[
        ("Name", "Twenty Five"),
        ("Version", "1.0"),
        ("Author", "WordPress"),
    ]);
    let c = theme_comparison(&setup.ports(), &installed_theme("2.0"), &theme, THEME_URL)
        .expect("no callback failed");
    assert_eq!(c.heading, "This theme is already installed.");
    assert_eq!(c.columns, ("Installed".to_owned(), "Uploaded".to_owned()));
    assert_eq!(c.action, "downgrade-theme");
    assert_eq!(c.label, "Replace installed with uploaded");
    assert_eq!(
        c.blocked_intro,
        "The theme cannot be updated due to the following:"
    );
    assert_eq!(
        c.warnings,
        vec![format!(
            "You are uploading an older version of the installed theme. You can continue to install the older version, but be sure to <a href=\"{BACKUP}\">back up your database and files</a> first."
        )]
    );
    let c = theme_comparison(&setup.ports(), &installed_theme("1.0"), &theme, THEME_URL)
        .expect("no callback failed");
    assert_eq!(
        (c.action.as_str(), c.warnings.clone()),
        (
            "update-theme",
            vec![format!(
                "You are updating a theme. Be sure to <a href=\"{BACKUP}\">back up your database and files</a> first."
            )]
        )
    );
}

#[test]
fn php_requirement_blocks_with_reason() {
    let setup = Setup::new();
    setup
        .world
        .helpers
        .incompatible
        .borrow_mut()
        .extend(["9.0".to_owned(), "8.0".to_owned()]);
    setup.filters(&["install_plugin_overwrite_actions"]);
    let new = uploaded(&[
        ("Name", "Hello"),
        ("Version", "1.1"),
        ("Author", "Acme"),
        ("RequiresPHP", "9.0"),
    ]);
    let c = plugin_comparison(&setup.ports(), &installed_plugin("1.0"), &new, PLUGIN_URL)
        .expect("no callback failed");

    assert!(c.blocked);
    assert_eq!(
        c.warnings,
        vec![
            "The PHP version on your server is 8.3.0, however the uploaded plugin requires 9.0."
                .to_owned()
        ]
    );
    assert_eq!(
        c.rows[4],
        speedyspec_admin_extensions::ComparisonRow {
            label: "Required PHP version".into(),
            current: "-".into(),
            uploaded: "9.0".into(),
            differs: true,
        }
    );
    // Blocked: no Replace link, only Cancel.
    assert_eq!(
        c.actions_html.as_deref(),
        Some(
            "<a class=\"button\" href=\"update.php?action=upload-plugin-cancel-overwrite&package=5&_wpnonce=nonce-plugin-upload-cancel-overwrite\">Cancel and go back</a>"
        )
    );

    // Both requirements, PHP first; the WordPress version escaped.
    let both = uploaded(&[
        ("Name", "Twenty Five"),
        ("Version", "1.1"),
        ("RequiresWP", "8.0"),
        ("RequiresPHP", "9.0"),
    ]);
    let c = theme_comparison(&setup.ports(), &installed_theme("1.0"), &both, THEME_URL)
        .expect("no callback failed");
    assert!(c.blocked);
    assert_eq!(
        c.warnings,
        vec![
            "The PHP version on your server is 8.3.0, however the uploaded theme requires 9.0."
                .to_owned(),
            "Your WordPress version is 7.3, however the uploaded theme requires 8.0.".to_owned(),
        ]
    );
}

#[test]
fn empty_fields_show_a_dash() {
    let setup = Setup::new();
    let current = PluginData {
        requires_wp: "0".into(),
        ..installed_plugin("1.0")
    };
    let new = Value::map([
        ("Name", s("Hello <b>World</b>")),
        ("Version", Value::Int(2)),
        ("Author", s("")),
        ("RequiresWP", Value::Null),
    ]);
    let c =
        plugin_comparison(&setup.ports(), &current, &new, PLUGIN_URL).expect("no callback failed");
    assert_eq!(
        rows(&c),
        vec![
            row("Plugin name", "Hello", "Hello World", true),
            row("Version", "1.0", "2", false),
            row("Author", "Acme", "-", true),
            row("Required WordPress version", "-", "-", false),
            row("Required PHP version", "-", "-", false),
        ]
    );

    // A theme with no parent on either side has no Parent theme row.
    let theme = uploaded(&[("Name", "Twenty Five"), ("Version", "1.0")]);
    let c = theme_comparison(&setup.ports(), &installed_theme("1.0"), &theme, THEME_URL)
        .expect("no callback failed");
    assert_eq!(
        rows(&c),
        vec![
            row("Theme name", "Twenty Five", "Twenty Five", false),
            row("Version", "1.0", "1.0", false),
            row("Author", "WordPress", "-", true),
            row("Required WordPress version", "-", "-", false),
            row("Required PHP version", "-", "-", false),
        ]
    );
}

#[test]
fn theme_parent_not_installed_is_marked_not_found() {
    let setup = Setup::new();
    let child = |parent: &str| {
        uploaded(&[
            ("Name", "Twenty Five"),
            ("Version", "1.0"),
            ("Author", "WordPress"),
            ("Template", parent),
        ])
    };
    let c = theme_comparison(
        &setup.ports(),
        &installed_theme("1.0"),
        &child("ghost"),
        THEME_URL,
    )
    .expect("no callback failed");
    assert_eq!(
        c.rows.last().map(|r| (
            r.label.as_str(),
            r.current.as_str(),
            r.uploaded.as_str(),
            r.differs
        )),
        Some(("Parent theme", "-", "ghost (not found)", true))
    );

    // An installed parent (a broken theme counts: `wp_get_themes( array( 'errors' => null ) )`) is not marked, but
    // still differs from the installed theme's none.
    setup.themes.broken.borrow_mut().push(ThemeData {
        stylesheet: "broken".into(),
        ..ThemeData::default()
    });
    let c = theme_comparison(
        &setup.ports(),
        &installed_theme("1.0"),
        &child("broken"),
        THEME_URL,
    )
    .expect("no callback failed");
    assert_eq!(
        c.rows.last().map(|r| (r.uploaded.as_str(), r.differs)),
        Some(("broken", true))
    );
    let current = ThemeData {
        template: "twentyfive".into(),
        parent: Some("twentyfive".into()),
        ..installed_theme("1.0")
    };
    let c = theme_comparison(&setup.ports(), &current, &child("twentyfive"), THEME_URL)
        .expect("no callback failed");
    assert_eq!(
        c.rows
            .last()
            .map(|r| (r.current.as_str(), r.uploaded.as_str(), r.differs)),
        Some(("twentyfive", "twentyfive", false))
    );
}

#[test]
fn comparison_hooks_fire_only_with_callbacks() {
    let setup = Setup::new();
    let new = uploaded(&[("Name", "Hello"), ("Version", "1.1"), ("Author", "Acme")]);
    let c = plugin_comparison(&setup.ports(), &installed_plugin("1.0"), &new, PLUGIN_URL)
        .expect("no callback failed");
    assert_eq!((c.table_html, c.actions_html), (None, None));
    let theme = uploaded(&[("Name", "Twenty Five"), ("Version", "1.1")]);
    let c = theme_comparison(&setup.ports(), &installed_theme("1.0"), &theme, THEME_URL)
        .expect("no callback failed");
    assert_eq!((c.table_html, c.actions_html), (None, None));
    assert!(setup.fired().is_empty(), "{:?}", setup.fired());

    setup.filters(&[
        "install_plugin_overwrite_comparison",
        "install_plugin_overwrite_actions",
        "install_theme_overwrite_comparison",
        "install_theme_overwrite_actions",
    ]);
    let c = plugin_comparison(&setup.ports(), &installed_plugin("1.0"), &new, PLUGIN_URL)
        .expect("no callback failed");
    let table = "<table class=\"update-from-upload-comparison\"><tbody>\
        <tr><th></th><th>Current</th><th>Uploaded</th></tr>\
        <tr><td class=\"name-label\">Plugin name</td><td>Hello</td><td>Hello</td></tr>\
        <tr><td class=\"name-label\">Version</td><td>1.0</td><td>1.1</td></tr>\
        <tr><td class=\"name-label\">Author</td><td>Acme</td><td>Acme</td></tr>\
        <tr><td class=\"name-label\">Required WordPress version</td><td>-</td><td>-</td></tr>\
        <tr><td class=\"name-label\">Required PHP version</td><td>-</td><td>-</td></tr>\
        </tbody></table>";
    assert_eq!(c.table_html.as_deref(), Some(table));
    assert_eq!(
        c.actions_html.as_deref(),
        Some(
            "<a class=\"button button-primary update-from-upload-overwrite\" href=\"update.php?action=upload-plugin&package=5&overwrite=update-plugin&_wpnonce=nonce-plugin-upload\" target=\"_parent\">Replace current with uploaded</a> \
             <a class=\"button\" href=\"update.php?action=upload-plugin-cancel-overwrite&package=5&_wpnonce=nonce-plugin-upload-cancel-overwrite\">Cancel and go back</a>"
        )
    );
    let comparison_args = setup
        .world
        .hooks
        .args_of("install_plugin_overwrite_comparison");
    assert_eq!(comparison_args.len(), 1);
    assert_eq!(comparison_args[0][0], s(table));
    assert_eq!(comparison_args[0][1].get("Version"), Some(&s("1.0")));
    assert_eq!(comparison_args[0][2], new);
    let action_args = setup
        .world
        .hooks
        .args_of("install_plugin_overwrite_actions");
    assert_eq!(action_args[0][1], Value::List(Vec::new()));
    assert_eq!(action_args[0][2], new);

    let c = theme_comparison(&setup.ports(), &installed_theme("2.0"), &theme, THEME_URL)
        .expect("no callback failed");
    assert!(c.table_html.as_deref().is_some_and(|t| {
        t.contains("<th>Installed</th><th>Uploaded</th>")
            && t.contains(
                "<td class=\"name-label\">Version</td><td>2.0</td><td class=\"warning\">1.1</td>",
            )
    }));
    assert_eq!(
        c.actions_html.as_deref(),
        Some(
            "<a class=\"button button-primary update-from-upload-overwrite\" href=\"update.php?action=upload-theme&package=5&overwrite=downgrade-theme&_wpnonce=nonce-theme-upload\" target=\"_parent\">Replace installed with uploaded</a> \
             <a class=\"button\" href=\"update.php?action=upload-theme-cancel-overwrite&package=5&_wpnonce=nonce-theme-upload-cancel-overwrite\" target=\"_parent\">Cancel and go back</a>"
        )
    );
    let theme_args = setup
        .world
        .hooks
        .args_of("install_theme_overwrite_comparison");
    assert_eq!(theme_args[0][1], s("twentyfive"));
    assert_eq!(
        setup.world.hooks.args_of("install_theme_overwrite_actions")[0][1],
        Value::Null
    );
    assert_eq!(
        setup.fired(),
        vec![
            "install_plugin_overwrite_comparison",
            "install_plugin_overwrite_actions",
            "install_theme_overwrite_comparison",
            "install_theme_overwrite_actions",
        ]
    );

    // Only with callbacks: install_plugin_complete_actions too.
    let (actions, html) = plugin_install_actions(&setup.ports(), "hello/hello.php", false)
        .expect("no callback failed");
    assert_eq!(keys(&actions), vec!["activate_plugin", "plugins_page"]);
    assert_eq!(html, None);
    assert!(
        setup
            .world
            .hooks
            .args_of("install_plugin_complete_actions")
            .is_empty()
    );
    setup.filters(&["install_plugin_complete_actions"]);
    let (_, html) = plugin_install_actions(&setup.ports(), "hello/hello.php", false)
        .expect("no callback failed");
    assert_eq!(
        html.as_deref(),
        Some(
            "<a class=\"button button-primary\" href=\"plugins.php?action=activate&amp;plugin=hello%2Fhello.php&_wpnonce=nonce-activate-plugin_hello/hello.php\" target=\"_parent\">Activate Plugin</a> \
             <a href=\"https://site.test/wp-admin/plugin-install.php\">Go to Plugin Installer</a>"
        )
    );
    let args = setup.world.hooks.args_of("install_plugin_complete_actions");
    assert_eq!(
        (args[0][1].clone(), args[0][2].clone()),
        (Value::List(Vec::new()), s("hello/hello.php"))
    );
    // The data keeps only the core links still there.
    setup.world.hooks.answers.borrow_mut().insert(
        "install_plugin_complete_actions".into(),
        Value::map([("plugins_page", s("<a>x</a>")), ("mine", s("<a>mine</a>"))]),
    );
    let (actions, html) = plugin_install_actions(&setup.ports(), "hello/hello.php", false)
        .expect("no callback failed");
    assert_eq!(keys(&actions), vec!["plugins_page"]);
    assert_eq!(html.as_deref(), Some("<a>x</a> <a>mine</a>"));
    setup.world.hooks.answers.borrow_mut().insert(
        "install_plugin_complete_actions".into(),
        Value::List(Vec::new()),
    );
    let (actions, html) = plugin_install_actions(&setup.ports(), "hello/hello.php", false)
        .expect("no callback failed");
    assert_eq!((actions.len(), html.as_deref()), (0, Some("")));
}

#[test]
fn theme_complete_actions_always_fires() {
    let setup = Setup::new();
    let theme = installed_theme("1.0");
    let (actions, html) =
        theme_install_actions(&setup.ports(), &theme, false, None).expect("no callback failed");
    assert_eq!(keys(&actions), vec!["preview", "activate", "themes_page"]);
    assert_eq!(html, None);
    let args = setup.world.hooks.args_of("install_theme_complete_actions");
    assert_eq!(args.len(), 1);
    assert_eq!(args[0][1], Value::Null);
    assert_eq!(args[0][2], s("twentyfive"));
    assert_eq!(args[0][3], s("twentyfive"));
    let Value::Map(links) = &args[0][0] else {
        panic!("the links are a map");
    };
    assert_eq!(
        links["activate"],
        s(
            "<a href=\"https://site.test/wp-admin/themes.php?action=activate&#038;template=twentyfive&#038;stylesheet=twentyfive&#038;_wpnonce=nonce-switch-theme_twentyfive\" class=\"activatelink\"><span aria-hidden=\"true\">Activate</span><span class=\"screen-reader-text\">Activate &#8220;Twenty Five&#8221;</span></a>"
        )
    );
    assert_eq!(
        links["themes_page"],
        s(
            "<a href=\"https://site.test/wp-admin/themes.php\" target=\"_parent\">Go to Themes page</a>"
        )
    );

    // The data: Live Preview as an admin path, Activate as a request, the page as a path.
    assert_eq!(
        actions[1],
        Value::map([
            ("key", s("activate")),
            ("label", s("Activate")),
            ("path", Value::Null),
            (
                "request",
                Value::map([
                    ("method", s("POST")),
                    ("route", s("themes/activate")),
                    ("body", Value::map([("stylesheet", s("twentyfive"))])),
                ])
            ),
        ])
    );
    assert_eq!(
        actions[2],
        Value::map([
            ("key", s("themes_page")),
            ("label", s("Go to Themes page")),
            ("path", s("themes.php")),
            ("request", Value::Null),
        ])
    );
    assert!(
        matches!(actions[0].get("path"), Some(Value::String(path)) if path.starts_with("customize.php?theme=twentyfive&return=")),
        "{:?}",
        actions[0]
    );

    // Theme_Upgrader's own callbacks do not count; any other does.
    let api = Value::map([("slug", s("twentyfive"))]);
    setup.world.helpers.callbacks.borrow_mut().insert(
        "install_theme_complete_actions".into(),
        vec![
            ("__return_false".into(), 999),
            ("Theme_Upgrader::hide_activate_preview_actions".into(), 10),
        ],
    );
    setup.world.hooks.answers.borrow_mut().insert(
        "install_theme_complete_actions".into(),
        Value::map([("themes_page", s("<a>T</a>")), ("mine", s("<a>M</a>"))]),
    );
    let (actions, html) = theme_install_actions(&setup.ports(), &theme, false, Some(&api))
        .expect("no callback failed");
    assert_eq!(
        (keys(&actions), html),
        (vec!["themes_page".to_owned()], None)
    );
    assert_eq!(
        setup.world.hooks.args_of("install_theme_complete_actions")[1][1],
        api
    );
    setup
        .world
        .helpers
        .callbacks
        .borrow_mut()
        .get_mut("install_theme_complete_actions")
        .expect("registered")
        .push(("my_links".into(), 10));
    let (_, html) =
        theme_install_actions(&setup.ports(), &theme, false, None).expect("no callback failed");
    assert_eq!(html.as_deref(), Some("<a>T</a> | <a>M</a>"));
    setup
        .world
        .hooks
        .answers
        .borrow_mut()
        .insert("install_theme_complete_actions".into(), Value::Bool(false));
    let (actions, html) =
        theme_install_actions(&setup.ports(), &theme, false, None).expect("no callback failed");
    assert_eq!((actions.len(), html.as_deref()), (0, Some("")));
}

#[test]
fn activation_action_dropped_on_failure_or_without_cap() {
    let setup = Setup::new();
    let (actions, _) = plugin_install_actions(&setup.ports(), "hello/hello.php", false)
        .expect("no callback failed");
    assert_eq!(
        actions[0],
        Value::map([
            ("key", s("activate_plugin")),
            ("label", s("Activate Plugin")),
            ("path", Value::Null),
            (
                "request",
                Value::map([
                    ("method", s("POST")),
                    ("route", s("plugins/activate")),
                    ("body", Value::map([("plugin", s("hello/hello.php"))])),
                ])
            ),
        ])
    );
    assert_eq!(
        actions[1],
        Value::map([
            ("key", s("plugins_page")),
            ("label", s("Go to Plugin Installer")),
            ("path", s("plugin-install.php")),
            ("request", Value::Null),
        ])
    );
    assert!(
        setup
            .world
            .identity
            .asked
            .borrow()
            .iter()
            .any(|(user, cap)| *user == Some(USER) && cap == "activate_plugin")
    );

    // A failed install, an active plugin, or no capability: no Activate.
    let (actions, _) = plugin_install_actions(&setup.ports(), "hello/hello.php", true)
        .expect("no callback failed");
    assert_eq!(keys(&actions), vec!["plugins_page"]);
    setup
        .plugins
        .active
        .borrow_mut()
        .push("hello/hello.php".into());
    let (actions, _) = plugin_install_actions(&setup.ports(), "hello/hello.php", false)
        .expect("no callback failed");
    assert_eq!(keys(&actions), vec!["plugins_page"]);
    setup.plugins.active.borrow_mut().clear();
    setup.world.identity.revoke(USER, "activate_plugin");
    let (actions, _) = plugin_install_actions(&setup.ports(), "hello/hello.php", false)
        .expect("no callback failed");
    assert_eq!(keys(&actions), vec!["plugins_page"]);

    // Themes: a failure or no switch_themes drops Activate and Live Preview; the active theme drops Activate.
    let theme = installed_theme("1.0");
    let (actions, _) =
        theme_install_actions(&setup.ports(), &theme, true, None).expect("no callback failed");
    assert_eq!(keys(&actions), vec!["themes_page"]);
    setup
        .world
        .options
        .values
        .borrow_mut()
        .insert("template".into(), HookValue::Str("twentyfive".into()));
    let (actions, _) =
        theme_install_actions(&setup.ports(), &theme, false, None).expect("no callback failed");
    assert_eq!(keys(&actions), vec!["preview", "themes_page"]);
    setup.world.identity.revoke(USER, "switch_themes");
    let (actions, _) =
        theme_install_actions(&setup.ports(), &theme, false, None).expect("no callback failed");
    assert_eq!(keys(&actions), vec!["themes_page"]);
    // No customize on a classic theme: no Live Preview.
    setup.world.options.values.borrow_mut().clear();
    setup.world.identity.grant(USER, "switch_themes");
    setup.world.identity.revoke(USER, "customize");
    let (actions, _) =
        theme_install_actions(&setup.ports(), &theme, false, None).expect("no callback failed");
    assert_eq!(keys(&actions), vec!["activate", "themes_page"]);
}

#[test]
fn a_throwing_callback_propagates() {
    let setup = Setup::new();
    setup.filters(&[
        "install_plugin_overwrite_comparison",
        "install_plugin_overwrite_actions",
        "install_plugin_complete_actions",
    ]);
    setup.world.hooks.failing.borrow_mut().extend([
        "install_plugin_overwrite_comparison".to_owned(),
        "install_plugin_complete_actions".to_owned(),
        "install_theme_complete_actions".to_owned(),
    ]);
    let new = uploaded(&[("Name", "Hello"), ("Version", "1.1")]);

    let error = plugin_comparison(&setup.ports(), &installed_plugin("1.0"), &new, PLUGIN_URL)
        .expect_err("the comparison filter threw");
    assert_eq!(
        (error.code.as_str(), error.status),
        ("ss_admin_php_exception", Some(500))
    );
    // It stops there: the actions filter does not fire.
    assert_eq!(setup.fired(), vec!["install_plugin_overwrite_comparison"]);

    let error = plugin_install_actions(&setup.ports(), "hello/hello.php", false)
        .expect_err("the complete actions filter threw");
    assert_eq!(error.code, "ss_admin_php_exception");
    let error = theme_install_actions(&setup.ports(), &installed_theme("1.0"), false, None)
        .expect_err("the theme complete actions filter threw");
    assert_eq!(error.code, "ss_admin_php_exception");

    // Without failing callbacks the same calls answer.
    setup.world.hooks.failing.borrow_mut().clear();
    assert!(plugin_install_actions(&setup.ports(), "hello/hello.php", false).is_ok());
}
