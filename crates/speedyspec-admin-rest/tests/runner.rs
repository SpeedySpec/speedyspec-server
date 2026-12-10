//! `AdminRouteRunner`: any registered admin route, run in-process by name, its capability checked as the call's user
//! at run time, answered through the REST server's own pipeline (`RestServer::dispatch_batched`), hooks and all.

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::rc::Rc;

use speedyspec_admin::MemoryRouteRegistry;
use speedyspec_admin_contracts::{
    AdminCall, AdminError, AdminReply, AdminRoute, NAMESPACE, PlainRouteHandler, RouteHandler,
    RouteName, RouteRegistry,
};
use speedyspec_admin_journal_contracts::RouteRunner;
use speedyspec_admin_rest::{
    AdminOperationRoute, AdminRestRoutes, AdminRouteRunner, PlainAsOperation, RestRespond,
    bind_operation_routes, path_for, with_admin_call,
};
use speedyspec_container::Container;
use speedyspec_http_message::HttpServerRequest;
use speedyspec_operation::{Operation, Registries, S};
use speedyspec_operation_contracts::{Caller, Category, Identity, OperationError, Value};
use speedyspec_operation_contracts::{RawInput, RawOutput};
use speedyspec_operation_dispatch::{OperationHandler, bind_handler};
use speedyspec_rest::{DispatchStack, RestServer, RestTransport, current_request};
use speedyspec_rest_contracts::{RestHooks, RestMethod, RestOutcome, RestResponse, SharedRequest};
use speedyspec_transport::{MemoryBindingStore, TransportRegistry};
use speedyspec_transport_contracts::Authenticator;

const PLAIN: &str = "ss-admin-api/journal-test";
const OPERATION: &str = "ss-admin-api/journal-test-op";
const ITEM: &str = "ss-admin-api/journal-test-item";

/// Grants `capability` to user 7 only when `allow` is set.
struct Fake {
    allow: bool,
}
impl Identity for Fake {
    fn can(&self, user: Option<u64>, capability: &str, _: &[Value]) -> bool {
        self.allow && user == Some(7) && capability == "manage_options"
    }
}

/// Records the calls it gets and answers with their path params.
#[derive(Default)]
struct Recorder {
    calls: RefCell<Vec<AdminCall>>,
}
impl PlainRouteHandler for Recorder {
    fn handle(&self, call: &AdminCall) -> Result<AdminReply, AdminError> {
        self.calls.borrow_mut().push(call.clone());
        let params = call
            .path_params
            .iter()
            .map(|(k, v)| (k.clone(), v.clone()))
            .collect();
        Ok(AdminReply::ok(Value::Map(params)))
    }
}

fn name(n: &str) -> RouteName {
    RouteName::new(n).unwrap()
}

fn registry(handler: Rc<Recorder>) -> Rc<MemoryRouteRegistry> {
    let routes = Rc::new(MemoryRouteRegistry::new());
    routes
        .register(AdminRoute {
            name: name(PLAIN),
            route: r"/journal-test/(?P<id>\d+)".into(),
            methods: vec![RestMethod::Post],
            handler: RouteHandler::Plain(handler),
            capability: Some("manage_options".into()),
            hooks: vec![],
        })
        .unwrap();
    routes
        .register(AdminRoute {
            name: name(OPERATION),
            route: r"/journal-op/(?P<page>[a-z]+)".into(),
            methods: vec![RestMethod::Post],
            handler: RouteHandler::Operation(OPERATION.into()),
            capability: Some("manage_options".into()),
            hooks: vec![],
        })
        .unwrap();
    routes
        .register(AdminRoute {
            name: name(ITEM),
            route: r"/journal-item/(?P<id>\d+)".into(),
            methods: vec![RestMethod::Post],
            handler: RouteHandler::Operation(ITEM.into()),
            capability: None,
            hooks: vec![],
        })
        .unwrap();
    routes
}

/// The operations' schemas, as the REST server's registries hold them.
fn registries() -> Rc<Registries> {
    let r = Registries::new();
    let op = |name: &str, input| {
        Operation::command(name)
            .input::<RawInput>(input)
            .output::<RawOutput>(S::any())
            .public()
            .build()
            .unwrap()
    };
    r.register_operation(op(
        OPERATION,
        S::object([("page", S::string()), ("title", S::string())]),
    ))
    .unwrap();
    r.register_operation(op(
        ITEM,
        S::object([
            ("id", S::integer()),
            ("context", S::string()),
            ("count", S::integer()),
            ("title", S::string()),
        ]),
    ))
    .unwrap();
    r.close().unwrap();
    Rc::new(r)
}

