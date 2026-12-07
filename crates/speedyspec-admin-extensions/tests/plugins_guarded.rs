//! `POST plugins/activate` (operation `ss-admin-api/plugins-activate`) and `POST plugins/resume`: plugin code run
//! under the write runner and the extension guard.

mod support;

use std::collections::BTreeMap;
use std::rc::Rc;

use indexmap::IndexMap;
use speedyspec_admin::{MemoryPageRegistry, MemoryRouteRegistry};
use speedyspec_admin_contracts::{AdminCall, AdminReply, RouteHandler, RouteName, RouteRegistry};
use speedyspec_admin_extensions::{
    BuilderEntry, BuilderFamily, ExtError, ExtensionPortsFactory, GuardContext, GuardEnding,
    PLUGINS_ACTIVATE, PLUGINS_RESUME, ScreenPartBuilder, extensions_operations,
    extensions_registrar,
};
use speedyspec_operation_contracts::{Kind, Value};
use speedyspec_php_serialize::PhpValue;
use speedyspec_rest_contracts::RestMethod;
use speedyspec_wp_hooks_contracts::{HookValue, Key};
use speedyspec_wp_plugins_contracts::PluginError;

use support::{FakeNonces, FakePlugins, GuardScript, World, s};

const PLUGIN: &str = "hello/hello.php";

struct Setup {
    world: Rc<World>,
    plugins: Option<Rc<FakePlugins>>,
    nonces: Option<Rc<FakeNonces>>,
}

impl Setup {
    /// An administrator (user 1) who may activate and resume, with `hello/hello.php` installed; `plugins` and
    /// `nonces` bound.
    fn new() -> Setup {
        let world = World::new();
        for cap in [
            "activate_plugins",
            "activate_plugin",
            "resume_plugins",
            "resume_plugin",
        ] {
            world.identity.grant(1, cap);
        }
        let plugins = FakePlugins::default();
        plugins.install(PLUGIN, "Hello");
        Setup {
            world: Rc::new(world),
            plugins: Some(Rc::new(plugins)),
            nonces: Some(Rc::new(FakeNonces::default())),
        }
    }

    fn plugins(&self) -> &FakePlugins {
        self.plugins.as_deref().expect("plugins bound")
    }

    fn factory(&self) -> ExtensionPortsFactory {
        let world = self.world.clone();
        let plugins = self.plugins.clone();
        let nonces = self.nonces.clone();
        Rc::new(move || {
            let mut ports = world.ports();
            ports.plugins = plugins.clone().map(|p| p as _);
            ports.nonces = nonces.clone().map(|n| n as _);
            ports
        })
    }

    /// `POST {route}` with `body`, as `user`, through the route the registrar registers (and the operation's handler
    /// for an operation route).
    fn post(&self, route: &str, user: Option<u64>, body: Value) -> AdminReply {
        let routes = MemoryRouteRegistry::new();
        extensions_registrar(self.factory())(&MemoryPageRegistry::new(), &routes);
        let registered = routes
            .routes()
            .into_iter()
            .find(|r| r.name.as_str() == route)
            .expect("the route is registered");
        assert_eq!(registered.methods, vec![RestMethod::Post]);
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
        let handler = match registered.handler {
            RouteHandler::Plain(handler) => handler,
            RouteHandler::Operation(name) => {
                let operation = extensions_operations(self.factory())
                    .into_iter()
                    .find(|o| o.spec.name.as_str() == name)
                    .expect("the operation");
                assert_eq!(operation.spec.kind, Kind::Command);
                assert!(operation.spec.exposed_on("rest"));
                operation.handler
            }
        };
        handler.handle(&call).expect("an answer")
    }

    fn activate(&self, body: Value) -> AdminReply {
        self.post(PLUGINS_ACTIVATE, Some(1), body)
    }

    fn resume(&self, body: Value) -> AdminReply {
        self.post(PLUGINS_RESUME, Some(1), body)
    }

    fn script(&self, script: GuardScript) {
        *self.world.guard.script.borrow_mut() = Some(script);
    }

    fn recently_activated_writes(&self) -> Vec<(String, HookValue, HookValue)> {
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

fn header<'a>(reply: &'a AdminReply, name: &str) -> Option<&'a str> {
    reply
        .headers
        .iter()
        .find(|(n, _)| n.eq_ignore_ascii_case(name))
        .map(|(_, v)| v.as_str())
}

