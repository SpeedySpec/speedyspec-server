//! `AdminRouteRunner`: any registered admin route, run in-process by name, its capability checked as the call's user
//! at run time.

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
    AdminOperationRoute, AdminRouteRunner, OperationCall, Operations, PlainAsOperation, path_for,
    with_admin_call,
};
use speedyspec_operation::{Operation, Registries, S};
use speedyspec_operation_contracts::{Caller, Category, Identity, OperationError, Value};
use speedyspec_operation_contracts::{RawInput, RawOutput};
use speedyspec_rest::current_request;
use speedyspec_rest_contracts::RestMethod;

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

fn runner(
    handler: Rc<Recorder>,
    allow: bool,
    operations: Option<OperationCall>,
) -> AdminRouteRunner {
    let r = registries();
    AdminRouteRunner::new(
        registry(handler),
        Rc::new(Fake { allow }),
        operations.map(|call| Operations::new(call, r.clone(), r)),
    )
}

#[test]
fn runs_plain_route() {
    let handler = Rc::new(Recorder::default());
    let reply = runner(handler.clone(), true, None)
        .run(&call(PLAIN, RestMethod::Post, &[("id", "7")], Some(7)))
        .unwrap();
    assert_eq!(reply.status, 200);
    let calls = handler.calls.borrow();
    assert_eq!(calls.len(), 1);
    assert_eq!(
        calls[0].body,
        Value::map([("title", Value::from("Offline"))])
    );
    assert_eq!(calls[0].user, Some(7));
}

#[test]
fn unknown_route_unavailable() {
    let handler = Rc::new(Recorder::default());
    let error = runner(handler, true, None)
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
}

#[test]
fn wrong_method_invalid() {
    let handler = Rc::new(Recorder::default());
    let error = runner(handler.clone(), true, None)
        .run(&call(PLAIN, RestMethod::Delete, &[("id", "7")], Some(7)))
        .unwrap_err();
    assert!(matches!(error, AdminError::InvalidRoute(_)), "{error:?}");
    assert!(handler.calls.borrow().is_empty());
}

#[test]
fn path_params_validated() {
    let handler = Rc::new(Recorder::default());
    let runner = runner(handler.clone(), true, None);
    let error = runner
        .run(&call(PLAIN, RestMethod::Post, &[("id", "x")], Some(7)))
        .unwrap_err();
    assert!(matches!(error, AdminError::InvalidRoute(_)), "{error:?}");
    let missing = runner
        .run(&call(PLAIN, RestMethod::Post, &[], Some(7)))
        .unwrap_err();
    assert!(
        matches!(missing, AdminError::InvalidRoute(_)),
        "{missing:?}"
    );
    assert!(handler.calls.borrow().is_empty());

    let reply = runner
        .run(&call(PLAIN, RestMethod::Post, &[("id", "7")], Some(7)))
        .unwrap();
    assert_eq!(reply.body, Value::map([("id", Value::from("7"))]));
    assert_eq!(
        handler.calls.borrow()[0].path_params.get("id"),
        Some(&Value::from("7"))
    );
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
    let handler = Rc::new(Recorder::default());
    let error = runner(handler.clone(), false, None)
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
    assert!(handler.calls.borrow().is_empty());
}

#[test]
fn no_user_401() {
    let handler = Rc::new(Recorder::default());
    let error = runner(handler.clone(), true, None)
        .run(&call(PLAIN, RestMethod::Post, &[("id", "7")], None))
        .unwrap_err();
    assert!(
        matches!(&error, AdminError::Handler { code, status: 401, .. } if code == "rest_not_logged_in"),
        "{error:?}"
    );
    assert!(handler.calls.borrow().is_empty());
}

/// The shell's handler of the operation route: answers 201 with what it received.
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

/// What the dispatcher was called with: operation, input, user, transport.
type Dispatched = Rc<RefCell<Vec<(String, Value, Option<u64>, String)>>>;

