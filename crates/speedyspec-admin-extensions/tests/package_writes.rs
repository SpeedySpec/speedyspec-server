//! The package writes (`POST plugins/update`, `plugins/delete`, `themes/update`, `themes/delete`): the request's
//! credentials, the shared write, its error as a route answers it, and the screen's part.

mod support;

use std::collections::BTreeMap;
use std::rc::Rc;

use indexmap::IndexMap;
use speedyspec_admin::{MemoryPageRegistry, MemoryRouteRegistry};
use speedyspec_admin_contracts::{AdminCall, AdminReply, RouteHandler, RouteName, RouteRegistry};
use speedyspec_admin_extensions::{
    BuilderEntry, BuilderFamily, ExtError, ExtensionPortsFactory, PLUGINS_DELETE, PLUGINS_UPDATE,
    ScreenPartBuilder, THEMES_DELETE, THEMES_UPDATE, extensions_operations, extensions_registrar,
};
use speedyspec_operation_contracts::{Kind, Value};
use speedyspec_php_serialize::PhpValue;
use speedyspec_rest_contracts::RestMethod;
use speedyspec_wp_filesystem_contracts::{FsError, FsMethod, Resolved, Secret};
use speedyspec_wp_plugins_contracts::{DeleteOutcome, PluginError};
use speedyspec_wp_upgrader_contracts::{ItemOutcome, UpgraderError};

use support::{
    FakeAutoUpdates, FakeClassic, FakeFilesystem, FakeHelpers, FakePlugins, FakeThemes,
    FakeUpdateChecks, FakeUpgrader, World, hook_list, s,
};

const USER: u64 = 7;
const PLUGIN: &str = "hello/hello.php";
const PASSWORD: &str = "hunter2hunter2";
const FTP_PASS: &str = "const-pass-9876";

/// The areas each test binds; `None` is unbound.
struct Setup {
    world: Rc<World>,
    plugins: Option<Rc<FakePlugins>>,
    themes: Option<Rc<FakeThemes>>,
    fs: Option<Rc<FakeFilesystem>>,
    upgrader: Option<Rc<FakeUpgrader>>,
    checks: Option<Rc<FakeUpdateChecks>>,
}

impl Setup {
    /// User 7 may update and delete plugins and themes and manage plugins; `hello/hello.php` (1.0, inactive) and the
    /// themes `twentytwenty` (active) and `old` are installed; every area bound, the filesystem `direct`.
    fn new() -> Setup {
        let mut world = World::new();
        world.helpers = Rc::new(FakeHelpers {
            user: USER,
            ..FakeHelpers::default()
        });
        world.classic = Some(Rc::new(FakeClassic::new(world.hooks.clone())));
        for cap in [
            "activate_plugins",
            "activate_plugin",
            "update_plugins",
            "delete_plugins",
            "update_themes",
            "delete_themes",
        ] {
            world.identity.grant(USER, cap);
        }
        world
            .options
            .values
            .borrow_mut()
            .insert("recently_activated".into(), hook_list(&[]));
        let plugins = FakePlugins::default();
        plugins.install(PLUGIN, "Hello");
        let themes = FakeThemes::default();
        themes.install("twentytwenty", "Twenty Twenty", false);
        themes.install("old", "Old", false);
        themes.themes.borrow_mut()[1].version = "2.0".into();
        *themes.active.borrow_mut() = "twentytwenty".into();
        let fs = FakeFilesystem::default();
        *fs.method.borrow_mut() = FsMethod::Direct;
        Setup {
            world: Rc::new(world),
            plugins: Some(Rc::new(plugins)),
            themes: Some(Rc::new(themes)),
            fs: Some(Rc::new(fs)),
            upgrader: Some(Rc::new(FakeUpgrader::default())),
            checks: Some(Rc::new(FakeUpdateChecks::default())),
        }
    }

    fn plugins(&self) -> &FakePlugins {
        self.plugins.as_deref().expect("plugins bound")
    }

    fn themes(&self) -> &FakeThemes {
        self.themes.as_deref().expect("themes bound")
    }

    fn fs(&self) -> &FakeFilesystem {
        self.fs.as_deref().expect("filesystem bound")
    }