fn target(redirect: Option<&str>, location: Option<&str>) -> Value {
    body(&[
        ("redirect", redirect.map_or(Value::Null, s)),
        ("location", location.map_or(Value::Null, s)),
    ])
}

fn data<'a>(reply: &'a AdminReply, key: &str) -> Option<&'a Value> {
    reply.body.get("data").and_then(|d| d.get(key))
}

// ---- Who may, and which plugin ------------------------------------------------------------------------------------

#[test]
fn signed_out_is_401_before_any_port() {
    let setup = Setup::new();
    let reply = setup.post(PLUGINS_ACTIVATE, None, plugin_body());
    assert_eq!(reply.status, 401);
    assert_eq!(code(&reply), Some("rest_not_logged_in"));
    assert!(setup.plugins().calls.borrow().is_empty());
    assert!(setup.world.writes.runs.borrow().is_empty());
    assert!(setup.world.builders.calls.borrow().is_empty());

    let reply = setup.post(PLUGINS_RESUME, None, plugin_body());
    assert_eq!(reply.status, 401);
    assert!(setup.plugins().calls.borrow().is_empty());
}

#[test]
fn no_activate_plugins_is_403_with_the_screen_message() {
    let setup = Setup::new();
    let reply = setup.post(PLUGINS_ACTIVATE, Some(2), plugin_body());
    assert_eq!(reply.status, 403);
    assert_eq!(code(&reply), Some("plugin_forbidden"));
    assert_eq!(
        message(&reply),
        Some("Sorry, you are not allowed to manage plugins for this site.")
    );

    let reply = setup.post(
        PLUGINS_ACTIVATE,
        Some(2),
        body(&[("plugin", s(PLUGIN)), ("screen", s("import"))]),
    );
    assert_eq!(reply.status, 403);
    assert_eq!(
        message(&reply),
        Some("Sorry, you are not allowed to activate plugins on this site.")
    );
    assert!(setup.plugins().calls.borrow().is_empty());
}

#[test]
fn no_activate_plugin_meta_cap_is_403() {
    let setup = Setup::new();
    setup.world.identity.grant(3, "activate_plugins");
    let reply = setup.post(PLUGINS_ACTIVATE, Some(3), plugin_body());
    assert_eq!(reply.status, 403);
    assert_eq!(code(&reply), Some("plugin_forbidden"));
    assert_eq!(
        message(&reply),
        Some("Sorry, you are not allowed to activate this plugin.")
    );
    assert!(setup.world.writes.runs.borrow().is_empty());
}

#[test]
fn path_checks_before_plugins_port() {
    let setup = Setup::new();
    for path in [
        "../../wp-config.php",
        "C:\\x.php",
        "akismet/../../x.php",
        "../x.php",
    ] {
        let reply = setup.activate(body(&[("plugin", s(path))]));
        assert_eq!(reply.status, 400, "{path}");
        assert_eq!(code(&reply), Some("plugin_invalid"), "{path}");
        assert_eq!(message(&reply), Some("Invalid plugin path."), "{path}");
        let reply = setup.resume(body(&[("plugin", s(path))]));
        assert_eq!(code(&reply), Some("plugin_invalid"), "{path}");
    }
    assert!(setup.plugins().calls.borrow().is_empty());
    // Paths validate_file() lets through reach validate_plugin(), which refuses them with its own code, as 400.
    for path in ["/etc/passwd", "./akismet.php"] {
        let reply = setup.activate(body(&[("plugin", s(path))]));
        assert_eq!(reply.status, 400, "{path}");
        assert_eq!(code(&reply), Some("plugin_not_found"), "{path}");
    }
    assert!(setup.world.writes.runs.borrow().is_empty());
}

