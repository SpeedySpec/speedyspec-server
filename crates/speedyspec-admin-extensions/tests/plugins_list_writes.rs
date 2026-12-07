//! `POST plugins/deactivate` and `DELETE plugins/recent`: the Plugins list's deactivate link and its Clear List.

mod support;

use std::collections::BTreeMap;
use std::rc::Rc;

use speedyspec_admin::{MemoryPageRegistry, MemoryRouteRegistry};
use speedyspec_admin_contracts::{AdminCall, AdminReply, RouteHandler, RouteName, RouteRegistry};
use speedyspec_admin_extensions::{
    ExtensionPortsFactory, GuardContext, GuardEnding, PLUGINS_DEACTIVATE, PLUGINS_RECENT,
    extensions_registrar,
};
use speedyspec_operation_contracts::Value;
use speedyspec_rest_contracts::RestMethod;
use speedyspec_wp_hooks_contracts::{HookValue, Key};

use support::{FakePlugins, GuardScript, World, s};

const PLUGIN: &str = "hello/hello.php";

struct Setup {
    world: Rc<World>,
    plugins: Option<Rc<FakePlugins>>,
}

impl Setup {
    /// An administrator (user 1) who may deactivate, with `hello/hello.php` installed and active; `plugins` bound.
    fn new() -> Setup {
        let world = World::new();
        for cap in [
            "activate_plugins",
            "deactivate_plugins",
            "deactivate_plugin",
        ] {
            world.identity.grant(1, cap);
        }
        let plugins = FakePlugins::default();
        plugins.install(PLUGIN, "Hello");
        plugins.active.borrow_mut().push(PLUGIN.into());
        Setup {
            world: Rc::new(world),
            plugins: Some(Rc::new(plugins)),
        }
    }

    fn plugins(&self) -> &FakePlugins {
        self.plugins.as_deref().expect("plugins bound")
    }

    fn factory(&self) -> ExtensionPortsFactory {
        let world = self.world.clone();
        let plugins = self.plugins.clone();
        Rc::new(move || {
            let mut ports = world.ports();
            ports.plugins = plugins.clone().map(|p| p as _);
            ports
        })
    }

    /// `{method} {route}` with `body`, as `user`, through the plain route the registrar registers.
    fn call(&self, route: &str, method: RestMethod, user: Option<u64>, body: Value) -> AdminReply {
        let routes = MemoryRouteRegistry::new();
        extensions_registrar(self.factory())(&MemoryPageRegistry::new(), &routes);
        let registered = routes
            .routes()
            .into_iter()
            .find(|r| r.name.as_str() == route)
            .expect("the route is registered");
        assert_eq!(registered.methods, vec![method]);
        assert!(registered.hooks.is_empty(), "a plain route fires no hook");
        let RouteHandler::Plain(handler) = registered.handler else {
            panic!("a plain route");
        };
        let call = AdminCall {
            route: RouteName::new(route).unwrap(),
            method,
            path_params: BTreeMap::new(),
            query: BTreeMap::new(),
            body,
            user,
            headers: BTreeMap::new(),
            raw_body: Vec::new(),
        };
        handler.handle(&call).expect("an answer")
    }

    fn deactivate(&self, user: Option<u64>, body: Value) -> AdminReply {
        self.call(PLUGINS_DEACTIVATE, RestMethod::Post, user, body)
    }

    fn recent(&self, user: Option<u64>, body: Value) -> AdminReply {
        self.call(PLUGINS_RECENT, RestMethod::Delete, user, body)
    }

    fn option_writes(&self) -> Vec<(String, HookValue, HookValue)> {
        self.world.options.updates.borrow().clone()
    }
}

fn body(entries: &[(&str, Value)]) -> Value {
    Value::map(entries.iter().cloned())
}

fn plugin_body() -> Value {
    body(&[("plugin", s(PLUGIN))])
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

fn target(redirect: &str) -> Value {
    body(&[("redirect", s(redirect)), ("location", Value::Null)])
}

fn now() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_secs() as i64
}

// ---- plugins/deactivate -------------------------------------------------------------------------------------------