/// The REST dispatcher as the composition root passes it: here it calls the operation route's `answer` directly.
fn dispatcher(route: Rc<AdminOperationRoute>, seen: Dispatched) -> OperationCall {
    Rc::new(move |operation: &str, input: Value, caller: &Caller| {
        seen.borrow_mut().push((
            operation.to_owned(),
            input,
            caller.user,
            caller.transport.clone(),
        ));
        route.answer(caller)
    })
}

#[test]
fn operation_route_through_dispatcher() {
    let shell = Rc::new(Created {
        seen: RefCell::new(Vec::new()),
    });
    let route = Rc::new(AdminOperationRoute::new(
        name(OPERATION),
        Rc::new(PlainAsOperation(shell.clone())),
    ));
    let seen = Rc::new(RefCell::new(Vec::new()));
    let reply = runner(
        Rc::new(Recorder::default()),
        true,
        Some(dispatcher(route, seen.clone())),
    )
    .run(&call(
        OPERATION,
        RestMethod::Post,
        &[("page", "general")],
        Some(7),
    ))
    .unwrap();
    assert_eq!(reply.status, 201);
    assert_eq!(reply.body, Value::map([("created", Value::Bool(true))]));
    assert_eq!(
        reply.headers,
        vec![("Location".to_owned(), "/x/1".to_owned())]
    );
    let seen = seen.borrow();
    assert_eq!(seen.len(), 1);
    assert_eq!(seen[0].0, OPERATION);
    assert_eq!(
        seen[0].1,
        Value::map([
            ("page", Value::from("general")),
            ("title", Value::from("Offline"))
        ])
    );
    assert_eq!(seen[0].2, Some(7));
    assert_eq!(seen[0].3, "rest");
    let calls = shell.seen.borrow();
    assert_eq!(calls.len(), 1);
    assert_eq!(calls[0].route, name(OPERATION));
    assert_eq!(
        calls[0].path_params.get("page"),
        Some(&Value::from("general"))
    );
    assert_eq!(calls[0].user, Some(7));
}

#[test]
fn operation_route_without_operations_unavailable() {
    let error = runner(Rc::new(Recorder::default()), true, None)
        .run(&call(
            OPERATION,
            RestMethod::Post,
            &[("page", "general")],
            Some(7),
        ))
        .unwrap_err();
    assert_eq!(
        error,
        AdminError::Unavailable {
            area: "operations".into()
        }
    );
}

#[test]
fn operation_error_maps_back() {
    let failing: OperationCall = Rc::new(|_: &str, _: Value, _: &Caller| {
        Err(
            OperationError::new("acme_teapot", Category::InvalidArgument, "No.")
                .with_details(Value::map([("status", Value::Int(418))])),
        )
    });
    let error = runner(Rc::new(Recorder::default()), true, Some(failing))
        .run(&call(
            OPERATION,
            RestMethod::Post,
            &[("page", "general")],
            Some(7),
        ))
        .unwrap_err();
    assert_eq!(
        error,
        AdminError::Handler {
            code: "acme_teapot".into(),
            message: "No.".into(),
            status: 418,
        }
    );

    let by_category: OperationCall = Rc::new(|_: &str, _: Value, _: &Caller| {
        Err(OperationError::new(
            "acme_denied",
            Category::PermissionDenied,
            "Denied.",
        ))
    });
    let error = runner(Rc::new(Recorder::default()), true, Some(by_category))
        .run(&call(
            OPERATION,
            RestMethod::Post,
            &[("page", "general")],
            Some(7),
        ))
        .unwrap_err();
    assert!(
        matches!(&error, AdminError::Handler { code, status: 403, .. } if code == "acme_denied"),
        "{error:?}"
    );

    let unavailable: OperationCall = Rc::new(|_: &str, _: Value, _: &Caller| {
        Err(
            OperationError::new("ss_admin_unavailable", Category::Internal, "Not yet.")
                .with_details(Value::map([
                    ("status", Value::Int(501)),
                    ("area", Value::from("options")),
                ])),
        )
    });
    let error = runner(Rc::new(Recorder::default()), true, Some(unavailable))
        .run(&call(
            OPERATION,
            RestMethod::Post,
            &[("page", "general")],
            Some(7),
        ))
        .unwrap_err();
    assert_eq!(
        error,
        AdminError::Unavailable {
            area: "options".into()
        }
    );
}