#[test]
fn arguments_are_checked_as_the_rest_server_checks_them() {
    let setup = Setup::new();
    let reply = setup.activate(body(&[]));
    assert_eq!(reply.status, 400);
    assert_eq!(code(&reply), Some("rest_missing_callback_param"));
    assert_eq!(message(&reply), Some("Missing parameter(s): plugin"));

    let reply = setup.activate(body(&[
        ("plugin", Value::Int(3)),
        ("from", s("elsewhere")),
        ("list", s("x")),
    ]));
    assert_eq!(reply.status, 400);
    assert_eq!(code(&reply), Some("rest_invalid_param"));
    assert_eq!(
        message(&reply),
        Some("Invalid parameter(s): plugin, list, from")
    );
    assert_eq!(
        data(&reply, "params").and_then(|p| p.get("from")),
        Some(&s("from is not one of , import, and press-this."))
    );
    assert_eq!(
        data(&reply, "params").and_then(|p| p.get("list")),
        Some(&s("list is not of type object."))
    );
    // `rest_not_in_enum` carries no data; `rest_invalid_type` names the param.
    let details = data(&reply, "details");
    assert_eq!(
        details
            .and_then(|d| d.get("from"))
            .and_then(|d| d.get("data")),
        Some(&Value::Null)
    );
    assert_eq!(
        details
            .and_then(|d| d.get("list"))
            .and_then(|d| d.get("data")),
        Some(&Value::map([("param", s("list"))]))
    );
    assert!(setup.plugins().calls.borrow().is_empty());
}

#[test]
fn unbound_plugins_is_501_and_nothing_changes() {
    let mut setup = Setup::new();
    setup.plugins = None;
    let reply = setup.activate(plugin_body());
    assert_eq!(reply.status, 501);
    assert_eq!(code(&reply), Some("ss_admin_unavailable"));
    assert_eq!(data(&reply, "area"), Some(&s("plugins")));
    assert!(setup.recently_activated_writes().is_empty());
    assert!(setup.world.writes.runs.borrow().is_empty());

    let reply = setup.resume(plugin_body());
    assert_eq!(reply.status, 501);
    assert_eq!(data(&reply, "area"), Some(&s("plugins")));
}

#[test]
fn unknown_screen_is_400_before_any_area_is_501() {
    let mut setup = Setup::new();
    setup.plugins = None;
    let reply = setup.activate(body(&[("plugin", s(PLUGIN)), ("screen", s("nope"))]));
    assert_eq!(reply.status, 400);
    assert_eq!(code(&reply), Some("plugin_screen_invalid"));
    assert_eq!(message(&reply), Some("Invalid parameter(s): screen"));
    assert_eq!(setup.world.builders.calls.borrow().len(), 1);
    assert!(setup.world.writes.runs.borrow().is_empty());
}

// ---- Activate, for the Plugins list ------------------------------------------------------------------------------

#[test]
fn activate_success_redirects_to_the_list() {
    let setup = Setup::new();
    setup.world.options.values.borrow_mut().insert(
        "recently_activated".into(),
        HookValue::Array(vec![
            (Key::Str(PLUGIN.into()), HookValue::Int(100)),
            (Key::Str("other/other.php".into()), HookValue::Int(200)),
        ]),
    );
    let reply = setup.activate(plugin_body());
    assert_eq!(reply.status, 200, "{reply:?}");
    assert_eq!(
        reply.body,
        target(
            Some("plugins.php?activate=true&plugin_status=all&paged=1&s="),
            None
        )
    );
    assert_eq!(
        *setup.plugins().calls.borrow(),
        vec![format!("activate {PLUGIN} false")]
    );
    assert_eq!(
        *setup.world.writes.runs.borrow(),
        vec![("plugin".to_owned(), true)]
    );
    assert_eq!(
        *setup.world.guard.runs.borrow(),
        vec![GuardContext::Activate]
    );
    assert_eq!(
        setup.recently_activated_writes(),
        vec![(
            "recently_activated".to_owned(),
            HookValue::Array(vec![(
                Key::Str("other/other.php".into()),
                HookValue::Int(200)
            )]),
            HookValue::Bool(false),
        )]
    );
    // Settled with the list while the guard ran, then the answer.
    assert_eq!(
        *setup.world.guard.armed.borrow(),
        vec![
            (
                200,
                target(Some("plugins.php?plugin_status=all&paged=1&s="), None)
            ),
            (200, reply.body.clone()),
        ]
    );
}

