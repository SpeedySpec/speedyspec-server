//! The routes only the runtime front calls: `sites/{site}/…` (admit), `members/{member}/launch` and
//! `members/{member}/links/{user}`.
//!
//! The front proves itself with a signed proof in a param no client can set ([`FrontRequest::proof`]), bound to one
//! purpose and one target (P31): an admit proof names the site of the admit route, a launch proof the member of the
//! launch route, a link proof the member and the hub user of the link route. Each route accepts only its own
//! purpose, and only for the target its matched route names; launch and link also refuse any request the front
//! marked as its admit request. So the admit hop, which carries a client's request as sent (a `rest_route` in a POST
//! body included), can reach the admit route and nothing else. Without a proof that passes, every route here answers
//! WordPress's own `404 rest_no_route`. A worker no front started has no front key at all ([`FrontPorts::front`] is
//! `None`): it answers the same 404 and says in its body that `members` are unavailable (R8).
//!
//! WordPress matches REST routes ignoring case, so `SITES/12/` reaches the admit route too: the proof, not the
//! spelling, decides. The site comes only from the matched route, and is held to the member id rule (`MemberId`).
//!
//! The launch answer seals the member's password to the front ([`FrontRequest::seal`]), bound to the site and the
//! launch proof's `jti` (P32): hub plugins that see REST responses see only ciphertext.
//!
//! On a request an API token authenticated, the admit route holds the request to the token's scopes itself (the admin
//! routes' token gate passes this one route by, since its name and the hub's current blog say nothing of where the
//! request goes): with the site as the blog, and the route the request will be served by where the hub knows it
//! ([`FrontPorts::route_name`], over the path after `sites/{site}/` and a network's `sites/{blog}/`), else with a
//! scope that reaches the site with the access the call needs, the route being held to the scopes where it is
//! served: by the hub's own routes on a hub blog's second hop, and by the member's routes for a database member,
//! whose assertion carries the scopes that reach it ([`crate::carried_scopes`]). A token member's remote holds the
//! call to the member's own token only, so a token request reaches it only for a route the hub knows. Refused:
//! 403 `ss_admin_token_scope`, before anything is admitted, signed or forwarded.
//!
//! A token member is admitted and served in the same call: the admit route forwards the request to the member's own
//! admin API through the [`TokenGateway`] (its path after `sites/{site}/`, its query without the `rest_route` that
//! named the member, its method, body and allowed headers, under the member root the front routed) and answers with
//! the member's answer, marked `X-SS-Admit: {"kind":"token","site":…}` so the front passes it to the client as it is. A write
//! the grant makes read-only is refused before anything is forwarded.
//!
//! Patterns: Registrar (the routes register themselves), Command (one [`Action`] per route), Gateway port
//! ([`FrontRequest`], the front's params as the PHP edge reads them), Application Service ([`AdmitService`]),
//! Gateway ([`TokenGateway`], over the [`RemoteAdminApi`] port), Published Language (the wire types of
//! `speedyspec-front-wire`).

use std::rc::Rc;

use speedyspec_admin_contracts::{
    AdminCall, AdminError, AdminReply, AdminRoute, PlainRouteHandler, Registrar, RouteHandler,
    RouteName, with_unavailable,
};
use speedyspec_admin_members_contracts::{Connection, Link, Member, MemberId, SecretRef};
use speedyspec_front_wire::{
    ADMIT_HEADER, AdmitDecision, LaunchAnswer, ProofClaims, Purpose, launch_associated_data,
};
use speedyspec_operation_contracts::Value;
use speedyspec_rest_contracts::RestMethod;
use speedyspec_wp_tokens_contracts::TokenScope;

use crate::admit::AdmitService;
use crate::gateway::{
    FORWARDED_REQUEST_HEADERS, ForwardedCall, RemoteAdminApi, TokenGateway, forwarded_query,
};
use crate::policy::{Admission, Viewer};
use crate::token_scope::{admit_allows, carried_scopes};