    fn upgrader(&self) -> &FakeUpgrader {
        self.upgrader.as_deref().expect("upgrader bound")
    }

    fn checks(&self) -> &FakeUpdateChecks {
        self.checks.as_deref().expect("updates bound")
    }

    /// The filesystem asks for FTP credentials.
    fn ftp(&self) {
        *self.fs().method.borrow_mut() = FsMethod::FtpExt;
    }

    fn factory(&self) -> ExtensionPortsFactory {
        let world = self.world.clone();
        let (plugins, themes, fs, upgrader, checks) = (
            self.plugins.clone(),
            self.themes.clone(),
            self.fs.clone(),
            self.upgrader.clone(),
            self.checks.clone(),
        );
        Rc::new(move || {
            let mut ports = world.ports();
            ports.plugins = plugins.clone().map(|p| p as _);
            ports.themes = themes.clone().map(|t| t as _);
            ports.filesystem = fs.clone().map(|f| f as _);
            ports.upgrader = upgrader.clone().map(|u| u as _);
            // The `updates` area: the auto-updates come with the checks.
            ports.auto_updates = checks
                .as_ref()
                .map(|_| Rc::new(FakeAutoUpdates { enabled: true }) as _);
            ports.update_checks = checks.clone().map(|c| c as _);
            ports
        })
    }

    /// `POST {route}` with `body`, as `user`, through the operation the registrar names.
    fn post_as(&self, route: &str, user: Option<u64>, body: Value) -> AdminReply {
        let routes = MemoryRouteRegistry::new();
        extensions_registrar(self.factory())(&MemoryPageRegistry::new(), &routes);
        let registered = routes
            .routes()
            .into_iter()
            .find(|r| r.name.as_str() == route)
            .expect("the route is registered");
        assert_eq!(registered.methods, vec![RestMethod::Post]);
        let RouteHandler::Operation(name) = registered.handler else {
            panic!("{route} is an operation");
        };
        let operation = extensions_operations(self.factory())
            .into_iter()
            .find(|o| o.spec.name.as_str() == name)
            .expect("the operation");
        assert_eq!(operation.spec.kind, Kind::Command);
        assert!(operation.spec.exposed_on("rest"));
        let call = AdminCall {
            route: RouteName::new(route).unwrap(),
            method: RestMethod::Post,
            path_params: BTreeMap::new(),
            query: BTreeMap::new(),
            body,
            user,
            headers: BTreeMap::new(),
            raw_body: Vec::new(),
        };
        operation.handler.handle(&call).expect("an answer")
    }

    fn post(&self, route: &str, body: Value) -> AdminReply {
        self.post_as(route, Some(USER), body)
    }
}

fn body(entries: &[(&str, Value)]) -> Value {
    Value::map(entries.iter().cloned())
}

fn plugin_body() -> Value {
    body(&[("plugin", s(PLUGIN))])
}

fn theme_body(stylesheet: &str) -> Value {
    body(&[("stylesheet", s(stylesheet))])
}

fn credentials(password: &str) -> Value {
    Value::map([
        ("hostname", s("ftp.example.com")),
        ("username", s("deployer")),
        ("password", s(password)),
        ("connection_type", s("ftp")),
    ])
}

fn code(reply: &AdminReply) -> Value {
    reply.body.get("code").cloned().unwrap_or(Value::Null)
}

fn message(reply: &AdminReply) -> Value {
    reply.body.get("message").cloned().unwrap_or(Value::Null)
}

fn data(reply: &AdminReply) -> Value {
    reply.body.get("data").cloned().unwrap_or(Value::Null)
}

fn keys(value: &Value) -> Vec<String> {
    match value {
        Value::Map(map) => map.keys().cloned().collect(),
        other => panic!("not a map: {other:?}"),
    }
}

/// The error answer `code` with `status` and nothing else in its data.
fn assert_text_error(reply: &AdminReply, status: u16, error: &str, text: &str) {
    assert_eq!(reply.status, status, "{reply:?}");
    assert_eq!(code(reply), s(error), "{reply:?}");
    assert_eq!(message(reply), s(text));
    assert_eq!(
        data(reply),
        Value::map([("status", Value::Int(i64::from(status)))])
    );
}

/// A part with one key, for a screen a test lists.
struct Part;