fn call(route: &str, method: RestMethod, params: &[(&str, &str)], user: Option<u64>) -> AdminCall {
    AdminCall {
        route: name(route),
        method,
        path_params: params
            .iter()
            .map(|(k, v)| ((*k).to_owned(), Value::from(*v)))
            .collect(),
        query: BTreeMap::new(),
        body: Value::map([("title", Value::from("Offline"))]),
        user,
        headers: BTreeMap::new(),
        raw_body: Vec::new(),
    }
}

/// The REST hooks a plugin could add: `rest_pre_dispatch` blocks paths holding `blocked`; every hook is logged;
/// `rest_post_dispatch` marks the response it sees.
#[derive(Default)]
struct Hooks {
    log: RefCell<Vec<String>>,
    blocked: RefCell<Option<String>>,
}
impl Hooks {
    fn hit(&self, hook: &str, request: &SharedRequest) {
        self.log
            .borrow_mut()
            .push(format!("{hook} {}", request.borrow().path));
    }
}
impl RestHooks for Hooks {
    fn authentication_errors(&self) -> Result<(), OperationError> {
        Ok(())
    }
    fn endpoints(&self, routes: Vec<String>) -> Vec<String> {
        routes
    }
    fn pre_dispatch(&self, request: &SharedRequest) -> Option<RestOutcome> {
        self.hit("pre_dispatch", request);
        let blocked = self.blocked.borrow().clone()?;
        request.borrow().path.contains(&blocked).then(|| {
            Err(OperationError::new(
                "acme_blocked",
                Category::PermissionDenied,
                "Blocked by a plugin.",
            ))
        })
    }
    fn before_callbacks(&self, request: &SharedRequest) -> Result<(), OperationError> {
        self.hit("before_callbacks", request);
        Ok(())
    }
    fn dispatch_request(&self, request: &SharedRequest) -> Option<RestOutcome> {
        self.hit("dispatch_request", request);
        None
    }
    fn prepare_item(&self, _: &str, response: RestResponse, _: &SharedRequest) -> RestResponse {
        response
    }
    fn after_callbacks(&self, outcome: RestOutcome, request: &SharedRequest) -> RestOutcome {
        self.hit("after_callbacks", request);
        outcome
    }
    fn post_dispatch(&self, mut response: RestResponse, request: &SharedRequest) -> RestResponse {
        self.hit("post_dispatch", request);
        response
            .headers
            .insert("X-Post-Dispatch".into(), response.status.to_string());
        response
    }
    fn pre_serve(&self, _: &RestResponse, _: &SharedRequest) -> bool {
        false
    }
}

/// Never asked: an in-process request carries its caller.
struct NoAuth;
impl Authenticator<HttpServerRequest> for NoAuth {
    fn authenticate(&self, _: &HttpServerRequest) -> Result<Caller, OperationError> {
        unreachable!("respond never authenticates")
    }
}

/// An operation route's answer as the composition root binds it: a neutral handler over [`AdminOperationRoute`].
struct Dispatched(AdminOperationRoute);
impl OperationHandler for Dispatched {
    fn handle(
        &self,
        _: Box<dyn std::any::Any>,
        _: &Caller,
    ) -> Result<Box<dyn std::any::Any>, OperationError> {
        unreachable!("neutral only")
    }
    fn neutral(&self) -> bool {
        true
    }
    fn handle_neutral(&self, _: &Value, caller: &Caller) -> Result<Value, OperationError> {
        self.0.answer(caller)
    }
}

/// The request an operation saw: method, path, matched route and its `context` query value.
type SeenRequest = Option<(RestMethod, String, Option<String>, Value)>;
type SeenInputs = Rc<RefCell<Vec<(Value, SeenRequest)>>>;

/// `ITEM`'s handler: records its input and the REST request being dispatched.
struct Item(SeenInputs);
impl OperationHandler for Item {
    fn handle(
        &self,
        _: Box<dyn std::any::Any>,
        _: &Caller,
    ) -> Result<Box<dyn std::any::Any>, OperationError> {
        unreachable!("neutral only")
    }
    fn neutral(&self) -> bool {
        true
    }
    fn handle_neutral(&self, input: &Value, _: &Caller) -> Result<Value, OperationError> {
        let request = current_request().map(|r| {
            let r = r.borrow();
            (
                r.method,
                r.path.clone(),
                r.route.clone(),
                r.query_params
                    .get("context")
                    .cloned()
                    .unwrap_or(Value::Null),
            )
        });
        self.0.borrow_mut().push((input.clone(), request));
        Ok(Value::Null)
    }
}

