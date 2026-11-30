//! Native routes: a route that is not an operation answers inside WordPress's serve order, after authentication and
//! `rest_pre_dispatch`, before operation routing, and its response still passes `rest_post_dispatch`.

use std::rc::Rc;

use speedyspec_container::Container;
use speedyspec_http::{Message, Method, Response, ServerRequestFactory};
use speedyspec_http_message::{HttpResponse, HttpServerRequest, MessageFactory};
use speedyspec_operation::{Operation, Registries, S};
use speedyspec_operation_contracts::{
    Caller, Identity, OperationError, RawInput, RawOutput, Value,
};
use speedyspec_operation_dispatch::{OperationHandler, bind_handler};
use speedyspec_rest::{NativeRoutes, RestServer, RestTransport};
use speedyspec_rest_contracts::{RestHooks, RestOutcome, RestResponse, SharedRequest};
use speedyspec_transport::{MemoryBindingStore, TransportRegistry};
use speedyspec_transport_contracts::{Authenticator, BindingStore};

struct Everyone;
impl Identity for Everyone {
    fn can(&self, _: Option<u64>, _: &str, _: &[Value]) -> bool {
        true
    }
}

struct Auth;
impl Authenticator<HttpServerRequest> for Auth {
    fn authenticate(&self, _: &HttpServerRequest) -> Result<Caller, OperationError> {
        Ok(Caller::new(Some(1), "rest", Rc::new(Everyone)))
    }
}

/// `rest_post_dispatch` adds `X-Seen: 1`; everything else passes.
struct SeeingHooks;
impl RestHooks for SeeingHooks {
    fn authentication_errors(&self) -> Result<(), OperationError> {
        Ok(())
    }
    fn endpoints(&self, routes: Vec<String>) -> Vec<String> {
        routes
    }
    fn pre_dispatch(&self, _: &SharedRequest) -> Option<RestOutcome> {
        None
    }
    fn before_callbacks(&self, _: &SharedRequest) -> Result<(), OperationError> {
        Ok(())
    }
    fn dispatch_request(&self, _: &SharedRequest) -> Option<RestOutcome> {
        None
    }
    fn prepare_item(&self, _: &str, response: RestResponse, _: &SharedRequest) -> RestResponse {
        response
    }
    fn after_callbacks(&self, outcome: RestOutcome, _: &SharedRequest) -> RestOutcome {
        outcome
    }
    fn post_dispatch(&self, mut response: RestResponse, _: &SharedRequest) -> RestResponse {
        response.headers.insert("X-Seen".into(), "1".into());
        response
    }
    fn pre_serve(&self, _: &RestResponse, _: &SharedRequest) -> bool {
        false
    }
}

/// Answers `GET /ss-admin-api/v1/ping` and `GET /ss-admin-api/v1/missing`; nothing else.
struct Fake;
impl NativeRoutes for Fake {
    fn answer(&self, request: &SharedRequest, caller: &Caller) -> Option<RestResponse> {
        assert_eq!(
            caller.user,
            Some(1),
            "the authenticated caller reaches native routes"
        );
        match request.borrow().path.as_str() {
            "/ss-admin-api/v1/ping" => {
                Some(RestResponse::ok(Value::map([("pong", Value::Bool(true))])))
            }
            "/ss-admin-api/v1/missing" => Some(RestResponse {
                status: 501,
                ..RestResponse::ok(Value::map([("code", Value::from("ss_admin_unavailable"))]))
            }),
            _ => None,
        }
    }
}

/// A neutral handler answering `{"operation": true}`.
struct Answers;
impl OperationHandler for Answers {
    fn handle(
        &self,
        _: Box<dyn std::any::Any>,
        _: &Caller,
    ) -> Result<Box<dyn std::any::Any>, OperationError> {
        unreachable!("neutral")
    }
    fn neutral(&self) -> bool {
        true
    }
    fn handle_neutral(&self, _: &Value, _: &Caller) -> Result<Value, OperationError> {
        Ok(Value::map([("operation", Value::Bool(true))]))
    }
}

/// An operation bound at `/ss-admin-api/v1/ping` too, and one at `/acme/v1/thing`.
fn server() -> RestServer {
    let r = Registries::new();
    for name in ["ss-admin-api/ping", "acme/thing"] {
        r.register_operation(
            Operation::query(name)
                .input::<RawInput>(S::object([]))
                .output::<RawOutput>(S::any())
                .public()
                .build()
                .unwrap(),
        )
        .unwrap();
    }
    r.close().unwrap();
    let r = Rc::new(r);
    let container = Rc::new(Container::new());
    for name in ["ss-admin-api/ping", "acme/thing"] {
        let h: Rc<dyn OperationHandler> = Rc::new(Answers);
        bind_handler(&container, name, move |_, _| Ok(h.clone()));
    }
    let bindings = Rc::new(MemoryBindingStore::new());
    bindings.bind(
        "ss-admin-api/ping",
        "rest",
        Value::map([
            ("namespace", Value::from("ss-admin-api/v1")),
            ("route", Value::from("/ping")),
            ("methods", Value::List(vec![Value::from("GET")])),
        ]),
    );
    let transports = TransportRegistry::new(bindings);
    transports
        .install(Rc::new(RestTransport::new(r.clone())))
        .unwrap();
    let exposure = Rc::new(transports.expose(&r).unwrap());
    RestServer::new(
        container,
        r,
        exposure,
        Rc::new(SeeingHooks),
        Rc::new(Auth),
        "http://x.test/wp-json",
    )
    .with_native_routes(Rc::new(Fake))
}

fn get(server: &RestServer, path: &str) -> HttpResponse {
    let request = MessageFactory
        .create_server_request(Method::Get, &format!("http://x.test{path}"), vec![])
        .unwrap();
    server.serve(&request).expect("a REST request")
}

fn json_of(response: &HttpResponse) -> serde_json::Value {
    let body = response.body().borrow_mut().read_all().unwrap();
    serde_json::from_slice(&body).unwrap_or(serde_json::Value::Null)
}

#[test]
fn native_route_answers_before_operations() {
    let r = get(&server(), "/wp-json/ss-admin-api/v1/ping");
    assert_eq!(r.status().as_u16(), 200);
    assert_eq!(json_of(&r), serde_json::json!({"pong": true}));
}

#[test]
fn unmatched_falls_through() {
    let r = get(&server(), "/wp-json/acme/v1/thing");
    assert_eq!(r.status().as_u16(), 200, "{:?}", json_of(&r));
    assert_eq!(json_of(&r), serde_json::json!({"operation": true}));
}

#[test]
fn post_dispatch_filter_sees_native_response() {
    let r = get(&server(), "/wp-json/ss-admin-api/v1/ping");
    assert_eq!(r.headers().get("X-Seen").as_deref(), Some("1"));
}

#[test]
fn error_status_kept() {
    let r = get(&server(), "/wp-json/ss-admin-api/v1/missing");
    assert_eq!(r.status().as_u16(), 501);
    assert_eq!(
        json_of(&r),
        serde_json::json!({"code": "ss_admin_unavailable"})
    );
}