impl ScreenPartBuilder for Part {
    fn build(
        &self,
        item: &str,
        _: &BTreeMap<String, String>,
    ) -> Result<IndexMap<String, Value>, ExtError> {
        Ok(IndexMap::from([("built".to_owned(), s(item))]))
    }
}

/// The themes' builders: only `card`, [`Part`].
fn card_builder(setup: &Setup) {
    setup.world.builders.answers.borrow_mut().push((
        BuilderFamily::Theme,
        vec![("card".to_owned(), BuilderEntry::Callable(Rc::new(Part)))],
    ));
}

#[test]
fn unknown_screen_is_400_before_the_write() {
    let setup = Setup::new();
    let mut unknown = plugin_body();
    if let Value::Map(map) = &mut unknown {
        map.insert("screen".into(), s("nope"));
    }

    for route in [PLUGINS_UPDATE, PLUGINS_DELETE] {
        let reply = setup.post(route, unknown.clone());
        assert_text_error(
            &reply,
            400,
            "plugin_screen_invalid",
            "Invalid parameter(s): screen",
        );
    }
    let reply = setup.post(
        THEMES_DELETE,
        body(&[("stylesheet", s("old")), ("screen", s("nope"))]),
    );
    assert_text_error(
        &reply,
        400,
        "theme_screen_invalid",
        "Invalid parameter(s): screen",
    );
    // Nothing ran: no write, no update check, no upgrade, no connection, no delete.
    assert!(setup.world.writes.runs.borrow().is_empty());
    assert!(setup.checks().calls.borrow().is_empty());
    assert!(setup.upgrader().calls.borrow().is_empty());
    assert!(setup.fs().calls.borrow().is_empty());
    assert!(setup.plugins().deleted_with.borrow().is_empty());

    // The screen is checked before the areas: with all of them unbound, still 400.
    let unbound = Setup {
        plugins: None,
        themes: None,
        fs: None,
        upgrader: None,
        checks: None,
        ..Setup::new()
    };
    let reply = unbound.post(PLUGINS_UPDATE, unknown.clone());
    assert_eq!(code(&reply), s("plugin_screen_invalid"));
    // And after the capability check.
    let reply = unbound.post_as(PLUGINS_UPDATE, Some(99), unknown);
    assert_eq!(reply.status, 403);
    // A known screen then meets the first unbound area.
    let reply = unbound.post(PLUGINS_UPDATE, plugin_body());
    assert_eq!(reply.status, 501);
    assert_eq!(code(&reply), s("ss_admin_unavailable"));
    assert_eq!(data(&reply).get("area"), Some(&s("plugins")));
}

#[test]
fn update_needs_update_plugins_403() {
    let setup = Setup::new();

    let reply = setup.post_as(PLUGINS_UPDATE, Some(99), plugin_body());
    assert_text_error(
        &reply,
        403,
        "plugin_forbidden",
        "Sorry, you are not allowed to update plugins for this site.",
    );
    let reply = setup.post_as(PLUGINS_UPDATE, None, plugin_body());
    assert_eq!(reply.status, 401);
    assert_eq!(code(&reply), s("rest_not_logged_in"));
    let reply = setup.post_as(PLUGINS_DELETE, Some(99), plugin_body());
    assert_text_error(
        &reply,
        403,
        "plugin_forbidden",
        "Sorry, you are not allowed to delete plugins for this site.",
    );
    let reply = setup.post_as(THEMES_UPDATE, Some(99), theme_body("old"));
    assert_text_error(
        &reply,
        403,
        "theme_update_forbidden",
        "Sorry, you are not allowed to update themes for this site.",
    );
    // Before the builders' filter and anything else.
    assert!(setup.world.builders.calls.borrow().is_empty());
    assert!(setup.upgrader().calls.borrow().is_empty());

    // The path comes next (validate_file(), no area needed).
    let reply = setup.post(
        PLUGINS_UPDATE,
        body(&[("plugin", s("../../wp-config.php"))]),
    );
    assert_text_error(&reply, 400, "plugin_invalid", "Invalid plugin path.");
    let reply = setup.post(PLUGINS_UPDATE, Value::Map(IndexMap::new()));
    assert_eq!(code(&reply), s("rest_missing_callback_param"));
}

