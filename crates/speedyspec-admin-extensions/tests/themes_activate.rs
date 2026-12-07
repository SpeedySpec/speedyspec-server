//! `POST themes/activate`: `themes.php`'s `activate`, the switch run in phase 2's classic `themes` screen.

mod support;

use std::collections::BTreeMap;
use std::rc::Rc;

use speedyspec_admin::{MemoryPageRegistry, MemoryRouteRegistry};
use speedyspec_admin_contracts::{AdminCall, AdminReply, RouteHandler, RouteName, RouteRegistry};
use speedyspec_admin_extensions::{ExtensionPortsFactory, THEMES_ACTIVATE, extensions_registrar};
use speedyspec_operation_contracts::Value;
use speedyspec_php_serialize::PhpValue;
use speedyspec_rest_contracts::RestMethod;
use speedyspec_wp_themes_contracts::ThemeError;

use support::{FakeClassic, FakeScreens, FakeThemes, World, s};

struct Setup {
    world: Rc<World>,
    themes: Option<Rc<FakeThemes>>,
    classic: Rc<FakeClassic>,
    screen: bool,
}

impl Setup {
    /// User 1 may switch themes; `twentyten` (active) and `twentytwenty` installed; `themes` and `screen` bound.
    fn new() -> Setup {
        let mut world = World::new();
        world.identity.grant(1, "switch_themes");
        let themes = FakeThemes::default();
        themes.install("twentyten", "Twenty Ten", false);
        themes.install("twentytwenty", "Twenty Twenty", false);
        *themes.active.borrow_mut() = "twentyten".into();
        let classic = Rc::new(FakeClassic::new(world.hooks.clone()));
        world.classic = Some(classic.clone());
        Setup {
            world: Rc::new(world),
            themes: Some(Rc::new(themes)),
            classic,
            screen: true,
        }
    }

    fn themes(&self) -> &FakeThemes {
        self.themes.as_deref().expect("themes bound")
    }

    fn switched(&self) -> Vec<String> {
        self.themes()
            .calls
            .borrow()
            .iter()
            .filter(|c| c.starts_with("switch "))
            .cloned()
            .collect()
    }

