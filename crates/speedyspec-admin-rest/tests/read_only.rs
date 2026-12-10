//! A read-only worker's admin routes (`AdminRestRoutes::with_read_only`, the `ReadOnlyRoutes` decorator): every
//! request whose effective method writes (anything but `GET`, `HEAD` and `OPTIONS`, after WordPress's `_method` and
//! `X-HTTP-Method-Override`) answers 403 `ss_admin_read_only` before any permission check or handler runs, a plain
//! route's and an operation route's alike; reads, and every request while the worker may write, are served.

use std::cell::RefCell;
use std::rc::Rc;

use speedyspec_admin::MemoryRouteRegistry;
use speedyspec_admin_contracts::{
    AdminCall, AdminError, AdminReply, AdminRoute, PlainRouteHandler, RouteHandler, RouteName,
    RouteRegistry,
};
use speedyspec_admin_members::{READ_ONLY_CODE, READ_ONLY_MESSAGE};
use speedyspec_admin_rest::{
    AdminOperationHandler, AdminOperationRoute, AdminRestRoutes, bind_operation_routes,
};
use speedyspec_container::Container;
use speedyspec_http::{Message, Method, Response, ServerRequestFactory};
use speedyspec_http_message::{BytesBody, HttpResponse, MessageFactory};
use speedyspec_operation::{Operation, Registries, S};
use speedyspec_operation_contracts::{
    Caller, Category, Identity, OperationError, RawInput, RawOutput, Value,
};
use speedyspec_operation_dispatch::{OperationHandler, bind_handler};
use speedyspec_rest::{DispatchStack, NoRestHooks, RestServer, RestTransport};
use speedyspec_rest_contracts::RestMethod;
use speedyspec_transport::{MemoryBindingStore, TransportRegistry};
use speedyspec_transport_contracts::Authenticator;

/// Every handler that ran, by route.
type Ran = Rc<RefCell<Vec<String>>>;

struct Everyone;
impl Identity for Everyone {
    fn can(&self, _: Option<u64>, _: &str, _: &[Value]) -> bool {
        true
    }
}

struct Auth;
impl Authenticator<speedyspec_http_message::HttpServerRequest> for Auth {
    fn authenticate(
        &self,
        _: &speedyspec_http_message::HttpServerRequest,
    ) -> Result<Caller, OperationError> {
        Ok(Caller::new(Some(7), "rest", Rc::new(Everyone)))
    }
}

/// A handler that records that it ran and answers its route's name.
struct Records {
    name: &'static str,
    ran: Ran,
}

impl PlainRouteHandler for Records {
    fn handle(&self, call: &AdminCall) -> Result<AdminReply, AdminError> {
        self.ran.borrow_mut().push(self.name.to_owned());
        Ok(AdminReply::ok(Value::map([
            ("route", Value::from(self.name)),
            ("method", Value::from(call.method.as_str())),
        ])))
    }
}

impl AdminOperationHandler for Records {
    fn handle(&self, call: &AdminCall) -> Result<AdminReply, AdminError> {
        PlainRouteHandler::handle(self, call)
    }
}

/// The composition root's adapter: the operation route as a neutral operation handler.
struct Dispatched(AdminOperationRoute);
impl OperationHandler for Dispatched {
    fn handle(
        &self,
        _: Box<dyn std::any::Any>,
        _: &Caller,
    ) -> Result<Box<dyn std::any::Any>, OperationError> {
        Err(OperationError::new(
            "handler_not_neutral",
            Category::Internal,
            "neutral only",
        ))
    }
    fn neutral(&self) -> bool {
        true
    }
    fn handle_neutral(&self, _: &Value, caller: &Caller) -> Result<Value, OperationError> {
        self.0.answer(caller)
    }
}

const SETTINGS: &str = "ss-admin-api/settings-update";

fn plain(name: &'static str, pattern: &str, methods: &[RestMethod], ran: &Ran) -> AdminRoute {
    AdminRoute {
        name: RouteName::new(name).unwrap(),
        route: pattern.into(),
        methods: methods.to_vec(),
        handler: RouteHandler::Plain(Rc::new(Records {
            name,
            ran: ran.clone(),
        })),
        // A permission check that would refuse nobody: the refusal comes before it.
        capability: Some("read".into()),
        hooks: vec![],
    }
}