#[test]
fn credentials_needed_is_400_with_the_form_heading_level_1() {
    let setup = Setup::new();
    setup.ftp();

    let reply = setup.post(PLUGINS_UPDATE, plugin_body());

    assert_eq!(reply.status, 400, "{reply:?}");
    assert_eq!(code(&reply), s("fs_credentials_required"));
    assert_eq!(
        message(&reply),
        s("Unable to connect to the filesystem. Please confirm your credentials.")
    );
    // Only the status and the form: the Ajax status keys are left out.
    assert_eq!(keys(&data(&reply)), vec!["status", "form"]);
    let form = data(&reply).get("form").cloned().unwrap();
    assert_eq!(form.get("headingLevel"), Some(&Value::Int(1)));
    assert_eq!(form.get("needed"), Some(&Value::Bool(true)));
    assert_eq!(form.get("privateKey"), Some(&s("")));
    // The upgrade stopped at the credentials.
    assert_eq!(
        *setup.upgrader().calls.borrow(),
        vec![format!("upgrade_plugins {PLUGIN}")]
    );

    // A delete asks before it deletes anything.
    let reply = setup.post(PLUGINS_DELETE, plugin_body());
    assert_eq!(code(&reply), s("fs_credentials_required"));
    let form = data(&reply).get("form").cloned().unwrap();
    assert_eq!(form.get("headingLevel"), Some(&Value::Int(1)));
    assert_eq!(form.get("error"), Some(&Value::Null));
    assert!(setup.plugins().deleted_with.borrow().is_empty());
}

#[test]
fn credentials_needed_is_400_with_the_form_heading_level_2_for_themes() {
    let setup = Setup::new();
    setup.ftp();

    for (route, stylesheet) in [(THEMES_UPDATE, "twentytwenty"), (THEMES_DELETE, "old")] {
        let reply = setup.post(route, theme_body(stylesheet));
        assert_eq!(reply.status, 400, "{route}: {reply:?}");
        assert_eq!(code(&reply), s("fs_credentials_required"));
        assert_eq!(keys(&data(&reply)), vec!["status", "form"]);
        let form = data(&reply).get("form").cloned().unwrap();
        assert_eq!(form.get("headingLevel"), Some(&Value::Int(2)), "{route}");
    }
    assert!(setup.themes().deleted_with.borrow().is_empty());
}

#[test]
fn up_to_date_is_400() {
    let setup = Setup::new();
    setup
        .upgrader()
        .outcome
        .borrow_mut()
        .items
        .insert(PLUGIN.into(), ItemOutcome::UpToDate);

    let reply = setup.post(PLUGINS_UPDATE, plugin_body());
    assert_text_error(
        &reply,
        400,
        "up_to_date",
        "The plugin is at the latest version.",
    );

    setup
        .upgrader()
        .outcome
        .borrow_mut()
        .items
        .insert("old".into(), ItemOutcome::UpToDate);
    let reply = setup.post(THEMES_UPDATE, theme_body("old"));
    assert_text_error(
        &reply,
        400,
        "up_to_date",
        "The theme is at the latest version.",
    );

    // An item that failed with nothing to tell: the unknown failure.
    setup
        .upgrader()
        .outcome
        .borrow_mut()
        .items
        .insert(PLUGIN.into(), ItemOutcome::Failed);
    let reply = setup.post(PLUGINS_UPDATE, plugin_body());
    assert_text_error(&reply, 500, "plugin_update_failed", "Plugin update failed.");
}

