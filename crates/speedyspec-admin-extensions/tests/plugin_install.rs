//! Add Plugins' routes (`POST plugins/install`, `GET plugins/information`, `POST plugins/favorites-user`) and the
//! plugin-install card.

mod support;

use std::collections::BTreeMap;
use std::rc::Rc;

use indexmap::IndexMap;
use speedyspec_admin::{MemoryPageRegistry, MemoryRouteRegistry};
use speedyspec_admin_contracts::{AdminCall, AdminReply, RouteHandler, RouteName, RouteRegistry};
use speedyspec_admin_extensions::{
    ExtensionPortsFactory, PLUGINS_FAVORITES_USER, PLUGINS_INFORMATION, PLUGINS_INSTALL,
    extensions_operations, extensions_registrar, plugin_install_card,
};
use speedyspec_operation_contracts::{Kind, Value};
use speedyspec_php_serialize::PhpValue;
use speedyspec_rest_contracts::RestMethod;
use speedyspec_wp_meta_contracts::UpdateOutcome;
use speedyspec_wp_upgrader_contracts::PackageSource;

use support::{
    FakeDirectory, FakeHelpers, FakePlugins, FakeUpdateChecks, FakeUpgrader, World, hook_list,
    php_array, php_object, php_str, s,
};

const USER: u64 = 7;

/// The areas each test binds; `None` is unbound.
struct Setup {
    world: Rc<World>,
    plugins: Option<Rc<FakePlugins>>,
    directory: Option<Rc<FakeDirectory>>,
    upgrader: Option<Rc<FakeUpgrader>>,
    checks: Option<Rc<FakeUpdateChecks>>,
}

impl Setup {
    /// User 7 may install, update and activate plugins; WordPress.org knows `hello` (1.0, `Hello`), and installing it
    /// puts `hello/hello.php` (1.0) in the plugins folder.
    fn new() -> Setup {
        let mut world = World::new();
        world.helpers = Rc::new(FakeHelpers {
            user: USER,
            ..FakeHelpers::default()
        });
        for cap in ["install_plugins", "update_plugins", "activate_plugin"] {
            world.identity.grant(USER, cap);
        }
        world
            .options
            .values
            .borrow_mut()
            .insert("active_plugins".into(), hook_list(&[]));
        let plugins = Rc::new(FakePlugins::default());
        let directory = FakeDirectory::default();
        directory
            .plugins
            .borrow_mut()
            .insert("hello".into(), Ok(hello_api()));
        let upgrader = FakeUpgrader::default();
        upgrader.asks_credentials.set(false);
        let installed = plugins.clone();
        *upgrader.on_upgrade.borrow_mut() = Some(Box::new(move || {
            installed.install("hello/hello.php", "Hello");
        }));
        Setup {
            world: Rc::new(world),
            plugins: Some(plugins),
            directory: Some(Rc::new(directory)),
            upgrader: Some(Rc::new(upgrader)),
            checks: Some(Rc::new(FakeUpdateChecks::default())),
        }
    }

    fn factory(&self) -> ExtensionPortsFactory {
        let world = self.world.clone();
        let (plugins, directory, upgrader, checks) = (
            self.plugins.clone(),
            self.directory.clone(),
            self.upgrader.clone(),
            self.checks.clone(),
        );
        Rc::new(move || {
            let mut ports = world.ports();
            ports.plugins = plugins.clone().map(|p| p as _);
            ports.directory = directory.clone().map(|d| d as _);
            ports.upgrader = upgrader.clone().map(|u| u as _);
            ports.update_checks = checks.clone().map(|c| c as _);
            ports
        })
    }

    fn call(route: &str, method: RestMethod, user: Option<u64>, body: Value) -> AdminCall {
        let query = match (&method, &body) {
            (RestMethod::Get, Value::Map(map)) => {
                map.iter().map(|(k, v)| (k.clone(), v.clone())).collect()
            }
            _ => BTreeMap::new(),
        };
        AdminCall {
            route: RouteName::new(route).unwrap(),
            method,
            path_params: BTreeMap::new(),
            query,
            body: if method == RestMethod::Get {
                Value::Null
            } else {
                body
            },
            user,
            headers: BTreeMap::new(),
            raw_body: Vec::new(),
        }
    }