/// A REST server over `router` (plain, `GET`), `session` (plain, `GET` and `DELETE`) and `settings/{page}` (an
/// operation route, `POST`), read-only while `read_only` says so.
fn server(read_only: Rc<dyn Fn() -> bool>, ran: &Ran) -> RestServer {
    let routes = Rc::new(MemoryRouteRegistry::new());
    routes
        .register(plain(
            "ss-admin-api/router",
            "/router",
            &[RestMethod::Get],
            ran,
        ))
        .unwrap();
    routes
        .register(plain(
            "ss-admin-api/session",
            "/session",
            &[RestMethod::Get, RestMethod::Delete],
            ran,
        ))
        .unwrap();
    routes
        .register(AdminRoute {
            name: RouteName::new(SETTINGS).unwrap(),
            route: "/settings/(?P<page>[a-z]+)".into(),
            methods: vec![RestMethod::Post],
            handler: RouteHandler::Operation(SETTINGS.into()),
            capability: None,
            hooks: vec![],
        })
        .unwrap();
    let r = Registries::new();
    r.register_operation(
        Operation::command(SETTINGS)
            .input::<RawInput>(S::object([("page", S::string())]))
            .output::<RawOutput>(S::any())
            .public()
            .build()
            .unwrap(),
    )
    .unwrap();
    r.close().unwrap();
    let r = Rc::new(r);
    let container = Rc::new(Container::new());
    let handler: Rc<dyn OperationHandler> = Rc::new(Dispatched(AdminOperationRoute::new(
        RouteName::new(SETTINGS).unwrap(),
        Rc::new(Records {
            name: SETTINGS,
            ran: ran.clone(),
        }),
        Rc::new(DispatchStack),
    )));
    bind_handler(&container, SETTINGS, move |_, _| Ok(handler.clone()));
    let bindings = Rc::new(MemoryBindingStore::new());
    bind_operation_routes(routes.as_ref(), bindings.as_ref(), true);
    let transports = TransportRegistry::new(bindings);
    transports
        .install(Rc::new(RestTransport::new(r.clone())))
        .unwrap();
    let exposure = Rc::new(transports.expose(&r).unwrap());
    let routes: Rc<dyn RouteRegistry> = routes;
    RestServer::new(
        container,
        r,
        exposure,
        Rc::new(NoRestHooks),
        Rc::new(Auth),
        "http://x.test/wp-json",
    )
    .with_native_routes(Rc::new(
        AdminRestRoutes::new(routes, true).with_read_only(read_only),
    ))
}

fn read_only(ran: &Ran) -> RestServer {
    server(Rc::new(|| true), ran)
}

fn send(server: &RestServer, method: Method, path: &str, headers: &[(&str, &str)]) -> HttpResponse {
    let mut request = MessageFactory
        .create_server_request(method, &format!("http://x.test/wp-json{path}"), vec![])
        .unwrap();
    for (name, value) in headers {
        request = request
            .with_header(name, vec![(*value).to_string()])
            .unwrap();
    }
    let request = request.with_body(Box::new(BytesBody::new(b"a=1".to_vec())));
    server.serve(&request).expect("a REST request")
}

fn json_of(response: &HttpResponse) -> serde_json::Value {
    let body = response.body().borrow_mut().read_all().unwrap();
    serde_json::from_slice(&body).unwrap_or(serde_json::Value::Null)
}

/// `response` is the read-only refusal.
fn refused(response: &HttpResponse) {
    assert_eq!(response.status().as_u16(), 403, "{:?}", json_of(response));
    assert_eq!(
        json_of(response),
        serde_json::json!({
            "code": READ_ONLY_CODE,
            "message": READ_ONLY_MESSAGE,
            "data": {"status": 403},
        })
    );
}

#[test]
fn a_write_to_an_operation_route_is_refused_before_its_handler() {
    let ran = Ran::default();
    let server = read_only(&ran);
    refused(&send(
        &server,
        Method::Post,
        "/ss-admin-api/v1/settings/general",
        &[],
    ));
    assert!(ran.borrow().is_empty(), "{:?}", ran.borrow());
}

