//! `POST themes/resume`: a paused theme's code run under the write runner and the extension guard.

mod support;

use std::collections::BTreeMap;
use std::rc::Rc;

use speedyspec_admin::{MemoryPageRegistry, MemoryRouteRegistry};
use speedyspec_admin_contracts::{AdminCall, AdminReply, RouteHandler, RouteName, RouteRegistry};
use speedyspec_admin_extensions::{
    ExtensionPortsFactory, GuardContext, GuardEnding, THEMES_RESUME, extensions_registrar,
};
use speedyspec_operation_contracts::Value;
use speedyspec_php_serialize::PhpValue;
use speedyspec_rest_contracts::RestMethod;
use speedyspec_wp_themes_contracts::ThemeError;

use support::{FakeNonces, FakeThemes, GuardScript, World, s};

struct Setup {
    world: Rc<World>,
    themes: Option<Rc<FakeThemes>>,
    nonces: Option<Rc<FakeNonces>>,
}

impl Setup {
    /// User 1 may switch themes and resume them; `twentyten` is installed; `themes` and `nonces` bound.
    fn new() -> Setup {
        let world = World::new();
        for cap in ["switch_themes", "resume_theme"] {
            world.identity.grant(1, cap);
        }
        let themes = FakeThemes::default();
        themes.install("twentyten", "Twenty Ten", false);
        Setup {
            world: Rc::new(world),
            themes: Some(Rc::new(themes)),
            nonces: Some(Rc::new(FakeNonces::default())),
        }
    }

    fn themes(&self) -> &FakeThemes {
        self.themes.as_deref().expect("themes bound")
    }