    /// `POST plugins/install` with `body`, as `user`, through the operation the registrar names.
    fn install_as(&self, user: Option<u64>, body: Value) -> AdminReply {
        let routes = MemoryRouteRegistry::new();
        extensions_registrar(self.factory())(&MemoryPageRegistry::new(), &routes);
        let registered = routes
            .routes()
            .into_iter()
            .find(|r| r.name.as_str() == PLUGINS_INSTALL)
            .expect("the route is registered");
        assert_eq!(registered.route, "/plugins/install");
        assert_eq!(registered.methods, vec![RestMethod::Post]);
        let RouteHandler::Operation(name) = registered.handler else {
            panic!("plugins/install is an operation");
        };
        let operation = extensions_operations(self.factory())
            .into_iter()
            .find(|o| o.spec.name.as_str() == name)
            .expect("the operation");
        assert_eq!(operation.spec.kind, Kind::Command);
        assert!(operation.spec.exposed_on("rest"));
        let call = Setup::call(PLUGINS_INSTALL, RestMethod::Post, user, body);
        operation.handler.handle(&call).expect("an answer")
    }

    fn install(&self, slug: &str) -> AdminReply {
        self.install_as(Some(USER), Value::map([("slug", s(slug))]))
    }

    /// A plain route, as `user`.
    fn plain(&self, route: &str, method: RestMethod, user: Option<u64>, body: Value) -> AdminReply {
        let routes = MemoryRouteRegistry::new();
        extensions_registrar(self.factory())(&MemoryPageRegistry::new(), &routes);
        let registered = routes
            .routes()
            .into_iter()
            .find(|r| r.name.as_str() == route)
            .expect("the route is registered");
        assert_eq!(registered.methods, vec![method]);
        let RouteHandler::Plain(handler) = registered.handler else {
            panic!("{route} is plain");
        };
        handler
            .handle(&Setup::call(route, method, user, body))
            .expect("an answer")
    }

    fn information(&self, slug: &str, section: &str) -> AdminReply {
        self.plain(
            PLUGINS_INFORMATION,
            RestMethod::Get,
            Some(USER),
            Value::map([("slug", s(slug)), ("section", s(section))]),
        )
    }

    fn favorites_as(&self, user: Option<u64>, name: &str) -> AdminReply {
        self.plain(
            PLUGINS_FAVORITES_USER,
            RestMethod::Post,
            user,
            Value::map([("user", s(name))]),
        )
    }
}

/// `plugins_api( 'plugin_information' )` for `hello`, as WordPress.org answers it.
fn hello_api() -> PhpValue {
    php_object(vec![
        ("name", php_str("Hello")),
        ("slug", php_str("hello")),
        ("version", php_str("1.0")),
        (
            "download_link",
            php_str("https://downloads.wordpress.org/plugin/hello.1.0.zip"),
        ),
        ("short_description", php_str("Says <b>hello</b>.")),
        ("active_installs", PhpValue::Int(5000)),
        ("rating", PhpValue::Int(90)),
        ("num_ratings", PhpValue::Int(12)),
    ])
}

fn code(reply: &AdminReply) -> Value {
    reply.body.get("code").cloned().unwrap_or(Value::Null)
}

fn message(reply: &AdminReply) -> Value {
    reply.body.get("message").cloned().unwrap_or(Value::Null)
}

fn field(reply: &AdminReply, name: &str) -> Value {
    reply.body.get(name).cloned().unwrap_or(Value::Null)
}

#[test]
fn install_needs_install_plugins_403() {
    let setup = Setup::new();
    let reply = setup.install_as(Some(8), Value::map([("slug", s("hello"))]));
    assert_eq!(reply.status, 403);
    assert_eq!(code(&reply), s("plugin_forbidden"));
    assert_eq!(
        message(&reply),
        s("Sorry, you are not allowed to install plugins on this site.")
    );
    // Nothing was asked of WordPress.org, nothing installed.
    assert!(setup.directory.as_ref().unwrap().calls.borrow().is_empty());
    assert!(setup.upgrader.as_ref().unwrap().calls.borrow().is_empty());
    assert!(setup.world.writes.runs.borrow().is_empty());

    let reply = setup.install_as(None, Value::map([("slug", s("hello"))]));
    assert_eq!(reply.status, 401);
    assert_eq!(code(&reply), s("rest_not_logged_in"));
}