use super::{MembersStore, Out, Stop, error, member_not_found, path_param, unavailable};

/// The route name of the admit route.
pub const ADMIT_ROUTE: &str = "ss-admin-api/member-admit";
/// The route name of the launch route.
pub const LAUNCH_ROUTE: &str = "ss-admin-api/member-launch";
/// The route name of the link route.
pub const LINK_ROUTE: &str = "ss-admin-api/member-link";

/// What the hub worker knows of the front's request (port): the params the front set, which `strip_reserved` keeps
/// clients from setting, and the front key's sealing.
pub trait FrontRequest {
    /// The claims of the request's front proof, when it verifies under this worker's front key and is fresh.
    fn proof(&self) -> Option<ProofClaims>;
    /// Whether the front marked the request as its admit request (`SPEEDYSPEC_ADMIT=1`).
    fn admitting(&self) -> bool;
    /// The blog of a connected network the request addresses (`SPEEDYSPEC_MEMBER_BLOG`).
    fn member_blog(&self) -> Option<u64>;
    /// The admin base the hub accepted for this request, if any.
    fn admin_base(&self) -> Option<String>;
    /// The client-visible prefix of the member route the front routed (`SPEEDYSPEC_MEMBER_ROOT`), up to and including
    /// `sites/{site}/` (and `sites/{blog}/`).
    fn member_root(&self) -> Option<String>;
    /// The request's query string as the client sent it (`QUERY_STRING`), without `?`; empty when there is none.
    fn query(&self) -> String;
    /// `secret` sealed to the front with `associated` bound to it; `None` when it could not be sealed.
    fn seal(&self, secret: &[u8], associated: &[u8]) -> Option<String>;
}

/// The name of the admin route that serves a method on a REST path (`/ss-admin-api/v1/…`), if any.
pub type RouteNamer = Rc<dyn Fn(RestMethod, &str) -> Option<String>>;

/// What the front's routes work over.
pub struct FrontPorts {
    /// The front's request; `None` when no front started this worker (it holds no front key).
    pub front: Option<Rc<dyn FrontRequest>>,
    /// The member stores; `None` when the members area is unbound (501 area `members`).
    pub store: Option<MembersStore>,
    /// The admit service; `None` when the hub has no installation id or no store (501 area `members`).
    pub admit: Option<AdmitService>,
    /// The hub user as a [`Viewer`]; `None` when there is no such user.
    pub viewer: Rc<dyn Fn(u64) -> Option<Viewer>>,
    /// The origin of the hub's own `rest_url()`, from its options (never the request), stamped on a database
    /// member's admit decision; `None` when it is not a plain origin.
    pub rest_origin: Rc<dyn Fn() -> Option<String>>,
    /// Other installations' admin APIs, which token members are reached through.
    pub remote: Rc<dyn RemoteAdminApi>,
    /// The scopes of the API token that authenticated the request; `None` when none did.
    pub token_scopes: Rc<dyn Fn() -> Option<Vec<TokenScope>>>,
    /// The name of the hub's admin route that serves `method` on `path` (`/ss-admin-api/v1/…`); `None` when it has
    /// none.
    pub route_name: RouteNamer,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Action {
    Admit,
    Launch,
    Link,
}

impl Action {
    fn purpose(self) -> Purpose {
        match self {
            Action::Admit => Purpose::Admit,
            Action::Launch => Purpose::Launch,
            Action::Link => Purpose::Link,
        }
    }
}

/// Registers the front's routes; `ports` is shared by them.
pub fn front_registrar(ports: FrontPorts) -> Registrar {
    let ports = Rc::new(ports);
    Rc::new(move |_pages, routes| {
        let any = vec![
            RestMethod::Get,
            RestMethod::Post,
            RestMethod::Put,
            RestMethod::Patch,
            RestMethod::Delete,
        ];
        let table = [
            (
                ADMIT_ROUTE,
                "/sites/(?P<site>[1-9][0-9]*)/(?P<rest>.*)",
                any,
                Action::Admit,
            ),
            (
                LAUNCH_ROUTE,
                "/members/(?P<member>[1-9][0-9]*)/launch",
                vec![RestMethod::Get],
                Action::Launch,
            ),
            (
                LINK_ROUTE,
                "/members/(?P<member>[1-9][0-9]*)/links/(?P<user>[1-9][0-9]*)",
                vec![RestMethod::Put],
                Action::Link,
            ),
        ];
        for (name, route, methods, action) in table {
            let route = AdminRoute {
                name: RouteName::new(name).expect("the front's route names are valid"),
                route: route.into(),
                methods,
                handler: RouteHandler::Plain(Rc::new(Route {
                    ports: ports.clone(),
                    action,
                })),
                capability: None,
                hooks: Vec::new(),
            };
            // The front's routes' own patterns always compile.
            let _ = routes.register(route);
        }
    })
}

struct Route {
    ports: Rc<FrontPorts>,
    action: Action,
}

/// A request the front proved for this route: its front, its proof and the target the matched route names.
struct Proven<'a> {
    front: &'a dyn FrontRequest,
    proof: ProofClaims,
    site: u64,
    user: Option<u64>,
}

