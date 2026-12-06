//! `POST plugins/auto-updates` (operation `ss-admin-api/plugins-auto-updates`) and `POST themes/auto-updates` (plain):
//! the auto-updates toggle, as `wp_ajax_toggle_auto_updates()` runs it.

mod support;

use std::collections::BTreeMap;
use std::rc::Rc;

use speedyspec_admin::{MemoryPageRegistry, MemoryRouteRegistry};
use speedyspec_admin_contracts::{AdminCall, AdminReply, RouteHandler, RouteName, RouteRegistry};
use speedyspec_admin_extensions::{
    ExtensionPortsFactory, KsesList, PLUGINS_AUTO_UPDATES, THEMES_AUTO_UPDATES,
    extensions_operations, extensions_registrar,
};
use speedyspec_operation_contracts::{Kind, Value};
use speedyspec_php_serialize::{PhpKey, PhpValue};
use speedyspec_rest_contracts::RestMethod;
use speedyspec_wp_hooks_contracts::{HookValue, Key};

use support::{FakeAutoUpdates, FakePlugins, FakeThemes, FakeUpdateChecks, World, hook_list, s};

/// What `FakeAutoUpdates::message()` answers.
const MESSAGE: &str = "Automatic update scheduled in 3 hours.";

struct Setup {
    world: Rc<World>,
    plugins: Option<Rc<FakePlugins>>,
    themes: Option<Rc<FakeThemes>>,
    auto_updates: Option<Rc<FakeAutoUpdates>>,
    update_checks: Option<Rc<FakeUpdateChecks>>,
}

impl Setup {
    /// User 1 may update plugins and themes; `a/a.php` to `c/c.php` and the themes `one` to `three` installed;
    /// `plugins`, `themes` and `updates` (auto-updates on, no update pending) bound.
    fn new() -> Setup {
        Setup::with(World::new())
    }

    fn with(world: World) -> Setup {
        for cap in ["update_plugins", "update_themes"] {
            world.identity.grant(1, cap);
        }
        let plugins = FakePlugins::default();
        for name in ["a", "b", "c"] {
            plugins.install(&format!("{name}/{name}.php"), &name.to_uppercase());
        }
        let themes = FakeThemes::default();
        for name in ["one", "two", "three"] {
            themes.install(name, &name.to_uppercase(), false);
        }
        Setup {
            world: Rc::new(world),
            plugins: Some(Rc::new(plugins)),
            themes: Some(Rc::new(themes)),
            auto_updates: Some(Rc::new(FakeAutoUpdates { enabled: true })),
            update_checks: Some(Rc::new(FakeUpdateChecks::default())),
        }
    }

    fn multisite() -> Setup {
        let mut world = World::new();
        world.multisite = true;
        Setup::with(world)
    }

    fn themes(&self) -> &FakeThemes {
        self.themes.as_deref().expect("themes bound")
    }

    fn factory(&self) -> ExtensionPortsFactory {
        let world = self.world.clone();
        let plugins = self.plugins.clone();
        let themes = self.themes.clone();
        let auto_updates = self.auto_updates.clone();
        let update_checks = self.update_checks.clone();
        Rc::new(move || {
            let mut ports = world.ports();
            ports.plugins = plugins.clone().map(|p| p as _);
            ports.themes = themes.clone().map(|t| t as _);
            ports.auto_updates = auto_updates.clone().map(|a| a as _);
            ports.update_checks = update_checks.clone().map(|u| u as _);
            ports
        })
    }

    fn call(name: &str, user: Option<u64>, body: Value) -> AdminCall {
        AdminCall {
            route: RouteName::new(name).unwrap(),
            method: RestMethod::Post,
            path_params: BTreeMap::new(),
            query: BTreeMap::new(),
            body,
            user,
            headers: BTreeMap::new(),
            raw_body: Vec::new(),
        }
    }

