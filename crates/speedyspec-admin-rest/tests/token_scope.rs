//! A request authenticated by a fine-grained API token reaches only what its scopes allow: after route matching and
//! before the permission check, a route name, a write or a blog the scopes do not cover answers 403
//! `ss_admin_token_scope`, for plain and operation routes alike. Capabilities still apply on top. Without a token
//! nothing changes. The members admit route alone is passed by: it holds the request to the scopes itself, against
//! the site the request goes to.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use speedyspec_admin::MemoryRouteRegistry;
use speedyspec_admin_contracts::{
    AdminCall, AdminError, AdminReply, AdminRoute, PlainRouteHandler, RouteHandler, RouteName,
    RouteRegistry,
};
use speedyspec_admin_rest::AdminRestRoutes;
use speedyspec_operation_contracts::{Caller, Identity, Value};
use speedyspec_rest::NativeRoutes;
use speedyspec_rest_contracts::{RestMethod, RestRequest, RestResponse};
use speedyspec_wp_tokens_contracts::{BlogScope, TokenAccess, TokenScope};

/// Holds every capability, or none.
struct Caps(bool);
impl Identity for Caps {
    fn can(&self, _: Option<u64>, _: &str, _: &[Value]) -> bool {
        self.0
    }
}

/// Counts its calls.
#[derive(Default)]
struct Counted(Cell<u32>);
impl PlainRouteHandler for Counted {
    fn handle(&self, _: &AdminCall) -> Result<AdminReply, AdminError> {
        self.0.set(self.0.get() + 1);
        Ok(AdminReply::ok(Value::from("ran")))
    }
}

fn route(name: &str, pattern: &str, method: RestMethod, handler: RouteHandler) -> AdminRoute {
    AdminRoute {
        name: RouteName::new(name).unwrap(),
        route: pattern.into(),
        methods: vec![method],
        handler,
        capability: None,
        hooks: vec![],
    }
}

/// `settings/general` (GET, plain), its update (POST, an operation route), `router` (GET), `options` (GET, plain,
/// needing `manage_options`), all answered by `handler` where plain.
fn registry(handler: &Rc<Counted>) -> Rc<dyn RouteRegistry> {
    let r = Rc::new(MemoryRouteRegistry::new());
    let plain = || RouteHandler::Plain(handler.clone());
    r.register(route(
        "ss-admin-api/settings-general",
        "/settings/general",
        RestMethod::Get,
        plain(),
    ))
    .unwrap();
    r.register(route(
        "ss-admin-api/settings-update",
        "/settings/general",
        RestMethod::Post,
        RouteHandler::Operation("ss-admin-api/settings-update".into()),
    ))
    .unwrap();
    r.register(route(
        "ss-admin-api/settings-write",
        "/settings/write",
        RestMethod::Put,
        plain(),
    ))
    .unwrap();
    r.register(route(
        "ss-admin-api/router",
        "/router",
        RestMethod::Get,
        plain(),
    ))
    .unwrap();
    let mut options = route(
        "ss-admin-api/settings-options",
        "/settings/options",
        RestMethod::Get,
        plain(),
    );
    options.capability = Some("manage_options".into());
    r.register(options).unwrap();
    r
}

fn scope(routes: &[&str], access: TokenAccess, blogs: BlogScope) -> TokenScope {
    TokenScope::new(
        routes.iter().map(|r| (*r).to_owned()).collect(),
        access,
        blogs,
    )
    .unwrap()
}

/// The routes, with `scopes` as the request's token (none when `None`) on blog `blog`.
fn routes(handler: &Rc<Counted>, scopes: Option<Vec<TokenScope>>, blog: u64) -> AdminRestRoutes {
    let scopes = RefCell::new(scopes);
    AdminRestRoutes::new(registry(handler), true)
        .with_token_scopes(Rc::new(move || scopes.borrow().clone()))
        .with_current_blog(Rc::new(move || blog))
}

fn call(
    routes: &AdminRestRoutes,
    method: RestMethod,
    path: &str,
    caps: bool,
) -> Option<RestResponse> {
    let request = Rc::new(RefCell::new(RestRequest::new(method, path)));
    routes.answer(&request, &Caller::new(Some(7), "rest", Rc::new(Caps(caps))))
}

fn is_scope_refusal(response: Option<RestResponse>) -> bool {
    response.is_some_and(|r| {
        r.status == 403
            && r.data.get("code") == Some(&Value::from("ss_admin_token_scope"))
            && r.data.get("data") == Some(&Value::map([("status", Value::Int(403))]))
            && matches!(r.data.get("message"), Some(Value::String(m)) if !m.is_empty())
    })
}

fn read_settings() -> Vec<TokenScope> {
    vec![scope(
        &["ss-admin-api/settings-*"],
        TokenAccess::Read,
        BlogScope::All,
    )]
}

#[test]
fn a_read_scope_reads_its_routes_and_nothing_else() {
    let handler = Rc::new(Counted::default());
    let routes = routes(&handler, Some(read_settings()), 1);
    let read = call(
        &routes,
        RestMethod::Get,
        "/ss-admin-api/v1/settings/general",
        true,
    )
    .expect("answered");
    assert_eq!(read.status, 200);
    assert_eq!(handler.0.get(), 1);
    // A write, as an operation route: refused here, never passed on to the operation's own permission.
    assert!(is_scope_refusal(call(
        &routes,
        RestMethod::Post,
        "/ss-admin-api/v1/settings/general",
        true
    )));
    // A write, as a plain route: refused before the handler.
    assert!(is_scope_refusal(call(
        &routes,
        RestMethod::Put,
        "/ss-admin-api/v1/settings/write",
        true
    )));
    // A route the patterns do not name.
    assert!(is_scope_refusal(call(
        &routes,
        RestMethod::Get,
        "/ss-admin-api/v1/router",
        true
    )));
    assert_eq!(handler.0.get(), 1, "no refused call reached the handler");
}