#[test]
fn deactivate_records_recently_activated_first() {
    let setup = Setup::new();
    setup.world.options.values.borrow_mut().insert(
        "recently_activated".into(),
        HookValue::Array(vec![
            (Key::Str("other/other.php".into()), HookValue::Int(100)),
            (Key::Str(PLUGIN.into()), HookValue::Int(50)),
        ]),
    );
    let before = now();
    let reply = setup.deactivate(
        Some(1),
        body(&[
            ("plugin", s(PLUGIN)),
            (
                "list",
                body(&[("plugin_status", s("active")), ("s", s("he llo"))]),
            ),
        ]),
    );
    assert_eq!(reply.status, 200, "{reply:?}");
    assert_eq!(
        reply.body,
        target("plugins.php?deactivate=true&plugin_status=active&paged=1&s=he+llo")
    );
    assert_eq!(
        *setup.plugins().calls.borrow(),
        vec![format!("deactivate {PLUGIN} Some(false)")]
    );
    // The deactivation hooks ran under the guard (an `Error` passes on), inside a write that records redirects.
    assert_eq!(
        *setup.world.guard.runs.borrow(),
        vec![GuardContext::Deactivate]
    );
    assert_eq!(
        *setup.world.writes.runs.borrow(),
        vec![("plugin".to_owned(), true)]
    );
    // `array( $plugin => time() ) + (array) get_option( 'recently_activated' )`: the plugin first, its old entry gone.
    let writes = setup.option_writes();
    assert_eq!(writes.len(), 1);
    let (name, value, autoload) = &writes[0];
    assert_eq!(name, "recently_activated");
    assert_eq!(autoload, &HookValue::Bool(false));
    let HookValue::Array(entries) = value else {
        panic!("an array: {value:?}");
    };
    assert_eq!(entries.len(), 2);
    assert_eq!(entries[0].0, Key::Str(PLUGIN.into()));
    let HookValue::Int(at) = entries[0].1 else {
        panic!("a time: {:?}", entries[0].1);
    };
    assert!(at >= before && at <= now());
    assert_eq!(
        entries[1],
        (Key::Str("other/other.php".into()), HookValue::Int(100))
    );
}

#[test]
fn network_active_plugin_is_a_noop() {
    let setup = Setup::new();
    setup
        .plugins()
        .network_active
        .borrow_mut()
        .push(PLUGIN.into());
    let reply = setup.deactivate(Some(1), plugin_body());
    assert_eq!(reply.status, 200, "{reply:?}");
    assert_eq!(
        reply.body,
        target("plugins.php?plugin_status=all&paged=1&s=")
    );
    assert!(setup.plugins().calls.borrow().is_empty());
    assert!(setup.world.guard.runs.borrow().is_empty());
    assert!(setup.option_writes().is_empty());
}

#[test]
fn deactivate_checks_who_may_before_the_path() {
    let setup = Setup::new();
    let reply = setup.deactivate(None, plugin_body());
    assert_eq!(reply.status, 401);
    assert_eq!(code(&reply), Some("rest_not_logged_in"));

    // `activate_plugins` first, as `plugins.php` checks it.
    let reply = setup.deactivate(Some(2), plugin_body());
    assert_eq!(reply.status, 403);
    assert_eq!(code(&reply), Some("plugin_forbidden"));
    assert_eq!(
        message(&reply),
        Some("Sorry, you are not allowed to manage plugins for this site.")
    );

    setup.world.identity.grant(3, "activate_plugins");
    let reply = setup.deactivate(Some(3), plugin_body());
    assert_eq!(reply.status, 403);
    assert_eq!(
        message(&reply),
        Some("Sorry, you are not allowed to deactivate plugins for this site.")
    );

    setup.world.identity.grant(3, "deactivate_plugins");
    let reply = setup.deactivate(Some(3), plugin_body());
    assert_eq!(reply.status, 403);
    assert_eq!(
        message(&reply),
        Some("Sorry, you are not allowed to deactivate this plugin.")
    );
    assert!(setup.plugins().calls.borrow().is_empty());
    assert!(setup.world.writes.runs.borrow().is_empty());
}

#[test]
fn deactivate_refuses_a_bad_path_and_a_missing_plugin() {
    let setup = Setup::new();
    let reply = setup.deactivate(Some(1), body(&[("plugin", s("../../wp-config.php"))]));
    assert_eq!(reply.status, 400);
    assert_eq!(code(&reply), Some("plugin_invalid"));

    let reply = setup.deactivate(Some(1), body(&[("plugin", s("gone/gone.php"))]));
    assert_eq!(reply.status, 400);
    assert_eq!(code(&reply), Some("plugin_not_found"));

    let reply = setup.deactivate(Some(1), body(&[]));
    assert_eq!(reply.status, 400);
    assert_eq!(code(&reply), Some("rest_missing_callback_param"));
    assert!(setup.plugins().calls.borrow().is_empty());
}