#[test]
fn update_success_merges_the_plugins_part() {
    let setup = Setup::new();
    setup.upgrader().outcome.borrow_mut().items.insert(
        PLUGIN.into(),
        ItemOutcome::Updated {
            destination_name: "hello".into(),
        },
    );
    let plugins = setup.plugins.clone().unwrap();
    *setup.upgrader().on_upgrade.borrow_mut() = Some(Box::new(move || {
        plugins.plugins.borrow_mut()[0].version = "1.1".into();
    }));

    let reply = setup.post(PLUGINS_UPDATE, plugin_body());

    assert_eq!(reply.status, 200, "{reply:?}");
    assert_eq!(
        keys(&reply.body),
        vec![
            "plugin",
            "slug",
            "pluginName",
            "oldVersion",
            "newVersion",
            "row",
            "views",
            "counts",
            "menuCounts",
            "title"
        ]
    );
    assert_eq!(reply.body.get("plugin"), Some(&s(PLUGIN)));
    assert_eq!(reply.body.get("slug"), Some(&s("hello")));
    assert_eq!(reply.body.get("pluginName"), Some(&s("Hello")));
    assert_eq!(reply.body.get("oldVersion"), Some(&s("Version 1.0")));
    assert_eq!(reply.body.get("newVersion"), Some(&s("Version 1.1")));
    assert_eq!(
        reply.body.get("row").and_then(|row| row.get("file")),
        Some(&s(PLUGIN))
    );
    assert_eq!(reply.body.get("title"), Some(&s("Plugins")));
    // The update check ran before the upgrade, inside one recorded write.
    assert_eq!(setup.checks().calls.borrow()[0], "check_plugins");
    assert_eq!(
        *setup.upgrader().calls.borrow(),
        vec![format!("upgrade_plugins {PLUGIN}")]
    );
    assert_eq!(
        *setup.world.writes.runs.borrow(),
        vec![("plugin".to_owned(), true)]
    );
    // The new version read from the plugin's folder.
    assert!(
        setup
            .plugins()
            .calls
            .borrow()
            .contains(&"in_folder /hello".to_owned())
    );
}

#[test]
fn theme_update_answers_the_raw_versions_with_the_screens_part() {
    let setup = Setup::new();
    card_builder(&setup);
    setup.upgrader().outcome.borrow_mut().items.insert(
        "old".into(),
        ItemOutcome::Updated {
            destination_name: "old".into(),
        },
    );
    let themes = setup.themes.clone().unwrap();
    *setup.upgrader().on_upgrade.borrow_mut() = Some(Box::new(move || {
        themes.themes.borrow_mut()[1].version = "2.1".into();
    }));
    // The update check runs only when none is stored.
    *setup.checks().themes.borrow_mut() = Some(PhpValue::Bool(true));

    let reply = setup.post(
        THEMES_UPDATE,
        body(&[("stylesheet", s("old")), ("screen", s("card"))]),
    );

    assert_eq!(reply.status, 200, "{reply:?}");
    assert_eq!(
        reply.body,
        Value::map([
            ("slug", s("old")),
            ("themeName", s("Old")),
            ("oldVersion", s("2.0")),
            ("newVersion", s("2.1")),
            ("built", s("old")),
        ])
    );
    assert!(setup.checks().calls.borrow().is_empty());
    assert_eq!(
        *setup.world.writes.runs.borrow(),
        vec![("theme".to_owned(), true)]
    );
}

#[test]
fn delete_active_plugin_is_400() {
    let setup = Setup::new();
    setup.plugins().active.borrow_mut().push(PLUGIN.into());

    let reply = setup.post(PLUGINS_DELETE, plugin_body());

    assert_text_error(
        &reply,
        400,
        "plugin_active",
        "You cannot delete a plugin while it is active on the main site.",
    );
    assert!(setup.fs().calls.borrow().is_empty());
    assert!(setup.plugins().deleted_with.borrow().is_empty());
}

#[test]
fn delete_required_plugin_is_400_after_the_slug_filter() {
    let setup = Setup::new();
    let plugins = setup.plugins();
    // An inactive dependent does not count, and its slugs are not read.
    plugins.install("idle/idle.php", "Idle");
    plugins.plugins.borrow_mut()[1].requires_plugins = vec!["IDLE-NEEDS".into()];
    // The active one names `hello` only through the filter.
    plugins.install("child/child.php", "Child");
    plugins.plugins.borrow_mut()[2].requires_plugins = vec![" HELLO ".into()];
    plugins.active.borrow_mut().push("child/child.php".into());
    setup
        .world
        .hooks
        .answers
        .borrow_mut()
        .insert("wp_plugin_dependencies_slug".into(), s("hello"));

    let reply = setup.post(PLUGINS_DELETE, plugin_body());

    assert_text_error(
        &reply,
        400,
        "plugin_required",
        "You cannot delete this plugin as other plugins require it.",
    );
    assert_eq!(
        setup.world.hooks.args_of("wp_plugin_dependencies_slug"),
        vec![vec![s("HELLO")]]
    );
    assert!(setup.fs().calls.borrow().is_empty());

    // Without the filter's answer, `HELLO` is no slug: nothing requires it.
    setup.world.hooks.answers.borrow_mut().clear();
    let reply = setup.post(PLUGINS_DELETE, plugin_body());
    assert_eq!(reply.status, 200, "{reply:?}");
}