    fn activate(&self, user: Option<u64>, stylesheet: Option<&str>) -> AdminReply {
        let world = self.world.clone();
        let themes = self.themes.clone();
        let screen = self.screen;
        let factory: ExtensionPortsFactory = Rc::new(move || {
            let mut ports = world.ports();
            ports.themes = themes.clone().map(|t| t as _);
            ports.screens = screen.then(|| Rc::new(FakeScreens) as _);
            ports
        });
        let routes = MemoryRouteRegistry::new();
        extensions_registrar(factory)(&MemoryPageRegistry::new(), &routes);
        let route = routes
            .routes()
            .into_iter()
            .find(|r| r.name.as_str() == THEMES_ACTIVATE)
            .expect("the route is registered");
        assert_eq!(route.route, "/themes/activate");
        assert_eq!(route.methods, vec![RestMethod::Post]);
        assert!(route.hooks.is_empty());
        let RouteHandler::Plain(handler) = route.handler else {
            panic!("a plain route");
        };
        let body = Value::map(stylesheet.map(|st| ("stylesheet", s(st))));
        let call = AdminCall {
            route: RouteName::new(THEMES_ACTIVATE).unwrap(),
            method: RestMethod::Post,
            path_params: BTreeMap::new(),
            query: BTreeMap::new(),
            body,
            user,
            headers: BTreeMap::new(),
            raw_body: Vec::new(),
        };
        handler.handle(&call).expect("an answer")
    }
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

#[test]
fn switch_needs_switch_themes_403() {
    let setup = Setup::new();
    let reply = setup.activate(None, Some("twentytwenty"));
    assert_eq!(reply.status, 401);
    assert_eq!(code(&reply), Some("rest_not_logged_in"));

    // Refused before the theme is looked up.
    let reply = setup.activate(Some(2), Some("twentytwenty"));
    assert_eq!(reply.status, 403, "{reply:?}");
    assert_eq!(code(&reply), Some("theme_switch_forbidden"));
    assert_eq!(
        message(&reply),
        Some("Sorry, you are not allowed to do that.")
    );
    assert!(setup.themes().calls.borrow().is_empty());

    // The argument first.
    let reply = setup.activate(Some(1), None);
    assert_eq!(reply.status, 400);
    assert_eq!(code(&reply), Some("rest_missing_callback_param"));

    // Then the stylesheet.
    for stylesheet in ["missing", "twentytwenty/../x", ""] {
        let reply = setup.activate(Some(1), Some(stylesheet));
        assert_eq!(reply.status, 400, "{stylesheet}: {reply:?}");
        assert_eq!(code(&reply), Some("theme_not_found"));
        assert_eq!(message(&reply), Some("The requested theme does not exist."));
    }
    assert!(setup.switched().is_empty());
    assert!(setup.world.writes.runs.borrow().is_empty());
}

#[test]
fn not_allowed_is_403() {
    let setup = Setup::new();
    setup
        .themes()
        .themes
        .borrow_mut()
        .iter_mut()
        .find(|t| t.stylesheet == "twentytwenty")
        .unwrap()
        .is_allowed = false;
    let reply = setup.activate(Some(1), Some("twentytwenty"));
    assert_eq!(reply.status, 403, "{reply:?}");
    assert_eq!(code(&reply), Some("theme_not_allowed"));
    assert_eq!(message(&reply), Some("The requested theme does not exist."));
    assert!(setup.switched().is_empty());
}

#[test]
fn requirement_error_is_400_with_its_code() {
    let setup = Setup::new();
    *setup.themes().requirements.borrow_mut() = Some(ThemeError {
        code: "theme_wp_incompatible".into(),
        message: "<strong>Error:</strong> Current WordPress version does not meet minimum requirements for Twenty Twenty.".into(),
        data: PhpValue::Str(b"twentytwenty".to_vec()),
    });
    let reply = setup.activate(Some(1), Some("twentytwenty"));
    assert_eq!(reply.status, 400, "{reply:?}");
    assert_eq!(code(&reply), Some("theme_wp_incompatible"));
    // A text error, as the route answers any error.
    assert_eq!(
        message(&reply),
        Some(
            "Error: Current WordPress version does not meet minimum requirements for Twenty Twenty."
        )
    );
    assert_eq!(data(&reply, "status"), Some(&Value::Int(400)));
    assert!(
        setup
            .themes()
            .calls
            .borrow()
            .contains(&"validate_requirements twentytwenty".to_owned())
    );
    assert!(setup.switched().is_empty());
}

#[test]
fn success_answers_activated() {
    let setup = Setup::new();
    let reply = setup.activate(Some(1), Some("twentytwenty"));
    assert_eq!(reply.status, 200, "{reply:?}");
    assert_eq!(
        reply.body,
        Value::map([
            ("redirect", s("themes.php?activated=true")),
            ("location", Value::Null),
        ])
    );
    assert_eq!(setup.switched(), vec!["switch twentytwenty".to_owned()]);
    // In the classic `themes` screen, under the write runner (redirects recorded).
    assert_eq!(*setup.classic.entered.borrow(), vec!["themes".to_owned()]);
    let entry = setup.classic.entries.borrow()[0].clone();
    assert_eq!(entry.pagenow.as_deref(), Some("themes.php"));
    assert_eq!(entry.hook_suffix.as_deref(), Some("themes.php"));
    assert_eq!(
        *setup.world.writes.runs.borrow(),
        vec![("theme".to_owned(), true)]
    );
    // No guard: `after_switch_theme` runs on the next request.
    assert!(setup.world.guard.runs.borrow().is_empty());
}

#[test]
fn unbound_themes_is_501() {
    let mut setup = Setup::new();
    let themes = setup.themes.take();
    let reply = setup.activate(Some(1), Some("twentytwenty"));
    assert_eq!(reply.status, 501, "{reply:?}");
    assert_eq!(code(&reply), Some("ss_admin_unavailable"));
    assert_eq!(data(&reply, "area"), Some(&s("themes")));

    // Then `screen`, before the screen is entered or anything switched.
    setup.themes = themes;
    setup.screen = false;
    let reply = setup.activate(Some(1), Some("twentytwenty"));
    assert_eq!(reply.status, 501, "{reply:?}");
    assert_eq!(data(&reply, "area"), Some(&s("screen")));
    assert!(setup.classic.entered.borrow().is_empty());
    assert!(setup.switched().is_empty());
    assert!(setup.world.writes.runs.borrow().is_empty());
}
