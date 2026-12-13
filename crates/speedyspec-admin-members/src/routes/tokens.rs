//! The `tokens` routes every installation serves, so its own admin can give a hub a token: `GET tokens` (the
//! caller's), `POST tokens` (`{name, scopes, expires?}`, answered 201 with the secret in `token`, the one time it is
//! ever shown) and `DELETE tokens/{id}` (the owner, or a super admin).
//!
//! Plain routes over the tokens contracts' [`ApiTokens`] port: unbound, every route answers 501 area `tokens` and
//! nothing is called. A request an API token authenticated manages no tokens (403 `ss_admin_token_scope`): a token
//! could otherwise mint one with wider scopes than its own.
//!
//! Patterns: Registrar (the routes register themselves), Command (one [`Action`] per route over a shared handler),
//! Gateway port ([`ApiTokens`]).

use std::rc::Rc;

use speedyspec_admin_contracts::{
    AdminCall, AdminError, AdminReply, AdminRoute, PlainRouteHandler, Registrar, RouteHandler,
    RouteName,
};
use speedyspec_operation_contracts::Value;
use speedyspec_rest_contracts::RestMethod;
use speedyspec_wp_tokens_contracts::{
    ApiToken, ApiTokens, BlogScope, TokenAccess, TokenError, TokenId, TokenScope,
};
use speedyspec_wp_users_contracts::UserId;

use super::{Out, Stop, error, int, invalid_param, path_param, string_field, unavailable};

/// What the `tokens` routes work over.
pub struct TokensPorts {
    /// The API tokens; `None` when the tokens area is unbound (every route answers 501 area `tokens`).
    pub tokens: Option<Rc<dyn ApiTokens>>,
    /// Whether a user is a super admin (on a single site, WordPress answers it with `delete_users`).
    pub is_super_admin: Rc<dyn Fn(u64) -> bool>,
    /// Whether an API token authenticated the current request.
    pub token_request: Rc<dyn Fn() -> bool>,
    /// Unix seconds now: a new token's `expires` must be after it.
    pub now: Rc<dyn Fn() -> i64>,
}

#[derive(Clone, Copy)]
enum Action {
    List,
    Create,
    Delete,
}

/// Registers the `tokens` routes; `ports` is shared by them.
pub fn tokens_registrar(ports: TokensPorts) -> Registrar {
    let ports = Rc::new(ports);
    Rc::new(move |_pages, routes| {
        let table = [
            ("tokens", "/tokens", RestMethod::Get, Action::List),
            ("tokens-create", "/tokens", RestMethod::Post, Action::Create),
            (
                "token-delete",
                "/tokens/(?P<id>[0-9a-f-]{36})",
                RestMethod::Delete,
                Action::Delete,
            ),
        ];
        for (name, route, method, action) in table {
            let route = AdminRoute {
                name: RouteName::new(&format!("ss-admin-api/{name}"))
                    .expect("the tokens route names are valid"),
                route: route.into(),
                methods: vec![method],
                handler: RouteHandler::Plain(Rc::new(Route {
                    ports: ports.clone(),
                    action,
                })),
                capability: None,
                hooks: Vec::new(),
            };
            // The tokens routes' own patterns always compile.
            let _ = routes.register(route);
        }
    })
}

struct Route {
    ports: Rc<TokensPorts>,
    action: Action,
}

impl PlainRouteHandler for Route {
    fn handle(&self, call: &AdminCall) -> Result<AdminReply, AdminError> {
        let result = caller(&self.ports, call).and_then(|user| {
            let tokens = self
                .ports
                .tokens
                .as_deref()
                .ok_or_else(|| unavailable("tokens"))?;
            match self.action {
                Action::List => list(tokens, user),
                Action::Create => create(tokens, user, call, (self.ports.now)()),
                Action::Delete => delete(&self.ports, tokens, user, call),
            }
        });
        match result {
            Ok(reply) | Err(Stop::Reply(reply)) => Ok(reply),
            Err(Stop::Error(error)) => Err(error),
        }
    }
}

/// The signed-in caller, as a WordPress user id, when no API token signed them in.
fn caller(ports: &TokensPorts, call: &AdminCall) -> Out<UserId> {
    let user = call
        .user
        .filter(|u| *u > 0)
        .and_then(|u| i64::try_from(u).ok())
        .ok_or_else(|| {
            error(
                "rest_not_logged_in",
                "You are not currently logged in.",
                401,
            )
        })?;
    if (ports.token_request)() {
        return Err(error(
            "ss_admin_token_scope",
            "Sorry, this API token does not allow that.",
            403,
        ));
    }
    Ok(UserId(user))
}

fn failed(e: TokenError) -> Stop {
    match e {
        TokenError::InvalidScope(_) => invalid_param("scopes", "a route pattern is not valid"),
        TokenError::Storage(_) | TokenError::Hook(_) => error(
            "ss_admin_tokens_failed",
            "The API tokens could not be changed.",
            500,
        ),
    }
}

/// `GET tokens`: the caller's tokens, never a secret.
fn list(tokens: &dyn ApiTokens, user: UserId) -> Out<AdminReply> {
    let listed = tokens.list(user).map_err(failed)?;
    Ok(AdminReply::ok(Value::List(
        listed.iter().map(view).collect(),
    )))
}