/// The admin routes, their REST server and a runner over both.
struct World {
    plain: Rc<Recorder>,
    shell: Rc<dyn PlainRouteHandler>,
    hooks: Rc<Hooks>,
    items: SeenInputs,
    runner: AdminRouteRunner,
}

impl World {
    fn new(allow: bool) -> World {
        World::with_shell(allow, Rc::new(Created::default()))
    }

    /// The operation route answered by `shell`.
    fn with_shell(allow: bool, shell: Rc<dyn PlainRouteHandler>) -> World {
        let plain = Rc::new(Recorder::default());
        let routes = registry(plain.clone());
        let r = registries();
        let container = Rc::new(Container::new());
        let operation: Rc<dyn OperationHandler> = Rc::new(Dispatched(AdminOperationRoute::new(
            name(OPERATION),
            Rc::new(PlainAsOperation(shell.clone())),
            Rc::new(DispatchStack),
        )));
        bind_handler(&container, OPERATION, move |_, _| Ok(operation.clone()));
        let items: SeenInputs = Rc::new(RefCell::new(Vec::new()));
        let item: Rc<dyn OperationHandler> = Rc::new(Item(items.clone()));
        bind_handler(&container, ITEM, move |_, _| Ok(item.clone()));
        let bindings = Rc::new(MemoryBindingStore::new());
        bind_operation_routes(routes.as_ref(), bindings.as_ref(), true);
        let transports = TransportRegistry::new(bindings);
        transports
            .install(Rc::new(RestTransport::new(r.clone())))
            .unwrap();
        let exposure = Rc::new(transports.expose(&r).unwrap());
        let hooks = Rc::new(Hooks::default());
        let server = Rc::new(
            RestServer::new(
                container,
                r,
                exposure,
                hooks.clone(),
                Rc::new(NoAuth),
                "http://x.test/wp-json",
            )
            .with_native_routes(Rc::new(AdminRestRoutes::new(routes.clone(), true))),
        );
        let respond: RestRespond = Rc::new(move |request: SharedRequest, caller: &Caller| {
            Some(server.dispatch_batched(request, caller))
        });
        World {
            plain,
            shell,
            hooks,
            items,
            runner: AdminRouteRunner::new(routes, Rc::new(Fake { allow }), respond),
        }
    }

    fn run(&self, call: &AdminCall) -> Result<AdminReply, AdminError> {
        self.runner.run(call)
    }

    fn log(&self) -> Vec<String> {
        self.hooks.log.borrow().clone()
    }
}

#[test]
fn runs_plain_route() {
    let w = World::new(true);
    let reply = w
        .run(&call(PLAIN, RestMethod::Post, &[("id", "7")], Some(7)))
        .unwrap();
    assert_eq!(reply.status, 200);
    assert_eq!(reply.body, Value::map([("id", Value::from("7"))]));
    let calls = w.plain.calls.borrow();
    assert_eq!(calls.len(), 1);
    assert_eq!(
        calls[0].body,
        Value::map([("title", Value::from("Offline"))])
    );
    assert_eq!(calls[0].user, Some(7));
    assert_eq!(calls[0].path_params.get("id"), Some(&Value::from("7")));
}

#[test]
fn unknown_route_unavailable() {
    let w = World::new(true);
    let error = w
        .run(&call(
            "ss-admin-api/nowhere",
            RestMethod::Post,
            &[],
            Some(7),
        ))
        .unwrap_err();
    assert_eq!(
        error,
        AdminError::Unavailable {
            area: "route".into()
        }
    );
    assert!(w.log().is_empty(), "the server is never asked");
}

/// Where no REST server is available the route is unavailable for now (the journal holds the entry).
#[test]
fn no_server_unavailable() {
    let plain = Rc::new(Recorder::default());
    let runner = AdminRouteRunner::new(
        registry(plain.clone()),
        Rc::new(Fake { allow: true }),
        Rc::new(|_: SharedRequest, _: &Caller| None),
    );
    let error = runner
        .run(&call(PLAIN, RestMethod::Post, &[("id", "7")], Some(7)))
        .unwrap_err();
    assert_eq!(
        error,
        AdminError::Unavailable {
            area: "rest".into()
        }
    );
    assert!(plain.calls.borrow().is_empty());
}

