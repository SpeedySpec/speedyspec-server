use std::cell::{Cell, RefCell};
use std::collections::BTreeMap;
use std::rc::Rc;

use speedyspec_admin::MemoryRouteRegistry;
use speedyspec_admin_contracts::{
    AdminCall, AdminError, AdminReply, AdminRoute, PlainRouteHandler, RouteHandler, RouteName,
    RouteRegistry,
};
use speedyspec_live_contracts::{
    LiveCredential, LiveDispatch, LiveGuard, LiveOutcome, ResolvedCall,
};
use speedyspec_operation_contracts::Value;
use speedyspec_rest_contracts::RestMethod;
use speedyspec_transport_live::{CallResolver, FrameRun, credential};

struct Nop;
impl PlainRouteHandler for Nop {
    fn handle(&self, _: &AdminCall) -> Result<AdminReply, AdminError> {
        Ok(AdminReply::ok(Value::Null))
    }
}

/// Echoes the path it was given; `/ss-admin-api/v1/missing` answers a WordPress-shaped 404.
struct Echo {
    seen: RefCell<Vec<String>>,
}
impl LiveDispatch for Echo {
    fn dispatch(&self, call: &ResolvedCall, _: &AdminCall) -> LiveOutcome {
        self.seen.borrow_mut().push(call.path.clone());
        if call.path.ends_with("/missing") {
            return LiveOutcome {
                status: 404,
                body: Value::map([
                    ("code", Value::from("not_found")),
                    ("message", Value::from("No such thing.")),
                    ("data", Value::map([("status", Value::Int(404))])),
                ]),
            };
        }
        LiveOutcome {
            status: 200,
            body: Value::from(call.path.clone()),
        }
    }
}

/// Allows `allow` re-checks, then refuses.
struct Guard {
    allow: usize,
    checks: Cell<usize>,
}
impl LiveGuard for Guard {
    fn recheck(&self, _: &LiveCredential, _: Option<u64>) -> Result<(), (u16, String)> {
        self.checks.set(self.checks.get() + 1);
        if self.checks.get() > self.allow {
            Err((401, "rest_not_logged_in".into()))
        } else {
            Ok(())
        }
    }
}

struct Fixture {
    run: FrameRun,
    echo: Rc<Echo>,
    guard: Rc<Guard>,
}

fn fixture(allow: usize, max_batch: usize) -> Fixture {
    let routes = MemoryRouteRegistry::new();
    for (name, pattern) in [
        ("ss-admin-api/ping", "/ping"),
        ("ss-admin-api/missing", "/missing"),
    ] {
        routes
            .register(AdminRoute {
                name: RouteName::new(name).unwrap(),
                route: pattern.into(),
                methods: vec![RestMethod::Get],
                handler: RouteHandler::Plain(Rc::new(Nop)),
                capability: None,
                hooks: Vec::new(),
            })
            .unwrap();
    }
    let echo = Rc::new(Echo {
        seen: RefCell::new(Vec::new()),
    });
    let guard = Rc::new(Guard {
        allow,
        checks: Cell::new(0),
    });
    let run = FrameRun {
        resolver: CallResolver::new(Rc::new(routes)),
        dispatch: echo.clone(),
        guard: guard.clone(),
        max_batch: Rc::new(move || max_batch),
    };
    Fixture { run, echo, guard }
}

fn frame(body: &str, authorization: Option<&str>) -> AdminCall {
    let mut headers = BTreeMap::new();
    if let Some(a) = authorization {
        headers.insert("authorization".to_owned(), vec![a.to_owned()]);
    }
    AdminCall {
        route: RouteName::new("ss-admin-api/live-frame").unwrap(),
        method: RestMethod::Post,
        path_params: BTreeMap::new(),
        query: BTreeMap::new(),
        body: Value::Null,
        user: Some(1),
        headers,
        raw_body: body.as_bytes().to_vec(),
    }
}