#[test]
fn activate_keeps_the_list_query() {
    let setup = Setup::new();
    let reply = setup.activate(body(&[
        ("plugin", s(PLUGIN)),
        (
            "list",
            body(&[
                ("plugin_status", s("inactive")),
                ("paged", s("2")),
                ("s", s("a b")),
                ("orderby", s("x")),
            ]),
        ),
    ]));
    assert_eq!(
        reply.body,
        target(
            Some("plugins.php?activate=true&plugin_status=inactive&paged=2&s=a+b"),
            None
        )
    );
}

#[test]
fn activate_from_import_or_press_this() {
    let setup = Setup::new();
    setup
        .plugins()
        .install("wordpress-importer/wordpress-importer.php", "Importer");
    setup.world.identity.grant(1, "activate_plugin");
    let reply = setup.activate(body(&[
        ("plugin", s("wordpress-importer/wordpress-importer.php")),
        ("from", s("import")),
    ]));
    assert_eq!(
        reply.body,
        target(Some("import.php?import=wordpress"), None)
    );

    let reply = setup.activate(body(&[("plugin", s(PLUGIN)), ("from", s("press-this"))]));
    assert_eq!(reply.body, target(Some("press-this.php"), None));
}

#[test]
fn recently_activated_that_is_not_an_array_is_cast() {
    let setup = Setup::new();
    // get_option() gives false: (array) false is array( false ).
    setup.activate(plugin_body());
    assert_eq!(
        setup.recently_activated_writes(),
        vec![(
            "recently_activated".to_owned(),
            HookValue::Array(vec![(Key::Int(0), HookValue::Bool(false))]),
            HookValue::Bool(false),
        )]
    );
}

#[test]
fn activation_error_is_a_text_error_and_recently_activated_is_kept() {
    let setup = Setup::new();
    *setup.plugins().fails.borrow_mut() = Some(PluginError {
        code: "plugin_wp_incompatible".into(),
        message: "<strong>Error:</strong> Current WordPress version does not meet minimum requirements for Hello.".into(),
        data: PhpValue::Null,
    });
    let reply = setup.activate(plugin_body());
    assert_eq!(reply.status, 400);
    assert_eq!(code(&reply), Some("plugin_wp_incompatible"));
    assert_eq!(
        message(&reply),
        Some("Error: Current WordPress version does not meet minimum requirements for Hello.")
    );
    assert_eq!(
        reply.body.get("data"),
        Some(&body(&[("status", Value::Int(400))]))
    );
    assert!(setup.recently_activated_writes().is_empty());
    let armed = setup.world.guard.armed.borrow();
    assert_eq!(armed.last(), Some(&(400, reply.body.clone())));
}

#[test]
fn activation_fatal_is_500_with_location_and_nonce() {
    let setup = Setup::new();
    setup.script(GuardScript::Fatal);
    let reply = setup.activate(plugin_body());
    assert_eq!(reply.status, 500);
    assert_eq!(code(&reply), Some("plugin_activation_fatal"));
    assert_eq!(
        message(&reply),
        Some("Plugin could not be activated because it triggered a fatal error.")
    );
    assert_eq!(
        reply.body.get("data"),
        Some(&body(&[
            ("status", Value::Int(500)),
            (
                "redirect",
                s(
                    "plugins.php?error=true&plugin=hello%2Fhello.php&plugin_status=all&paged=1&s=&_error_nonce=nonce-plugin-activation-error_hello/hello.php"
                )
            ),
            ("location", Value::Null),
        ]))
    );
    assert!(header(&reply, "X-SS-Admin-Unavailable").is_none());
    assert!(setup.recently_activated_writes().is_empty());
    assert_eq!(
        *setup.world.guard.armed.borrow(),
        vec![(500, reply.body.clone()), (500, reply.body.clone())]
    );
}

#[test]
fn activation_fatal_is_500_with_location_without_nonce_and_header() {
    let mut setup = Setup::new();
    setup.nonces = None;
    setup.script(GuardScript::Fatal);
    let reply = setup.activate(plugin_body());
    assert_eq!(reply.status, 500);
    assert_eq!(code(&reply), Some("plugin_activation_fatal"));
    assert_eq!(
        data(&reply, "redirect"),
        Some(&s(
            "plugins.php?error=true&plugin=hello%2Fhello.php&plugin_status=all&paged=1&s="
        ))
    );
    assert_eq!(header(&reply, "X-SS-Admin-Unavailable"), Some("nonces"));
    assert!(reply.body.get("unavailable").is_none());
}