#[test]
fn shell_error_through_the_dispatcher_maps_back() {
    struct Gone;
    impl PlainRouteHandler for Gone {
        fn handle(&self, _: &AdminCall) -> Result<AdminReply, AdminError> {
            Err(AdminError::Unavailable {
                area: "options".into(),
            })
        }
    }
    let route = Rc::new(AdminOperationRoute::new(
        name(OPERATION),
        Rc::new(PlainAsOperation(Rc::new(Gone))),
    ));
    let error = runner(
        Rc::new(Recorder::default()),
        true,
        Some(dispatcher(route, Rc::new(RefCell::new(Vec::new())))),
    )
    .run(&call(
        OPERATION,
        RestMethod::Post,
        &[("page", "general")],
        Some(7),
    ))
    .unwrap_err();
    assert_eq!(
        error,
        AdminError::Unavailable {
            area: "options".into()
        }
    );
}

#[test]
fn scope_cleared_after_run() {
    let shell = Rc::new(Created {
        seen: RefCell::new(Vec::new()),
    });
    let route = Rc::new(AdminOperationRoute::new(
        name(OPERATION),
        Rc::new(PlainAsOperation(shell)),
    ));
    runner(
        Rc::new(Recorder::default()),
        true,
        Some(dispatcher(route.clone(), Rc::new(RefCell::new(Vec::new())))),
    )
    .run(&call(
        OPERATION,
        RestMethod::Post,
        &[("page", "general")],
        Some(7),
    ))
    .unwrap();
    let caller = Caller::new(Some(7), "rest", Rc::new(Fake { allow: true }));
    let error = route.answer(&caller).unwrap_err();
    assert_eq!(error.code, "ss_admin_no_request");
}

#[test]
fn scope_returns_the_reply_and_ends_even_on_panic() {
    let shell = Rc::new(Created {
        seen: RefCell::new(Vec::new()),
    });
    let route = AdminOperationRoute::new(name(OPERATION), Rc::new(PlainAsOperation(shell)));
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

/// The request an operation saw: method, path, matched route and its `context` query value.
type SeenRequest = Option<(RestMethod, String, Option<String>, Value)>;

#[test]
fn operation_input_and_request_as_rest_builds_them() {
    let seen: Rc<RefCell<Vec<(Value, SeenRequest)>>> = Rc::new(RefCell::new(Vec::new()));
    let record = seen.clone();
    let operations: OperationCall = Rc::new(move |_: &str, input: Value, _: &Caller| {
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
        record.borrow_mut().push((input, request));
        Ok(Value::Null)
    });
    let mut item = call(ITEM, RestMethod::Post, &[("id", "7")], Some(7));
    item.query = BTreeMap::from([
        ("context".to_owned(), Value::from("edit")),
        ("_envelope".to_owned(), Value::from("1")),
    ]);
    item.body = Value::map([
        ("count", Value::from("3")),
        ("title", Value::from("Offline")),
    ]);
    let reply = runner(Rc::new(Recorder::default()), true, Some(operations))
        .run(&item)
        .unwrap();
    assert_eq!(reply, AdminReply::ok(Value::Null));
    let seen = seen.borrow();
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
    );
    let inner_shell = Rc::new(Recorder::default());
    let inner =
        AdminOperationRoute::new(name(ITEM), Rc::new(PlainAsOperation(inner_shell.clone())));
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
