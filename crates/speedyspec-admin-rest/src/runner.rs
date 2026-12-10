//! Any registered admin route, run in-process by name: the journal's replay runs each offline entry through
//! [`AdminRouteRunner`], as the entry's user, its capability checked at run time.
//!
//! The runner never calls a route's handler itself: it sends the REST request the call stands for through the REST
//! server's own pipeline ([`RestRespond`], the server's `dispatch_batched`), so a replayed entry passes `rest_pre_dispatch`,
//! `rest_request_before_callbacks`, the permission check, `rest_dispatch_request`, the handler,
//! `rest_request_after_callbacks` and `rest_post_dispatch` exactly as the same request over HTTP does. A plugin that
//! blocks a route blocks it through the journal too.
//!
//! Patterns: Command (an [`AdminCall`] is the serialized route call the runner executes); Adapter (the call as a
//! [`RestRequest`], the [`RestResponse`] as an [`AdminReply`]); Context Object ([`with_admin_call`] scopes an
//! in-process call so an operation route's [`crate::AdminOperationRoute`] takes it instead of the REST request).

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::rc::Rc;

use speedyspec_admin::{AdminRouter, MemoryRouteRegistry};
use speedyspec_admin_contracts::{
    AdminCall, AdminError, AdminReply, AdminRoute, NAMESPACE, RouteRegistry,
};
use speedyspec_admin_journal_contracts::RouteRunner;
use speedyspec_operation_contracts::{Caller, Identity, Value};
use speedyspec_rest_contracts::{RestMethod, RestRequest, RestResponse, SharedRequest};

/// The REST server's in-process pipeline (`RestServer::dispatch_batched`): answers `request` for `caller` as the server answers
/// the same request over HTTP once its caller is authenticated, `rest_pre_dispatch` through `rest_post_dispatch`;
/// `None` where no REST server is available. The composition root passes the current server's; a test may pass its
/// own.
pub type RestRespond = Rc<dyn Fn(SharedRequest, &Caller) -> Option<RestResponse>>;

/// Runs registered admin routes in-process by name (the [`RouteRunner`] port), as the call's user.
pub struct AdminRouteRunner {
    routes: Rc<dyn RouteRegistry>,
    identity: Rc<dyn Identity>,
    respond: RestRespond,
}

impl AdminRouteRunner {
    /// A runner over `routes`, checking capabilities with `identity`, answering each call through `respond`.
    pub fn new(
        routes: Rc<dyn RouteRegistry>,
        identity: Rc<dyn Identity>,
        respond: RestRespond,
    ) -> Self {
        AdminRouteRunner {
            routes,
            identity,
            respond,
        }
    }
}

impl RouteRunner for AdminRouteRunner {
    /// The route's reply as the REST server answers it: its status, body and headers, an error answered as a reply
    /// (`{code, message, data}` with its status), or [`AdminError::Unavailable`] (`area: "rest"`) with no REST server.
    /// Before the server is asked: an unknown route is [`AdminError::Unavailable`] (`area: "route"`); a method the route does not take, or path params its pattern
    /// refuses, [`AdminError::InvalidRoute`]; a capability the user lacks now, `rest_forbidden` (403) or
    /// `rest_not_logged_in` (401).
    fn run(&self, call: &AdminCall) -> Result<AdminReply, AdminError> {
        let route = self
            .routes
            .routes()
            .into_iter()
            .find(|route| route.name == call.route)
            .ok_or_else(|| AdminError::Unavailable {
                area: "route".into(),
            })?;
        let method = if call.method == RestMethod::Head {
            RestMethod::Get
        } else {
            call.method
        };
        if !route.methods.contains(&method) {
            return Err(AdminError::InvalidRoute(format!(
                "{} does not take {:?}",
                route.name.as_str(),
                call.method
            )));
        }
        let path = path_for(&route, &call.path_params)?;
        let caller = Caller::new(call.user, "rest", self.identity.clone());
        if let Some(refused) = crate::refused(&route, &caller) {
            return Err(refused);
        }
        let request = Rc::new(RefCell::new(rest_request(path, call)));
        (self.respond)(request, &caller)
            .map(response_reply)
            .ok_or_else(|| AdminError::Unavailable {
                area: "rest".into(),
            })
    }
}