    /// `POST plugins/auto-updates` with `body`, as `user`, through the operation the registrar names.
    fn plugin_as(&self, user: Option<u64>, body: Value) -> AdminReply {
        let routes = MemoryRouteRegistry::new();
        extensions_registrar(self.factory())(&MemoryPageRegistry::new(), &routes);
        let registered = routes
            .routes()
            .into_iter()
            .find(|r| r.name.as_str() == PLUGINS_AUTO_UPDATES)
            .expect("the route is registered");
        assert_eq!(registered.route, "/plugins/auto-updates");
        assert_eq!(registered.methods, vec![RestMethod::Post]);
        assert_eq!(registered.hooks, vec!["all_plugins".to_owned()]);
        let RouteHandler::Operation(name) = registered.handler else {
            panic!("an operation route");
        };
        let operation = extensions_operations(self.factory())
            .into_iter()
            .find(|o| o.spec.name.as_str() == name)
            .expect("the operation");
        assert_eq!(operation.spec.kind, Kind::Command);
        assert!(operation.spec.exposed_on("rest"));
        operation
            .handler
            .handle(&Setup::call(PLUGINS_AUTO_UPDATES, user, body))
            .expect("an answer")
    }

    fn plugin(&self, plugin: &str, state: &str) -> AdminReply {
        self.plugin_as(Some(1), body(&[("plugin", s(plugin)), ("state", s(state))]))
    }

    /// `POST themes/auto-updates` with `body`, as `user`, through the plain route.
    fn theme_as(&self, user: Option<u64>, body: Value) -> AdminReply {
        let routes = MemoryRouteRegistry::new();
        extensions_registrar(self.factory())(&MemoryPageRegistry::new(), &routes);
        let registered = routes
            .routes()
            .into_iter()
            .find(|r| r.name.as_str() == THEMES_AUTO_UPDATES)
            .expect("the route is registered");
        assert_eq!(registered.route, "/themes/auto-updates");
        assert_eq!(registered.methods, vec![RestMethod::Post]);
        assert!(registered.hooks.is_empty());
        let RouteHandler::Plain(handler) = registered.handler else {
            panic!("a plain route");
        };
        handler
            .handle(&Setup::call(THEMES_AUTO_UPDATES, user, body))
            .expect("an answer")
    }

    fn theme(&self, stylesheet: &str, state: &str) -> AdminReply {
        self.theme_as(
            Some(1),
            body(&[("stylesheet", s(stylesheet)), ("state", s(state))]),
        )
    }

    fn stored(&self, option: &str, items: HookValue) {
        self.world
            .options
            .values
            .borrow_mut()
            .insert(format!("site:{option}"), items);
    }

    fn option_writes(&self) -> Vec<(String, HookValue, HookValue)> {
        self.world.options.updates.borrow().clone()
    }

    fn fired(&self, hook: &str) -> Vec<Vec<Value>> {
        self.world.hooks.args_of(hook)
    }
}

fn body(entries: &[(&str, Value)]) -> Value {
    Value::map(entries.iter().cloned())
}

fn code(reply: &AdminReply) -> Option<&str> {
    match reply.body.get("code") {
        Some(Value::String(code)) => Some(code),
        _ => None,
    }
}

fn message(reply: &AdminReply) -> Option<&str> {
    match reply.body.get("message") {
        Some(Value::String(message)) => Some(message),
        _ => None,
    }
}

fn data<'a>(reply: &'a AdminReply, key: &str) -> Option<&'a Value> {
    reply.body.get("data").and_then(|d| d.get(key))
}

/// The toggle's answer.
fn state(enabled: bool, next_update: Option<&str>) -> Value {
    body(&[
        ("enabled", Value::Bool(enabled)),
        (
            "text",
            s(if enabled {
                "Disable auto-updates"
            } else {
                "Enable auto-updates"
            }),
        ),
        ("nextUpdate", next_update.map_or(Value::Null, s)),
        (
            "nextUpdateShown",
            Value::Bool(next_update.is_some() && enabled),
        ),
    ])
}