#[test]
fn deactivate_needs_the_plugins_area() {
    let mut setup = Setup::new();
    setup.plugins = None;
    let reply = setup.deactivate(Some(1), plugin_body());
    assert_eq!(reply.status, 501);
    assert_eq!(code(&reply), Some("ss_admin_unavailable"));
    assert_eq!(
        reply.body.get("data").and_then(|d| d.get("area")),
        Some(&s("plugins"))
    );
    assert!(setup.world.writes.runs.borrow().is_empty());
}

#[test]
fn deactivation_exit_answers_the_recorded_redirect_at_shutdown() {
    let setup = Setup::new();
    *setup.world.guard.script.borrow_mut() = Some(GuardScript::Exit(None));
    let reply = setup.deactivate(Some(1), plugin_body());
    // The route's own reply is never sent (the script is ending); nothing more was stored.
    assert_eq!(reply.status, 200);
    assert!(setup.option_writes().is_empty());
    let answer = setup.world.guard.exit_answers.borrow()[0].clone();
    assert_eq!(
        answer(&GuardEnding::Exited { redirected: None }),
        Some((200, target("plugins.php?plugin_status=all&paged=1&s=")))
    );
    assert_eq!(
        answer(&GuardEnding::Exited {
            redirected: Some("https://site.test/wp-admin/options-general.php?page=bye".into()),
        }),
        Some((200, target("options-general.php?page=bye")))
    );
    // Off the site: the admin.
    assert_eq!(
        answer(&GuardEnding::Exited {
            redirected: Some("https://evil.test/".into()),
        }),
        Some((200, target("")))
    );
    // A fatal error while deactivating is left to WordPress's fatal error handler, as on the classic screen.
    assert_eq!(answer(&GuardEnding::Fatal), None);
    // Nothing was armed: the deactivation route keeps no answer guarded.
    assert!(setup.world.guard.armed.borrow().is_empty());
}

// ---- plugins/recent ------------------------------------------------------------------------------------------------

#[test]
fn recent_empties_the_option_and_answers_the_list() {
    let setup = Setup::new();
    let reply = setup.recent(
        Some(1),
        body(&[(
            "list",
            body(&[
                ("plugin_status", s("recently_activated")),
                ("paged", Value::Int(2)),
                ("orderby", s("name")),
            ]),
        )]),
    );
    assert_eq!(reply.status, 200, "{reply:?}");
    assert_eq!(
        reply.body,
        target("plugins.php?plugin_status=recently_activated&paged=2&s=")
    );
    assert_eq!(
        setup.option_writes(),
        vec![(
            "recently_activated".to_owned(),
            HookValue::Array(Vec::new()),
            HookValue::Bool(false)
        )]
    );
    assert_eq!(
        *setup.world.writes.runs.borrow(),
        vec![("plugin".to_owned(), true)]
    );
}

#[test]
fn recent_works_with_no_area_bound() {
    let mut setup = Setup::new();
    setup.plugins = None;
    let reply = setup.recent(Some(1), body(&[]));
    assert_eq!(reply.status, 200, "{reply:?}");
    assert_eq!(
        reply.body,
        target("plugins.php?plugin_status=all&paged=1&s=")
    );
    assert_eq!(setup.option_writes().len(), 1);
}

#[test]
fn recent_needs_activate_plugins() {
    let setup = Setup::new();
    let reply = setup.recent(None, body(&[]));
    assert_eq!(reply.status, 401);
    let reply = setup.recent(Some(2), body(&[]));
    assert_eq!(reply.status, 403);
    assert_eq!(code(&reply), Some("plugin_forbidden"));
    assert_eq!(
        message(&reply),
        Some("Sorry, you are not allowed to manage plugins for this site.")
    );
    let reply = setup.recent(Some(1), body(&[("list", s("nope"))]));
    assert_eq!(reply.status, 400);
    assert_eq!(code(&reply), Some("rest_invalid_param"));
    assert!(setup.option_writes().is_empty());
}
