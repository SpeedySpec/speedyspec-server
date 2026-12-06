//! Add Themes' routes (`GET themes/directory`, `POST themes/install`, `POST themes/favorites-user`).

mod support;

use std::collections::BTreeMap;
use std::rc::Rc;

use speedyspec_admin::{MemoryPageRegistry, MemoryRouteRegistry};
use speedyspec_admin_contracts::{AdminCall, AdminReply, RouteHandler, RouteName, RouteRegistry};
use speedyspec_admin_extensions::{
    ExtensionPortsFactory, THEMES_DIRECTORY, THEMES_FAVORITES_USER, THEMES_INSTALL,
    extensions_operations, extensions_registrar,
};
use speedyspec_operation_contracts::{Kind, Value};
use speedyspec_php_serialize::{PhpKey, PhpValue};
use speedyspec_rest_contracts::RestMethod;
use speedyspec_wp_extension_directory_contracts::DirectoryError;
use speedyspec_wp_meta_contracts::UpdateOutcome;
use speedyspec_wp_upgrader_contracts::PackageSource;

use support::{
    FakeDirectory, FakeHelpers, FakeThemes, FakeUpgrader, World, php_array, php_object, php_str, s,
};

const USER: u64 = 7;

/// The areas each test binds; `None` is unbound.
struct Setup {
    world: Rc<World>,
    themes: Option<Rc<FakeThemes>>,
    directory: Option<Rc<FakeDirectory>>,
    upgrader: Option<Rc<FakeUpgrader>>,
}

impl Setup {
    /// User 7 may install, switch and customize themes; WordPress.org knows `twentyfive` (`Twenty Five`), and
    /// installing it puts the theme in the themes folder.
    fn new() -> Setup {
        Setup::with(World::new())
    }

    fn with(mut world: World) -> Setup {
        world.helpers = Rc::new(FakeHelpers {
            user: USER,
            ..FakeHelpers::default()
        });
        for cap in [
            "install_themes",
            "switch_themes",
            "edit_theme_options",
            "customize",
        ] {
            world.identity.grant(USER, cap);
        }
        let themes = Rc::new(FakeThemes::default());
        let directory = FakeDirectory::default();
        directory
            .themes
            .borrow_mut()
            .insert("twentyfive".into(), Ok(twentyfive_api()));
        let upgrader = FakeUpgrader::default();
        upgrader.asks_credentials.set(false);
        let installed = themes.clone();
        *upgrader.on_upgrade.borrow_mut() = Some(Box::new(move || {
            installed.install("twentyfive", "Twenty Five", true);
        }));
        Setup {
            world: Rc::new(world),
            themes: Some(themes),
            directory: Some(Rc::new(directory)),
            upgrader: Some(Rc::new(upgrader)),
        }
    }

    fn directory(&self) -> &FakeDirectory {
        self.directory.as_ref().unwrap()
    }

