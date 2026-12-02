//! The admin API over REST: `ss-admin-api/v1`'s plain routes answer as native REST routes (`NativeRoutes`), inside
//! WordPress's serve order; its operation routes are REST bindings under the namespace, served by the operation
//! route table. Both only in the admin API app (`SPEEDYSPEC_APP_ROLE=admin-api`), never in a public app.
//!
//! Patterns: Adapter (admin routes to the REST transport, [`AdminOperationRoute`] to the operation dispatcher).

use std::collections::BTreeMap;
use std::rc::Rc;

use speedyspec_admin::AdminRouter;
use speedyspec_admin_contracts::{
    AdminCall, AdminError, AdminReply, AdminRoute, NAMESPACE, PlainRouteHandler, RouteHandler,
    RouteName, RouteRegistry, unavailable_reply,
};
use speedyspec_operation_contracts::{Caller, Category, OperationError, Value};
use speedyspec_operation_dispatch::OperationHandler;
use speedyspec_rest::{NativeRoutes, answer, current_request};
use speedyspec_rest_contracts::{
    RestBinding, RestMethod, RestRequest, RestResponse, SharedRequest,
};
use speedyspec_transport_contracts::BindingStore;

/// The worker environment variable that names the app's role.
pub const APP_ROLE_ENV: &str = "SPEEDYSPEC_APP_ROLE";
/// The role of the admin API app: the only one that serves admin routes.
pub const ADMIN_API_ROLE: &str = "admin-api";

/// Whether a worker with `env` serves the admin API.
pub fn serves_admin(env: &[(String, String)]) -> bool {
    env.iter()
        .any(|(k, v)| k == APP_ROLE_ENV && v == ADMIN_API_ROLE)
}

/// The plain admin routes as native REST routes.
pub struct AdminRestRoutes {
    router: AdminRouter,
    routes: Rc<dyn RouteRegistry>,
    enabled: bool,
    rest_url: String,
}

impl AdminRestRoutes {
    /// Routes from `routes`; when not `enabled` (not the admin API app) nothing is ever answered.
    pub fn new(routes: Rc<dyn RouteRegistry>, enabled: bool) -> Self {
        AdminRestRoutes {
            router: AdminRouter::new(routes.clone()),
            routes,
            enabled,
            rest_url: String::new(),
        }
    }

    /// The REST root (`https://example.com/wp-json`) the namespace index links up to.
    pub fn with_rest_url(mut self, rest_url: &str) -> Self {
        self.rest_url = rest_url.trim_end_matches('/').to_owned();
        self
    }

    /// `GET /ss-admin-api/v1`: WordPress's namespace index (`WP_REST_Server::get_namespace_index()`) for a namespace
    /// whose routes are all hidden from indexes: the namespace, no routes (an empty PHP array, so `[]`) and the `up`
    /// link to the REST root (`rest_url( '/' )`). `None` while no route is registered: WordPress has no such namespace
    /// then.
    fn namespace_index(&self, method: RestMethod, path: &str) -> Option<RestResponse> {
        if !matches!(method, RestMethod::Get | RestMethod::Head)
            || !path.trim_matches('/').eq_ignore_ascii_case(NAMESPACE)
            || self.routes.routes().is_empty()
        {
            return None;
        }
        let up = Value::map([("href", Value::from(format!("{}/", self.rest_url)))]);
        Some(RestResponse::ok(Value::map([
            ("namespace", Value::from(NAMESPACE)),
            ("routes", Value::List(Vec::new())),
            ("_links", Value::map([("up", Value::List(vec![up]))])),
        ])))
    }
}

/// The call `request` makes to the admin route `route`: the same `AdminCall` for a plain route and an operation
/// route. Route parameters are the request's (`url_params`), set when its route matched; headers keep the request's
/// lower-case `_` names and the body is as sent.
pub fn operation_call(request: &SharedRequest, route: &RouteName, caller: &Caller) -> AdminCall {
    let r = request.borrow();
    let path_params = r
        .url_params
        .iter()
        .map(|(k, v)| (k.clone(), v.clone()))
        .collect();
    build_call(&r, route.clone(), path_params, caller)
}

