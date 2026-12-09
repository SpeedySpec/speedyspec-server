//! Operation routes through the REST server: the shell's handler receives the `AdminCall` (route parameters,
//! headers, raw body), its reply's status and headers are served, and its errors answer as a plain route's do.

use std::rc::Rc;

use speedyspec_admin::MemoryRouteRegistry;
use speedyspec_admin_contracts::{
    AdminCall, AdminError, AdminReply, AdminRoute, RouteHandler, RouteName, RouteRegistry,
};
use speedyspec_admin_rest::{
    AdminOperationHandler, AdminOperationRoute, AdminRestRoutes, bind_operation_routes,
};
use speedyspec_container::Container;
use speedyspec_http::{Message, Method, Response, ServerRequestFactory};
use speedyspec_http_message::{BytesBody, HttpResponse, HttpServerRequest, MessageFactory};
use speedyspec_operation::{Operation, Registries, S};
use speedyspec_operation_contracts::{
    Caller, Category, Identity, OperationError, RawInput, RawOutput, Value,
};
use speedyspec_operation_dispatch::{OperationHandler, bind_handler};
use speedyspec_rest::{DispatchStack, NoRestHooks, RestServer, RestTransport};
use speedyspec_rest_contracts::RestMethod;
use speedyspec_transport::{MemoryBindingStore, TransportRegistry};
use speedyspec_transport_contracts::Authenticator;

struct Everyone;
impl Identity for Everyone {
    fn can(&self, _: Option<u64>, _: &str, _: &[Value]) -> bool {
        true
    }
}

struct Auth;
impl Authenticator<HttpServerRequest> for Auth {
    fn authenticate(&self, _: &HttpServerRequest) -> Result<Caller, OperationError> {
        Ok(Caller::new(Some(7), "rest", Rc::new(Everyone)))
    }
}

/// `settings/<page>`: answers what it received; `settings/gone` is not converted; `settings/teapot` fails.
struct Settings;
impl AdminOperationHandler for Settings {
    fn handle(&self, call: &AdminCall) -> Result<AdminReply, AdminError> {
        match call.path_params.get("page") {
            Some(Value::String(page)) if page == "gone" => Err(AdminError::Unavailable {
                area: "options".into(),
            }),
            Some(Value::String(page)) if page == "teapot" => Err(AdminError::Handler {
                code: "acme_teapot".into(),
                message: "No.".into(),
                status: 418,
            }),
            Some(Value::String(page)) if page == "other" => {
                Err(AdminError::InvalidRoute("x".into()))
            }
            page => Ok(AdminReply {
                status: 202,
                body: Value::map([
                    ("page", page.cloned().unwrap_or(Value::Null)),
                    (
                        "base",
                        call.header("X-SS-Admin-Base")
                            .map_or(Value::Null, Value::from),
                    ),
                    (
                        "raw",
                        Value::from(String::from_utf8_lossy(&call.raw_body).into_owned()),
                    ),
                    ("user", Value::Int(call.user.unwrap_or(0) as i64)),
                ]),
                headers: vec![("X-Admin".into(), "yes".into())],
            }),
        }
    }
}

/// The composition root's adapter (the PHP runtime binds the same): the route as a neutral operation handler.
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

fn bind_admin_operation(
    container: &Container,
    operation: &str,
    route: RouteName,
    handler: Rc<dyn AdminOperationHandler>,
) {
    let route: Rc<dyn OperationHandler> = Rc::new(Dispatched(AdminOperationRoute::new(
        route,
        handler,
        Rc::new(DispatchStack),
    )));
    bind_handler(container, operation, move |_, _| Ok(route.clone()));
}

fn server() -> RestServer {
    let name = "ss-admin-api/settings-update";
    let routes = Rc::new(MemoryRouteRegistry::new());
    routes
        .register(AdminRoute {
            name: RouteName::new(name).unwrap(),
            route: "/settings/(?P<page>[a-z]+)".into(),
            methods: vec![RestMethod::Post],
            handler: RouteHandler::Operation(name.into()),
            capability: None,
            hooks: vec![],
        })
        .unwrap();
    let r = Registries::new();
    r.register_operation(
        Operation::command(name)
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
    bind_admin_operation(
        &container,
        name,
        RouteName::new(name).unwrap(),
        Rc::new(Settings),
    );
    let bindings = Rc::new(MemoryBindingStore::new());
    bind_operation_routes(routes.as_ref(), bindings.as_ref(), true);
    let transports = TransportRegistry::new(bindings);
    transports
        .install(Rc::new(RestTransport::new(r.clone())))
        .unwrap();
    let exposure = Rc::new(transports.expose(&r).unwrap());
    RestServer::new(
        container,
        r,
        exposure,
        Rc::new(NoRestHooks),
        Rc::new(Auth),
        "http://x.test/wp-json",
    )
    .with_native_routes(Rc::new(AdminRestRoutes::new(routes, true)))
}

fn post(server: &RestServer, page: &str) -> HttpResponse {
    let request = MessageFactory
        .create_server_request(
            Method::Post,
            &format!("http://x.test/wp-json/ss-admin-api/v1/settings/{page}"),
            vec![],
        )
        .unwrap()
        .with_header("X-SS-Admin-Base", vec!["https://admin.example".into()])
        .unwrap()
        .with_body(Box::new(BytesBody::new(b"a=1&b=2".to_vec())));
    server.serve(&request).expect("a REST request")
}

fn json_of(response: &HttpResponse) -> serde_json::Value {
    let body = response.body().borrow_mut().read_all().unwrap();
    serde_json::from_slice(&body).unwrap_or(serde_json::Value::Null)
}

#[test]
fn the_handler_gets_the_call_and_its_status_and_headers_are_served() {
    let server = server();
    let response = post(&server, "general");
    assert_eq!(response.status().as_u16(), 202, "{:?}", json_of(&response));
    assert_eq!(response.headers().get("X-Admin").as_deref(), Some("yes"));
    assert_eq!(
        json_of(&response),
        serde_json::json!({
            "page": "general",
            "base": "https://admin.example",
            "raw": "a=1&b=2",
            "user": 7,
        })
    );
}

#[test]
fn errors_answer_as_they_do_on_a_plain_route() {
    let server = server();
    let gone = post(&server, "gone");
    assert_eq!(gone.status().as_u16(), 501);
    assert_eq!(
        json_of(&gone),
        serde_json::json!({
            "code": "ss_admin_unavailable",
            "message": "This part of the admin is not available yet.",
            "data": {"status": 501, "area": "options"},
        })
    );
    let teapot = post(&server, "teapot");
    assert_eq!(teapot.status().as_u16(), 418);
    assert_eq!(
        json_of(&teapot),
        serde_json::json!({"code": "acme_teapot", "message": "No.", "data": {"status": 418}})
    );
    let other = post(&server, "other");
    assert_eq!(other.status().as_u16(), 500);
    assert_eq!(json_of(&other)["code"], "ss_admin_error");
    assert_eq!(json_of(&other)["data"], serde_json::json!({"status": 500}));
}