impl PlainRouteHandler for Route {
    fn handle(&self, call: &AdminCall) -> Result<AdminReply, AdminError> {
        let result =
            from_the_front(&self.ports, self.action, call).and_then(|proven| match self.action {
                Action::Admit => admit(&self.ports, &proven, call),
                Action::Launch => launch(&self.ports, &proven),
                Action::Link => link(&self.ports, &proven, call),
            });
        match result {
            Ok(reply) | Err(Stop::Reply(reply)) => Ok(reply),
            Err(Stop::Error(error)) => Err(error),
        }
    }
}

/// WordPress's answer when no route matches.
fn no_route() -> AdminReply {
    AdminReply {
        status: 404,
        body: Value::map([
            ("code", Value::from("rest_no_route")),
            (
                "message",
                Value::from("No route was found matching the URL and request method."),
            ),
            ("data", Value::map([("status", Value::Int(404))])),
        ]),
        headers: Vec::new(),
    }
}

/// An id of the matched route under the member id rule.
fn id_param(call: &AdminCall, name: &str) -> Option<u64> {
    path_param(call, name)
        .and_then(|s| MemberId::parse(&s).ok())
        .map(MemberId::get)
}

/// The request, when the front proved it for this very route and target: otherwise WordPress's 404, saying
/// `members` are unavailable when no front started this worker.
fn from_the_front<'a>(ports: &'a FrontPorts, action: Action, call: &AdminCall) -> Out<Proven<'a>> {
    let Some(front) = ports.front.as_deref() else {
        let mut reply = no_route();
        reply.body = with_unavailable(reply.body, &["members"]);
        return Err(Stop::Reply(reply));
    };
    let refused = || Stop::Reply(no_route());
    let proof = front.proof().ok_or_else(refused)?;
    let site = id_param(
        call,
        if action == Action::Admit {
            "site"
        } else {
            "member"
        },
    )
    .ok_or_else(refused)?;
    let user = match action {
        Action::Link => Some(
            path_param(call, "user")
                .and_then(|s| s.parse::<u64>().ok())
                .filter(|u| *u > 0)
                .ok_or_else(refused)?,
        ),
        _ => None,
    };
    // Only the admit route takes the admit hop; the admit hop carries a client's request as sent.
    let marked_right = front.admitting() == (action == Action::Admit);
    if marked_right && proof.is_for(action.purpose(), site, user) {
        Ok(Proven {
            front,
            proof,
            site,
            user,
        })
    } else {
        Err(refused())
    }
}

/// A `204` carrying the admit decision.
fn admitted(decision: &AdmitDecision) -> Out<AdminReply> {
    let header = serde_json::to_string(decision).map_err(|_| failed())?;
    Ok(AdminReply {
        status: 204,
        body: Value::Null,
        headers: vec![(ADMIT_HEADER.to_owned(), header)],
    })
}