#[test]
fn unexpected_output_is_a_success_with_charsout() {
    let setup = Setup::new();
    *setup.plugins().fails.borrow_mut() = Some(PluginError {
        code: "unexpected_output".into(),
        message: "The plugin generated 5 characters of <strong>unexpected output</strong> during activation."
            .into(),
        data: PhpValue::Str(b"hello".to_vec()),
    });
    let reply = setup.activate(plugin_body());
    assert_eq!(reply.status, 200);
    assert_eq!(
        reply.body,
        target(
            Some(
                "plugins.php?error=true&charsout=5&plugin=hello%2Fhello.php&plugin_status=all&paged=1&s=&_error_nonce=nonce-plugin-activation-error_hello/hello.php"
            ),
            None
        )
    );
    // activate_plugin() returned an error: the plugin did not activate.
    assert!(setup.recently_activated_writes().is_empty());

    // Without nonces: no `_error_nonce`, and the area is named.
    let mut setup = Setup::new();
    setup.nonces = None;
    *setup.plugins().fails.borrow_mut() = Some(PluginError {
        code: "unexpected_output".into(),
        message: "x".into(),
        data: PhpValue::Str(b"hi".to_vec()),
    });
    let reply = setup.activate(plugin_body());
    assert_eq!(reply.status, 200);
    assert_eq!(
        reply.body.get("redirect"),
        Some(&s(
            "plugins.php?error=true&charsout=2&plugin=hello%2Fhello.php&plugin_status=all&paged=1&s="
        ))
    );
    assert_eq!(
        reply.body.get("unavailable"),
        Some(&Value::List(vec![s("nonces")]))
    );
}

#[test]
fn exit_during_activation_answers_the_recorded_redirect() {
    let setup = Setup::new();
    setup.script(GuardScript::Exit(Some(
        "https://site.test/wp-admin/options-general.php?page=hello".into(),
    )));
    let reply = setup.activate(plugin_body());
    // After the exit nothing more is done: no option written, nothing armed, the route answers without PHP.
    assert!(setup.recently_activated_writes().is_empty());
    assert!(setup.world.guard.armed.borrow().is_empty());
    assert_eq!(reply.status, 200);
    assert_eq!(
        reply.body,
        target(Some("plugins.php?plugin_status=all&paged=1&s="), None)
    );
    // The answer the guard was given before the plugin's code ran: what the shutdown function sends.
    let answers = setup.world.guard.exit_answers.borrow();
    assert_eq!(answers.len(), 1);
    let answer = &answers[0];
    assert_eq!(
        answer(&GuardEnding::Exited {
            redirected: Some("https://site.test/wp-admin/options-general.php?page=hello".into())
        }),
        Some((200, target(Some("options-general.php?page=hello"), None)))
    );
    assert_eq!(
        answer(&GuardEnding::Exited { redirected: None }),
        Some((
            200,
            target(Some("plugins.php?plugin_status=all&paged=1&s="), None)
        ))
    );
    let (status, fatal) = answer(&GuardEnding::Fatal).expect("a fatal answer");
    assert_eq!(status, 500);
    assert_eq!(fatal.get("code"), Some(&s("plugin_activation_fatal")));
    assert_eq!(
        fatal.get("message"),
        Some(&s(
            "Plugin could not be activated because it triggered a fatal error."
        ))
    );
    assert_eq!(
        fatal.get("data").and_then(|d| d.get("redirect")),
        Some(&s(
            "plugins.php?error=true&plugin=hello%2Fhello.php&plugin_status=all&paged=1&s=&_error_nonce=nonce-plugin-activation-error_hello/hello.php"
        ))
    );
    // An off-site redirect answers the admin.
    assert_eq!(
        answer(&GuardEnding::Exited {
            redirected: Some("https://evil.test/".into())
        }),
        Some((200, target(Some(""), None)))
    );
}