fn ping(id: Option<u32>) -> String {
    match id {
        Some(id) => format!(r#"{{"jsonrpc":"2.0","id":{id},"method":"ss-admin-api/ping"}}"#),
        None => r#"{"jsonrpc":"2.0","method":"ss-admin-api/ping"}"#.to_owned(),
    }
}

fn list(reply: &AdminReply) -> &Vec<Value> {
    match &reply.body {
        Value::List(items) => items,
        other => panic!("not a list: {other:?}"),
    }
}

fn error_code(reply: &Value) -> i64 {
    match reply.get("error").and_then(|e| e.get("code")) {
        Some(Value::Int(code)) => *code,
        other => panic!("no error code: {other:?} in {reply:?}"),
    }
}

#[test]
fn a_batch_with_a_notification_answers_two_replies_in_order() {
    let f = fixture(10, 25);
    let body = format!("[{},{},{}]", ping(Some(1)), ping(None), ping(Some(3)));
    let reply = f.run.run(&frame(&body, None));
    assert_eq!(reply.status, 200);
    let items = list(&reply);
    assert_eq!(items.len(), 2);
    assert_eq!(items[0].get("id"), Some(&Value::Int(1)));
    assert_eq!(items[1].get("id"), Some(&Value::Int(3)));
    assert_eq!(
        items[0].get("result"),
        Some(&Value::from("/ss-admin-api/v1/ping"))
    );
    assert_eq!(f.echo.seen.borrow().len(), 3, "the notification still runs");
}

#[test]
fn a_batch_over_the_limit_dispatches_nothing() {
    let f = fixture(100, 25);
    let body = format!("[{}]", vec![ping(Some(1)); 26].join(","));
    let reply = f.run.run(&frame(&body, None));
    assert_eq!(reply.status, 200);
    assert_eq!(error_code(&reply.body), -32600);
    assert_eq!(reply.body.get("id"), Some(&Value::Null));
    assert!(f.echo.seen.borrow().is_empty());
}

#[test]
fn an_empty_batch_is_one_invalid_request() {
    let f = fixture(10, 25);
    let reply = f.run.run(&frame("[]", None));
    assert_eq!(error_code(&reply.body), -32600);
    assert_eq!(reply.body.get("id"), Some(&Value::Null));
}

#[test]
fn a_refusal_on_the_second_call_ends_the_rest_of_the_frame() {
    let f = fixture(0, 25);
    let body = format!("[{},{},{}]", ping(Some(1)), ping(Some(2)), ping(Some(3)));
    let reply = f.run.run(&frame(&body, None));
    let items = list(&reply);
    assert_eq!(items.len(), 3);
    assert!(items[0].get("result").is_some());
    for item in &items[1..] {
        assert_eq!(error_code(item), -32001);
        let data = item.get("error").and_then(|e| e.get("data")).unwrap();
        assert_eq!(data.get("status"), Some(&Value::Int(401)));
        assert_eq!(data.get("code"), Some(&Value::from("rest_not_logged_in")));
    }
    assert_eq!(f.echo.seen.borrow().len(), 1);
    assert_eq!(
        f.guard.checks.get(),
        1,
        "none before the first call, none after a refusal"
    );
}

#[test]
fn a_single_call_is_not_rechecked() {
    let f = fixture(0, 25);
    let reply = f.run.run(&frame(&ping(Some(1)), None));
    assert_eq!(reply.body.get("id"), Some(&Value::Int(1)));
    assert_eq!(f.guard.checks.get(), 0);
}

#[test]
fn a_404_outcome_maps_to_a_route_error() {
    let f = fixture(10, 25);
    let body = r#"{"jsonrpc":"2.0","id":9,"method":"ss-admin-api/missing"}"#;
    let reply = f.run.run(&frame(body, None));
    assert_eq!(error_code(&reply.body), -32000);
    let error = reply.body.get("error").unwrap();
    assert_eq!(error.get("message"), Some(&Value::from("No such thing.")));
    let data = error.get("data").unwrap();
    assert_eq!(data.get("status"), Some(&Value::Int(404)));
    assert_eq!(data.get("code"), Some(&Value::from("not_found")));
}

#[test]
fn all_notifications_answer_204() {
    let f = fixture(10, 25);
    let reply = f
        .run
        .run(&frame(&format!("[{},{}]", ping(None), ping(None)), None));
    assert_eq!(reply.status, 204);
    let reply = f.run.run(&frame(&ping(None), None));
    assert_eq!(reply.status, 204);
}

#[test]
fn undecodable_frames_answer_a_null_id_error() {
    let f = fixture(10, 25);
    let reply = f.run.run(&frame("{", None));
    assert_eq!(error_code(&reply.body), -32700);
    assert_eq!(reply.body.get("id"), Some(&Value::Null));
}

#[test]
fn unresolvable_calls_answer_with_their_id() {
    let f = fixture(10, 25);
    let reply = f.run.run(&frame(
        r#"{"jsonrpc":"2.0","id":"q","method":"ss-admin-api/none"}"#,
        None,
    ));
    assert_eq!(error_code(&reply.body), -32601);
    assert_eq!(reply.body.get("id"), Some(&Value::from("q")));
}

#[test]
fn credentials_come_from_authorization_then_cookie() {
    let mut call = frame("", Some("Bearer abc"));
    assert_eq!(credential(&call), LiveCredential::Bearer("abc".into()));
    call.headers
        .insert("authorization".into(), vec!["basic dTpw".into()]);
    assert_eq!(credential(&call), LiveCredential::Basic("dTpw".into()));
    call.headers.clear();
    call.headers.insert("cookie".into(), vec!["a=b".into()]);
    assert_eq!(credential(&call), LiveCredential::Cookie("a=b".into()));
    call.headers.clear();
    assert_eq!(credential(&call), LiveCredential::None);
}