/// `POST tokens`: a new token for the caller, its secret in `token` this once. An `expires` at or before `now` is
/// refused (400 `rest_invalid_param`): the token would be dead on arrival.
fn create(tokens: &dyn ApiTokens, user: UserId, call: &AdminCall, now: i64) -> Out<AdminReply> {
    let name = string_field(&call.body, "name")?;
    let scopes = scopes(call.body.get("scopes"))?;
    let expires = match call.body.get("expires") {
        None | Some(Value::Null) => None,
        Some(Value::Int(n)) if *n > 0 && *n <= now => {
            return Err(invalid_param("expires", "it must be in the future"));
        }
        Some(Value::Int(n)) if *n > 0 => Some(*n),
        Some(_) => return Err(invalid_param("expires", "a positive integer is required")),
    };
    let issued = tokens
        .issue(user, &name, &scopes, expires)
        .map_err(failed)?;
    let mut body = view(&issued.token);
    if let Value::Map(map) = &mut body {
        map.insert(
            "token".to_owned(),
            Value::String(issued.secret.expose().to_owned()),
        );
    }
    Ok(AdminReply {
        status: 201,
        body,
        headers: Vec::new(),
    })
}

/// `DELETE tokens/{id}`: revoked when it is the caller's own, or by a super admin.
fn delete(
    ports: &TokensPorts,
    tokens: &dyn ApiTokens,
    user: UserId,
    call: &AdminCall,
) -> Out<AdminReply> {
    let id = path_param(call, "id")
        .map(TokenId::new)
        .ok_or_else(not_found)?;
    let super_admin = u64::try_from(user.0).is_ok_and(|u| (ports.is_super_admin)(u));
    if !super_admin {
        let own = tokens.list(user).map_err(failed)?;
        if !own.iter().any(|t| t.id == id) {
            return Err(error(
                "rest_forbidden",
                "Sorry, you are not allowed to do that.",
                403,
            ));
        }
    }
    if !tokens.revoke(&id).map_err(failed)? {
        return Err(not_found());
    }
    Ok(AdminReply::ok(Value::map([
        ("deleted", Value::Bool(true)),
        ("id", Value::from(id.as_str())),
    ])))
}

fn not_found() -> Stop {
    error("ss_admin_token_not_found", "No such API token.", 404)
}

/// A token as the routes show it: never its secret.
fn view(token: &ApiToken) -> Value {
    let optional = |n: Option<i64>| n.map_or(Value::Null, Value::Int);
    Value::map([
        ("id", Value::from(token.id.as_str())),
        ("name", Value::from(token.name.as_str())),
        (
            "scopes",
            Value::List(token.scopes.iter().map(scope_view).collect()),
        ),
        ("created", Value::Int(token.created)),
        ("expires", optional(token.expires)),
        ("lastUsed", optional(token.last_used)),
    ])
}

fn scope_view(scope: &TokenScope) -> Value {
    Value::map([
        (
            "routes",
            Value::List(
                scope
                    .routes
                    .iter()
                    .map(|r| Value::from(r.as_str()))
                    .collect(),
            ),
        ),
        (
            "access",
            Value::from(match scope.access {
                TokenAccess::Read => "read",
                TokenAccess::Write => "write",
            }),
        ),
        (
            "blogs",
            match &scope.blogs {
                BlogScope::All => Value::from("all"),
                BlogScope::Only(ids) => Value::List(ids.iter().map(|id| int(*id)).collect()),
            },
        ),
    ])
}

/// The `scopes` field: a non-empty list of `{routes, access, blogs}`, each well formed.
fn scopes(value: Option<&Value>) -> Out<Vec<TokenScope>> {
    let bad = || invalid_param("scopes", "a non-empty list of scopes is required");
    let Some(Value::List(items)) = value else {
        return Err(bad());
    };
    if items.is_empty() {
        return Err(bad());
    }
    items
        .iter()
        .map(|item| scope(item).ok_or_else(bad))
        .collect::<Out<Vec<_>>>()?
        .into_iter()
        .map(|(routes, access, blogs)| TokenScope::new(routes, access, blogs).map_err(failed))
        .collect()
}

/// One scope's parts, when each is of the right shape.
fn scope(item: &Value) -> Option<(Vec<String>, TokenAccess, BlogScope)> {
    let Some(Value::List(routes)) = item.get("routes") else {
        return None;
    };
    let routes = routes
        .iter()
        .map(|r| match r {
            Value::String(s) => Some(s.clone()),
            _ => None,
        })
        .collect::<Option<Vec<_>>>()
        .filter(|routes| !routes.is_empty())?;
    let access = match item.get("access") {
        Some(Value::String(s)) if s == "read" => TokenAccess::Read,
        Some(Value::String(s)) if s == "write" => TokenAccess::Write,
        _ => return None,
    };
    let blogs = match item.get("blogs") {
        Some(Value::String(s)) if s == "all" => BlogScope::All,
        Some(Value::List(ids)) => BlogScope::Only(
            ids.iter()
                .map(|id| match id {
                    Value::Int(n) if *n > 0 => Some(*n as u64),
                    _ => None,
                })
                .collect::<Option<Vec<_>>>()?,
        ),
        _ => return None,
    };
    Some((routes, access, blogs))
}