    fn factory(&self) -> ExtensionPortsFactory {
        let world = self.world.clone();
        let (themes, directory, upgrader) = (
            self.themes.clone(),
            self.directory.clone(),
            self.upgrader.clone(),
        );
        Rc::new(move || {
            let mut ports = world.ports();
            ports.themes = themes.clone().map(|t| t as _);
            ports.directory = directory.clone().map(|d| d as _);
            ports.upgrader = upgrader.clone().map(|u| u as _);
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

    /// An operation route, as `user`, through the operation the registrar names.
    fn operation(
        &self,
        route: &str,
        path: &str,
        method: RestMethod,
        kind: Kind,
        user: Option<u64>,
        body: Value,
    ) -> AdminReply {
        let routes = MemoryRouteRegistry::new();
        extensions_registrar(self.factory())(&MemoryPageRegistry::new(), &routes);
        let registered = routes
            .routes()
            .into_iter()
            .find(|r| r.name.as_str() == route)
            .expect("the route is registered");
        assert_eq!(registered.route, path);
        assert_eq!(registered.methods, vec![method]);
        let RouteHandler::Operation(name) = registered.handler else {
            panic!("{route} is an operation");
        };
        let operation = extensions_operations(self.factory())
            .into_iter()
            .find(|o| o.spec.name.as_str() == name)
            .expect("the operation");
        assert_eq!(operation.spec.kind, kind);
        assert!(operation.spec.exposed_on("rest"));
        let call = Setup::call(route, method, user, body);
        operation.handler.handle(&call).expect("an answer")
    }

    fn query_as(&self, user: Option<u64>, query: Value) -> AdminReply {
        self.operation(
            THEMES_DIRECTORY,
            "/themes/directory",
            RestMethod::Get,
            Kind::Query,
            user,
            query,
        )
    }

    fn query(&self, query: Value) -> AdminReply {
        self.query_as(Some(USER), query)
    }

    fn install_as(&self, user: Option<u64>, body: Value) -> AdminReply {
        self.operation(
            THEMES_INSTALL,
            "/themes/install",
            RestMethod::Post,
            Kind::Command,
            user,
            body,
        )
    }

    fn install(&self, slug: &str) -> AdminReply {
        self.install_as(Some(USER), Value::map([("slug", s(slug))]))
    }

    fn favorites_as(&self, user: Option<u64>, name: &str) -> AdminReply {
        let routes = MemoryRouteRegistry::new();
        extensions_registrar(self.factory())(&MemoryPageRegistry::new(), &routes);
        let registered = routes
            .routes()
            .into_iter()
            .find(|r| r.name.as_str() == THEMES_FAVORITES_USER)
            .expect("the route is registered");
        assert_eq!(registered.route, "/themes/favorites-user");
        assert_eq!(registered.methods, vec![RestMethod::Post]);
        let RouteHandler::Plain(handler) = registered.handler else {
            panic!("themes/favorites-user is plain");
        };
        let body = Value::map([("user", s(name))]);
        handler
            .handle(&Setup::call(
                THEMES_FAVORITES_USER,
                RestMethod::Post,
                user,
                body,
            ))
            .expect("an answer")
    }
}

/// `themes_api( 'theme_information' )` for `twentyfive`, as WordPress.org answers it.
fn twentyfive_api() -> PhpValue {
    php_object(vec![
        ("name", php_str("Twenty Five")),
        ("slug", php_str("twentyfive")),
        ("version", php_str("1.0")),
        (
            "download_link",
            php_str("https://downloads.wordpress.org/theme/twentyfive.1.0.zip"),
        ),
    ])
}

/// A theme of `query_themes`' answer.
fn directory_theme(slug: &str, name: &str) -> PhpValue {
    php_object(vec![
        ("slug", php_str(slug)),
        ("name", php_str(name)),
        ("version", php_str("2.0")),
        ("author", php_str("Acme")),
        ("description", php_str("A <script>theme</script>.")),
        (
            "screenshot_url",
            php_str("https://ts.w.org/themes/shot.png"),
        ),
        ("rating", PhpValue::Int(80)),
        ("num_ratings", PhpValue::Int(3)),
    ])
}

/// `query_themes`' answer: `info` and `themes` (an array item is not a theme and is skipped).
fn page_of_themes() -> PhpValue {
    php_object(vec![
        (
            "info",
            php_array(vec![
                ("page", PhpValue::Int(2)),
                ("pages", PhpValue::Int(5)),
                ("results", php_str("421")),
            ]),
        ),
        (
            "themes",
            PhpValue::Array(vec![
                (PhpKey::Int(0), directory_theme("astra", "Astra")),
                (
                    PhpKey::Int(1),
                    php_array(vec![("slug", php_str("not-a-theme"))]),
                ),
                (PhpKey::Int(2), directory_theme("twentyfive", "Twenty Five")),
            ]),
        ),
    ])
}

/// A PHP array with string keys, as the arguments `query_themes` is given.
fn args(entries: Vec<(&str, PhpValue)>) -> PhpValue {
    php_array(entries)
}

fn reviews_url_only() -> PhpValue {
    php_array(vec![("reviews_url", PhpValue::Bool(true))])
}

fn field(reply: &AdminReply, name: &str) -> Value {
    reply.body.get(name).cloned().unwrap_or(Value::Null)
}

// ---- themes/directory -------------------------------------------------------------------------------------------

#[test]
fn directory_asks_for_100_per_page_and_reviews_url_only() {
    let setup = Setup::new();
    *setup.directory().query.borrow_mut() = Some(Ok(page_of_themes()));
    setup
        .themes
        .as_ref()
        .unwrap()
        .install("twentyfive", "Twenty Five", false);
    let reply = setup.query(Value::map([
        ("browse", s("popular")),
        ("search", s("  blocks ")),
        ("author", s("")),
        ("tag", Value::List(vec![s("dark"), s(" "), s("grid ")])),
        ("page", s("2")),
    ]));
    assert_eq!(reply.status, 200, "{:?}", reply.body);
    // Only the parameters given (sanitized, an empty one left out), after `per_page` and `fields`.
    assert_eq!(
        *setup.directory().queries.borrow(),
        vec![args(vec![
            ("per_page", PhpValue::Int(100)),
            ("fields", reviews_url_only()),
            ("browse", php_str("popular")),
            ("search", php_str("blocks")),
            (
                "tag",
                PhpValue::Array(vec![
                    (PhpKey::Int(0), php_str("dark")),
                    (PhpKey::Int(1), php_str("grid")),
                ]),
            ),
            ("page", PhpValue::Int(2)),
        ])]
    );
    assert_eq!(
        field(&reply, "info"),
        Value::map([
            ("page", Value::Int(2)),
            ("pages", Value::Int(5)),
            ("results", Value::Int(421)),
        ])
    );
    // The objects as cards, in order, with the installed folders.
    let Value::List(themes) = field(&reply, "themes") else {
        panic!("themes is a list: {:?}", reply.body);
    };
    assert_eq!(themes.len(), 2);
    assert_eq!(themes[0].get("slug"), Some(&s("astra")));
    assert_eq!(themes[0].get("installed"), Some(&Value::Bool(false)));
    assert_eq!(themes[1].get("slug"), Some(&s("twentyfive")));
    assert_eq!(themes[1].get("installed"), Some(&Value::Bool(true)));
    // The default `$allowedtags` (R10).
    assert!(
        setup
            .world
            .helpers
            .kses_calls
            .borrow()
            .iter()
            .any(|(html, allowed)| html == "A <script>theme</script>." && allowed == "AllowedTags")
    );
    assert_eq!(reply.body.get("unavailable"), None);
}

#[test]
fn directory_filter_named_after_browse() {
    // No browse: the `search` filter, with the arguments as asked.
    let setup = Setup::new();
    let reply = setup.query(Value::map([("search", s("dark"))]));
    assert_eq!(reply.status, 200, "{:?}", reply.body);
    let expected = Value::map([
        ("per_page", Value::Int(100)),
        ("fields", Value::map([("reviews_url", Value::Bool(true))])),
        ("search", s("dark")),
    ]);
    assert_eq!(
        setup
            .world
            .hooks
            .args_of("install_themes_table_api_args_search"),
        vec![vec![expected]]
    );
    // The answer with nothing in it.
    assert_eq!(
        reply.body,
        Value::map([
            (
                "info",
                Value::map([
                    ("page", Value::Int(1)),
                    ("pages", Value::Int(0)),
                    ("results", Value::Int(0)),
                ]),
            ),
            ("themes", Value::List(Vec::new())),
        ])
    );

    // A browse names the filter; what it answers is what themes_api() is asked.
    let setup = Setup::new();
    setup.world.hooks.answers.borrow_mut().insert(
        "install_themes_table_api_args_new".into(),
        Value::map([("browse", s("new")), ("per_page", Value::Int(3))]),
    );
    setup.query(Value::map([("browse", s("new"))]));
    assert_eq!(
        setup
            .world
            .hooks
            .args_of("install_themes_table_api_args_new")
            .len(),
        1
    );
    assert!(
        setup
            .world
            .hooks
            .args_of("install_themes_table_api_args_search")
            .is_empty()
    );
    assert_eq!(
        *setup.directory().queries.borrow(),
        vec![args(vec![
            ("browse", php_str("new")),
            ("per_page", PhpValue::Int(3)),
        ])]
    );

    // themes_api()'s error: its code, its message as text, its status or 500.
    let setup = Setup::new();
    *setup.directory().query.borrow_mut() = Some(Err(DirectoryError {
        code: "themes_api_failed".into(),
        message: "An <em>unexpected</em> error.".into(),
        data: PhpValue::Null,
    }));
    let reply = setup.query(Value::Map(Default::default()));
    assert_eq!(reply.status, 500);
    assert_eq!(field(&reply, "code"), s("themes_api_failed"));
    assert_eq!(field(&reply, "message"), s("An unexpected error."));
    let setup = Setup::new();
    *setup.directory().query.borrow_mut() = Some(Err(DirectoryError {
        code: "themes_api_failed".into(),
        message: "Gone.".into(),
        data: php_array(vec![("status", PhpValue::Int(404))]),
    }));
    assert_eq!(setup.query(Value::Map(Default::default())).status, 404);
}

#[test]
fn favorites_browse_reads_the_user_option() {
    let setup = Setup::new();
    setup
        .world
        .helpers
        .user_options
        .borrow_mut()
        .insert("wporg_favorites".into(), "matt".into());
    setup.query(Value::map([("browse", s("favorites"))]));
    // Without `user`, the stored username, last.
    assert_eq!(
        *setup.directory().queries.borrow(),
        vec![args(vec![
            ("per_page", PhpValue::Int(100)),
            ("fields", reviews_url_only()),
            ("browse", php_str("favorites")),
            ("user", php_str("matt")),
        ])]
    );
    // A `user` given is kept.
    setup.query(Value::map([("browse", s("favorites")), ("user", s("ann"))]));
    assert_eq!(
        setup.directory().queries.borrow()[1],
        args(vec![
            ("per_page", PhpValue::Int(100)),
            ("fields", reviews_url_only()),
            ("browse", php_str("favorites")),
            ("user", php_str("ann")),
        ])
    );
    // No stored username: no `user`.
    let setup = Setup::new();
    setup.query(Value::map([("browse", s("favorites"))]));
    assert_eq!(
        *setup.directory().queries.borrow(),
        vec![args(vec![
            ("per_page", PhpValue::Int(100)),
            ("fields", reviews_url_only()),
            ("browse", php_str("favorites")),
        ])]
    );
}

#[test]
fn page_zero_is_400() {
    for user in [Some(USER), None] {
        let setup = Setup::new();
        let reply = setup.query_as(user, Value::map([("page", s("0"))]));
        assert_eq!(reply.status, 400, "{:?}", reply.body);
        assert_eq!(field(&reply, "code"), s("rest_invalid_param"));
        assert_eq!(field(&reply, "message"), s("Invalid parameter(s): page"));
        let data = field(&reply, "data");
        assert_eq!(
            data.get("params"),
            Some(&Value::map([(
                "page",
                s("page must be greater than or equal to 1")
            )]))
        );
        assert_eq!(
            data.get("details").and_then(|d| d.get("page")),
            Some(&Value::map([
                ("code", s("rest_out_of_bounds")),
                ("message", s("page must be greater than or equal to 1")),
                ("data", Value::Null),
            ]))
        );
        assert!(setup.directory().queries.borrow().is_empty());
    }
    // Not a number, or not whole: not an integer.
    for page in [s("two"), s("1.5"), Value::Bool(true)] {
        let setup = Setup::new();
        let reply = setup.query(Value::map([("page", page)]));
        assert_eq!(reply.status, 400, "{:?}", reply.body);
        let data = field(&reply, "data");
        assert_eq!(
            data.get("params"),
            Some(&Value::map([("page", s("page is not of type integer."))]))
        );
        assert_eq!(
            data.get("details")
                .and_then(|d| d.get("page"))
                .and_then(|d| d.get("code")),
            Some(&s("rest_invalid_type"))
        );
    }
}

#[test]
fn directory_without_directory_port_is_unavailable() {
    let mut setup = Setup::new();
    setup.directory = None;
    let reply = setup.query(Value::map([("browse", s("popular"))]));
    assert_eq!(reply.status, 200, "{:?}", reply.body);
    assert_eq!(
        reply.body,
        Value::map([
            (
                "info",
                Value::map([
                    ("page", Value::Int(1)),
                    ("pages", Value::Int(0)),
                    ("results", Value::Int(0)),
                ]),
            ),
            ("themes", Value::List(Vec::new())),
            ("unavailable", Value::List(vec![s("extension-directory")])),
        ])
    );
    // Nothing called.
    assert!(setup.world.hooks.fired.borrow().is_empty());

    // Without `themes`: the cards, nothing installed, and `themes` listed.
    let mut setup = Setup::new();
    setup.themes = None;
    *setup.directory().query.borrow_mut() = Some(Ok(page_of_themes()));
    let reply = setup.query(Value::Map(Default::default()));
    assert_eq!(reply.status, 200, "{:?}", reply.body);
    let Value::List(themes) = field(&reply, "themes") else {
        panic!("themes is a list: {:?}", reply.body);
    };
    assert_eq!(themes.len(), 2);
    assert_eq!(themes[1].get("installed"), Some(&Value::Bool(false)));
    assert_eq!(field(&reply, "unavailable"), Value::List(vec![s("themes")]));

    // The capability is checked before the areas.
    let mut setup = Setup::new();
    setup.directory = None;
    let reply = setup.query_as(Some(8), Value::Map(Default::default()));
    assert_eq!(reply.status, 403);
    assert_eq!(field(&reply, "code"), s("theme_install_forbidden"));
    assert_eq!(
        field(&reply, "message"),
        s("Sorry, you are not allowed to install themes on this site.")
    );
    assert_eq!(
        field(
            &setup.query_as(None, Value::Map(Default::default())),
            "code"
        ),
        s("rest_not_logged_in")
    );
}

// ---- themes/install ---------------------------------------------------------------------------------------------

#[test]
fn install_needs_install_themes_403() {
    let setup = Setup::new();
    let reply = setup.install_as(Some(8), Value::map([("slug", s("twentyfive"))]));
    assert_eq!(reply.status, 403, "{:?}", reply.body);
    assert_eq!(field(&reply, "code"), s("theme_install_forbidden"));
    assert_eq!(
        field(&reply, "message"),
        s("Sorry, you are not allowed to install themes on this site.")
    );
    let reply = setup.install_as(None, Value::map([("slug", s("twentyfive"))]));
    assert_eq!(reply.status, 401);
    assert_eq!(field(&reply, "code"), s("rest_not_logged_in"));
    // Nothing asked, nothing installed.
    assert!(setup.directory().calls.borrow().is_empty());
    assert!(setup.upgrader.as_ref().unwrap().calls.borrow().is_empty());

    // An empty slug, then themes_api()'s error.
    let reply = setup.install("!!");
    assert_eq!(reply.status, 400, "{:?}", reply.body);
    assert_eq!(field(&reply, "code"), s("no_theme_specified"));
    assert_eq!(field(&reply, "message"), s("No theme specified."));
    let reply = setup.install("missing");
    assert_eq!(reply.status, 500, "{:?}", reply.body);
    assert_eq!(field(&reply, "code"), s("themes_api_failed"));
    assert_eq!(field(&reply, "message"), s("Theme not found."));
    assert!(setup.upgrader.as_ref().unwrap().calls.borrow().is_empty());

    // An unknown screen, before anything is asked.
    let setup = Setup::new();
    let reply = setup.install_as(
        Some(USER),
        Value::map([("slug", s("twentyfive")), ("screen", s("nowhere"))]),
    );
    assert_eq!(reply.status, 400, "{:?}", reply.body);
    assert_eq!(field(&reply, "code"), s("theme_screen_invalid"));
    assert!(setup.directory().calls.borrow().is_empty());

    // The upgrader unbound: 501 before anything is installed.
    let mut setup = Setup::new();
    setup.upgrader = None;
    let reply = setup.install("twentyfive");
    assert_eq!(reply.status, 501, "{:?}", reply.body);
    assert_eq!(field(&reply, "code"), s("ss_admin_unavailable"));
    assert_eq!(field(&reply, "data").get("area"), Some(&s("upgrader")));
}

#[test]
fn install_answer_offers_activation_on_single_site_only() {
    let setup = Setup::new();
    let reply = setup.install("TwentyFive");
    assert_eq!(reply.status, 200, "{:?}", reply.body);
    // The slug's WordPress.org data, without sections, is the package and the skin's `api`.
    assert_eq!(
        *setup.directory().calls.borrow(),
        vec![(
            "twentyfive".to_owned(),
            php_array(vec![("sections", PhpValue::Bool(false))])
        )]
    );
    assert_eq!(
        *setup.upgrader.as_ref().unwrap().calls.borrow(),
        vec![format!(
            "install_theme {:?} \"\" api true",
            PackageSource::Url("https://downloads.wordpress.org/theme/twentyfive.1.0.zip".into())
        )]
    );
    assert_eq!(field(&reply, "slug"), s("twentyfive"));
    assert_eq!(field(&reply, "themeName"), s("Twenty Five"));
    assert_eq!(
        field(&reply, "activate"),
        Value::map([(
            "request",
            Value::map([
                ("method", s("POST")),
                ("route", s("themes/activate")),
                ("body", Value::map([("stylesheet", s("twentyfive"))])),
            ]),
        )])
    );
    assert_eq!(
        field(&reply, "customize"),
        Value::map([(
            "path",
            s("customize.php?theme=twentyfive&return=%2Fwp-admin%2Ftheme-install.php")
        )])
    );
    assert_eq!(field(&reply, "blockTheme"), Value::Bool(true));
    // The `theme-install` part, after the answer.
    let card = field(&reply, "card");
    assert_eq!(card.get("installed"), Some(&Value::Bool(true)));
    let keys: Vec<String> = match &reply.body {
        Value::Map(map) => map.keys().cloned().collect(),
        _ => Vec::new(),
    };
    assert_eq!(
        keys,
        [
            "slug",
            "themeName",
            "activate",
            "customize",
            "blockTheme",
            "card"
        ]
    );
    assert_eq!(
        *setup.world.writes.runs.borrow(),
        vec![("theme".to_owned(), true)]
    );

    // Without switch_themes, customize or edit_theme_options: neither.
    let setup = Setup::new();
    setup.world.identity.revoke(USER, "switch_themes");
    setup.world.identity.revoke(USER, "customize");
    let reply = setup.install("twentyfive");
    assert_eq!(reply.status, 200, "{:?}", reply.body);
    assert_eq!(field(&reply, "activate"), Value::Null);
    assert_eq!(field(&reply, "customize"), Value::Null);

    // On a network: neither (the network enables themes; the REST path is never the network admin).
    let mut world = World::new();
    world.multisite = true;
    let setup = Setup::with(world);
    let reply = setup.install("twentyfive");
    assert_eq!(reply.status, 200, "{:?}", reply.body);
    assert_eq!(field(&reply, "themeName"), s("Twenty Five"));
    assert_eq!(field(&reply, "activate"), Value::Null);
    assert_eq!(field(&reply, "customize"), Value::Null);
}

// ---- themes/favorites-user --------------------------------------------------------------------------------------

#[test]
fn favorites_needs_install_themes_even_with_install_plugins() {
    let setup = Setup::new();
    setup.world.identity.grant(8, "install_plugins");
    let reply = setup.favorites_as(Some(8), "matt");
    assert_eq!(reply.status, 403, "{:?}", reply.body);
    assert_eq!(field(&reply, "code"), s("theme_install_forbidden"));
    assert_eq!(
        field(&reply, "message"),
        s("Sorry, you are not allowed to install themes on this site.")
    );
    assert_eq!(
        field(&setup.favorites_as(None, "matt"), "code"),
        s("rest_not_logged_in")
    );
    assert!(setup.world.meta.updates.borrow().is_empty());

    // With install_themes: saved, and the Favorites browse.
    let reply = setup.favorites_as(Some(USER), "matt");
    assert_eq!(reply.status, 200, "{:?}", reply.body);
    assert_eq!(
        reply.body,
        Value::map([
            ("saved", Value::Int(42)),
            ("redirect", s("theme-install.php?browse=favorites")),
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
        vec![("theme".to_owned(), true)]
    );
    *setup.world.meta.outcome.borrow_mut() = Some(Ok(UpdateOutcome::Unchanged));
    assert_eq!(
        field(&setup.favorites_as(Some(USER), "matt"), "saved"),
        Value::Bool(false)
    );

    // An empty name: 400.
    for name in ["", "0"] {
        let reply = setup.favorites_as(Some(USER), name);
        assert_eq!(reply.status, 400, "{:?}", reply.body);
        assert_eq!(field(&reply, "code"), s("wporg_username_missing"));
        assert_eq!(field(&reply, "message"), s("Please enter a username."));
    }
}