#[test]
fn delete_direct_filesystem_failure_is_500_unable_to_connect() {
    let setup = Setup::new();
    *setup.fs().connect_error.borrow_mut() = Some(Some(FsError {
        code: "fs_unavailable".into(),
        message: "Could not access filesystem.".into(),
    }));

    let reply = setup.post(PLUGINS_DELETE, plugin_body());
    assert_text_error(
        &reply,
        500,
        "unable_to_connect_to_filesystem",
        "Could not access filesystem.",
    );
    assert!(setup.plugins().deleted_with.borrow().is_empty());

    // A plain `false`: the fallback text.
    *setup.fs().connect_error.borrow_mut() = Some(None);
    let reply = setup.post(THEMES_DELETE, theme_body("old"));
    assert_text_error(
        &reply,
        500,
        "unable_to_connect_to_filesystem",
        "Unable to connect to the filesystem. Please confirm your credentials.",
    );
    assert!(setup.themes().deleted_with.borrow().is_empty());
}

#[test]
fn delete_passes_resolved_credentials_to_the_port() {
    let setup = Setup::new();
    setup.ftp();

    let reply = setup.post(
        PLUGINS_DELETE,
        body(&[
            ("plugin", s(PLUGIN)),
            ("credentials", credentials(PASSWORD)),
        ]),
    );

    assert_eq!(reply.status, 200, "{reply:?}");
    assert_eq!(
        keys(&reply.body)[..3],
        [
            "plugin".to_owned(),
            "slug".to_owned(),
            "pluginName".to_owned()
        ]
    );
    assert_eq!(reply.body.get("slug"), Some(&s("hello")));
    assert_eq!(reply.body.get("pluginName"), Some(&s("Hello")));
    let deleted = setup.plugins().deleted_with.borrow();
    let Resolved::Credentials(given) = &deleted[0] else {
        panic!("credentials: {:?}", deleted[0]);
    };
    assert_eq!(given.hostname, "ftp.example.com");
    assert_eq!(given.username, "deployer");
    assert_eq!(given.password.as_str(), PASSWORD);
    // Connected with them first.
    assert!(matches!(
        setup.fs().connected_with.borrow()[0],
        Resolved::Credentials(_)
    ));
    // The classic form's address, as request_filesystem_credentials() is given it.
    assert_eq!(
        setup.world.hooks.args_of("request_filesystem_credentials")[0][1],
        s(
            "plugins.php?action=delete-selected&verify-delete=1&checked[]=hello/hello.php&_wpnonce=nonce-bulk-plugins"
        )
    );

    // A theme's delete: its own address, and the answer.
    let reply = setup.post(
        THEMES_DELETE,
        body(&[
            ("stylesheet", s("old")),
            ("credentials", credentials(PASSWORD)),
        ]),
    );
    assert_eq!(reply.status, 200, "{reply:?}");
    assert_eq!(reply.body.get("slug"), Some(&s("old")));
    assert_eq!(reply.body.get("themeName"), Some(&s("Old")));
    assert!(matches!(
        setup.themes().deleted_with.borrow()[0],
        Resolved::Credentials(_)
    ));
    assert_eq!(
        setup.world.hooks.args_of("request_filesystem_credentials")[1][1],
        s("themes.php?action=delete&stylesheet=old&_wpnonce=nonce-delete-theme_old")
    );
}

