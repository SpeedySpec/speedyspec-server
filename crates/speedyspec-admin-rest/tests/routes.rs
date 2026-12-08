//! Admin routes over REST: plain routes answer as native REST routes only when the app is the admin API, errors
//! become WordPress's error bodies, and operation routes become REST bindings under ss-admin-api/v1.

use std::cell::RefCell;
use std::rc::Rc;

use speedyspec_admin::MemoryRouteRegistry;
use speedyspec_admin_contracts::{
    AdminCall, AdminError, AdminReply, AdminRoute, PlainRouteHandler, RouteHandler, RouteName,
    RouteRegistry,
};
use speedyspec_admin_rest::{
    AdminOperationHandler, AdminOperationRoute, AdminRestRoutes, RestUrl, bind_operation_routes,
    operation_call,
};
use speedyspec_operation_contracts::{Caller, Identity, Value};
use speedyspec_rest_contracts::{
    DispatchingRequests, NativeRoutes, RestMethod, RestRequest, RestResponse, SharedRequest,
};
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

/// Reports the call's header `x-ss-admin-base` and raw body length.
struct Inspect;
impl PlainRouteHandler for Inspect {
    fn handle(&self, call: &AdminCall) -> Result<AdminReply, AdminError> {
        Ok(AdminReply::ok(inspect(call)))
    }
}

fn inspect(call: &AdminCall) -> Value {
    Value::map([
        (
            "base",
            call.header("X-SS-Admin-Base")
                .map_or(Value::Null, Value::from),
        ),
        (
            "key",
            Value::List(
                call.headers
                    .keys()
                    .map(|k| Value::from(k.as_str()))
                    .collect(),
            ),
        ),
        (
            "raw",
            Value::from(String::from_utf8_lossy(&call.raw_body).into_owned()),
        ),
    ])
}

fn inspecting() -> Rc<MemoryRouteRegistry> {
    let r = Rc::new(MemoryRouteRegistry::new());
    r.register(plain(
        "ss-admin-api/inspect",
        "/inspect",
        &[RestMethod::Post],
        Rc::new(Inspect),
    ))
    .unwrap();
    r
}

fn with_headers_and_body(path: &str) -> SharedRequest {
    let r = request(RestMethod::Post, path);
    r.borrow_mut().headers.insert(
        "x_ss_admin_base".into(),
        vec!["https://admin.example".into()],
    );
    r.borrow_mut().body = b"a=1&b=2".to_vec();
    r
}

#[test]
fn headers_reach_the_call() {
    let routes = AdminRestRoutes::new(inspecting(), true);
    let plain = routes
        .answer(
            &with_headers_and_body("/ss-admin-api/v1/inspect"),
            &caller(),
        )
        .expect("answered");
    assert_eq!(
        plain.data.get("base"),
        Some(&Value::from("https://admin.example"))
    );
    assert_eq!(
        plain.data.get("key"),
        Some(&Value::List(vec![Value::from("x_ss_admin_base")]))
    );

    let operation = operation_call(
        &with_headers_and_body("/ss-admin-api/v1/inspect"),
        &RouteName::new("ss-admin-api/inspect").unwrap(),
        &caller(),
    );
    assert_eq!(
        inspect(&operation).get("base"),
        Some(&Value::from("https://admin.example"))
    );
    assert_eq!(
        operation.header("x-ss-admin-base"),
        Some("https://admin.example")
    );
}

#[test]
fn raw_body_reaches_the_call() {
    let routes = AdminRestRoutes::new(inspecting(), true);
    let plain = routes
        .answer(
            &with_headers_and_body("/ss-admin-api/v1/inspect"),
            &caller(),
        )
        .expect("answered");
    assert_eq!(plain.data.get("raw"), Some(&Value::from("a=1&b=2")));

    let operation = operation_call(
        &with_headers_and_body("/ss-admin-api/v1/inspect"),
        &RouteName::new("ss-admin-api/inspect").unwrap(),
        &caller(),
    );
    assert_eq!(operation.raw_body, b"a=1&b=2");
    assert_eq!(operation.user, Some(7));
}

