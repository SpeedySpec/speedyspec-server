//! Any registered admin route, run in-process by name: the journal's replay runs each offline entry through
//! [`AdminRouteRunner`], as the entry's user, its capability checked at run time.
//!
//! Patterns: Command (an [`AdminCall`] is the serialized route call the runner executes); Context Object
//! ([`with_admin_call`] scopes the in-process call so an operation route's [`crate::AdminOperationRoute`] takes it
//! instead of the REST request, and hands its full reply back).

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::rc::Rc;

use speedyspec_admin::{AdminRouter, MemoryRouteRegistry};
use speedyspec_admin_contracts::{
    AdminCall, AdminError, AdminReply, AdminRoute, NAMESPACE, RouteHandler, RouteRegistry,
    UNAVAILABLE_CODE,
};
use speedyspec_admin_journal_contracts::RouteRunner;
use speedyspec_operation_contracts::{Caller, Identity, OperationError, Value};
use speedyspec_rest::errors::status_of;
use speedyspec_rest_contracts::RestMethod;

/// The operation dispatcher's call: runs operation `name` with `input` for `caller`. The composition root passes the
/// same dispatcher call the REST transport uses, so PHP's `Handler::for` rebinding and the permission middleware
/// apply to an in-process run as they do to a REST request.
pub type OperationCall = Rc<dyn Fn(&str, Value, &Caller) -> Result<Value, OperationError>>;

/// Runs registered admin routes in-process by name (the [`RouteRunner`] port), as the call's user.
pub struct AdminRouteRunner {
    routes: Rc<dyn RouteRegistry>,
    identity: Rc<dyn Identity>,
    operations: Option<OperationCall>,
}

impl AdminRouteRunner {
    /// A runner over `routes`, checking capabilities with `identity`; operation routes go through `operations`, and
    /// are unavailable (`area: "operations"`) without it.
    pub fn new(
        routes: Rc<dyn RouteRegistry>,
        identity: Rc<dyn Identity>,
        operations: Option<OperationCall>,
    ) -> Self {
        AdminRouteRunner {
            routes,
            identity,
            operations,
        }
    }
}

impl RouteRunner for AdminRouteRunner {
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
        let (_, path_params) = matched(&route, &call.path_params)?;
        let caller = Caller::new(call.user, "rest", self.identity.clone());
        if let Some(refused) = crate::refused(&route, &caller) {
            return Err(refused);
        }
        let call = AdminCall {
            path_params,
            ..call.clone()
        };
        match &route.handler {
            RouteHandler::Plain(handler) => handler.handle(&call),
            RouteHandler::Operation(operation) => {
                let Some(operations) = &self.operations else {
                    return Err(AdminError::Unavailable {
                        area: "operations".into(),
                    });
                };
                let body = call.body.clone();
                let (output, reply) =
                    with_admin_call(call, || operations(operation, body, &caller));
                match output {
                    Ok(output) => Ok(reply.unwrap_or_else(|| AdminReply::ok(output))),
                    Err(error) => Err(admin_error(error)),
                }
            }
        }
    }
}

/// The REST path of `route` with `params` in its named groups (`/ss-admin-api/v1/terms/12`), checked against the
/// route's compiled pattern as the REST server matches it ([`AdminRouter::find`]). Each `(?P<name>…)` group is
/// replaced by `params[name]` as literal text (a string, or an integer's digits), never as a pattern, and the match
/// must give back exactly those values. A missing or non-scalar param, or a path the pattern refuses, is
/// [`AdminError::InvalidRoute`].
///
/// Meant for every in-process transport (the journal's replay; the live transports may reuse it).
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

/// An operation's error as the admin error it began as: `ss_admin_unavailable` is
/// [`AdminError::Unavailable`] with its `data.area`; any other is [`AdminError::Handler`] with its code, message and
/// HTTP status (a numeric `details.status`, else its category's).
fn admin_error(error: OperationError) -> AdminError {
    if error.code == UNAVAILABLE_CODE {
        let area = match error.details.get("area") {
            Some(Value::String(area)) => area.clone(),
            _ => "operations".to_owned(),
        };
        return AdminError::Unavailable { area };
    }
    let status = status_of(&error);
    AdminError::Handler {
        code: error.code,
        message: error.message,
        status,
    }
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
/// Meant for every in-process transport (the journal's replay; the live transports may reuse it).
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
