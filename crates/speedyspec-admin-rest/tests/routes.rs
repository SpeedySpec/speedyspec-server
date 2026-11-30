//! Admin routes over REST: plain routes answer as native REST routes only when the app is the admin API, errors
//! become WordPress's error bodies, and operation routes become REST bindings under ss-admin-api/v1.

use std::cell::RefCell;
use std::rc::Rc;

use speedyspec_admin::MemoryRouteRegistry;
use speedyspec_admin_contracts::{
    AdminCall, AdminError, AdminReply, AdminRoute, PlainRouteHandler, RouteHandler, RouteName,
    RouteRegistry,
};
use speedyspec_admin_rest::{AdminRestRoutes, backend_route, bind_operation_routes};
use speedyspec_operation_contracts::{Caller, Identity, Value};
use speedyspec_rest::NativeRoutes;
use speedyspec_rest_contracts::{RestMethod, RestRequest};
use speedyspec_transport::MemoryBindingStore;
use speedyspec_transport_contracts::BindingStore;

struct Nobody;
impl Identity for Nobody {
    fn can(&self, _: Option<u64>, _: &str, _: &[Value]) -> bool {
        false
    }
}

struct Echo;
impl PlainRouteHandler for Echo {
    fn handle(&self, call: &AdminCall) -> Result<AdminReply, AdminError> {
        Ok(AdminReply::ok(Value::map([
            (
                "id",
                call.path_params.get("id").cloned().unwrap_or(Value::Null),
            ),
            ("q", call.query.get("q").cloned().unwrap_or(Value::Null)),
            (
                "title",
                call.body.get("title").cloned().unwrap_or(Value::Null),
            ),
            (
                "user",
                call.user.map_or(Value::Null, |u| Value::Int(u as i64)),
            ),
        ])))
    }
}

struct Fails(AdminError);
impl PlainRouteHandler for Fails {
    fn handle(&self, _: &AdminCall) -> Result<AdminReply, AdminError> {
        Err(self.0.clone())
    }
}

fn plain(
    name: &str,
    pattern: &str,
    methods: &[RestMethod],
    handler: Rc<dyn PlainRouteHandler>,
) -> AdminRoute {
    AdminRoute {
        name: RouteName::new(name).unwrap(),
        route: pattern.into(),
        methods: methods.to_vec(),
        handler: RouteHandler::Plain(handler),
        capability: None,
        hooks: vec![],
    }
}

fn registry() -> Rc<MemoryRouteRegistry> {
    let r = Rc::new(MemoryRouteRegistry::new());
    r.register(plain(
        "ss-admin-api/echo",
        r"/things/(?P<id>\d+)",
        &[RestMethod::Post],
        Rc::new(Echo),
    ))
    .unwrap();
    r.register(plain(
        "ss-admin-api/broken",
        "/broken",
        &[RestMethod::Get],
        Rc::new(Fails(AdminError::Handler {
            code: "acme_bad".into(),
            message: "Bad.".into(),
            status: 409,
        })),
    ))
    .unwrap();
    r.register(plain(
        "ss-admin-api/users-missing",
        "/users-missing",
        &[RestMethod::Get],
        Rc::new(Fails(AdminError::Unavailable {
            area: "users".into(),
        })),
    ))
    .unwrap();
    r
}

fn request(method: RestMethod, path: &str) -> Rc<RefCell<RestRequest>> {
    Rc::new(RefCell::new(RestRequest::new(method, path)))
}

fn caller() -> Caller {
    Caller::new(Some(7), "rest", Rc::new(Nobody))
}

#[test]
fn plain_route_served() {
    let routes = AdminRestRoutes::new(registry(), true);
    let r = request(RestMethod::Post, "/ss-admin-api/v1/things/12");
    r.borrow_mut()
        .query_params
        .insert("q".into(), Value::from("x"));
    r.borrow_mut()
        .json_params
        .insert("title".into(), Value::from("T"));
    let response = routes.answer(&r, &caller()).expect("answered");
    assert_eq!(response.status, 200);
    assert_eq!(
        response.data,
        Value::map([
            ("id", Value::from("12")),
            ("q", Value::from("x")),
            ("title", Value::from("T")),
            ("user", Value::Int(7)),
        ])
    );
    assert_eq!(
        r.borrow().route.as_deref(),
        Some(r"/ss-admin-api/v1/things/(?P<id>\d+)")
    );
}

#[test]
fn body_params_when_not_json() {
    let routes = AdminRestRoutes::new(registry(), true);
    let r = request(RestMethod::Post, "/ss-admin-api/v1/things/1");
    r.borrow_mut()
        .body_params
        .insert("title".into(), Value::from("Form"));
    let response = routes.answer(&r, &caller()).unwrap();
    assert_eq!(response.data.get("title"), Some(&Value::from("Form")));
}

#[test]
fn disabled_serves_nothing() {
    let routes = AdminRestRoutes::new(registry(), false);
    assert!(
        routes
            .answer(
                &request(RestMethod::Post, "/ss-admin-api/v1/things/12"),
                &caller()
            )
            .is_none()
    );
}