#[test]
fn a_write_to_a_plain_route_is_refused_before_its_permission_check_and_handler() {
    let ran = Ran::default();
    let server = read_only(&ran);
    refused(&send(
        &server,
        Method::Delete,
        "/ss-admin-api/v1/session",
        &[],
    ));
    // PUT and PATCH write too, whatever route they name (an unknown one included).
    refused(&send(&server, Method::Put, "/ss-admin-api/v1/session", &[]));
    refused(&send(
        &server,
        Method::Patch,
        "/ss-admin-api/v1/nothing-here",
        &[],
    ));
    assert!(ran.borrow().is_empty(), "{:?}", ran.borrow());
}

#[test]
fn reads_are_served() {
    let ran = Ran::default();
    let server = read_only(&ran);
    let router = send(&server, Method::Get, "/ss-admin-api/v1/router", &[]);
    assert_eq!(router.status().as_u16(), 200, "{:?}", json_of(&router));
    assert_eq!(json_of(&router)["route"], "ss-admin-api/router");
    let head = send(&server, Method::Head, "/ss-admin-api/v1/router", &[]);
    assert_eq!(head.status().as_u16(), 200);
    assert_eq!(
        *ran.borrow(),
        ["ss-admin-api/router", "ss-admin-api/router"]
    );
}

#[test]
fn an_options_request_is_not_a_write() {
    // A CORS preflight never reaches a member, but an OPTIONS that does is not refused as a write.
    let ran = Ran::default();
    let server = read_only(&ran);
    let options = send(&server, Method::Options, "/ss-admin-api/v1/router", &[]);
    assert_ne!(options.status().as_u16(), 403, "{:?}", json_of(&options));
}

#[test]
fn a_post_overridden_to_get_is_served_as_a_get() {
    let ran = Ran::default();
    let server = read_only(&ran);
    let query = send(
        &server,
        Method::Post,
        "/ss-admin-api/v1/router?_method=GET",
        &[],
    );
    assert_eq!(query.status().as_u16(), 200, "{:?}", json_of(&query));
    assert_eq!(json_of(&query)["method"], "GET");
    let header = send(
        &server,
        Method::Post,
        "/ss-admin-api/v1/router",
        &[("X-HTTP-Method-Override", "GET")],
    );
    assert_eq!(header.status().as_u16(), 200, "{:?}", json_of(&header));
    // And a GET overridden to a write is one.
    refused(&send(
        &server,
        Method::Get,
        "/ss-admin-api/v1/session?_method=DELETE",
        &[],
    ));
    assert_eq!(
        *ran.borrow(),
        ["ss-admin-api/router", "ss-admin-api/router"]
    );
}

#[test]
fn a_worker_that_may_write_serves_writes() {
    let ran = Ran::default();
    let server = server(Rc::new(|| false), &ran);
    let settings = send(
        &server,
        Method::Post,
        "/ss-admin-api/v1/settings/general",
        &[],
    );
    assert_eq!(settings.status().as_u16(), 200, "{:?}", json_of(&settings));
    let session = send(&server, Method::Delete, "/ss-admin-api/v1/session", &[]);
    assert_eq!(session.status().as_u16(), 200, "{:?}", json_of(&session));
    assert_eq!(*ran.borrow(), [SETTINGS, "ss-admin-api/session"]);
}

#[test]
fn the_answer_is_read_for_each_request() {
    // The assertion decides per request: the same routes refuse one request's write and serve the next one's.
    let ran = Ran::default();
    let flag = Rc::new(std::cell::Cell::new(true));
    let read = flag.clone();
    let server = server(Rc::new(move || read.get()), &ran);
    refused(&send(
        &server,
        Method::Delete,
        "/ss-admin-api/v1/session",
        &[],
    ));
    flag.set(false);
    let served = send(&server, Method::Delete, "/ss-admin-api/v1/session", &[]);
    assert_eq!(served.status().as_u16(), 200, "{:?}", json_of(&served));
}