#[test]
fn network_only_plugin_on_multisite_answers_the_list_without_activating() {
    let mut world = World::new();
    world.multisite = true;
    for cap in ["activate_plugins", "activate_plugin"] {
        world.identity.grant(1, cap);
    }
    let plugins = FakePlugins::default();
    plugins.install(PLUGIN, "Hello");
    plugins.network_only.borrow_mut().push(PLUGIN.into());
    let setup = Setup {
        world: Rc::new(world),
        plugins: Some(Rc::new(plugins)),
        nonces: Some(Rc::new(FakeNonces::default())),
    };
    let reply = setup.activate(plugin_body());
    assert_eq!(reply.status, 200);
    assert_eq!(
        reply.body,
        target(Some("plugins.php?plugin_status=all&paged=1&s="), None)
    );
    assert!(setup.plugins().calls.borrow().is_empty());
    assert!(setup.world.guard.runs.borrow().is_empty());
    assert!(setup.world.guard.armed.borrow().is_empty());
    assert!(setup.recently_activated_writes().is_empty());
}

// ---- Activate, for a card ------------------------------------------------------------------------------------------

/// A builder a plugin added for its own screen: `{"part": item, "page": query.page}`.
struct PartBuilder;

impl ScreenPartBuilder for PartBuilder {
    fn build(
        &self,
        item: &str,
        query: &BTreeMap<String, String>,
    ) -> Result<IndexMap<String, Value>, ExtError> {
        Ok(IndexMap::from([
            ("part".to_owned(), s(item)),
            (
                "page".to_owned(),
                query.get("page").map_or(Value::Null, |p| s(p)),
            ),
        ]))
    }
}

/// A builder that throws.
struct ThrowingBuilder;

impl ScreenPartBuilder for ThrowingBuilder {
    fn build(
        &self,
        _: &str,
        _: &BTreeMap<String, String>,
    ) -> Result<IndexMap<String, Value>, ExtError> {
        Err(ExtError::php_error("Call to undefined function nope()"))
    }
}

fn with_builder(setup: &Setup, screen: &str, builder: Rc<dyn ScreenPartBuilder>) {
    setup.world.builders.answers.borrow_mut().push((
        BuilderFamily::Plugin,
        vec![(screen.to_owned(), BuilderEntry::Callable(builder))],
    ));
}

#[test]
fn card_screen_activates_and_merges_the_part() {
    let setup = Setup::new();
    with_builder(&setup, "mine", Rc::new(PartBuilder));
    let reply = setup.activate(body(&[
        ("plugin", s(PLUGIN)),
        ("screen", s("mine")),
        ("query", body(&[("page", Value::Int(2))])),
    ]));
    assert_eq!(reply.status, 200, "{reply:?}");
    assert_eq!(
        reply.body,
        body(&[
            ("activate", s("plugin")),
            ("slug", s("hello")),
            ("pluginName", s("Hello")),
            ("plugin", s(PLUGIN)),
            ("part", s(PLUGIN)),
            ("page", s("2")),
        ])
    );
    assert_eq!(
        *setup.world.guard.runs.borrow(),
        vec![GuardContext::ActivateCard]
    );
    // A card's builder runs after the activation: the fatal answer is armed until the answer is.
    let armed = setup.world.guard.armed.borrow();
    assert_eq!(armed.len(), 2);
    assert_eq!(armed[0].0, 500);
    assert_eq!(armed[0].1.get("code"), Some(&s("plugin_activation_fatal")));
    assert_eq!(armed[1], (200, reply.body.clone()));
    // The card does not touch recently_activated.
    assert!(setup.recently_activated_writes().is_empty());
}

#[test]
fn card_screen_already_active_sets_error_message() {
    let setup = Setup::new();
    setup.plugins().active.borrow_mut().push(PLUGIN.into());
    with_builder(&setup, "mine", Rc::new(PartBuilder));
    let reply = setup.activate(body(&[("plugin", s(PLUGIN)), ("screen", s("mine"))]));
    assert_eq!(reply.status, 200);
    assert_eq!(
        reply.body.get("errorMessage"),
        Some(&s("Hello is already active."))
    );
}

#[test]
fn card_builder_that_throws_answers_the_armed_fatal() {
    let setup = Setup::new();
    with_builder(&setup, "mine", Rc::new(ThrowingBuilder));
    let reply = setup.activate(body(&[("plugin", s(PLUGIN)), ("screen", s("mine"))]));
    assert_eq!(reply.status, 500);
    assert_eq!(code(&reply), Some("plugin_activation_fatal"));
    assert!(!format!("{reply:?}").contains("nope()"));
}

