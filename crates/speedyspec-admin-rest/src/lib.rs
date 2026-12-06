//! The admin API over REST: `ss-admin-api/v1`'s plain routes answer as native REST routes (`NativeRoutes`), inside
//! WordPress's serve order; its operation routes are REST bindings under the namespace, served by the operation
//! route table. Both only in the admin API app (`SPEEDYSPEC_APP_ROLE=admin-api`), never in a public app.
//!
//! A request authenticated by a fine-grained API token ([`AdminRestRoutes::with_token_scopes`]) reaches only what its
//! scopes allow: after route matching and before the permission check, a plain or operation route whose name,
//! write-ness or current blog the scopes do not cover answers 403 `ss_admin_token_scope`. The token user's
//! capabilities still apply after that. Any other path in the namespace (a plugin's `register_rest_route()` there, or
//! no route at all) answers the same 403 to a token, since no scope can name it; only the namespace index stays open.
//! A token request never embeds (Ruling P53): its `_embed` is dropped, so no linked resource (`wp/v2`, which tokens
//! never authenticate, R10) is fetched as the token's user.
//!
//! Patterns: Adapter (admin routes to the REST transport, [`AdminOperationRoute`] answering an operation route from the
//! REST request; the composition root adapts it to the operation dispatcher).

use std::collections::BTreeMap;
use std::rc::Rc;

use speedyspec_admin::AdminRouter;
use speedyspec_admin_contracts::{
    AdminCall, AdminError, AdminReply, NAMESPACE, PlainRouteHandler, RouteHandler, RouteName,
    RouteRegistry, unavailable_reply,
};
use speedyspec_operation_contracts::{Caller, Category, OperationError, Value};
use speedyspec_rest::{NativeRoutes, answer, current_request};
use speedyspec_rest_contracts::{
    RestBinding, RestMethod, RestRequest, RestResponse, SharedRequest,
};
use speedyspec_transport_contracts::BindingStore;
use speedyspec_wp_tokens_contracts::{TokenScope, scopes_allow};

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
    rest_url: RestUrl,
    token_scopes: TokenScopes,
    current_blog: CurrentBlog,
}

/// The REST root (`https://example.com/wp-json`, no trailing slash), read when a link is written.
pub type RestUrl = Rc<dyn Fn() -> String>;

/// The scopes of the API token the current request authenticated with; `None` when it did not authenticate with one.
pub type TokenScopes = Rc<dyn Fn() -> Option<Vec<TokenScope>>>;

/// The current blog's id (WordPress's `get_current_blog_id()`).
pub type CurrentBlog = Rc<dyn Fn() -> u64>;

impl AdminRestRoutes {
    /// Routes from `routes`; when not `enabled` (not the admin API app) nothing is ever answered.
    pub fn new(routes: Rc<dyn RouteRegistry>, enabled: bool) -> Self {
        AdminRestRoutes {
            router: AdminRouter::new(routes.clone()),
            routes,
            enabled,
            rest_url: Rc::new(String::new),
            token_scopes: Rc::new(|| None),
            current_blog: Rc::new(|| 1),
        }
    }

    /// The scopes of the request's API token, asked once per matched route: a token request reaches only the routes,
    /// access and blogs they allow. Without it (or when it answers `None`) nothing is limited.
    pub fn with_token_scopes(mut self, token_scopes: TokenScopes) -> Self {
        self.token_scopes = token_scopes;
        self
    }

    /// The current blog a token's scopes are checked against; blog 1 (a single site's) without it.
    pub fn with_current_blog(mut self, current_blog: CurrentBlog) -> Self {
        self.current_blog = current_blog;
        self
    }

    /// Whether a token with `scopes` may call `route` with `method` on the current blog. A write is any method but
    /// `GET`, `HEAD` and `OPTIONS` (the method after WordPress's `_method` / `X-HTTP-Method-Override`).
    fn token_allows(&self, scopes: &[TokenScope], route: &RouteName, method: RestMethod) -> bool {
        let write = !matches!(
            method,
            RestMethod::Get | RestMethod::Head | RestMethod::Options
        );
        scopes_allow(scopes, route.as_str(), write, (self.current_blog)())
    }

    /// The REST root the namespace index links to (`up`, and its own route's `self`): WordPress's `rest_url()`.
    pub fn with_rest_url(mut self, rest_url: RestUrl) -> Self {
        self.rest_url = rest_url;
        self
    }