#[test]
fn wrong_method_invalid() {
    let w = World::new(true);
    let error = w
        .run(&call(PLAIN, RestMethod::Delete, &[("id", "7")], Some(7)))
        .unwrap_err();
    assert!(matches!(error, AdminError::InvalidRoute(_)), "{error:?}");
    assert!(w.plain.calls.borrow().is_empty());
}

#[test]
fn path_params_validated() {
    let w = World::new(true);
    let error = w
        .run(&call(PLAIN, RestMethod::Post, &[("id", "x")], Some(7)))
        .unwrap_err();
    assert!(matches!(error, AdminError::InvalidRoute(_)), "{error:?}");
    let missing = w
        .run(&call(PLAIN, RestMethod::Post, &[], Some(7)))
        .unwrap_err();
    assert!(
        matches!(missing, AdminError::InvalidRoute(_)),
        "{missing:?}"
    );
    assert!(w.plain.calls.borrow().is_empty());
}

#[test]
fn path_value_escaped() {
    let routes = registry(Rc::new(Recorder::default()));
    let route = routes
        .routes()
        .into_iter()
        .find(|r| r.name == name(PLAIN))
        .unwrap();
    let params = |id: &str| BTreeMap::from([("id".to_owned(), Value::from(id))]);
    assert!(matches!(
        path_for(&route, &params(".*")),
        Err(AdminError::InvalidRoute(_))
    ));
    assert!(matches!(
        path_for(&route, &params("7/8")),
        Err(AdminError::InvalidRoute(_))
    ));
    assert_eq!(
        path_for(&route, &params("42")).unwrap(),
        format!("/{NAMESPACE}/journal-test/42")
    );
}

#[test]
fn capability_checked_now() {
    let w = World::new(false);
    let error = w
        .run(&call(PLAIN, RestMethod::Post, &[("id", "7")], Some(7)))
        .unwrap_err();
    assert_eq!(
        error,
        AdminError::Handler {
            code: "rest_forbidden".into(),
            message: "Sorry, you are not allowed to do that.".into(),
            status: 403,
        }
    );
    assert!(w.plain.calls.borrow().is_empty());
}

#[test]
fn no_user_401() {
    let w = World::new(true);
    let error = w
        .run(&call(PLAIN, RestMethod::Post, &[("id", "7")], None))
        .unwrap_err();
    assert!(
        matches!(&error, AdminError::Handler { code, status: 401, .. } if code == "rest_not_logged_in"),
        "{error:?}"
    );
    assert!(w.plain.calls.borrow().is_empty());
}

/// The shell's handler of the operation route: answers 201 with what it received.
#[derive(Default)]
struct Created {
    seen: RefCell<Vec<AdminCall>>,
}
impl PlainRouteHandler for Created {
    fn handle(&self, call: &AdminCall) -> Result<AdminReply, AdminError> {
        self.seen.borrow_mut().push(call.clone());
        Ok(AdminReply {
            status: 201,
            body: Value::map([("created", Value::Bool(true))]),
            headers: vec![("Location".into(), "/x/1".into())],
        })
    }
}

/// An operation route runs through the server's dispatcher: the shell's handler gets the call the REST request
/// makes, and its reply's status and headers come back.
#[test]
fn operation_route_through_the_server() {
    let shell = Rc::new(Created::default());
    let w = World::with_shell(true, shell.clone());
    let reply = w
        .run(&call(
            OPERATION,
            RestMethod::Post,
            &[("page", "general")],
            Some(7),
        ))
        .unwrap();
    assert_eq!(reply.status, 201);
    assert_eq!(reply.body, Value::map([("created", Value::Bool(true))]));
    assert!(
        reply
            .headers
            .contains(&("Location".to_owned(), "/x/1".to_owned())),
        "{:?}",
        reply.headers
    );
    let calls = shell.seen.borrow();
    assert_eq!(calls.len(), 1);
    assert_eq!(calls[0].route, name(OPERATION));
    assert_eq!(
        calls[0].path_params.get("page"),
        Some(&Value::from("general"))
    );
    assert_eq!(
        calls[0].body,
        Value::map([("title", Value::from("Offline"))])
    );
    assert_eq!(calls[0].user, Some(7));
}

