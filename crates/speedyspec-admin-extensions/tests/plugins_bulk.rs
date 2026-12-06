//! `POST plugins/bulk` (operation `ss-admin-api/plugins-bulk`): the Plugins list's bulk actions, core and plugins'.

mod support;

use std::collections::BTreeMap;
use std::rc::Rc;

use speedyspec_admin::{MemoryPageRegistry, MemoryRouteRegistry};
use speedyspec_admin_contracts::{AdminCall, AdminReply, RouteHandler, RouteName, RouteRegistry};
use speedyspec_admin_extensions::{
    ExtensionPortsFactory, GuardContext, GuardEnding, PLUGINS_BULK, extensions_operations,
    extensions_registrar,
};
use speedyspec_operation_contracts::{Kind, Value};
use speedyspec_rest_contracts::RestMethod;
use speedyspec_wp_hooks_contracts::{HookValue, Key};

use support::{
    BulkHandler, FakeAutoUpdates, FakeClassic, FakeNonces, FakePlugins, FakeScreens, World,
    hook_list, s,
};

const HOOK: &str = "handle_bulk_actions-plugins";

struct Setup {
    world: Rc<World>,
    plugins: Option<Rc<FakePlugins>>,
    classic: Rc<FakeClassic>,
    screen: bool,
    auto_updates: Option<Rc<FakeAutoUpdates>>,
    nonces: Option<Rc<FakeNonces>>,
}

impl Setup {
    /// An administrator (user 1) who may do every core bulk action; `a/a.php` to `d/d.php` installed; `plugins`,
    /// `screen`, `updates` (auto-updates on) and `nonces` bound.
    fn new() -> Setup {
        let mut world = World::new();
        for cap in [
            "activate_plugins",
            "activate_plugin",
            "deactivate_plugins",
            "deactivate_plugin",
            "update_plugins",
        ] {
            world.identity.grant(1, cap);
        }
        let plugins = FakePlugins::default();
        for name in ["a", "b", "c", "d"] {
            plugins.install(&format!("{name}/{name}.php"), &name.to_uppercase());
        }
        let classic = Rc::new(FakeClassic::new(world.hooks.clone()));
        world.classic = Some(classic.clone());
        Setup {
            world: Rc::new(world),
            plugins: Some(Rc::new(plugins)),
            classic,
            screen: true,
            auto_updates: Some(Rc::new(FakeAutoUpdates { enabled: true })),
            nonces: Some(Rc::new(FakeNonces::default())),
        }
    }

    fn plugins(&self) -> &FakePlugins {
        self.plugins.as_deref().expect("plugins bound")
    }

    fn factory(&self) -> ExtensionPortsFactory {
        let world = self.world.clone();
        let plugins = self.plugins.clone();
        let screen = self.screen;
        let auto_updates = self.auto_updates.clone();
        let nonces = self.nonces.clone();
        Rc::new(move || {
            let mut ports = world.ports();
            ports.plugins = plugins.clone().map(|p| p as _);
            ports.screens = screen.then(|| Rc::new(FakeScreens) as _);
            ports.auto_updates = auto_updates.clone().map(|a| a as _);
            ports.nonces = nonces.clone().map(|n| n as _);
            ports
        })
    }