    /// `GET /ss-admin-api/v1`: WordPress's namespace index (`WP_REST_Server::get_namespace_index()`). The namespace's
    /// only route is its own index route, which `register_route()` adds with `show_in_index` true, so the index lists
    /// it as `get_data_for_route()` shapes it, and links `up` to the REST root. Hook-free like the other plain
    /// routes: it ignores `context` and does not fire `rest_namespace_index`. `None` while no route is registered:
    /// WordPress has no such namespace then.
    fn namespace_index(&self, method: RestMethod, path: &str) -> Option<RestResponse> {
        let index = format!("/{NAMESPACE}");
        if !matches!(method, RestMethod::Get | RestMethod::Head)
            || !path
                .strip_suffix('/')
                .unwrap_or(path)
                .eq_ignore_ascii_case(&index)
            || self.routes.routes().is_empty()
        {
            return None;
        }
        let base = (self.rest_url)();
        let get = || Value::List(vec![Value::from("GET")]);
        let arg = |default: &str| {
            Value::map([
                ("default", Value::from(default)),
                ("required", Value::Bool(false)),
            ])
        };
        let own = Value::map([
            ("namespace", Value::from(NAMESPACE)),
            ("methods", get()),
            (
                "endpoints",
                Value::List(vec![Value::map([
                    ("methods", get()),
                    (
                        "args",
                        Value::map([("namespace", arg(NAMESPACE)), ("context", arg("view"))]),
                    ),
                ])]),
            ),
            (
                "_links",
                Value::map([(
                    "self",
                    Value::List(vec![Value::map([(
                        "href",
                        Value::from(format!("{base}{index}")),
                    )])]),
                )]),
            ),
        ]);
        let up = Value::map([("href", Value::from(format!("{base}/")))]);
        Some(RestResponse::ok(Value::map([
            ("namespace", Value::from(NAMESPACE)),
            ("routes", Value::map([(index.as_str(), own)])),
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
    /// Answers `call`; an error answers as it would from a plain route.
    fn handle(&self, call: &AdminCall) -> Result<AdminReply, AdminError>;
}

/// A handler written as a plain route's (the shell's operation handlers are) answering an operation route: both take
/// the same [`AdminCall`].
pub struct PlainAsOperation(pub Rc<dyn PlainRouteHandler>);

impl AdminOperationHandler for PlainAsOperation {
    fn handle(&self, call: &AdminCall) -> Result<AdminReply, AdminError> {
        self.0.handle(call)
    }
}

/// An operation route's answer: it builds the [`AdminCall`] from the REST request being dispatched and hands it to
/// the shell's [`AdminOperationHandler`]. Its reply's status and headers are served as the reply gave them; its body
/// is the operation's output. The composition root binds it as the operation's handler.
pub struct AdminOperationRoute {
    route: RouteName,
    handler: Rc<dyn AdminOperationHandler>,
}

impl AdminOperationRoute {
    /// The handler of `route` (named in its [`AdminCall`]), answered by `handler`.
    pub fn new(route: RouteName, handler: Rc<dyn AdminOperationHandler>) -> Self {
        AdminOperationRoute { route, handler }
    }
}

impl AdminOperationRoute {
    /// Answers the operation for `caller`: builds the [`AdminCall`] from the REST request being dispatched and hands it
    /// to the handler. The REST transport's dispatcher calls this through the composition root's neutral
    /// `OperationHandler` adapter (the operation dispatcher is another seam's implementation, so it is not named here).
    /// A reply whose status is not 200, or that carries headers, is served as the reply gave it.
    pub fn answer(&self, caller: &Caller) -> Result<Value, OperationError> {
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

/// `error` as the dispatcher's error, so an operation route answers it exactly as a plain route does: the REST server
/// renders `{code, message, data: {status, ..}}` from it again, `data.area` and all.
fn operation_error(error: AdminError) -> OperationError {
    let response = error_response(error);
    let text = |key: &str| match response.data.get(key) {
        Some(Value::String(s)) => s.clone(),
        _ => String::new(),
    };
    let category = match response.status {
        401 => Category::Unauthenticated,
        403 => Category::PermissionDenied,
        404 => Category::NotFound,
        409 => Category::Conflict,
        429 => Category::ResourceExhausted,
        503 => Category::Unavailable,
        400..=499 => Category::InvalidArgument,
        _ => Category::Internal,
    };
    let mut out = OperationError::new(text("code"), category, text("message"));
    out.details = Box::new(response.data.get("data").cloned().unwrap_or(Value::Null));
    out
}

/// Whether `path` is in the admin namespace (`/ss-admin-api/v1` or below it), in any letter case, as WordPress
/// matches routes.
fn in_namespace(path: &str) -> bool {
    let path = path.trim_start_matches('/').to_ascii_lowercase();
    path.strip_prefix(NAMESPACE)
        .is_some_and(|rest| rest.is_empty() || rest.starts_with('/'))
}

/// The answer to a token request its scopes do not allow.
fn token_scope_refused() -> RestResponse {
    reply_response(AdminReply {
        status: 403,
        body: Value::map([
            ("code", Value::from("ss_admin_token_scope")),
            (
                "message",
                Value::from("Sorry, this API token does not allow that."),
            ),
            ("data", Value::map([("status", Value::Int(403))])),
        ]),
        headers: Vec::new(),
    })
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
        let token = (self.token_scopes)();
        let Some(found) = self.router.find(method, &path) else {
            if let Some(index) = self.namespace_index(method, &path) {
                return Some(index);
            }
            // Not an admin route but in its namespace: served by the operation route table (a plugin's legacy
            // route), out of every token's reach.
            if token.is_some() && in_namespace(&path) {
                return Some(token_scope_refused());
            }
            return None;
        };
        if let Some(scopes) = &token {
            // Before any permission check: a plain route's capability and an operation route's own permission alike.
            if !self.token_allows(scopes, &found.route.name, method) {
                return Some(token_scope_refused());
            }
            // Ruling P53: nothing is embedded for a token.
            request.borrow_mut().query_params.shift_remove("_embed");
        }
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