fn items(entries: &[(i64, &str)]) -> HookValue {
    HookValue::Array(
        entries
            .iter()
            .map(|(k, v)| (Key::Int(*k), HookValue::Str((*v).to_owned())))
            .collect(),
    )
}

/// `_wp_admin_inline_markup()`'s list, as the fake helpers record it.
fn inline_markup() -> String {
    format!(
        "{:?}",
        KsesList::Tags(&[
            ("a", &["href"]),
            ("code", &[]),
            ("strong", &[]),
            ("em", &[]),
        ])
    )
}

/// An `update_themes` transient whose `response` lists `stylesheets`.
fn theme_updates(stylesheets: &[&str]) -> PhpValue {
    PhpValue::Object {
        class: "stdClass".into(),
        properties: vec![(
            PhpKey::Str(b"response".to_vec()),
            PhpValue::Array(
                stylesheets
                    .iter()
                    .map(|st| {
                        (
                            PhpKey::Str(st.as_bytes().to_vec()),
                            PhpValue::Array(vec![(
                                PhpKey::Str(b"new_version".to_vec()),
                                PhpValue::Str(b"2.0".to_vec()),
                            )]),
                        )
                    })
                    .collect(),
            ),
        )],
    }
}

// ---- Who may ------------------------------------------------------------------------------------------------------

#[test]
fn auto_updates_disabled_is_403_auto_updates_forbidden() {
    let mut setup = Setup::new();
    setup.auto_updates = Some(Rc::new(FakeAutoUpdates { enabled: false }));
    let reply = setup.plugin("a/a.php", "enable");
    assert_eq!(reply.status, 403, "{reply:?}");
    assert_eq!(code(&reply), Some("auto_updates_forbidden"));
    assert_eq!(
        message(&reply),
        Some("Sorry, you are not allowed to manage plugins automatic updates.")
    );

    // Themes: `theme_forbidden`, its text by the state asked.
    let reply = setup.theme("one", "enable");
    assert_eq!(reply.status, 403, "{reply:?}");
    assert_eq!(code(&reply), Some("theme_forbidden"));
    assert_eq!(
        message(&reply),
        Some("Sorry, you are not allowed to enable themes automatic updates.")
    );
    let reply = setup.theme("one", "disable");
    assert_eq!(
        message(&reply),
        Some("Sorry, you are not allowed to disable themes automatic updates.")
    );
    assert!(setup.world.writes.runs.borrow().is_empty());
    assert!(setup.option_writes().is_empty());
}

#[test]
fn the_capability_comes_first_with_its_own_text() {
    let setup = Setup::with(World::new());
    // Not signed in.
    let reply = setup.plugin_as(
        None,
        body(&[("plugin", s("a/a.php")), ("state", s("enable"))]),
    );
    assert_eq!(reply.status, 401);
    assert_eq!(code(&reply), Some("rest_not_logged_in"));

    // A user without `update_plugins` / `update_themes`: refused before any area, a theme not even looked up.
    let mut setup = Setup::new();
    setup.auto_updates = None;
    setup.plugins = None;
    setup.themes = None;
    let reply = setup.plugin_as(
        Some(2),
        body(&[("plugin", s("a/a.php")), ("state", s("enable"))]),
    );
    assert_eq!(reply.status, 403, "{reply:?}");
    assert_eq!(code(&reply), Some("plugin_forbidden"));
    assert_eq!(
        message(&reply),
        Some("Sorry, you are not allowed to manage plugins automatic updates.")
    );
    let reply = setup.theme_as(
        Some(2),
        body(&[("stylesheet", s("one")), ("state", s("disable"))]),
    );
    assert_eq!(reply.status, 403, "{reply:?}");
    assert_eq!(code(&reply), Some("theme_forbidden"));
    assert_eq!(
        message(&reply),
        Some("Sorry, you are not allowed to disable themes automatic updates.")
    );
}