/// `sites/{site}/…`, any method: whether the signed-in viewer may reach the site, and how.
fn admit(ports: &FrontPorts, proven: &Proven<'_>, call: &AdminCall) -> Out<AdminReply> {
    let service = ports.admit.as_ref().ok_or_else(|| unavailable("members"))?;
    let viewer = call
        .user
        .filter(|u| *u > 0)
        .and_then(|user| (ports.viewer)(user));
    // The method after WordPress's override (`_method`, `X-HTTP-Method-Override`), as the REST server matched it.
    let write = crate::is_write(call.method.as_str());
    let blog = proven.front.member_blog();
    let scopes = (ports.token_scopes)();
    let route = scopes
        .as_ref()
        .and_then(|_| served_route(ports, call, blog));
    if let Some(scopes) = &scopes
        && !admit_allows(scopes, route.as_deref(), write, proven.site)
    {
        return Err(token_scope_refused());
    }
    let admission = service
        .admit(
            viewer.as_ref(),
            proven.site,
            blog,
            write,
            proven.front.admin_base().as_deref(),
        )
        .map_err(Stop::Error)?;
    match admission {
        // A hub blog has no blogs of its own to address.
        Admission::HubBlog { .. } if blog.is_some() => {
            Err(error("ss_admin_member_not_found", "No such site.", 404))
        }
        Admission::HubBlog { blog } => admitted(&AdmitDecision::Blog { blog }),
        Admission::Database { member, assertion } => {
            let carried = scopes.map(|scopes| carried_scopes(&scopes, proven.site));
            let token = service
                .sign(&assertion, carried.as_deref())
                .map_err(Stop::Error)?;
            admitted(&AdmitDecision::Database {
                installation: member.installation,
                revision: member.revision,
                assertion: token,
                hub_rest_origin: (ports.rest_origin)(),
            })
        }
        // The member's remote holds the call to the member's own token alone: the route must be one the hub knows.
        Admission::Token { .. } if scopes.is_some() && route.is_none() => {
            Err(token_scope_refused())
        }
        Admission::Token { member, .. } => forward(ports, proven, call, &member),
    }
}

/// 403 `ss_admin_token_scope`, as the admin routes refuse a call a token's scopes do not cover.
fn token_scope_refused() -> Stop {
    error(
        "ss_admin_token_scope",
        "Sorry, this API token does not allow that.",
        403,
    )
}

/// The name of the hub's admin route that serves the admitted request: its path after `sites/{site}/` (and, for a
/// network's blog, after `sites/{blog}/`, as the front routed it), under its method.
fn served_route(ports: &FrontPorts, call: &AdminCall, blog: Option<u64>) -> Option<String> {
    let rest = path_param(call, "rest")?;
    let rest = match blog {
        Some(blog) => rest.strip_prefix(&format!("sites/{blog}/"))?.to_owned(),
        None => rest,
    };
    (ports.route_name)(
        call.method,
        &format!("/{}/{rest}", crate::REMOTE_NAMESPACE.trim_matches('/')),
    )
}

/// A token member's call, forwarded through the gateway in this very request: the member's answer, marked with the
/// token decision so the front passes it to the client.
fn forward(
    ports: &FrontPorts,
    proven: &Proven<'_>,
    call: &AdminCall,
    member: &Member,
) -> Out<AdminReply> {
    let store = store(ports)?;
    let member_root = proven.front.member_root().ok_or_else(failed)?;
    let headers = FORWARDED_REQUEST_HEADERS
        .iter()
        .filter_map(|name| {
            call.header(name)
                .map(|v| ((*name).to_owned(), v.to_owned()))
        })
        .collect();
    let forwarded = ForwardedCall {
        method: call.method.as_str().to_owned(),
        path: path_param(call, "rest").unwrap_or_default(),
        query: forwarded_query(&proven.front.query()),
        body: call.raw_body.clone(),
        headers,
    };
    let gateway = TokenGateway::new(ports.remote.clone(), store.secrets.clone());
    let mut reply = gateway.forward(
        member,
        forwarded,
        proven.front.admin_base().as_deref(),
        &member_root,
    );
    let decision =
        serde_json::to_string(&AdmitDecision::Token { site: proven.site }).map_err(|_| failed())?;
    reply.headers.push((ADMIT_HEADER.to_owned(), decision));
    Ok(reply)
}