    fn resume(&self, user: Option<u64>, stylesheet: Option<&str>) -> AdminReply {
        let world = self.world.clone();
        let themes = self.themes.clone();
        let nonces = self.nonces.clone();
        let factory: ExtensionPortsFactory = Rc::new(move || {
            let mut ports = world.ports();
            ports.themes = themes.clone().map(|t| t as _);
            ports.nonces = nonces.clone().map(|n| n as _);
            ports
        });
        let routes = MemoryRouteRegistry::new();
        extensions_registrar(factory)(&MemoryPageRegistry::new(), &routes);
        let route = routes
            .routes()
            .into_iter()
            .find(|r| r.name.as_str() == THEMES_RESUME)
            .expect("the route is registered");
        assert_eq!(route.route, "/themes/resume");
        assert_eq!(route.methods, vec![RestMethod::Post]);
        let RouteHandler::Plain(handler) = route.handler else {
            panic!("a plain route");
        };
        let body = Value::map(stylesheet.map(|st| ("stylesheet", s(st))));
        let call = AdminCall {
            route: RouteName::new(THEMES_RESUME).unwrap(),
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

fn code(reply: &AdminReply) -> Option<&Value> {
    reply.body.get("code")
}

fn target(redirect: Option<&str>, location: Option<&str>) -> Value {
    Value::map([
        ("redirect", redirect.map_or(Value::Null, s)),
        ("location", location.map_or(Value::Null, s)),
    ])
}

#[test]
fn resume_redirects_to_themes_resumed() {
    let setup = Setup::new();
    let reply = setup.resume(Some(1), Some("twentyten"));
    assert_eq!(reply.status, 200, "{reply:?}");
    assert_eq!(reply.body, target(Some("themes.php?resumed=true"), None));
    assert!(setup.themes().calls.borrow().contains(
        &"resume twentyten https://site.test/wp-admin/themes.php?error=resuming".to_owned()
    ));
    assert_eq!(
        *setup.world.writes.runs.borrow(),
        vec![("theme".to_owned(), true)]
    );
    assert_eq!(
        *setup.world.guard.runs.borrow(),
        vec![GuardContext::ThemeResume]
    );
    assert_eq!(
        *setup.world.guard.armed.borrow(),
        vec![(200, reply.body.clone()), (200, reply.body.clone())]
    );
}

#[test]
fn resume_fatal_is_500_theme_resume_fatal() {
    let setup = Setup::new();
    *setup.world.guard.script.borrow_mut() = Some(GuardScript::Fatal);
    let reply = setup.resume(Some(1), Some("twentyten"));
    assert_eq!(reply.status, 500);
    assert_eq!(code(&reply), Some(&s("theme_resume_fatal")));
    assert_eq!(
        reply.body.get("message"),
        Some(&s(
            "Theme could not be resumed because it triggered a fatal error."
        ))
    );
    assert_eq!(
        reply.body.get("data"),
        Some(&Value::map([
            ("status", Value::Int(500)),
            (
                "redirect",
                s("themes.php?error=resuming&_error_nonce=nonce-theme-resume-error_twentyten")
            ),
            ("location", Value::Null),
        ]))
    );
    assert_eq!(
        setup.world.guard.armed.borrow().last(),
        Some(&(500, reply.body.clone()))
    );
}

#[test]
fn resume_fatal_keeps_the_location_resume_theme_redirected_to() {
    let setup = Setup::new();
    *setup.world.guard.script.borrow_mut() = Some(GuardScript::Fatal);
    *setup.world.guard.redirected.borrow_mut() =
        Some("https://site.test/wp-admin/themes.php?error=resuming&_error_nonce=wp".into());
    let reply = setup.resume(Some(1), Some("twentyten"));
    assert_eq!(
        reply.body.get("data").and_then(|d| d.get("redirect")),
        Some(&s("themes.php?error=resuming&_error_nonce=wp"))
    );
}

#[test]
fn resume_fatal_without_nonces_names_the_area_in_the_header() {
    let mut setup = Setup::new();
    setup.nonces = None;
    *setup.world.guard.script.borrow_mut() = Some(GuardScript::Fatal);
    let reply = setup.resume(Some(1), Some("twentyten"));
    assert_eq!(reply.status, 500);
    assert_eq!(
        reply.body.get("data").and_then(|d| d.get("redirect")),
        Some(&s("themes.php?error=resuming"))
    );
    assert!(
        reply
            .headers
            .contains(&("X-SS-Admin-Unavailable".to_owned(), "nonces".to_owned()))
    );
}

#[test]
fn resume_exit_answers_the_recorded_redirect_at_shutdown() {
    let setup = Setup::new();
    *setup.world.guard.script.borrow_mut() = Some(GuardScript::Exit(None));
    let reply = setup.resume(Some(1), Some("twentyten"));
    assert_eq!(reply.status, 200);
    assert!(setup.world.guard.armed.borrow().is_empty());
    let answers = setup.world.guard.exit_answers.borrow();
    let answer = &answers[0];
    assert_eq!(
        answer(&GuardEnding::Exited { redirected: None }),
        Some((200, target(Some("themes.php"), None)))
    );
    assert_eq!(
        answer(&GuardEnding::Exited {
            redirected: Some("https://site.test/wp-admin/index.php".into())
        }),
        Some((200, target(Some("index.php"), None)))
    );
    let (status, fatal) = answer(&GuardEnding::Fatal).expect("an answer");
    assert_eq!(status, 500);
    assert_eq!(fatal.get("code"), Some(&s("theme_resume_fatal")));
}

#[test]
fn resume_error_is_a_text_error() {
    let setup = Setup::new();
    *setup.themes().fails.borrow_mut() = Some(ThemeError {
        code: "could_not_resume_theme".into(),
        message: "Could not resume the theme.".into(),
        data: PhpValue::Null,
    });
    let reply = setup.resume(Some(1), Some("twentyten"));
    assert_eq!(reply.status, 400);
    assert_eq!(code(&reply), Some(&s("could_not_resume_theme")));
}

#[test]
fn resume_needs_resume_theme_meta_cap_403() {
    let setup = Setup::new();
    let reply = setup.resume(None, Some("twentyten"));
    assert_eq!(reply.status, 401);
    assert_eq!(code(&reply), Some(&s("rest_not_logged_in")));

    setup.world.identity.grant(2, "switch_themes");
    let reply = setup.resume(Some(2), Some("twentyten"));
    assert_eq!(reply.status, 403);
    assert_eq!(code(&reply), Some(&s("theme_resume_forbidden")));
    assert_eq!(
        reply.body.get("message"),
        Some(&s("Sorry, you are not allowed to resume this theme."))
    );

    let reply = setup.resume(Some(3), Some("twentyten"));
    assert_eq!(reply.status, 403);
    assert_eq!(code(&reply), Some(&s("theme_resume_forbidden")));
    assert!(setup.themes().calls.borrow().is_empty());
}

#[test]
fn unknown_or_escaping_theme_is_400_theme_not_found() {
    let setup = Setup::new();
    for stylesheet in ["twentyten/../x", "", "missing"] {
        let reply = setup.resume(Some(1), Some(stylesheet));
        assert_eq!(reply.status, 400, "{stylesheet}");
        assert_eq!(code(&reply), Some(&s("theme_not_found")), "{stylesheet}");
        assert_eq!(
            reply.body.get("message"),
            Some(&s("The requested theme does not exist."))
        );
    }
    assert_eq!(
        *setup.themes().calls.borrow(),
        vec!["get missing".to_owned()]
    );

    let reply = setup.resume(Some(1), None);
    assert_eq!(code(&reply), Some(&s("rest_missing_callback_param")));
}

#[test]
fn resume_on_multisite_is_400() {
    let mut world = World::new();
    world.multisite = true;
    for cap in ["switch_themes", "resume_theme"] {
        world.identity.grant(1, cap);
    }
    let setup = Setup {
        world: Rc::new(world),
        themes: Some(Rc::new(FakeThemes::default())),
        nonces: None,
    };
    let reply = setup.resume(Some(1), Some("twentyten"));
    assert_eq!(reply.status, 400);
    assert_eq!(code(&reply), Some(&s("theme_resume_multisite")));
    assert_eq!(
        reply.body.get("message"),
        Some(&s("Could not resume the theme."))
    );
}

#[test]
fn unbound_themes_is_501() {
    let mut setup = Setup::new();
    setup.themes = None;
    let reply = setup.resume(Some(1), Some("twentyten"));
    assert_eq!(reply.status, 501);
    assert_eq!(
        reply.body.get("data").and_then(|d| d.get("area")),
        Some(&s("themes"))
    );
    assert!(setup.world.writes.runs.borrow().is_empty());
}