#[test]
fn empty_slug_is_400_no_plugin_specified() {
    let setup = Setup::new();
    // `sanitize_key()` leaves nothing.
    let reply = setup.install("!!!");
    assert_eq!(reply.status, 400);
    assert_eq!(code(&reply), s("no_plugin_specified"));
    assert_eq!(message(&reply), s("No plugin specified."));
    assert_eq!(
        reply.body.get("data"),
        Some(&Value::map([("status", Value::Int(400))]))
    );
    assert!(setup.directory.as_ref().unwrap().calls.borrow().is_empty());

    // A missing slug is the REST server's own refusal.
    let reply = setup.install_as(Some(USER), Value::Map(IndexMap::new()));
    assert_eq!(reply.status, 400);
    assert_eq!(code(&reply), s("rest_missing_callback_param"));
}

#[test]
fn directory_error_is_500_with_its_code() {
    let setup = Setup::new();
    let reply = setup.install("missing");
    assert_eq!(reply.status, 500);
    assert_eq!(code(&reply), s("plugins_api_failed"));
    assert_eq!(message(&reply), s("Plugin not found."));
    // `plugins_api()` was asked for the slug, without sections; nothing was installed.
    let calls = setup.directory.as_ref().unwrap().calls.borrow().clone();
    assert_eq!(
        calls,
        vec![(
            "missing".to_owned(),
            php_array(vec![("sections", PhpValue::Bool(false))])
        )]
    );
    assert!(setup.upgrader.as_ref().unwrap().calls.borrow().is_empty());

    // An unbound directory is unavailable, before anything is installed.
    let mut setup = Setup::new();
    setup.directory = None;
    let reply = setup.install("hello");
    assert_eq!(reply.status, 501);
    assert_eq!(code(&reply), s("ss_admin_unavailable"));
    assert!(setup.upgrader.as_ref().unwrap().calls.borrow().is_empty());
}

#[test]
fn install_success_offers_activation() {
    let setup = Setup::new();
    let reply = setup.install("Hello");
    assert_eq!(reply.status, 200, "{:?}", reply.body);
    assert_eq!(
        *setup.upgrader.as_ref().unwrap().calls.borrow(),
        vec![format!(
            "install_plugin {:?} \"\"",
            PackageSource::Url("https://downloads.wordpress.org/plugin/hello.1.0.zip".into())
        )]
    );
    assert_eq!(field(&reply, "slug"), s("hello"));
    assert_eq!(field(&reply, "pluginName"), s("Hello"));
    assert_eq!(field(&reply, "plugin"), s("hello/hello.php"));
    assert_eq!(
        field(&reply, "activate"),
        Value::map([("allowed", Value::Bool(true)), ("reason", Value::Null)])
    );
    // The `plugin-install` part: the fresh card of the slug.
    let card = field(&reply, "card");
    assert_eq!(card.get("slug"), Some(&s("hello")));
    assert_eq!(card.get("name"), Some(&s("Hello")));
    let button = card.get("button").cloned().unwrap_or(Value::Null);
    assert_eq!(button.get("action"), Some(&s("activate")));
    assert_eq!(button.get("file"), Some(&s("hello/hello.php")));
    assert_eq!(
        button.get("request"),
        Some(&Value::map([
            ("method", s("POST")),
            ("path", s("plugins/activate")),
            ("body", Value::map([("plugin", s("hello/hello.php"))])),
        ]))
    );
    // It ran as a write, redirects recorded.
    assert_eq!(
        *setup.world.writes.runs.borrow(),
        vec![("plugin".to_owned(), true)]
    );

    // A required plugin installed but inactive: not allowed yet.
    let setup = Setup::new();
    setup
        .plugins
        .as_ref()
        .unwrap()
        .install("dep/dep.php", "Dep");
    let installed = setup.plugins.clone().unwrap();
    *setup.upgrader.as_ref().unwrap().on_upgrade.borrow_mut() = Some(Box::new(move || {
        installed.install("hello/hello.php", "Hello");
        installed
            .plugins
            .borrow_mut()
            .last_mut()
            .unwrap()
            .requires_plugins = vec!["dep".into(), "zeta".into()];
    }));
    let reply = setup.install("hello");
    assert_eq!(
        field(&reply, "activate"),
        Value::map([
            ("allowed", Value::Bool(false)),
            (
                "reason",
                s("The following plugins must be activated first: dep, zeta.")
            ),
        ])
    );
    // The required slugs went through their filter.
    assert_eq!(
        setup.world.hooks.args_of("wp_plugin_dependencies_slug"),
        vec![vec![s("dep")], vec![s("zeta")]]
    );
}