#[test]
fn delete_credentials_the_port_refuses_ask_again() {
    let setup = Setup::new();
    setup.ftp();
    *setup.plugins().delete_outcome.borrow_mut() = Some(DeleteOutcome::CredentialsNeeded);

    let reply = setup.post(
        PLUGINS_DELETE,
        body(&[
            ("plugin", s(PLUGIN)),
            ("credentials", credentials(PASSWORD)),
        ]),
    );

    assert_eq!(reply.status, 400, "{reply:?}");
    assert_eq!(code(&reply), s("fs_credentials_required"));
    let form = data(&reply).get("form").cloned().unwrap();
    assert_eq!(
        form.get("error"),
        Some(&s(
            "<strong>Error:</strong> Could not connect to the server. Please verify the settings are correct."
        ))
    );

    *setup.plugins().delete_outcome.borrow_mut() = Some(DeleteOutcome::Failed);
    let reply = setup.post(
        PLUGINS_DELETE,
        body(&[
            ("plugin", s(PLUGIN)),
            ("credentials", credentials(PASSWORD)),
        ]),
    );
    assert_text_error(
        &reply,
        500,
        "plugin_delete_failed",
        "Plugin could not be deleted.",
    );
}

#[test]
fn errors_never_carry_the_password() {
    let setup = Setup::new();
    setup.ftp();
    setup.fs().constants.borrow_mut().ftp_pass = Some(Secret::new(FTP_PASS.into()));
    let leaks = |reply: &AdminReply| {
        let printed = format!("{reply:?}");
        printed.contains(PASSWORD) || printed.contains(FTP_PASS)
    };
    let with_credentials =
        |item: (&str, &str)| body(&[(item.0, s(item.1)), ("credentials", credentials(PASSWORD))]);

    // A connection that fails: the retry form's error.
    *setup.fs().connect_error.borrow_mut() = Some(Some(FsError {
        code: "fs_error".into(),
        message: format!("Login failed with {PASSWORD} and {FTP_PASS}."),
    }));
    let reply = setup.post(PLUGINS_DELETE, with_credentials(("plugin", PLUGIN)));
    assert_eq!(code(&reply), s("fs_credentials_required"));
    assert!(!leaks(&reply), "{reply:?}");
    let reply = setup.post(THEMES_DELETE, with_credentials(("stylesheet", "old")));
    assert_eq!(code(&reply), s("fs_credentials_required"));
    assert!(!leaks(&reply), "{reply:?}");
    *setup.fs().connect_error.borrow_mut() = None;

    // The delete's own error.
    *setup.plugins().delete_outcome.borrow_mut() = Some(DeleteOutcome::Error(PluginError {
        code: "could_not_remove_plugin".into(),
        message: format!("Could not fully remove the plugin as {PASSWORD}."),
        data: PhpValue::Null,
    }));
    let reply = setup.post(PLUGINS_DELETE, with_credentials(("plugin", PLUGIN)));
    assert_eq!(reply.status, 500);
    assert_eq!(code(&reply), s("could_not_remove_plugin"));
    assert_eq!(message(&reply), s("Could not fully remove the plugin as ."));
    assert!(!leaks(&reply), "{reply:?}");

    // An upgrader error the skin kept.
    setup
        .upgrader()
        .skin_errors
        .borrow_mut()
        .push(UpgraderError {
            code: "download_failed".into(),
            message: format!("Download failed for {PASSWORD}."),
            data: PhpValue::Str(format!("ftp://deployer:{FTP_PASS}@host").into_bytes()),
        });
    setup
        .upgrader()
        .outcome
        .borrow_mut()
        .items
        .insert(PLUGIN.into(), ItemOutcome::Failed);
    let reply = setup.post(PLUGINS_UPDATE, with_credentials(("plugin", PLUGIN)));
    assert_eq!(code(&reply), s("download_failed"));
    assert!(!leaks(&reply), "{reply:?}");

    // A refused argument names the field, never its value.
    let reply = setup.post(
        PLUGINS_UPDATE,
        body(&[
            ("plugin", s(PLUGIN)),
            (
                "credentials",
                Value::map([("password", s(PASSWORD)), ("secret", s(PASSWORD))]),
            ),
        ]),
    );
    assert_eq!(code(&reply), s("rest_invalid_param"));
    assert_eq!(
        data(&reply)
            .get("params")
            .and_then(|params| params.get("credentials")),
        Some(&s("secret is not a valid property of Object."))
    );
    // `rest_additional_properties_forbidden` carries no data.
    assert_eq!(
        data(&reply)
            .get("details")
            .and_then(|d| d.get("credentials"))
            .and_then(|d| d.get("data")),
        Some(&Value::Null)
    );
    assert!(!leaks(&reply), "{reply:?}");
    let reply = setup.post(
        PLUGINS_UPDATE,
        body(&[
            ("plugin", s(PLUGIN)),
            ("credentials", Value::map([("password", Value::Int(5))])),
        ]),
    );
    assert_eq!(
        data(&reply)
            .get("params")
            .and_then(|params| params.get("credentials")),
        Some(&s("credentials[password] is not of type string."))
    );
    // `rest_invalid_type` names the nested param.
    assert_eq!(
        data(&reply)
            .get("details")
            .and_then(|d| d.get("credentials"))
            .and_then(|d| d.get("data")),
        Some(&Value::map([("param", s("credentials[password]"))]))
    );
}