fn build_call(
    r: &RestRequest,
    route: RouteName,
    path_params: BTreeMap<String, Value>,
    caller: &Caller,
) -> AdminCall {
    let body = if r.json_body || !r.json_params.is_empty() {
        &r.json_params
    } else {
        &r.body_params
    };
    AdminCall {
        route,
        method: r.method,
        path_params,
        query: r
            .query_params
            .iter()
            .map(|(k, v)| (k.clone(), v.clone()))
            .collect(),
        body: Value::Map(body.clone()),
        user: caller.user,
        headers: r
            .headers
            .iter()
            .map(|(k, v)| (k.clone(), v.clone()))
            .collect(),
        raw_body: r.body.clone(),
    }
}

/// The shell's handler of an operation route: it takes the call, as a plain route's handler does.
pub trait AdminOperationHandler {
    fn handle(&self, call: &AdminCall) -> Result<AdminReply, AdminError>;
}

/// An operation route's handler for the operation dispatcher: it builds the [`AdminCall`] from the REST request being
/// dispatched and hands it to the shell's [`AdminOperationHandler`]. Its reply's status and headers are served as
/// the reply gave them; its body is the operation's output.
pub struct AdminOperationRoute {
    route: RouteName,
    handler: Rc<dyn AdminOperationHandler>,
}

impl AdminOperationRoute {
    pub fn new(route: RouteName, handler: Rc<dyn AdminOperationHandler>) -> Self {
        AdminOperationRoute { route, handler }
    }
}

impl OperationHandler for AdminOperationRoute {
    fn handle(
        &self,
        _: Box<dyn std::any::Any>,
        _: &Caller,
    ) -> Result<Box<dyn std::any::Any>, OperationError> {
        Err(OperationError::new(
            "handler_not_neutral",
            Category::Internal,
            "an admin operation route takes neutral values",
        ))
    }

    fn neutral(&self) -> bool {
        true
    }

    fn handle_neutral(&self, _: &Value, caller: &Caller) -> Result<Value, OperationError> {
        let Some(request) = current_request() else {
            return Err(OperationError::new(
                "ss_admin_no_request",
                Category::Internal,
                "an admin operation route runs inside a REST dispatch",
            ));
        };
        let call = operation_call(&request, &self.route, caller);
        match self.handler.handle(&call) {
            Ok(reply) => {
                let body = reply.body.clone();
                if reply.status != 200 || !reply.headers.is_empty() {
                    answer(reply_response(reply));
                }
                Ok(body)
            }
            Err(error) => Err(operation_error(error)),
        }
    }
}

fn category_of(status: u16) -> Category {
    match status {
        401 => Category::Unauthenticated,
        403 => Category::PermissionDenied,
        404 => Category::NotFound,
        409 => Category::Conflict,
        429 => Category::ResourceExhausted,
        503 => Category::Unavailable,
        400..=499 => Category::InvalidArgument,
        _ => Category::Internal,
    }
}

fn operation_error(error: AdminError) -> OperationError {
    match error {
        AdminError::Unavailable { area } => OperationError::new(
            "ss_admin_unavailable",
            Category::Unavailable,
            format!("the {area} area is not available yet"),
        ),
        AdminError::Handler {
            code,
            message,
            status,
        } => {
            let mut error = OperationError::new(code, category_of(status), message);
            error.details = Box::new(Value::map([("status", Value::Int(i64::from(status)))]));
            error
        }
        other => OperationError::new("ss_admin_error", Category::Internal, other.to_string()),
    }
}

fn reply_response(reply: AdminReply) -> RestResponse {
    let mut response = RestResponse::ok(reply.body);
    response.status = reply.status;
    for (name, value) in reply.headers {
        response.headers.insert(name, value);
    }
    response
}

fn error_response(error: AdminError) -> RestResponse {
    match error {
        AdminError::Unavailable { area } => reply_response(unavailable_reply(&area)),
        AdminError::Handler {
            code,
            message,
            status,
        } => reply_response(AdminReply {
            status,
            body: Value::map([
                ("code", Value::from(code)),
                ("message", Value::from(message)),
                (
                    "data",
                    Value::map([("status", Value::Int(i64::from(status)))]),
                ),
            ]),
            headers: Vec::new(),
        }),
        other => reply_response(AdminReply {
            status: 500,
            body: Value::map([
                ("code", Value::from("ss_admin_error")),
                ("message", Value::from(other.to_string())),
                ("data", Value::map([("status", Value::Int(500))])),
            ]),
            headers: Vec::new(),
        }),
    }
}