#[test]
fn arguments_are_checked_as_the_rest_server_does() {
    let setup = Setup::new();
    let reply = setup.plugin_as(Some(1), body(&[("plugin", s("a/a.php"))]));
    assert_eq!(reply.status, 400);
    assert_eq!(code(&reply), Some("rest_missing_callback_param"));
    let reply = setup.theme("one", "on");
    assert_eq!(reply.status, 400);
    assert_eq!(code(&reply), Some("rest_invalid_param"));
    assert_eq!(
        data(&reply, "params").and_then(|p| p.get("state")),
        Some(&s("state is not one of enable and disable."))
    );
    // `rest_not_in_enum` carries no data in the reference.
    assert_eq!(
        data(&reply, "details")
            .and_then(|d| d.get("state"))
            .and_then(|d| d.get("data")),
        Some(&Value::Null)
    );
}

#[test]
fn multisite_is_403_auto_updates_network() {
    let setup = Setup::multisite();
    let reply = setup.plugin("a/a.php", "enable");
    assert_eq!(reply.status, 403, "{reply:?}");
    assert_eq!(code(&reply), Some("auto_updates_network"));
    assert_eq!(
        message(&reply),
        Some("Please connect to your network admin to manage plugins automatic updates.")
    );
    let reply = setup.theme("one", "disable");
    assert_eq!(reply.status, 403, "{reply:?}");
    assert_eq!(code(&reply), Some("theme_forbidden"));
    assert_eq!(
        message(&reply),
        Some("Sorry, you are not allowed to disable themes automatic updates.")
    );
    assert!(setup.option_writes().is_empty());
}

#[test]
fn bad_paths_answer_the_path_errors() {
    let setup = Setup::new();
    let reply = setup.plugin("../../wp-config.php", "enable");
    assert_eq!(reply.status, 400);
    assert_eq!(code(&reply), Some("plugin_invalid"));
    let reply = setup.theme("one/../x", "enable");
    assert_eq!(reply.status, 400);
    assert_eq!(code(&reply), Some("theme_not_found"));
    let reply = setup.theme("missing", "enable");
    assert_eq!(code(&reply), Some("theme_not_found"));
    assert!(setup.world.writes.runs.borrow().is_empty());
}

/// A plugin that is not installed answers `plugin_not_found` before the toggle's `auto_updates_invalid`, as
/// `check_plugin()` runs before `toggle_auto_updates()` in the reference.
#[test]
fn plugin_not_installed_is_plugin_not_found() {
    let setup = Setup::new();
    let reply = setup.plugin("gone/gone.php", "enable");
    assert_eq!(reply.status, 400, "{reply:?}");
    assert_eq!(code(&reply), Some("plugin_not_found"));
    assert!(setup.world.writes.runs.borrow().is_empty());
    assert!(setup.option_writes().is_empty());
}

/// The themes route's 403s come before the `updates` area's update checks (R-ORD): auto-updates off answers
/// `theme_forbidden` with the update checks unbound, and a network answers it with no `updates` port at all.
#[test]
fn theme_forbidden_comes_before_the_update_checks() {
    let mut setup = Setup::new();
    setup.auto_updates = Some(Rc::new(FakeAutoUpdates { enabled: false }));
    setup.update_checks = None;
    let reply = setup.theme("one", "enable");
    assert_eq!(reply.status, 403, "{reply:?}");
    assert_eq!(code(&reply), Some("theme_forbidden"));

    let mut setup = Setup::multisite();
    (setup.auto_updates, setup.update_checks) = (None, None);
    let reply = setup.theme("one", "enable");
    assert_eq!(reply.status, 403, "{reply:?}");
    assert_eq!(code(&reply), Some("theme_forbidden"));
}