#[test]
fn unmatched_passes_on() {
    let routes = AdminRestRoutes::new(registry(), true);
    assert!(
        routes
            .answer(&request(RestMethod::Get, "/wp/v2/posts"), &caller())
            .is_none()
    );
    assert!(
        routes
            .answer(
                &request(RestMethod::Get, "/ss-admin-api/v1/things/12"),
                &caller()
            )
            .is_none()
    );
}

#[test]
fn handler_error_maps_to_wp_error() {
    let routes = AdminRestRoutes::new(registry(), true);
    let response = routes
        .answer(
            &request(RestMethod::Get, "/ss-admin-api/v1/broken"),
            &caller(),
        )
        .unwrap();
    assert_eq!(response.status, 409);
    assert_eq!(
        response.data,
        Value::map([
            ("code", Value::from("acme_bad")),
            ("message", Value::from("Bad.")),
            ("data", Value::map([("status", Value::Int(409))])),
        ])
    );
}

#[test]
fn unavailable_maps_to_501() {
    let routes = AdminRestRoutes::new(registry(), true);
    let response = routes
        .answer(
            &request(RestMethod::Get, "/ss-admin-api/v1/users-missing"),
            &caller(),
        )
        .unwrap();
    assert_eq!(response.status, 501);
    assert_eq!(
        response.data.get("code"),
        Some(&Value::from("ss_admin_unavailable"))
    );
}

#[test]
fn backend_route_answers() {
    let r = Rc::new(MemoryRouteRegistry::new());
    r.register(backend_route()).unwrap();
    let routes = AdminRestRoutes::new(r, true);
    let response = routes
        .answer(
            &request(RestMethod::Get, "/ss-admin-api/v1/backend"),
            &caller(),
        )
        .unwrap();
    assert_eq!(
        response.data,
        Value::map([
            ("backend", Value::from("speedyspec")),
            ("namespace", Value::from("ss-admin-api/v1")),
            ("features", Value::List(vec![])),
        ])
    );
}

#[test]
fn operation_routes_bound_only_when_enabled() {
    let r = Rc::new(MemoryRouteRegistry::new());
    r.register(AdminRoute {
        name: RouteName::new("ss-admin-api/settings-update").unwrap(),
        route: "/settings/(?P<page>[a-z]+)".into(),
        methods: vec![RestMethod::Post, RestMethod::Put, RestMethod::Patch],
        handler: RouteHandler::Operation("ss-admin-api/settings-update".into()),
        capability: None,
        hooks: vec![],
    })
    .unwrap();
    let store = MemoryBindingStore::new();
    bind_operation_routes(r.as_ref(), &store, false);
    assert!(store.bindings().is_empty());
    bind_operation_routes(r.as_ref(), &store, true);
    let binding = store
        .binding("ss-admin-api/settings-update", "rest")
        .expect("bound");
    assert_eq!(
        binding.get("namespace"),
        Some(&Value::from("ss-admin-api/v1"))
    );
    assert_eq!(
        binding.get("route"),
        Some(&Value::from("/settings/(?P<page>[a-z]+)"))
    );
    assert_eq!(
        binding.get("methods"),
        Some(&Value::List(vec![
            Value::from("POST"),
            Value::from("PUT"),
            Value::from("PATCH")
        ]))
    );
}

struct Everyone;
impl Identity for Everyone {
    fn can(&self, _: Option<u64>, _: &str, _: &[Value]) -> bool {
        true
    }
}

fn guarded() -> Rc<MemoryRouteRegistry> {
    let r = Rc::new(MemoryRouteRegistry::new());
    let mut route = plain(
        "ss-admin-api/guarded",
        "/guarded",
        &[RestMethod::Get],
        Rc::new(Echo),
    );
    route.capability = Some("manage_options".into());
    r.register(route).unwrap();
    r
}

#[test]
fn route_capability_refuses_signed_out_with_401() {
    let routes = AdminRestRoutes::new(guarded(), true);
    let response = routes
        .answer(
            &request(RestMethod::Get, "/ss-admin-api/v1/guarded"),
            &Caller::new(None, "rest", Rc::new(Everyone)),
        )
        .expect("answered");
    assert_eq!(response.status, 401);
    assert_eq!(
        response.data.get("code"),
        Some(&Value::from("rest_forbidden"))
    );
    assert_eq!(
        response.data.get("message"),
        Some(&Value::from("Sorry, you are not allowed to do that."))
    );
}

#[test]
fn route_capability_refuses_user_without_it_with_403() {
    let routes = AdminRestRoutes::new(guarded(), true);
    let response = routes
        .answer(
            &request(RestMethod::Get, "/ss-admin-api/v1/guarded"),
            &caller(),
        )
        .expect("answered");
    assert_eq!(response.status, 403);
    assert_eq!(
        response.data.get("code"),
        Some(&Value::from("rest_forbidden"))
    );
}

#[test]
fn route_capability_lets_user_with_it_through() {
    let routes = AdminRestRoutes::new(guarded(), true);
    let response = routes
        .answer(
            &request(RestMethod::Get, "/ss-admin-api/v1/guarded"),
            &Caller::new(Some(1), "rest", Rc::new(Everyone)),
        )
        .expect("answered");
    assert_eq!(response.status, 200);
}
