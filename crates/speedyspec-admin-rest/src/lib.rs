//! The admin API over REST: `ss-admin-api/v1`'s plain routes answer as native REST routes (`NativeRoutes`), inside
//! WordPress's serve order; its operation routes are REST bindings under the namespace, served by the operation
//! route table. Both only in the admin API app (`SPEEDYSPEC_APP_ROLE=admin-api`), never in a public app.
//!
//! Patterns: Adapter (admin routes to the REST transport).

use std::collections::BTreeMap;
use std::rc::Rc;

use speedyspec_admin::AdminRouter;
use speedyspec_admin_contracts::{
    AdminCall, AdminError, AdminReply, AdminRoute, NAMESPACE, PlainRouteHandler, RouteHandler,
    RouteName, RouteRegistry, unavailable_reply,
};
use speedyspec_operation_contracts::{Caller, Value};
use speedyspec_rest::NativeRoutes;
use speedyspec_rest_contracts::{RestBinding, RestMethod, RestResponse, SharedRequest};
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
    enabled: bool,
}

impl AdminRestRoutes {
    /// Routes from `routes`; when not `enabled` (not the admin API app) nothing is ever answered.
    pub fn new(routes: Rc<dyn RouteRegistry>, enabled: bool) -> Self {
        AdminRestRoutes {
            router: AdminRouter::new(routes),
            enabled,
        }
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
        let found = self.router.find(method, &path)?;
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
            let body = if r.json_body || !r.json_params.is_empty() {
                &r.json_params
            } else {
                &r.body_params
            };
            AdminCall {
                route: found.route.name.clone(),
                method,
                path_params: found.path_params.clone(),
                query: r
                    .query_params
                    .iter()
                    .map(|(k, v)| (k.clone(), v.clone()))
                    .collect::<BTreeMap<_, _>>(),
                body: Value::Map(body.clone()),
                user: caller.user,
            }
        };
        Some(match handler.handle(&call) {
            Ok(reply) => reply_response(reply),
            Err(error) => error_response(error),
        })
    }
}

/// Binds every operation route of `routes` in `bindings` for the REST transport, under the admin namespace, when
/// `enabled`.
pub fn bind_operation_routes(
    routes: &dyn RouteRegistry,
    bindings: &dyn BindingStore,
    enabled: bool,
) {
    if !enabled {
        return;
    }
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