#[test]
fn operation_call_takes_the_route_parameters_from_the_request() {
    let r = with_headers_and_body("/ss-admin-api/v1/settings/general");
    r.borrow_mut()
        .url_params
        .insert("page".into(), Value::from("general"));
    r.borrow_mut()
        .query_params
        .insert("q".into(), Value::from("x"));
    r.borrow_mut()
        .json_params
        .insert("title".into(), Value::from("T"));
    let call = operation_call(
        &r,
        &RouteName::new("ss-admin-api/settings-update").unwrap(),
        &caller(),
    );
    assert_eq!(call.method, RestMethod::Post);
    assert_eq!(call.path_params.get("page"), Some(&Value::from("general")));
    assert_eq!(call.query.get("q"), Some(&Value::from("x")));
    assert_eq!(call.body.get("title"), Some(&Value::from("T")));
}

#[test]
fn operation_handler_needs_a_dispatching_request() {
    struct Never;
    impl AdminOperationHandler for Never {
        fn handle(&self, _: &AdminCall) -> Result<AdminReply, AdminError> {
            panic!("no request is being dispatched");
        }
    }
    let route = AdminOperationRoute::new(
        RouteName::new("ss-admin-api/settings-update").unwrap(),
        Rc::new(Never),
        Rc::new(Dispatching::default()),
    );
    let error = route
        .answer(&caller())
        .expect_err("outside a REST dispatch");
    assert_eq!(error.code, "ss_admin_no_request");
}

/// A REST dispatch in progress, as the [`DispatchingRequests`] port shows it to the route.
#[derive(Default)]
struct Dispatching {
    request: Option<SharedRequest>,
    answered: RefCell<Option<RestResponse>>,
}

impl DispatchingRequests for Dispatching {
    fn current(&self) -> Option<SharedRequest> {
        self.request.clone()
    }
    fn answer(&self, response: RestResponse) {
        *self.answered.borrow_mut() = Some(response);
    }
}

#[test]
fn operation_route_reads_and_answers_through_the_dispatching_port() {
    struct Created;
    impl AdminOperationHandler for Created {
        fn handle(&self, call: &AdminCall) -> Result<AdminReply, AdminError> {
            let mut reply = AdminReply::ok(Value::from(call.route.to_string()));
            reply.status = 201;
            Ok(reply)
        }
    }
    let dispatching = Rc::new(Dispatching {
        request: Some(request(
            RestMethod::Post,
            "/ss-admin-api/v1/settings/general",
        )),
        ..Dispatching::default()
    });
    let route = AdminOperationRoute::new(
        RouteName::new("ss-admin-api/settings-update").unwrap(),
        Rc::new(Created),
        dispatching.clone(),
    );
    let body = route.answer(&caller()).expect("answered");
    let answered = dispatching
        .answered
        .borrow_mut()
        .take()
        .expect("a full response");
    assert_eq!(answered.status, 201);
    assert_eq!(answered.data, body);
}

fn operation_route(name: &str, pattern: &str) -> AdminRoute {
    AdminRoute {
        name: RouteName::new(name).unwrap(),
        route: pattern.into(),
        methods: vec![RestMethod::Post],
        handler: RouteHandler::Operation(name.into()),
        capability: None,
        hooks: vec![],
    }
}

#[test]
fn rebinding_drops_removed_operation_routes() {
    let r = Rc::new(MemoryRouteRegistry::new());
    r.register(operation_route("ss-admin-api/one", "/one"))
        .unwrap();
    r.register(operation_route("ss-admin-api/two", "/two"))
        .unwrap();
    let store = MemoryBindingStore::new();
    // A binding that is not the admin's stays.
    store.bind("acme/report", "rest", Value::from("kept"));
    store.bind("ss-admin-api/one", "xmlrpc", Value::from("other transport"));
    bind_operation_routes(r.as_ref(), &store, true);
    assert!(store.binding("ss-admin-api/one", "rest").is_some());
    assert!(store.binding("ss-admin-api/two", "rest").is_some());

    r.unregister(&RouteName::new("ss-admin-api/two").unwrap());
    bind_operation_routes(r.as_ref(), &store, true);
    assert!(store.binding("ss-admin-api/one", "rest").is_some());
    assert!(
        store.binding("ss-admin-api/two", "rest").is_none(),
        "a route that is gone is unbound"
    );
    assert_eq!(
        store.binding("acme/report", "rest"),
        Some(Value::from("kept"))
    );
    assert!(store.binding("ss-admin-api/one", "xmlrpc").is_some());

    // A route that turns plain no longer has an operation to bind.
    r.register(plain(
        "ss-admin-api/one",
        "/one",
        &[RestMethod::Get],
        Rc::new(Echo),
    ))
    .unwrap();
    bind_operation_routes(r.as_ref(), &store, true);
    assert!(store.binding("ss-admin-api/one", "rest").is_none());
}