/// Every hook a request over HTTP passes, in WordPress's order, for an operation route run in-process.
#[test]
fn the_server_pipeline_runs_for_a_replayed_route() {
    let w = World::new(true);
    w.run(&call(
        OPERATION,
        RestMethod::Post,
        &[("page", "general")],
        Some(7),
    ))
    .unwrap();
    let path = format!("/{NAMESPACE}/journal-op/general");
    assert_eq!(
        w.log(),
        [
            "pre_dispatch",
            "before_callbacks",
            "dispatch_request",
            "after_callbacks",
            "post_dispatch"
        ]
        .map(|hook| format!("{hook} {path}"))
    );
}

/// A plugin's `rest_pre_dispatch` that blocks a route blocks it through the journal too; `rest_post_dispatch` sees
/// the answer.
#[test]
fn pre_dispatch_blocks_the_replayed_route() {
    let w = World::new(true);
    *w.hooks.blocked.borrow_mut() = Some("journal-test".into());
    let reply = w
        .run(&call(PLAIN, RestMethod::Post, &[("id", "7")], Some(7)))
        .unwrap();
    assert_eq!(reply.status, 403);
    assert_eq!(reply.body.get("code"), Some(&Value::from("acme_blocked")));
    assert!(w.plain.calls.borrow().is_empty(), "the handler never ran");
    let path = format!("/{NAMESPACE}/journal-test/7");
    assert_eq!(
        w.log(),
        [
            format!("pre_dispatch {path}"),
            format!("post_dispatch {path}")
        ]
    );
    assert!(
        reply
            .headers
            .contains(&("X-Post-Dispatch".to_owned(), "403".to_owned())),
        "{:?}",
        reply.headers
    );
}

/// `rest_post_dispatch` sees (and may change) a replayed route's response.
#[test]
fn post_dispatch_sees_the_replayed_response() {
    let w = World::new(true);
    let reply = w
        .run(&call(PLAIN, RestMethod::Post, &[("id", "7")], Some(7)))
        .unwrap();
    assert_eq!(reply.status, 200);
    assert!(
        reply
            .headers
            .contains(&("X-Post-Dispatch".to_owned(), "200".to_owned())),
        "{:?}",
        reply.headers
    );
}

/// The shell's errors answer as the server answers them over HTTP: a reply with `{code, message, data}`.
#[test]
fn shell_errors_answer_as_replies() {
    struct Failing(AdminError);
    impl PlainRouteHandler for Failing {
        fn handle(&self, _: &AdminCall) -> Result<AdminReply, AdminError> {
            Err(self.0.clone())
        }
    }
    let gone = World::with_shell(
        true,
        Rc::new(Failing(AdminError::Unavailable {
            area: "options".into(),
        })),
    )
    .run(&call(
        OPERATION,
        RestMethod::Post,
        &[("page", "general")],
        Some(7),
    ))
    .unwrap();
    assert_eq!(gone.status, 501);
    assert_eq!(
        gone.body.get("code"),
        Some(&Value::from("ss_admin_unavailable"))
    );
    assert_eq!(
        gone.body.get("data").and_then(|d| d.get("area")),
        Some(&Value::from("options"))
    );
    let teapot = World::with_shell(
        true,
        Rc::new(Failing(AdminError::Handler {
            code: "acme_teapot".into(),
            message: "No.".into(),
            status: 418,
        })),
    )
    .run(&call(
        OPERATION,
        RestMethod::Post,
        &[("page", "general")],
        Some(7),
    ))
    .unwrap();
    assert_eq!(teapot.status, 418);
    assert_eq!(teapot.body.get("code"), Some(&Value::from("acme_teapot")));
}

#[test]
fn scope_cleared_after_run() {
    let w = World::new(true);
    w.run(&call(
        OPERATION,
        RestMethod::Post,
        &[("page", "general")],
        Some(7),
    ))
    .unwrap();
    let route = AdminOperationRoute::new(
        name(OPERATION),
        Rc::new(PlainAsOperation(w.shell.clone())),
        Rc::new(DispatchStack),
    );
    let caller = Caller::new(Some(7), "rest", Rc::new(Fake { allow: true }));
    assert_eq!(
        route.answer(&caller).unwrap_err().code,
        "ss_admin_no_request"
    );
    assert!(current_request().is_none(), "the dispatching scope ends");
}

