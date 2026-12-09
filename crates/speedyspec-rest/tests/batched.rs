//! `RestServer::dispatch_batched`: one call as WordPress's `serve_batch_request_v1` runs each request.

use std::cell::RefCell;
use std::rc::Rc;

use speedyspec_container::Container;
use speedyspec_http_message::HttpServerRequest;
use speedyspec_operation::{Operation, Registries, S};
use speedyspec_operation_contracts::{
    Caller, Identity, OperationError, RawInput, RawOutput, Value,
};
use speedyspec_operation_dispatch::{OperationHandler, bind_handler};
use speedyspec_rest::{RestServer, RestTransport};
use speedyspec_rest_contracts::{
    RestHooks, RestMethod, RestOutcome, RestRequest, RestResponse, SharedRequest,
};
use speedyspec_transport::{MemoryBindingStore, TransportRegistry};
use speedyspec_transport_contracts::Authenticator;

type Log = Rc<RefCell<Vec<String>>>;

/// Logs each hook; `rest_post_dispatch` adds a header and a field.
struct Hooks(Log);

impl Hooks {
    fn hit(&self, hook: &str) {
        self.0.borrow_mut().push(hook.to_owned());
    }
}

impl RestHooks for Hooks {
    fn authentication_errors(&self) -> Result<(), OperationError> {
        self.hit("authentication_errors");
        Ok(())
    }
    fn endpoints(&self, routes: Vec<String>) -> Vec<String> {
        routes
    }
    fn pre_dispatch(&self, _: &SharedRequest) -> Option<RestOutcome> {
        self.hit("pre_dispatch");
        None
    }
    fn before_callbacks(&self, _: &SharedRequest) -> Result<(), OperationError> {
        self.hit("before_callbacks");
        Ok(())
    }
    fn dispatch_request(&self, _: &SharedRequest) -> Option<RestOutcome> {
        None
    }
    fn prepare_item(&self, _: &str, response: RestResponse, _: &SharedRequest) -> RestResponse {
        response
    }
    fn after_callbacks(&self, outcome: RestOutcome, _: &SharedRequest) -> RestOutcome {
        self.hit("after_callbacks");
        outcome
    }
    fn post_dispatch(&self, mut response: RestResponse, _: &SharedRequest) -> RestResponse {
        self.hit("post_dispatch");
        response
            .headers
            .insert("X-Post-Dispatch".into(), "yes".into());
        if let Value::Map(map) = &mut response.data {
            map.insert("added".into(), Value::Bool(true));
        }
        response
    }
    fn pre_serve(&self, _: &RestResponse, _: &SharedRequest) -> bool {
        self.hit("pre_serve");
        false
    }
}

struct Everyone;

impl Identity for Everyone {
    fn can(&self, _: Option<u64>, _: &str, _: &[Value]) -> bool {
        true
    }
}

/// Never asked: a batched call runs on the frame's authentication.
struct Unused;

impl Authenticator<HttpServerRequest> for Unused {
    fn authenticate(&self, _: &HttpServerRequest) -> Result<Caller, OperationError> {
        panic!("dispatch_batched never authenticates")
    }
}

struct Ping;

impl OperationHandler for Ping {
    fn handle(
        &self,
        _: Box<dyn std::any::Any>,
        _: &Caller,
    ) -> Result<Box<dyn std::any::Any>, OperationError> {
        unreachable!()
    }
    fn neutral(&self) -> bool {
        true
    }
    fn handle_neutral(&self, _: &Value, _: &Caller) -> Result<Value, OperationError> {
        Ok(Value::map([
            ("id", Value::Int(3)),
            ("title", Value::from("t")),
        ]))
    }
}

fn server(log: &Log) -> RestServer {
    let r = Registries::new();
    r.register_operation(
        Operation::query("acme/ping")
            .input::<RawInput>(S::object([]))
            .output::<RawOutput>(S::any())
            .public()
            .build()
            .unwrap(),
    )
    .unwrap();
    r.close().unwrap();
    let r = Rc::new(r);
    let container = Rc::new(Container::new());
    let handler: Rc<dyn OperationHandler> = Rc::new(Ping);
    bind_handler(&container, "acme/ping", move |_, _| Ok(handler.clone()));
    let transports = TransportRegistry::new(Rc::new(MemoryBindingStore::new()));
    transports
        .install(Rc::new(RestTransport::new(r.clone())))
        .unwrap();
    let exposure = Rc::new(transports.expose(&r).unwrap());
    RestServer::new(
        container,
        r,
        exposure,
        Rc::new(Hooks(log.clone())),
        Rc::new(Unused),
        "http://x.test/wp-json",
    )
}

fn call(server: &RestServer, fields: Option<&str>) -> RestResponse {
    let mut request = RestRequest::new(RestMethod::Get, "/acme/v1/ping");
    if let Some(fields) = fields {
        request
            .query_params
            .insert("_fields".into(), Value::from(fields));
    }
    let caller = Caller::new(None, "rest", Rc::new(Everyone));
    server.dispatch_batched(Rc::new(RefCell::new(request)), &caller)
}

#[test]
fn post_dispatch_applies() {
    let log: Log = Rc::default();
    let response = call(&server(&log), None);
    assert_eq!(response.status, 200);
    assert_eq!(
        response.headers.get("X-Post-Dispatch").map(String::as_str),
        Some("yes")
    );
    assert_eq!(response.data.get("added"), Some(&Value::Bool(true)));
    assert_eq!(response.data.get("title"), Some(&Value::from("t")));
}

#[test]
fn fields_filter_after_post_dispatch() {
    let log: Log = Rc::default();
    let response = call(&server(&log), Some("id,added"));
    assert_eq!(
        response.data,
        Value::map([("id", Value::Int(3)), ("added", Value::Bool(true))])
    );
}

#[test]
fn no_authentication_and_no_pre_serve() {
    let log: Log = Rc::default();
    call(&server(&log), None);
    assert_eq!(
        *log.borrow(),
        [
            "pre_dispatch",
            "before_callbacks",
            "after_callbacks",
            "post_dispatch"
        ]
    );
}