#[test]
fn disabled_rebinding_changes_nothing() {
    let r = Rc::new(MemoryRouteRegistry::new());
    let store = MemoryBindingStore::new();
    let old = Value::map([
        ("namespace", Value::from("ss-admin-api/v1")),
        ("route", Value::from("/old")),
        ("methods", Value::List(vec![Value::from("GET")])),
    ]);
    store.bind("ss-admin-api/old", "rest", old);
    bind_operation_routes(r.as_ref(), &store, false);
    assert!(store.binding("ss-admin-api/old", "rest").is_some());
    bind_operation_routes(r.as_ref(), &store, true);
    assert!(store.binding("ss-admin-api/old", "rest").is_none());
}

fn rest_url() -> RestUrl {
    Rc::new(|| "https://example.com/wp-json".to_owned())
}

/// What stock WordPress answers for `GET /wp-json/<namespace>`: the namespace's own index route, listed with
/// `get_data_for_route()`'s shape, and `up` to the REST root.
fn expected_index() -> Value {
    let arg = |default: &str| {
        Value::map([
            ("default", Value::from(default)),
            ("required", Value::Bool(false)),
        ])
    };
    let get = || Value::List(vec![Value::from("GET")]);
    let link = |rel: &str, href: &str| {
        Value::map([(
            rel,
            Value::List(vec![Value::map([("href", Value::from(href))])]),
        )])
    };
    Value::map([
        ("namespace", Value::from("ss-admin-api/v1")),
        (
            "routes",
            Value::map([(
                "/ss-admin-api/v1",
                Value::map([
                    ("namespace", Value::from("ss-admin-api/v1")),
                    ("methods", get()),
                    (
                        "endpoints",
                        Value::List(vec![Value::map([
                            ("methods", get()),
                            (
                                "args",
                                Value::map([
                                    ("namespace", arg("ss-admin-api/v1")),
                                    ("context", arg("view")),
                                ]),
                            ),
                        ])]),
                    ),
                    (
                        "_links",
                        link("self", "https://example.com/wp-json/ss-admin-api/v1"),
                    ),
                ]),
            )]),
        ),
        ("_links", link("up", "https://example.com/wp-json/")),
    ])
}

#[test]
fn namespace_index_answers() {
    let routes = AdminRestRoutes::new(registry(), true).with_rest_url(rest_url());
    for path in ["/ss-admin-api/v1", "/ss-admin-api/v1/", "/SS-Admin-API/v1"] {
        let response = routes
            .answer(&request(RestMethod::Get, path), &caller())
            .unwrap_or_else(|| panic!("{path} answered"));
        assert_eq!(response.status, 200);
        assert_eq!(response.data, expected_index(), "{path}");
    }
    assert!(
        routes
            .answer(&request(RestMethod::Head, "/ss-admin-api/v1"), &caller())
            .is_some()
    );
    assert!(
        routes
            .answer(&request(RestMethod::Post, "/ss-admin-api/v1"), &caller())
            .is_none()
    );
    for path in ["//ss-admin-api/v1", "/ss-admin-api/v1//", "ss-admin-api/v1"] {
        assert!(
            routes
                .answer(&request(RestMethod::Get, path), &caller())
                .is_none(),
            "{path}"
        );
    }
    // Not the admin API app, or no route registered: no such namespace.
    assert!(
        AdminRestRoutes::new(registry(), false)
            .answer(&request(RestMethod::Get, "/ss-admin-api/v1"), &caller())
            .is_none()
    );
    assert!(
        AdminRestRoutes::new(Rc::new(MemoryRouteRegistry::new()), true)
            .answer(&request(RestMethod::Get, "/ss-admin-api/v1"), &caller())
            .is_none()
    );
}

#[test]
fn namespace_index_reads_the_rest_url_when_asked() {
    let url = Rc::new(RefCell::new("https://a.test/wp-json".to_owned()));
    let seen = url.clone();
    let routes = AdminRestRoutes::new(registry(), true)
        .with_rest_url(Rc::new(move || seen.borrow().clone()));
    *url.borrow_mut() = "https://b.test/wp-json".to_owned();
    let response = routes
        .answer(&request(RestMethod::Get, "/ss-admin-api/v1"), &caller())
        .unwrap();
    assert_eq!(
        response.data.get("_links"),
        Some(&Value::map([(
            "up",
            Value::List(vec![Value::map([(
                "href",
                Value::from("https://b.test/wp-json/")
            )])])
        )]))
    );
}