#[test]
fn unknown_item_is_400_auto_updates_invalid() {
    // A plugin `all_plugins` leaves out.
    let setup = Setup::new();
    setup.world.hooks.answers.borrow_mut().insert(
        "all_plugins".into(),
        Value::map([("b/b.php", Value::map([("Name", s("B"))]))]),
    );
    let reply = setup.plugin("a/a.php", "enable");
    assert_eq!(reply.status, 400, "{reply:?}");
    assert_eq!(code(&reply), Some("auto_updates_invalid"));
    assert_eq!(
        message(&reply),
        Some("Invalid data. The item does not exist.")
    );
    assert!(setup.option_writes().is_empty());

    // A theme that exists but is not one of wp_get_themes() (it has errors).
    setup.themes().hidden.borrow_mut().push("two".into());
    let reply = setup.theme("two", "enable");
    assert_eq!(reply.status, 400, "{reply:?}");
    assert_eq!(code(&reply), Some("auto_updates_invalid"));
    assert!(setup.option_writes().is_empty());
}

// ---- The toggle -----------------------------------------------------------------------------------------------------

#[test]
fn enable_appends_and_intersects() {
    let setup = Setup::new();
    setup.stored(
        "auto_update_plugins",
        items(&[(0, "gone/gone.php"), (3, "b/b.php")]),
    );
    let reply = setup.plugin("a/a.php", "enable");
    assert_eq!(reply.status, 200, "{reply:?}");
    assert_eq!(reply.body, state(true, Some(MESSAGE)));
    // `all_plugins` with get_plugins(), keyed by file, inside the write.
    let fired = setup.fired("all_plugins");
    assert_eq!(fired.len(), 1);
    let Value::Map(all) = &fired[0][0] else {
        panic!("{fired:?}");
    };
    assert_eq!(
        all.keys().collect::<Vec<_>>(),
        vec!["a/a.php", "b/b.php", "c/c.php"]
    );
    assert_eq!(
        *setup.world.writes.runs.borrow(),
        vec![("plugin".to_owned(), true)]
    );
    // `$items[] = $asset` (the next integer key), array_unique(), then array_intersect() with the installed keys.
    assert_eq!(
        setup.option_writes(),
        vec![(
            "site:auto_update_plugins".to_owned(),
            items(&[(3, "b/b.php"), (4, "a/a.php")]),
            HookValue::Null
        )]
    );

    // Already on: stored again as it is.
    let reply = setup.plugin("a/a.php", "enable");
    assert_eq!(reply.body, state(true, Some(MESSAGE)));
    assert_eq!(
        setup.option_writes()[1].1,
        items(&[(3, "b/b.php"), (4, "a/a.php")])
    );

    // Themes: wp_get_themes(), no hook.
    let setup = Setup::new();
    setup.stored("auto_update_themes", hook_list(&["gone", "two"]));
    let reply = setup.theme("one", "enable");
    assert_eq!(reply.status, 200, "{reply:?}");
    assert_eq!(reply.body, state(true, None));
    assert!(setup.fired("all_plugins").is_empty());
    assert_eq!(
        *setup.world.writes.runs.borrow(),
        vec![("theme".to_owned(), true)]
    );
    assert_eq!(
        setup.option_writes(),
        vec![(
            "site:auto_update_themes".to_owned(),
            items(&[(1, "two"), (2, "one")]),
            HookValue::Null
        )]
    );
}

#[test]
fn disable_removes() {
    let setup = Setup::new();
    setup.stored(
        "auto_update_plugins",
        hook_list(&["a/a.php", "b/b.php", "c/c.php"]),
    );
    let reply = setup.plugin("b/b.php", "disable");
    assert_eq!(reply.status, 200, "{reply:?}");
    assert_eq!(reply.body, state(false, None));
    assert_eq!(
        setup.option_writes(),
        vec![(
            "site:auto_update_plugins".to_owned(),
            items(&[(0, "a/a.php"), (2, "c/c.php")]),
            HookValue::Null
        )]
    );

    // Not on: nothing to remove, still stored (the deleted ones left out).
    let setup = Setup::new();
    setup.stored("auto_update_themes", hook_list(&["gone", "one"]));
    let reply = setup.theme("two", "disable");
    assert_eq!(reply.body, state(false, None));
    assert_eq!(
        setup.option_writes(),
        vec![(
            "site:auto_update_themes".to_owned(),
            items(&[(1, "one")]),
            HookValue::Null
        )]
    );
}