#[test]
fn scope_returns_the_reply_and_ends_even_on_panic() {
    let shell = Rc::new(Created::default());
    let route = AdminOperationRoute::new(
        name(OPERATION),
        Rc::new(PlainAsOperation(shell)),
        Rc::new(DispatchStack),
    );
    let caller = Caller::new(Some(7), "rest", Rc::new(Fake { allow: true }));
    let scoped = call(OPERATION, RestMethod::Post, &[("page", "general")], Some(7));
    let (body, reply) = with_admin_call(scoped.clone(), || route.answer(&caller));
    assert_eq!(body.unwrap(), Value::map([("created", Value::Bool(true))]));
    assert_eq!(reply.unwrap().status, 201);

    let panicked = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        with_admin_call(scoped, || panic!("boom"))
    }));
    assert!(panicked.is_err());
    assert_eq!(
        route.answer(&caller).unwrap_err().code,
        "ss_admin_no_request"
    );
}

#[test]
fn operation_input_and_request_as_rest_builds_them() {
    let w = World::new(true);
    let mut item = call(ITEM, RestMethod::Post, &[("id", "7")], Some(7));
    item.query = BTreeMap::from([
        ("context".to_owned(), Value::from("edit")),
        ("_envelope".to_owned(), Value::from("1")),
    ]);
    item.body = Value::map([
        ("count", Value::from("3")),
        ("title", Value::from("Offline")),
    ]);
    let reply = w.run(&item).unwrap();
    assert_eq!(reply.status, 200);
    assert_eq!(reply.body, Value::Null);
    let seen = w.items.borrow();
    assert_eq!(seen.len(), 1);
    // `id` from the path, `context` from the query, `count` coerced to an integer, `_envelope` (reserved) dropped.
    assert_eq!(
        seen[0].0,
        Value::map([
            ("id", Value::Int(7)),
            ("context", Value::from("edit")),
            ("count", Value::Int(3)),
            ("title", Value::from("Offline")),
        ])
    );
    assert_eq!(
        seen[0].1,
        Some((
            RestMethod::Post,
            format!("/{NAMESPACE}/journal-item/7"),
            Some(format!(r"/{NAMESPACE}/journal-item/(?P<id>\d+)")),
            Value::from("edit"),
        ))
    );
    assert!(current_request().is_none(), "the dispatching scope ends");
}

#[test]
fn unsupported_patterns_refused() {
    let route = |pattern: &str| AdminRoute {
        name: name(PLAIN),
        route: pattern.into(),
        methods: vec![RestMethod::Post],
        handler: RouteHandler::Operation(PLAIN.into()),
        capability: None,
        hooks: vec![],
    };
    let params = BTreeMap::from([("id".to_owned(), Value::from("7"))]);
    for pattern in [
        r"/a/(?P<id>\d+)?",
        r"/a(?:/b)?/(?P<id>\d+)",
        r"/a/(\d+)",
        r"/a/(?P<id>\d+)+",
    ] {
        assert!(
            matches!(
                path_for(&route(pattern), &params),
                Err(AdminError::InvalidRoute(_))
            ),
            "{pattern}"
        );
    }
    assert_eq!(
        path_for(&route(r"/a\.b/(?P<id>(\d|x)+)"), &params).unwrap(),
        format!("/{NAMESPACE}/a.b/7")
    );
}

#[test]
fn nested_scopes_keep_their_own_replies() {
    let outer = AdminOperationRoute::new(
        name(OPERATION),
        Rc::new(PlainAsOperation(Rc::new(Created {
            seen: RefCell::new(Vec::new()),
        }))),
        Rc::new(DispatchStack),
    );
    let inner_shell = Rc::new(Recorder::default());
    let inner = AdminOperationRoute::new(
        name(ITEM),
        Rc::new(PlainAsOperation(inner_shell.clone())),
        Rc::new(DispatchStack),
    );
    let caller = Caller::new(Some(7), "rest", Rc::new(Fake { allow: true }));
    let outer_call = call(OPERATION, RestMethod::Post, &[("page", "general")], Some(7));
    let inner_call = call(ITEM, RestMethod::Post, &[("id", "9")], Some(7));
    let ((inner_result, outer_result), outer_reply) = with_admin_call(outer_call, || {
        let (_, inner_reply) = with_admin_call(inner_call, || {
            // Inside the inner scope only the inner route takes a scoped call.
            assert_eq!(
                outer.answer(&caller).unwrap_err().code,
                "ss_admin_no_request"
            );
            inner.answer(&caller)
        });
        (inner_reply, outer.answer(&caller))
    });
    let inner_reply = inner_result.unwrap();
    assert_eq!(inner_reply.status, 200);
    assert_eq!(inner_reply.body, Value::map([("id", Value::from("9"))]));
    assert!(outer_result.is_ok());
    assert_eq!(outer_reply.unwrap().status, 201);
    assert_eq!(inner_shell.calls.borrow().len(), 1);
}