#[test]
fn a_write_scope_writes() {
    let handler = Rc::new(Counted::default());
    let scopes = vec![scope(
        &["ss-admin-api/settings-*"],
        TokenAccess::Write,
        BlogScope::All,
    )];
    let routes = routes(&handler, Some(scopes), 1);
    let put = call(
        &routes,
        RestMethod::Put,
        "/ss-admin-api/v1/settings/write",
        true,
    )
    .expect("answered");
    assert_eq!(put.status, 200);
    // The operation route passes on to operation routing, as without a token.
    assert!(
        call(
            &routes,
            RestMethod::Post,
            "/ss-admin-api/v1/settings/general",
            true
        )
        .is_none()
    );
}

#[test]
fn the_current_blog_must_be_in_scope() {
    let handler = Rc::new(Counted::default());
    let only_two = vec![scope(&["*"], TokenAccess::Write, BlogScope::Only(vec![2]))];
    let on_three = routes(&handler, Some(only_two.clone()), 3);
    assert!(is_scope_refusal(call(
        &on_three,
        RestMethod::Get,
        "/ss-admin-api/v1/router",
        true
    )));
    assert_eq!(handler.0.get(), 0);
    let on_two = routes(&handler, Some(only_two), 2);
    let ok = call(&on_two, RestMethod::Get, "/ss-admin-api/v1/router", true).expect("answered");
    assert_eq!(ok.status, 200);
}

#[test]
fn no_scopes_allow_nothing() {
    let handler = Rc::new(Counted::default());
    let routes = routes(&handler, Some(Vec::new()), 1);
    assert!(is_scope_refusal(call(
        &routes,
        RestMethod::Get,
        "/ss-admin-api/v1/router",
        true
    )));
}

#[test]
fn capabilities_still_apply_within_the_scopes() {
    let handler = Rc::new(Counted::default());
    let routes = routes(&handler, Some(read_settings()), 1);
    let refused = call(
        &routes,
        RestMethod::Get,
        "/ss-admin-api/v1/settings/options",
        false,
    )
    .expect("answered");
    assert_eq!(refused.status, 403);
    assert_eq!(
        refused.data.get("code"),
        Some(&Value::from("rest_forbidden"))
    );
    let allowed = call(
        &routes,
        RestMethod::Get,
        "/ss-admin-api/v1/settings/options",
        true,
    )
    .expect("answered");
    assert_eq!(allowed.status, 200);
}

#[test]
fn without_a_token_nothing_changes() {
    let handler = Rc::new(Counted::default());
    let routes = routes(&handler, None, 3);
    let router = call(&routes, RestMethod::Get, "/ss-admin-api/v1/router", true).expect("answered");
    assert_eq!(router.status, 200);
    assert!(
        call(
            &routes,
            RestMethod::Post,
            "/ss-admin-api/v1/settings/general",
            true
        )
        .is_none()
    );
    // And a route that is not the admin API's is never answered, token or not.
    let token = routes_with_token(&handler);
    assert!(call(&token, RestMethod::Get, "/wp/v2/posts", true).is_none());
}

fn routes_with_token(handler: &Rc<Counted>) -> AdminRestRoutes {
    routes(handler, Some(read_settings()), 1)
}

/// `sites/{site}/…` names a site and a route the admit route checks itself: the gate's route name and current blog
/// say nothing of where the request goes, so it passes the admit route by (and nothing else of the namespace).
#[test]
fn the_members_admit_route_holds_a_token_to_its_scopes_itself() {
    let handler = Rc::new(Counted::default());
    let registry = registry(&handler);
    registry
        .register(AdminRoute {
            methods: vec![RestMethod::Get, RestMethod::Post],
            ..route(
                speedyspec_admin_members::ADMIT_ROUTE,
                "/sites/(?P<site>[1-9][0-9]*)/(?P<rest>.*)",
                RestMethod::Get,
                RouteHandler::Plain(handler.clone()),
            )
        })
        .unwrap();
    // Scoped to blog 5 alone, while the hub's current blog is 1.
    let scopes = RefCell::new(Some(vec![scope(
        &["ss-admin-api/settings-*"],
        TokenAccess::Read,
        BlogScope::Only(vec![5]),
    )]));
    let routes = AdminRestRoutes::new(registry, true)
        .with_token_scopes(Rc::new(move || scopes.borrow().clone()))
        .with_current_blog(Rc::new(|| 1));
    for method in [RestMethod::Get, RestMethod::Post] {
        let response = call(
            &routes,
            method,
            "/ss-admin-api/v1/sites/5/settings/general",
            true,
        );
        assert_eq!(response.map(|r| r.status), Some(200));
    }
    assert_eq!(handler.0.get(), 2);
    // Every other route still answers to the gate.
    assert!(is_scope_refusal(call(
        &routes,
        RestMethod::Get,
        "/ss-admin-api/v1/settings/general",
        true
    )));
}