#[test]
fn next_update_only_when_enabled() {
    let setup = Setup::new();
    let reply = setup.plugin("a/a.php", "enable");
    assert_eq!(reply.body.get("nextUpdate"), Some(&s(MESSAGE)));
    assert_eq!(reply.body.get("nextUpdateShown"), Some(&Value::Bool(true)));
    // Through `_wp_admin_inline_markup()`.
    assert_eq!(
        *setup.world.helpers.kses_calls.borrow(),
        vec![(MESSAGE.to_owned(), inline_markup())]
    );

    let setup = Setup::new();
    let reply = setup.plugin("a/a.php", "disable");
    assert_eq!(reply.body.get("nextUpdate"), Some(&Value::Null));
    assert_eq!(reply.body.get("nextUpdateShown"), Some(&Value::Bool(false)));
    assert!(setup.world.helpers.kses_calls.borrow().is_empty());
}

#[test]
fn theme_next_update_needs_a_pending_update() {
    let setup = Setup::new();
    // No transient: no time.
    let reply = setup.theme("one", "enable");
    assert_eq!(reply.body, state(true, None));

    // Another theme's update: no time.
    *setup.update_checks.as_ref().unwrap().themes.borrow_mut() = Some(theme_updates(&["two"]));
    let reply = setup.theme("one", "enable");
    assert_eq!(reply.body, state(true, None));
    assert!(setup.world.helpers.kses_calls.borrow().is_empty());

    // Its own update: the time, through `_wp_admin_inline_markup()`.
    *setup.update_checks.as_ref().unwrap().themes.borrow_mut() =
        Some(theme_updates(&["two", "one"]));
    let reply = setup.theme("one", "enable");
    assert_eq!(reply.body, state(true, Some(MESSAGE)));
    assert_eq!(
        *setup.world.helpers.kses_calls.borrow(),
        vec![(MESSAGE.to_owned(), inline_markup())]
    );

    // Disabled: none, even with an update.
    let reply = setup.theme("one", "disable");
    assert_eq!(reply.body, state(false, None));
}

// ---- Areas ----------------------------------------------------------------------------------------------------------

#[test]
fn unbound_updates_is_501_updates() {
    let mut setup = Setup::new();
    setup.auto_updates = None;
    for reply in [
        setup.plugin("a/a.php", "enable"),
        setup.theme("one", "enable"),
    ] {
        assert_eq!(reply.status, 501, "{reply:?}");
        assert_eq!(code(&reply), Some("ss_admin_unavailable"));
        assert_eq!(data(&reply, "area"), Some(&s("updates")));
    }

    // The themes' answer reads the update checks too.
    let mut setup = Setup::new();
    setup.update_checks = None;
    let reply = setup.theme("one", "enable");
    assert_eq!(reply.status, 501, "{reply:?}");
    assert_eq!(data(&reply, "area"), Some(&s("updates")));
    assert!(setup.option_writes().is_empty());

    // Then the item's area.
    let mut setup = Setup::new();
    setup.plugins = None;
    setup.themes = None;
    let reply = setup.plugin("a/a.php", "enable");
    assert_eq!(reply.status, 501, "{reply:?}");
    assert_eq!(data(&reply, "area"), Some(&s("plugins")));
    let reply = setup.theme("one", "enable");
    assert_eq!(reply.status, 501, "{reply:?}");
    assert_eq!(data(&reply, "area"), Some(&s("themes")));
    assert!(setup.world.writes.runs.borrow().is_empty());
    assert!(setup.option_writes().is_empty());
}