/// The REST request `call` stands for, before matching (the server matches its route, as for a request over HTTP):
/// its path, method, query, the body as a JSON object, headers and raw body.
fn rest_request(path: String, call: &AdminCall) -> RestRequest {
    let mut request = RestRequest::new(call.method, &path);
    request.head = call.method == RestMethod::Head;
    request.query_params = call
        .query
        .iter()
        .map(|(k, v)| (k.clone(), v.clone()))
        .collect();
    if let Value::Map(body) = &call.body {
        request.json_params = body.clone();
        request.json_body = true;
    }
    request.headers = call
        .headers
        .iter()
        .map(|(k, v)| (k.clone(), v.clone()))
        .collect();
    request.body = call.raw_body.clone();
    request
}

/// The server's response as the route's reply.
fn response_reply(response: RestResponse) -> AdminReply {
    AdminReply {
        status: response.status,
        body: response.data,
        headers: response.headers.into_iter().collect(),
    }
}

/// The REST path of `route` with `params` in its named groups (`/ss-admin-api/v1/terms/12`), checked against the
/// route's compiled pattern as the REST server matches it ([`AdminRouter::find`]). Each `(?P<name>…)` group is
/// replaced by `params[name]` as literal text (a string, or an integer's digits), never as a pattern, and the match
/// must give back exactly those values. A missing or non-scalar param, or a path the pattern refuses, is
/// [`AdminError::InvalidRoute`].
///
/// The patterns supported are literal text (escapes such as `\.` allowed) and named groups `(?P<name>…)`, with any
/// pattern inside a group. Other groups (non-capturing `(?:…)`, unnamed `(…)`) and quantified groups (an optional
/// `(?P<name>…)?`, or `*`, `+`, `{n}` after one) are refused with [`AdminError::InvalidRoute`].
///
/// Meant for every in-process transport (the journal's replay builds its REST request's path with it).
pub fn path_for(
    route: &AdminRoute,
    params: &BTreeMap<String, Value>,
) -> Result<String, AdminError> {
    matched(route, params).map(|(path, _)| path)
}

/// The built path and the path params its match gives (strings, as the REST server's are).
fn matched(
    route: &AdminRoute,
    params: &BTreeMap<String, Value>,
) -> Result<(String, BTreeMap<String, Value>), AdminError> {
    let invalid = |why: String| AdminError::InvalidRoute(format!("{}: {why}", route.name.as_str()));
    let mut wanted = BTreeMap::new();
    let mut path = format!("/{NAMESPACE}");
    let pattern = route.route.as_bytes();
    let mut i = 0;
    let mut literal = 0;
    while i < pattern.len() {
        match pattern[i] {
            b'\\' => i += 2,
            b'(' if pattern[i..].starts_with(b"(?P<") => {
                let start = i + 4;
                let end = start
                    + route.route[start..]
                        .find('>')
                        .ok_or_else(|| invalid("an unclosed group name".into()))?;
                let name = &route.route[start..end];
                let close =
                    group_end(pattern, i).ok_or_else(|| invalid("an unbalanced group".into()))?;
                if matches!(pattern.get(close + 1), Some(b'?' | b'*' | b'+' | b'{')) {
                    return Err(invalid(format!("{name} is a quantified group")));
                }
                let value = match params.get(name) {
                    Some(Value::String(s)) => s.clone(),
                    Some(Value::Int(n)) => n.to_string(),
                    Some(_) => return Err(invalid(format!("{name} is not a string"))),
                    None => return Err(invalid(format!("{name} is missing"))),
                };
                path.push_str(&unescaped(&route.route[literal..i]));
                path.push_str(&value);
                wanted.insert(name.to_owned(), Value::from(value));
                i = close + 1;
                literal = i;
            }
            b'(' => return Err(invalid("only named groups are supported".into())),
            _ => i += 1,
        }
    }
    path.push_str(&unescaped(&route.route[literal.min(route.route.len())..]));

    let only = Rc::new(MemoryRouteRegistry::new());
    only.register(route.clone())?;
    let method = route.methods.first().copied().unwrap_or(RestMethod::Get);
    let found = AdminRouter::new(only)
        .find(method, &path)
        .ok_or_else(|| invalid(format!("{path} does not match {}", route.route)))?;
    if found.path_params != wanted {
        return Err(invalid(format!("{path} does not give back its params")));
    }
    Ok((path, found.path_params))
}