/// A plugin of the API, as the card reads it.
fn card_plugin() -> Value {
    Value::map([
        ("slug", s("hello")),
        ("name", s("Hello")),
        ("version", s("1.0")),
        ("short_description", s("Says hello.")),
        ("author", s("<a href=\"https://acme.test\">Acme</a>")),
        ("active_installs", Value::Int(0)),
        ("tested", s("7.4")),
        ("rating", Value::Int(90)),
        ("num_ratings", Value::Int(3)),
        (
            "icons",
            Value::map([
                ("1x", s("https://ps.w.org/hello/icon.png")),
                ("default", s("x")),
            ]),
        ),
    ])
}

#[test]
fn card_hooks_fire_only_with_callbacks() {
    let setup = Setup::new();
    let p = (setup.factory())();
    let card = plugin_install_card(&p, &card_plugin(), &IndexMap::new()).expect("a card");
    let fired: Vec<String> = setup
        .world
        .hooks
        .fired
        .borrow()
        .iter()
        .map(|(hook, _)| hook.clone())
        .collect();
    assert!(fired.contains(&"plugin_install_description".to_owned()));
    assert!(!fired.contains(&"plugin_install_action_links".to_owned()));
    assert_eq!(
        setup.world.hooks.args_of("plugin_install_description")[0],
        vec![s("Says hello."), card_plugin()]
    );
    assert_eq!(card.get("actionsHtml"), Some(&Value::Null));
    assert_eq!(card.get("detailsAction"), Some(&Value::Bool(true)));
    assert_eq!(
        card.get("icon"),
        Some(&s("https://ps.w.org/hello/icon.png"))
    );
    assert_eq!(
        card.get("activeInstalls"),
        Some(&s("Less Than 10 Active Installations"))
    );
    assert_eq!(
        card.get("author"),
        Some(&s("By <a href=\"https://acme.test\">Acme</a>"))
    );
    let compatibility = card.get("compatibility").cloned().unwrap();
    assert_eq!(compatibility.get("status"), Some(&s("compatible")));
    // WordPress.org has it: an install button.
    let button = card.get("button").cloned().unwrap();
    assert_eq!(button.get("action"), Some(&s("install")));

    // With a callback: the filter runs, and what it adds is the card's actions.
    let setup = Setup::new();
    setup
        .world
        .helpers
        .filters
        .borrow_mut()
        .push("plugin_install_action_links".into());
    setup.world.hooks.answers.borrow_mut().insert(
        "plugin_install_action_links".into(),
        Value::List(vec![s("<a href=\"#x\">Extra</a>")]),
    );
    let p = (setup.factory())();
    let card = plugin_install_card(&p, &card_plugin(), &IndexMap::new()).expect("a card");
    let args = setup.world.hooks.args_of("plugin_install_action_links");
    assert_eq!(args.len(), 1);
    assert_eq!(args[0][1], card_plugin());
    assert_eq!(
        card.get("actionsHtml"),
        Some(&s("<li><a href=\"#x\">Extra</a></li>"))
    );
    // The filter removed both core links.
    assert_eq!(card.get("button"), Some(&Value::Null));
    assert_eq!(card.get("detailsAction"), Some(&Value::Bool(false)));
}