#[test]
fn card_activation_error_keeps_its_status() {
    let setup = Setup::new();
    with_builder(&setup, "mine", Rc::new(PartBuilder));
    *setup.plugins().fails.borrow_mut() = Some(PluginError {
        code: "plugin_php_incompatible".into(),
        message: "Current PHP version does not meet minimum requirements.".into(),
        data: PhpValue::Null,
    });
    let reply = setup.activate(body(&[("plugin", s(PLUGIN)), ("screen", s("mine"))]));
    assert_eq!(reply.status, 400);
    assert_eq!(code(&reply), Some("plugin_php_incompatible"));
}

#[test]
fn import_screen_uses_its_default_builder() {
    let setup = Setup::new();
    let reply = setup.activate(body(&[("plugin", s(PLUGIN)), ("screen", s("import"))]));
    assert_eq!(reply.status, 200, "{reply:?}");
    assert_eq!(reply.body.get("activate"), Some(&s("plugin")));
    assert!(reply.body.get("importer").is_some());
}

// ---- Resume ----------------------------------------------------------------------------------------------------------

#[test]
fn resume_success_and_fatal() {
    let setup = Setup::new();
    let reply = setup.resume(body(&[
        ("plugin", s(PLUGIN)),
        ("list", body(&[("plugin_status", s("paused"))])),
    ]));
    assert_eq!(reply.status, 200, "{reply:?}");
    assert_eq!(
        reply.body,
        target(
            Some("plugins.php?resume=true&plugin_status=paused&paged=1&s="),
            None
        )
    );
    assert_eq!(
        *setup.plugins().calls.borrow(),
        vec![format!("resume {PLUGIN}")]
    );
    assert_eq!(*setup.world.guard.runs.borrow(), vec![GuardContext::Resume]);
    assert_eq!(
        *setup.world.writes.runs.borrow(),
        vec![("plugin".to_owned(), true)]
    );

    let setup = Setup::new();
    setup.script(GuardScript::Fatal);
    let reply = setup.resume(plugin_body());
    assert_eq!(reply.status, 500);
    assert_eq!(code(&reply), Some("plugin_activation_fatal"));
    assert_eq!(
        message(&reply),
        Some("Plugin could not be resumed because it triggered a fatal error.")
    );
    assert_eq!(
        data(&reply, "redirect"),
        Some(&s(
            "plugins.php?error=resuming&plugin_status=all&paged=1&s=&_error_nonce=nonce-plugin-resume-error_hello/hello.php"
        ))
    );
}

#[test]
fn resume_error_is_a_text_error() {
    let setup = Setup::new();
    *setup.plugins().fails.borrow_mut() = Some(PluginError {
        code: "could_not_resume_plugin".into(),
        message: "Could not resume the plugin.".into(),
        data: PhpValue::Null,
    });
    let reply = setup.resume(plugin_body());
    assert_eq!(reply.status, 400);
    assert_eq!(code(&reply), Some("could_not_resume_plugin"));
}

#[test]
fn resume_needs_resume_plugins_403() {
    let setup = Setup::new();
    setup.world.identity.grant(4, "activate_plugins");
    let reply = setup.post(PLUGINS_RESUME, Some(4), plugin_body());
    assert_eq!(reply.status, 403);
    assert_eq!(code(&reply), Some("plugin_forbidden"));
    assert_eq!(
        message(&reply),
        Some("Sorry, you are not allowed to resume this plugin.")
    );
}

#[test]
fn resume_on_multisite_is_400() {
    let mut world = World::new();
    world.multisite = true;
    for cap in ["activate_plugins", "resume_plugins", "resume_plugin"] {
        world.identity.grant(1, cap);
    }
    let setup = Setup {
        world: Rc::new(world),
        plugins: Some(Rc::new(FakePlugins::default())),
        nonces: None,
    };
    let reply = setup.resume(plugin_body());
    assert_eq!(reply.status, 400);
    assert_eq!(code(&reply), Some("plugin_resume_multisite"));
    assert_eq!(message(&reply), Some("Could not resume the plugin."));
    assert!(setup.plugins().calls.borrow().is_empty());
}