/// A pattern's literal text as the path holds it: `\.` is `.`.
fn unescaped(literal: &str) -> String {
    let mut out = String::with_capacity(literal.len());
    let mut chars = literal.chars();
    while let Some(c) = chars.next() {
        match c {
            '\\' => out.extend(chars.next()),
            c => out.push(c),
        }
    }
    out
}

/// The index of the `)` closing the group opened at `open`, skipping escapes and character classes.
fn group_end(pattern: &[u8], open: usize) -> Option<usize> {
    let mut depth = 0usize;
    let mut class = false;
    let mut i = open;
    while i < pattern.len() {
        match pattern[i] {
            b'\\' => i += 1,
            b'[' if !class => class = true,
            b']' if class => class = false,
            b'(' if !class => depth += 1,
            b')' if !class => {
                depth -= 1;
                if depth == 0 {
                    return Some(i);
                }
            }
            _ => {}
        }
        i += 1;
    }
    None
}

struct Scope {
    call: AdminCall,
    reply: Option<AdminReply>,
}

thread_local! {
    static SCOPES: RefCell<Vec<Scope>> = const { RefCell::new(Vec::new()) };
}

/// Ends the innermost scope on drop, even when `run` panics.
struct ScopeGuard;

impl Drop for ScopeGuard {
    fn drop(&mut self) {
        SCOPES.with(|scopes| scopes.borrow_mut().pop());
    }
}

/// Runs `run` with `call` as the in-process admin call: while it runs, the [`crate::AdminOperationRoute`] of
/// `call.route` answers `call` instead of building one from the REST request, and keeps its full reply here instead
/// of serving it. Returns `run`'s result and that reply (`None` when the route never answered). Scopes nest; each
/// ends when `run` returns or panics.
///
/// For an in-process transport that calls an operation route's handler without a REST request. The journal's replay
/// does not: [`AdminRouteRunner`] sends a REST request through the REST server's pipeline instead.
pub fn with_admin_call<R>(call: AdminCall, run: impl FnOnce() -> R) -> (R, Option<AdminReply>) {
    SCOPES.with(|scopes| scopes.borrow_mut().push(Scope { call, reply: None }));
    let guard = ScopeGuard;
    let result = run();
    let reply = SCOPES.with(|scopes| {
        scopes
            .borrow_mut()
            .last_mut()
            .and_then(|scope| scope.reply.take())
    });
    drop(guard);
    (result, reply)
}

/// The innermost scoped call, when it is for `route`.
pub(crate) fn scoped_call(route: &speedyspec_admin_contracts::RouteName) -> Option<AdminCall> {
    SCOPES.with(|scopes| {
        scopes
            .borrow()
            .last()
            .filter(|scope| &scope.call.route == route)
            .map(|scope| scope.call.clone())
    })
}

/// Keeps `reply` as the innermost scope's reply.
pub(crate) fn keep_reply(reply: AdminReply) {
    SCOPES.with(|scopes| {
        if let Some(scope) = scopes.borrow_mut().last_mut() {
            scope.reply = Some(reply);
        }
    });
}