#[test]
fn card_button_label_is_decoded_as_get_attribute_reads_it() {
    // wp_kses leaves `&` as `&amp;`; the reference reads the label back with
    // `WP_HTML_Tag_Processor::get_attribute()`, which decodes it.
    let setup = Setup::new();
    let p = (setup.factory())();
    let mut plugin = card_plugin();
    if let Value::Map(map) = &mut plugin {
        map.insert("name".into(), s("Hello &amp; Co"));
        map.insert(
            "download_link".into(),
            s("https://downloads.wordpress.org/plugin/hello.zip"),
        );
    }
    let card = plugin_install_card(&p, &plugin, &IndexMap::new()).expect("a card");
    let button = card.get("button").cloned().unwrap();
    assert_eq!(button.get("action"), Some(&s("install")));
    assert_eq!(button.get("disabled"), Some(&Value::Bool(false)));
    assert_eq!(
        button.get("ariaLabel"),
        Some(&s("Install Hello & Co 1.0 now"))
    );
}

#[test]
fn information_kses_and_links() {
    let setup = Setup::new();
    setup
        .directory
        .as_ref()
        .unwrap()
        .plugins
        .borrow_mut()
        .insert(
            "hello".into(),
            Ok(php_object(vec![
                ("name", php_str("Hello &amp; Co")),
                ("slug", php_str("hello")),
                ("version", php_str("1.0")),
                (
                    "download_link",
                    php_str("https://downloads.wordpress.org/plugin/hello.zip"),
                ),
                (
                    "sections",
                    php_array(vec![(
                        "description",
                        php_str("<p>Hi<script>alert(1)</script> <a href=\"faq/\">FAQ</a></p>"),
                    )]),
                ),
                (
                    "banners",
                    php_array(vec![("low", php_str("https://ps.w.org/hello/banner.png"))]),
                ),
            ])),
        );
    let reply = setup.information("hello", "description");
    assert_eq!(reply.status, 200, "{:?}", reply.body);
    assert_eq!(field(&reply, "slug"), s("hello"));
    assert_eq!(field(&reply, "name"), s("Hello & Co"));
    assert_eq!(field(&reply, "section"), s("description"));
    let sections = field(&reply, "sections");
    let Value::List(sections) = sections else {
        panic!("sections");
    };
    assert_eq!(sections.len(), 1);
    assert_eq!(sections[0].get("title"), Some(&s("Description")));
    let html = sections[0].get("html").cloned().unwrap();
    assert_eq!(
        html,
        s(
            "<p>Hialert(1) <a target=\"_blank\" href=\"https://wordpress.org/plugins/hello/faq/\">FAQ</a></p>"
        )
    );
    // The section went through install_plugin_information()'s list.
    assert!(
        setup
            .world
            .helpers
            .kses_calls
            .borrow()
            .iter()
            .any(|(markup, list)| markup.contains("<script>") && list.contains("blockquote"))
    );
    // A missing high banner is the low one.
    assert_eq!(
        field(&reply, "banners"),
        Value::map([
            ("low", s("https://ps.w.org/hello/banner.png")),
            ("high", s("https://ps.w.org/hello/banner.png")),
        ])
    );
    assert_eq!(field(&reply, "rating"), Value::Null);
    let button = field(&reply, "button");
    assert_eq!(button.get("action"), Some(&s("install")));
    assert_eq!(reply.body.get("unavailable"), None);

    // The API's error keeps its markup, 500.
    let reply = setup.information("missing", "");
    assert_eq!(reply.status, 500);
    assert_eq!(code(&reply), s("plugins_api_failed"));
}

#[test]
fn information_unknown_section_falls_back_to_the_first() {
    let setup = Setup::new();
    setup
        .directory
        .as_ref()
        .unwrap()
        .plugins
        .borrow_mut()
        .insert(
            "hello".into(),
            Ok(php_object(vec![
                ("name", php_str("Hello")),
                (
                    "sections",
                    php_array(vec![
                        ("installation", php_str("<p>Install</p>")),
                        ("reviews", php_str("<p>Great</p>")),
                        ("other_notes", php_str("<p>Notes</p>")),
                    ]),
                ),
            ])),
        );
    let reply = setup.information("hello", "nope");
    assert_eq!(field(&reply, "section"), s("installation"));
    // The slug the request named, when the API gives none.
    assert_eq!(field(&reply, "slug"), s("hello"));
    let Value::List(sections) = field(&reply, "sections") else {
        panic!("sections");
    };
    // No ratings: no Reviews tab.
    let names: Vec<Value> = sections
        .iter()
        .map(|s| s.get("name").cloned().unwrap())
        .collect();
    assert_eq!(names, vec![s("installation"), s("other_notes")]);
    assert_eq!(sections[1].get("title"), Some(&s("Other Notes")));
    // No download link: no button.
    assert_eq!(field(&reply, "button"), Value::Null);
}