/// WordPress's answer to a refused `permission_callback`: `rest_forbidden` with `rest_authorization_required_code()`.
fn forbidden(signed_in: bool) -> RestResponse {
    let status: u16 = if signed_in { 403 } else { 401 };
    reply_response(AdminReply {
        status,
        body: Value::map([
            ("code", Value::from("rest_forbidden")),
            (
                "message",
                Value::from("Sorry, you are not allowed to do that."),
            ),
            (
                "data",
                Value::map([("status", Value::Int(i64::from(status)))]),
            ),
        ]),
        headers: Vec::new(),
    })
}

impl NativeRoutes for AdminRestRoutes {
    fn answer(&self, request: &SharedRequest, caller: &Caller) -> Option<RestResponse> {
        if !self.enabled {
            return None;
        }
        let (method, path) = {
            let r = request.borrow();
            (r.method, r.path.clone())
        };
        let Some(found) = self.router.find(method, &path) else {
            return self.namespace_index(method, &path);
        };
        let RouteHandler::Plain(handler) = &found.route.handler else {
            // Operation routes are served by the operation route table.
            return None;
        };
        if let Some(capability) = &found.route.capability
            && !(caller.user.is_some() && caller.can(capability, &[]))
        {
            return Some(forbidden(caller.user.is_some()));
        }
        let call = {
            let mut r = request.borrow_mut();
            r.route = Some(format!("/{NAMESPACE}{}", found.route.route));
            r.url_params = found
                .path_params
                .iter()
                .map(|(k, v)| (k.clone(), v.clone()))
                .collect();
            build_call(
                &r,
                found.route.name.clone(),
                found.path_params.clone(),
                caller,
            )
        };
        Some(match handler.handle(&call) {
            Ok(reply) => reply_response(reply),
            Err(error) => error_response(error),
        })
    }
}

/// Binds every operation route of `routes` in `bindings` for the REST transport, under the admin namespace, and
/// unbinds each admin binding whose operation no longer has a route, when `enabled`. Other bindings stay.
pub fn bind_operation_routes(
    routes: &dyn RouteRegistry,
    bindings: &dyn BindingStore,
    enabled: bool,
) {
    if !enabled {
        return;
    }
    let mut bound = Vec::new();
    for route in routes.routes() {
        let RouteHandler::Operation(operation) = &route.handler else {
            continue;
        };
        let binding = RestBinding {
            namespace: NAMESPACE.to_owned(),
            route: route.route.clone(),
            methods: route.methods.clone(),
        };
        bindings.bind(operation, speedyspec_rest::REST, binding.to_value());
        bound.push(operation.clone());
    }
    for (operation, transport, config) in bindings.bindings() {
        let admin = config.get("namespace") == Some(&Value::from(NAMESPACE));
        if transport == speedyspec_rest::REST && admin && !bound.contains(&operation) {
            bindings.unbind(&operation, &transport);
        }
    }
}

/// `GET ss-admin-api/v1/backend`: which backend serves the admin and what it offers beyond `wp-admin/v1`.
struct Backend;

impl PlainRouteHandler for Backend {
    fn handle(&self, _: &AdminCall) -> Result<AdminReply, AdminError> {
        Ok(AdminReply::ok(Value::map([
            ("backend", Value::from("speedyspec")),
            ("namespace", Value::from(NAMESPACE)),
            ("features", Value::List(Vec::new())),
        ])))
    }
}

/// The `backend` route.
pub fn backend_route() -> AdminRoute {
    AdminRoute {
        name: RouteName::new("ss-admin-api/backend").expect("a valid route name"),
        route: "/backend".into(),
        methods: vec![RestMethod::Get],
        handler: RouteHandler::Plain(Rc::new(Backend)),
        capability: None,
        hooks: Vec::new(),
    }
}