fn store(ports: &FrontPorts) -> Out<&MembersStore> {
    ports.store.as_ref().ok_or_else(|| unavailable("members"))
}

fn failed() -> Stop {
    error(
        "ss_admin_members_failed",
        "The connected sites could not be read.",
        500,
    )
}

/// `GET members/{member}/launch`: what starting a database member's workers needs, its password sealed to the
/// front under the launch proof. The front alone asks, over its private socket.
fn launch(ports: &FrontPorts, proven: &Proven<'_>) -> Out<AdminReply> {
    let store = store(ports)?;
    let id = MemberId::new(proven.site).map_err(|_| member_not_found())?;
    let member = store.registry.get(id)?.ok_or_else(member_not_found)?;
    let Connection::Database(db) = &member.connection else {
        return Err(member_not_found());
    };
    let secret = store
        .secrets
        .reveal(&SecretRef::db_password(&member.installation))?
        .ok_or_else(failed)?;
    let sealed_password = proven
        .front
        .seal(
            secret.reveal(),
            &launch_associated_data(proven.site, &proven.proof.jti),
        )
        .ok_or_else(failed)?;
    let answer = LaunchAnswer {
        installation: member.installation,
        revision: member.revision,
        database: db.clone(),
        network: member.network.clone(),
        home: member.home.clone(),
        site_url: member.site_url.clone(),
        sealed_password,
        fingerprint: secret.fingerprint().to_owned(),
    };
    let json = serde_json::to_value(&answer).map_err(|_| failed())?;
    Ok(AdminReply::ok(from_json(&json)))
}

/// `PUT members/{member}/links/{user}` with `{"localUser": n}`: the member linked hub user `user` to its local user
/// `n` (it said so in `X-SS-Member-Link`). The front alone records it.
fn link(ports: &FrontPorts, proven: &Proven<'_>, call: &AdminCall) -> Out<AdminReply> {
    let store = store(ports)?;
    let id = MemberId::new(proven.site).map_err(|_| member_not_found())?;
    let user = proven.user.ok_or_else(member_not_found)?;
    let local_user = match call.body.get("localUser") {
        Some(Value::Int(n)) if *n > 0 => *n,
        _ => {
            return Err(super::invalid_param(
                "localUser",
                "a positive integer is required",
            ));
        }
    };
    if store.registry.get(id)?.is_none() {
        return Err(member_not_found());
    }
    store.links.put(&Link {
        user,
        member: id,
        local_user,
    })?;
    Ok(AdminReply {
        status: 204,
        body: Value::Null,
        headers: Vec::new(),
    })
}

/// A JSON value as a neutral one.
fn from_json(json: &serde_json::Value) -> Value {
    match json {
        serde_json::Value::Null => Value::Null,
        serde_json::Value::Bool(b) => Value::Bool(*b),
        serde_json::Value::Number(n) => n
            .as_i64()
            .map(Value::Int)
            .or_else(|| n.as_u64().map(|u| Value::Float(u as f64)))
            .or_else(|| n.as_f64().map(Value::Float))
            .unwrap_or(Value::Null),
        serde_json::Value::String(s) => Value::String(s.clone()),
        serde_json::Value::Array(items) => Value::List(items.iter().map(from_json).collect()),
        serde_json::Value::Object(map) => {
            Value::Map(map.iter().map(|(k, v)| (k.clone(), from_json(v))).collect())
        }
    }
}