#[test]
fn theme_delete_refuses_active_and_parent() {
    let setup = Setup::new();
    let themes = setup.themes();
    themes.install("child", "Child", false);
    themes.themes.borrow_mut()[2].parent = Some("old".into());
    *themes.active.borrow_mut() = "child".into();

    let reply = setup.post(THEMES_DELETE, theme_body("child"));
    assert_text_error(
        &reply,
        400,
        "theme_delete_active",
        "You cannot delete a theme while it is active on the main site.",
    );
    let reply = setup.post(THEMES_DELETE, theme_body("old"));
    assert_text_error(
        &reply,
        400,
        "theme_delete_active_parent",
        "You cannot delete a theme while it has an active child theme.",
    );
    // A theme that does not exist, or a path that leaves the themes.
    for stylesheet in ["gone", "twentytwenty/../x"] {
        let reply = setup.post(THEMES_DELETE, theme_body(stylesheet));
        assert_text_error(
            &reply,
            400,
            "theme_not_found",
            "The requested theme does not exist.",
        );
    }
    assert!(setup.fs().calls.borrow().is_empty());
    assert!(themes.deleted_with.borrow().is_empty());

    // On a multisite, no theme is deleted here.
    let mut world = World::new();
    world.multisite = true;
    world.identity.grant(USER, "delete_themes");
    let multisite = Setup {
        world: Rc::new(world),
        ..Setup::new()
    };
    let reply = multisite.post(THEMES_DELETE, theme_body("old"));
    assert_text_error(
        &reply,
        403,
        "theme_delete_multisite",
        "Sorry, you are not allowed to delete themes on this site.",
    );
}

#[test]
fn unbound_upgrader_is_501_upgrader_after_the_capability_check() {
    let setup = Setup {
        upgrader: None,
        ..Setup::new()
    };

    // Without the capability: 403, whatever is bound.
    let reply = setup.post_as(PLUGINS_UPDATE, Some(99), plugin_body());
    assert_eq!(reply.status, 403);
    let reply = setup.post_as(THEMES_UPDATE, Some(99), theme_body("old"));
    assert_eq!(reply.status, 403);

    // With it: the plugins and updates areas are bound, the upgrader is not.
    for (route, item) in [
        (PLUGINS_UPDATE, plugin_body()),
        (THEMES_UPDATE, theme_body("old")),
    ] {
        let reply = setup.post(route, item);
        assert_eq!(reply.status, 501, "{route}: {reply:?}");
        assert_eq!(code(&reply), s("ss_admin_unavailable"));
        assert_eq!(data(&reply).get("area"), Some(&s("upgrader")));
    }
    // Before anything changed: no update check ran.
    assert!(setup.checks().calls.borrow().is_empty());

    // The table's order: updates before the upgrader.
    let setup = Setup {
        upgrader: None,
        checks: None,
        ..Setup::new()
    };
    let reply = setup.post(PLUGINS_UPDATE, plugin_body());
    assert_eq!(data(&reply).get("area"), Some(&s("updates")));
    // And the filesystem for a delete.
    let setup = Setup {
        fs: None,
        ..Setup::new()
    };
    let reply = setup.post(PLUGINS_DELETE, plugin_body());
    assert_eq!(data(&reply).get("area"), Some(&s("filesystem")));
    assert!(
        setup
            .world
            .hooks
            .args_of("request_filesystem_credentials")
            .is_empty()
    );
}