#[test]
fn information_without_directory_is_unavailable() {
    let mut setup = Setup::new();
    setup.directory = None;
    let reply = setup.information("hello", "description");
    assert_eq!(reply.status, 200);
    assert_eq!(field(&reply, "slug"), s("hello"));
    assert_eq!(field(&reply, "name"), s(""));
    assert_eq!(field(&reply, "sections"), Value::List(Vec::new()));
    assert_eq!(field(&reply, "rating"), Value::Null);
    assert_eq!(field(&reply, "button"), Value::Null);
    assert_eq!(field(&reply, "facts").get("version"), Some(&Value::Null));
    assert_eq!(
        field(&reply, "unavailable"),
        Value::List(vec![s("extension-directory")])
    );

    // The read checks its capability first.
    let reply = setup.plain(
        PLUGINS_INFORMATION,
        RestMethod::Get,
        Some(8),
        Value::map([("slug", s("hello"))]),
    );
    assert_eq!(reply.status, 403);
    assert_eq!(code(&reply), s("plugin_forbidden"));
}

#[test]
fn favorites_saves_meta_and_redirects() {
    let setup = Setup::new();
    let reply = setup.favorites_as(Some(USER), "matt");
    assert_eq!(reply.status, 200, "{:?}", reply.body);
    assert_eq!(
        reply.body,
        Value::map([
            ("saved", Value::Int(42)),
            ("redirect", s("plugin-install.php?tab=favorites")),
            ("location", Value::Null),
        ])
    );
    assert_eq!(
        *setup.world.meta.updates.borrow(),
        vec![(
            "user".to_owned(),
            USER,
            b"wporg_favorites".to_vec(),
            php_str("matt")
        )]
    );
    assert_eq!(
        *setup.world.writes.runs.borrow(),
        vec![("plugin".to_owned(), true)]
    );

    // A changed name is `true`, an unchanged one `false`.
    *setup.world.meta.outcome.borrow_mut() = Some(Ok(UpdateOutcome::Updated));
    assert_eq!(
        field(&setup.favorites_as(Some(USER), "other"), "saved"),
        Value::Bool(true)
    );
    *setup.world.meta.outcome.borrow_mut() = Some(Ok(UpdateOutcome::Unchanged));
    assert_eq!(
        field(&setup.favorites_as(Some(USER), "other"), "saved"),
        Value::Bool(false)
    );
}

#[test]
fn favorites_empty_user_is_400() {
    let setup = Setup::new();
    for name in ["", "0"] {
        let reply = setup.favorites_as(Some(USER), name);
        assert_eq!(reply.status, 400);
        assert_eq!(code(&reply), s("wporg_username_missing"));
        assert_eq!(message(&reply), s("Please enter a username."));
    }
    assert!(setup.world.meta.updates.borrow().is_empty());

    // Neither capability: refused before anything.
    let reply = setup.favorites_as(Some(8), "matt");
    assert_eq!(reply.status, 403);
    assert_eq!(code(&reply), s("plugin_forbidden"));
    assert_eq!(message(&reply), s("Sorry, you are not allowed to do that."));
    let reply = setup.favorites_as(None, "matt");
    assert_eq!(reply.status, 401);
}

#[test]
fn favorites_works_with_no_area_bound() {
    let mut world = World::new();
    world.helpers = Rc::new(FakeHelpers {
        user: 9,
        ..FakeHelpers::default()
    });
    // `install_themes` alone is enough.
    world.identity.grant(9, "install_themes");
    let world = Rc::new(world);
    let setup = Setup {
        world,
        plugins: None,
        directory: None,
        upgrader: None,
        checks: None,
    };
    let reply = setup.favorites_as(Some(9), "matt");
    assert_eq!(reply.status, 200, "{:?}", reply.body);
    assert_eq!(field(&reply, "saved"), Value::Int(42));
    assert_eq!(setup.world.meta.updates.borrow()[0].1, 9);
}