    /// `POST plugins/bulk` with `body`, as `user`, through the operation the registrar names.
    fn bulk_as(&self, user: Option<u64>, body: Value) -> AdminReply {
        let routes = MemoryRouteRegistry::new();
        extensions_registrar(self.factory())(&MemoryPageRegistry::new(), &routes);
        let registered = routes
            .routes()
            .into_iter()
            .find(|r| r.name.as_str() == PLUGINS_BULK)
            .expect("the route is registered");
        assert_eq!(registered.route, "/plugins/bulk");
        assert_eq!(registered.methods, vec![RestMethod::Post]);
        assert_eq!(
            registered.hooks,
            vec!["all_plugins".to_owned(), HOOK.to_owned()]
        );
        let RouteHandler::Operation(name) = registered.handler else {
            panic!("an operation route");
        };
        let operation = extensions_operations(self.factory())
            .into_iter()
            .find(|o| o.spec.name.as_str() == name)
            .expect("the operation");
        assert_eq!(operation.spec.kind, Kind::Command);
        assert!(operation.spec.exposed_on("rest"));
        let call = AdminCall {
            route: RouteName::new(PLUGINS_BULK).unwrap(),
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

    fn bulk(&self, action: &str, plugins: &[&str]) -> AdminReply {
        self.bulk_as(Some(1), bulk_body(action, plugins))
    }

    fn handlers(&self, handlers: Vec<BulkHandler>) {
        *self.world.bulk.handlers.borrow_mut() = handlers;
    }

    fn fired(&self, hook: &str) -> Vec<Vec<Value>> {
        self.world.hooks.args_of(hook)
    }

    fn option_writes(&self) -> Vec<(String, HookValue, HookValue)> {
        self.world.options.updates.borrow().clone()
    }
}

fn body(entries: &[(&str, Value)]) -> Value {
    Value::map(entries.iter().cloned())
}

fn list(items: &[&str]) -> Value {
    Value::List(items.iter().map(|i| s(i)).collect())
}

fn bulk_body(action: &str, plugins: &[&str]) -> Value {
    body(&[("action", s(action)), ("plugins", list(plugins))])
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

fn target(redirect: &str) -> Value {
    body(&[("redirect", s(redirect)), ("location", Value::Null)])
}

const LIST: &str = "plugins.php?plugin_status=all&paged=1&s=";

// ---- Who may, and which plugins -----------------------------------------------------------------------------------

#[test]
fn per_plugin_actions_are_400() {
    let setup = Setup::new();
    for action in ["update-selected", "delete-selected"] {
        let reply = setup.bulk(action, &["a/a.php"]);
        assert_eq!(reply.status, 400, "{action}: {reply:?}");
        assert_eq!(code(&reply), Some("plugin_bulk_per_plugin"));
        assert_eq!(message(&reply), Some("Invalid parameter(s): action"));
    }
    assert!(setup.world.writes.runs.borrow().is_empty());
    assert!(setup.fired(HOOK).is_empty());
    assert!(
        setup
            .plugins()
            .calls
            .borrow()
            .iter()
            .all(|c| !c.starts_with("activate") && !c.starts_with("deactivate"))
    );
}

#[test]
fn every_path_is_checked_first() {
    let setup = Setup::new();
    // One bad path refuses the whole selection, before anything runs (classic skipped it).
    for action in [
        "activate-selected",
        "deactivate-selected",
        "mine",
        "update-selected",
    ] {
        let reply = setup.bulk(action, &["a/a.php", "../../wp-config.php"]);
        assert_eq!(reply.status, 400, "{action}: {reply:?}");
        assert_eq!(code(&reply), Some("plugin_invalid"));
        assert_eq!(message(&reply), Some("Invalid plugin path."));

        let reply = setup.bulk(action, &["a/a.php", "gone/gone.php"]);
        assert_eq!(reply.status, 400, "{action}: {reply:?}");
        assert_eq!(code(&reply), Some("plugin_not_found"));
    }
    assert!(setup.world.writes.runs.borrow().is_empty());
    assert!(setup.fired(HOOK).is_empty());
    assert!(setup.classic.entered.borrow().is_empty());

    // An item that is not a string is refused as the REST server refuses it.
    let reply = setup.bulk_as(
        Some(1),
        body(&[
            ("action", s("activate-selected")),
            ("plugins", Value::List(vec![s("a/a.php"), Value::Int(3)])),
        ]),
    );
    assert_eq!(reply.status, 400);
    assert_eq!(code(&reply), Some("rest_invalid_param"));
    // The item's error names the nested param, as `rest_validate_array_value_from_schema()` does.
    let detail = data(&reply, "details").and_then(|d| d.get("plugins"));
    assert_eq!(
        detail.and_then(|d| d.get("message")),
        Some(&s("plugins[1] is not of type string."))
    );
    assert_eq!(
        detail.and_then(|d| d.get("data")),
        Some(&Value::map([("param", s("plugins[1]"))]))
    );
}

#[test]
fn bulk_checks_who_may_before_the_paths() {
    let setup = Setup::new();
    let reply = setup.bulk_as(None, bulk_body("activate-selected", &["../x.php"]));
    assert_eq!(reply.status, 401);
    assert_eq!(code(&reply), Some("rest_not_logged_in"));

    let reply = setup.bulk_as(Some(2), bulk_body("mine", &["../x.php"]));
    assert_eq!(reply.status, 403);
    assert_eq!(
        message(&reply),
        Some("Sorry, you are not allowed to manage plugins for this site.")
    );

    setup.world.identity.grant(2, "activate_plugins");
    let reply = setup.bulk_as(Some(2), bulk_body("deactivate-selected", &["../x.php"]));
    assert_eq!(reply.status, 403);
    assert_eq!(code(&reply), Some("plugin_forbidden"));
    assert_eq!(
        message(&reply),
        Some("Sorry, you are not allowed to deactivate plugins for this site.")
    );

    let reply = setup.bulk_as(Some(2), bulk_body("enable-auto-update-selected", &[]));
    assert_eq!(reply.status, 403);
    assert_eq!(code(&reply), Some("plugin_forbidden"));
    assert_eq!(
        message(&reply),
        Some("Sorry, you are not allowed to manage plugins automatic updates.")
    );

    let reply = setup.bulk_as(Some(1), body(&[("plugins", list(&[]))]));
    assert_eq!(reply.status, 400);
    assert_eq!(code(&reply), Some("rest_missing_callback_param"));
}

// ---- activate-selected, deactivate-selected -----------------------------------------------------------------------

#[test]
fn activate_selected_skips_active_and_stops_at_fatal() {
    let setup = Setup::new();
    setup.plugins().active.borrow_mut().push("a/a.php".into());
    setup
        .plugins()
        .fatal_for
        .borrow_mut()
        .push("c/c.php".into());
    let reply = setup.bulk_as(
        Some(1),
        body(&[
            ("action", s("activate-selected")),
            (
                "plugins",
                list(&["a/a.php", "b/b.php", "c/c.php", "d/d.php"]),
            ),
            ("list", body(&[("plugin_status", s("inactive"))])),
        ]),
    );
    assert_eq!(reply.status, 500, "{reply:?}");
    assert_eq!(code(&reply), Some("plugin_activation_fatal"));
    assert_eq!(
        message(&reply),
        Some("Plugin could not be activated because it triggered a fatal error.")
    );
    // As activate_plugins() builds it: no list query.
    assert_eq!(
        data(&reply, "redirect"),
        Some(&s(
            "plugins.php?error=true&plugin=c/c.php&_error_nonce=nonce-plugin-activation-error_c/c.php"
        ))
    );
    // `a` was active: skipped. `b` activated and stays active; `d` never ran.
    assert_eq!(
        *setup.plugins().calls.borrow(),
        vec!["activate b/b.php false", "activate c/c.php false"]
    );
    assert!(setup.plugins().active.borrow().contains(&"b/b.php".into()));
    assert_eq!(
        *setup.world.guard.runs.borrow(),
        vec![
            GuardContext::ActivateSelected,
            GuardContext::ActivateSelected
        ]
    );
    // Stopped before `recently_activated` changed.
    assert!(setup.option_writes().is_empty());
    // The fatal error is armed until the server echoes it.
    assert_eq!(
        setup.world.guard.armed.borrow().last(),
        Some(&(reply.status, reply.body.clone()))
    );
}

#[test]
fn activate_selected_activates_and_forgets_them_as_recent() {
    // `c` is forgotten too: classic forgets every plugin it tried.
    let setup = Setup::new();
    setup.world.options.values.borrow_mut().insert(
        "recently_activated".into(),
        HookValue::Array(vec![
            (Key::Str("b/b.php".into()), HookValue::Int(1)),
            (Key::Str("z/z.php".into()), HookValue::Int(2)),
        ]),
    );
    // A plain error of one activation is ignored, as classic ignores it.
    setup.plugins().fails_for.borrow_mut().push((
        "c/c.php".into(),
        speedyspec_wp_plugins_contracts::PluginError {
            code: "plugin_wp_incompatible".into(),
            message: "Requires a newer WordPress.".into(),
            data: speedyspec_php_serialize::PhpValue::Null,
        },
    ));
    let reply = setup.bulk("activate-selected", &["b/b.php", "c/c.php"]);
    assert_eq!(reply.status, 200, "{reply:?}");
    assert_eq!(
        reply.body,
        target("plugins.php?activate-multi=true&plugin_status=all&paged=1&s=")
    );
    assert_eq!(
        *setup.plugins().calls.borrow(),
        vec!["activate b/b.php false", "activate c/c.php false"]
    );
    assert_eq!(
        setup.option_writes(),
        vec![(
            "recently_activated".to_owned(),
            HookValue::Array(vec![(Key::Str("z/z.php".into()), HookValue::Int(2))]),
            HookValue::Bool(false)
        )]
    );
    // Settled after each plugin, then the answer itself.
    assert_eq!(
        setup.world.guard.armed.borrow().last(),
        Some(&(200, reply.body.clone()))
    );
}

#[test]
fn activate_selected_with_nothing_left_answers_the_list() {
    let setup = Setup::new();
    setup.plugins().active.borrow_mut().push("a/a.php".into());
    let reply = setup.bulk("activate-selected", &["a/a.php"]);
    assert_eq!(reply.status, 200);
    assert_eq!(reply.body, target(LIST));
    assert!(setup.world.guard.runs.borrow().is_empty());
    assert!(setup.option_writes().is_empty());
}

#[test]
fn activate_selected_without_nonces_names_them_in_the_header() {
    let mut setup = Setup::new();
    setup.nonces = None;
    setup
        .plugins()
        .fatal_for
        .borrow_mut()
        .push("b/b.php".into());
    let reply = setup.bulk("activate-selected", &["b/b.php"]);
    assert_eq!(reply.status, 500);
    assert_eq!(
        data(&reply, "redirect"),
        Some(&s("plugins.php?error=true&plugin=b/b.php"))
    );
    assert!(
        reply
            .headers
            .iter()
            .any(|(n, v)| n == "X-SS-Admin-Unavailable" && v == "nonces")
    );
}

#[test]
fn deactivate_selected_deactivates_the_active_ones() {
    let setup = Setup::new();
    {
        let plugins = setup.plugins();
        plugins
            .active
            .borrow_mut()
            .extend(["a/a.php".into(), "b/b.php".into(), "c/c.php".into()]);
        plugins.network_active.borrow_mut().push("c/c.php".into());
    }
    let reply = setup.bulk(
        "deactivate-selected",
        &["a/a.php", "b/b.php", "c/c.php", "d/d.php"],
    );
    assert_eq!(reply.status, 200, "{reply:?}");
    assert_eq!(
        reply.body,
        target("plugins.php?deactivate-multi=true&plugin_status=all&paged=1&s=")
    );
    // `c` is network-active and `d` inactive: skipped.
    assert_eq!(
        *setup.plugins().calls.borrow(),
        vec!["deactivate a/a.php,b/b.php Some(false)"]
    );
    assert_eq!(
        *setup.world.guard.runs.borrow(),
        vec![GuardContext::Deactivate]
    );
    let writes = setup.option_writes();
    let HookValue::Array(recent) = &writes[0].1 else {
        panic!("{writes:?}");
    };
    let keys: Vec<&Key> = recent.iter().map(|(k, _)| k).collect();
    assert_eq!(
        keys,
        vec![
            &Key::Str("a/a.php".into()),
            &Key::Str("b/b.php".into()),
            // `(array) get_option()` of no option: `[ false ]`.
            &Key::Int(0)
        ]
    );
}

#[test]
fn deactivate_selected_exit_answers_at_shutdown() {
    let setup = Setup::new();
    setup.plugins().active.borrow_mut().push("a/a.php".into());
    *setup.world.guard.script.borrow_mut() = Some(support::GuardScript::Exit(None));
    setup.bulk("deactivate-selected", &["a/a.php"]);
    assert!(setup.option_writes().is_empty());
    let answer = setup.world.guard.exit_answers.borrow()[0].clone();
    assert_eq!(
        answer(&GuardEnding::Exited { redirected: None }),
        Some((200, target(LIST)))
    );
    assert_eq!(answer(&GuardEnding::Fatal), None);
}

// ---- Auto-updates ---------------------------------------------------------------------------------------------------

#[test]
fn auto_update_selected_intersects_installed_and_fires_all_plugins() {
    let setup = Setup::new();
    setup.world.options.values.borrow_mut().insert(
        "site:auto_update_plugins".into(),
        hook_list(&["gone/gone.php", "a/a.php"]),
    );
    let reply = setup.bulk("enable-auto-update-selected", &["b/b.php", "a/a.php"]);
    assert_eq!(reply.status, 200, "{reply:?}");
    assert_eq!(
        reply.body,
        target("plugins.php?plugin_status=all&paged=1&s=&enabled-auto-update-multi=true")
    );
    // `all_plugins` with get_plugins(), keyed by file.
    let fired = setup.fired("all_plugins");
    assert_eq!(fired.len(), 1);
    let Value::Map(all) = &fired[0][0] else {
        panic!("{fired:?}");
    };
    assert_eq!(
        all.keys().collect::<Vec<_>>(),
        vec!["a/a.php", "b/b.php", "c/c.php", "d/d.php"]
    );
    assert_eq!(all["a/a.php"].get("Name"), Some(&s("A")));
    // array_intersect( array_unique( array_merge( $old, $new ) ), array_keys( $all ) ): keys kept.
    assert_eq!(
        setup.option_writes(),
        vec![(
            "site:auto_update_plugins".to_owned(),
            HookValue::Array(vec![
                (Key::Int(1), HookValue::Str("a/a.php".into())),
                (Key::Int(2), HookValue::Str("b/b.php".into())),
            ]),
            HookValue::Null
        )]
    );
}

#[test]
fn auto_update_selected_disables_and_keeps_the_unchanged_list() {
    let setup = Setup::new();
    setup.world.options.values.borrow_mut().insert(
        "site:auto_update_plugins".into(),
        hook_list(&["a/a.php", "b/b.php", "c/c.php"]),
    );
    let reply = setup.bulk("disable-auto-update-selected", &["b/b.php"]);
    assert_eq!(
        reply.body,
        target("plugins.php?plugin_status=all&paged=1&s=&disabled-auto-update-multi=true")
    );
    assert_eq!(
        setup.option_writes()[0].1,
        HookValue::Array(vec![
            (Key::Int(0), HookValue::Str("a/a.php".into())),
            (Key::Int(2), HookValue::Str("c/c.php".into())),
        ])
    );

    // Nothing changes: the list, no filter, no write.
    let setup = Setup::new();
    let reply = setup.bulk("disable-auto-update-selected", &["b/b.php"]);
    assert_eq!(reply.body, target(LIST));
    assert!(setup.fired("all_plugins").is_empty());
    assert!(setup.option_writes().is_empty());
}

#[test]
fn auto_update_selected_needs_updates_on_and_a_single_site() {
    let mut setup = Setup::new();
    setup.auto_updates = Some(Rc::new(FakeAutoUpdates { enabled: false }));
    let reply = setup.bulk("enable-auto-update-selected", &["a/a.php"]);
    assert_eq!(reply.status, 403);
    assert_eq!(code(&reply), Some("auto_updates_forbidden"));
    assert_eq!(
        message(&reply),
        Some("Sorry, you are not allowed to manage plugins automatic updates.")
    );

    setup.auto_updates = None;
    let reply = setup.bulk("enable-auto-update-selected", &["a/a.php"]);
    assert_eq!(reply.status, 501);
    assert_eq!(data(&reply, "area"), Some(&s("updates")));

    let mut world = World::new();
    world.multisite = true;
    world.identity.grant(1, "activate_plugins");
    world.identity.grant(1, "update_plugins");
    let setup = Setup {
        world: Rc::new(world),
        ..Setup::new()
    };
    let reply = setup.bulk("enable-auto-update-selected", &["a/a.php"]);
    assert_eq!(reply.status, 403);
    assert_eq!(code(&reply), Some("auto_updates_network"));
    assert_eq!(
        message(&reply),
        Some("Please connect to your network admin to manage plugins automatic updates.")
    );
}

// ---- A plugin's action ----------------------------------------------------------------------------------------------

#[test]
fn custom_action_runs_in_the_plugins_screen() {
    let setup = Setup::new();
    setup.handlers(vec![BulkHandler::Append("&mine=done".into())]);
    let reply = setup.bulk_as(
        Some(1),
        body(&[
            ("action", s("mine")),
            ("plugins", list(&["a/a.php", "b/b.php"])),
            (
                "list",
                body(&[("plugin_status", s("active")), ("paged", s("2"))]),
            ),
        ]),
    );
    assert_eq!(reply.status, 200, "{reply:?}");
    assert_eq!(
        reply.body,
        target("plugins.php?plugin_status=active&paged=2&s=&mine=done")
    );
    // Phase 2's classic entry for `plugins`, its query the list's (the request URI `/wp-admin/plugins.php?<list>`).
    let entries = setup.classic.entries.borrow();
    assert_eq!(entries.len(), 1);
    assert_eq!(entries[0].screen_id, "plugins");
    assert_eq!(entries[0].pagenow.as_deref(), Some("plugins.php"));
    assert_eq!(
        entries[0].query,
        BTreeMap::from([
            ("paged".to_owned(), "2".to_owned()),
            ("plugin_status".to_owned(), "active".to_owned()),
        ])
    );
    assert_eq!(
        setup.fired(HOOK),
        vec![vec![
            s("https://site.test/wp-admin/plugins.php?plugin_status=active&paged=2&s="),
            s("mine"),
            list(&["a/a.php", "b/b.php"]),
        ]]
    );
    // `_wp_admin_rest_write()` without the package controller's recorder: the handlers' redirects are their own.
    assert_eq!(
        *setup.world.writes.runs.borrow(),
        vec![("plugin".to_owned(), false)]
    );
}

#[test]
fn custom_handler_redirect_becomes_the_answer() {
    let setup = Setup::new();
    setup.handlers(vec![
        BulkHandler::Redirects("https://site.test/wp-admin/admin.php?page=mine&done=2".into()),
        BulkHandler::Append("&later=1".into()),
    ]);
    let reply = setup.bulk("mine", &["a/a.php"]);
    assert_eq!(reply.status, 200);
    assert_eq!(reply.body, target("admin.php?page=mine&done=2"));

    // Off the site: the admin's list.
    setup.handlers(vec![BulkHandler::Redirects("https://evil.test/".into())]);
    let reply = setup.bulk("mine", &["a/a.php"]);
    assert_eq!(reply.body, target(LIST));
}

#[test]
fn custom_handler_die_passes_the_value_on() {
    let setup = Setup::new();
    setup.handlers(vec![
        BulkHandler::Append("&first=1".into()),
        BulkHandler::Fails,
        BulkHandler::Append("&third=1".into()),
    ]);
    let reply = setup.bulk("mine", &["a/a.php"]);
    assert_eq!(reply.status, 200, "{reply:?}");
    assert_eq!(
        reply.body,
        target("plugins.php?plugin_status=all&paged=1&s=&first=1&third=1")
    );

    // A handler that leaves no string: the list.
    setup.handlers(vec![BulkHandler::NotAString]);
    let reply = setup.bulk("mine", &["a/a.php"]);
    assert_eq!(reply.body, target(LIST));
}

#[test]
fn custom_handler_exit_answers_the_list_at_shutdown() {
    let setup = Setup::new();
    setup.handlers(vec![BulkHandler::Exits]);
    setup.bulk("mine", &["a/a.php"]);
    let answer = setup.world.bulk.exit_answers.borrow()[0].clone();
    assert_eq!(
        answer(&GuardEnding::Exited { redirected: None }),
        Some((200, target(LIST)))
    );
    // A fatal error is WordPress's fatal error handler's to answer.
    assert_eq!(answer(&GuardEnding::Fatal), None);
}

#[test]
fn empty_selection_is_a_noop() {
    let setup = Setup::new();
    for (action, plugins) in [
        ("mine", &[][..]),
        ("-1", &["a/a.php"][..]),
        ("", &["a/a.php"][..]),
    ] {
        let reply = setup.bulk(action, plugins);
        assert_eq!(reply.status, 200, "{action:?}: {reply:?}");
        assert_eq!(reply.body, target(LIST));
    }
    for action in ["activate-selected", "deactivate-selected"] {
        let reply = setup.bulk(action, &[]);
        assert_eq!(reply.body, target(LIST));
    }
    assert!(setup.fired(HOOK).is_empty());
    assert!(setup.classic.entered.borrow().is_empty());
    assert!(setup.world.guard.runs.borrow().is_empty());
    assert!(setup.option_writes().is_empty());
}

#[test]
fn unbound_screen_is_501_screen() {
    let mut setup = Setup::new();
    setup.screen = false;
    let reply = setup.bulk("mine", &["a/a.php"]);
    assert_eq!(reply.status, 501, "{reply:?}");
    assert_eq!(code(&reply), Some("ss_admin_unavailable"));
    assert_eq!(data(&reply, "area"), Some(&s("screen")));
    assert!(setup.classic.entered.borrow().is_empty());
    assert!(setup.fired(HOOK).is_empty());
    assert!(setup.world.writes.runs.borrow().is_empty());
}

#[test]
fn unbound_plugins_is_501_before_a_selection_runs() {
    let mut setup = Setup::new();
    setup.plugins = None;
    let reply = setup.bulk("activate-selected", &["a/a.php"]);
    assert_eq!(reply.status, 501);
    assert_eq!(data(&reply, "area"), Some(&s("plugins")));
    // Without plugins nothing is checked or needed: the list.
    let reply = setup.bulk("activate-selected", &[]);
    assert_eq!(reply.status, 200);
    assert_eq!(reply.body, target(LIST));
}
