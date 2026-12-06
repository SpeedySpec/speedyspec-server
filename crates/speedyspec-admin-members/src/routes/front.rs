//! The routes only the runtime front calls: `sites/{site}/…` (admit), `members/{member}/launch` and
//! `members/{member}/links/{user}`.
//!
//! The front proves itself with a signed proof in a param no client can set ([`FrontRequest::proven`]). Without it
//! every route here answers WordPress's own `404 rest_no_route`, so a hub worker reached any other way never admits
//! anyone, never reveals a connection and never records a link. A worker no front started has no front key at all
//! ([`FrontPorts::front`] is `None`): it answers the same 404 and says in its body that `members` are unavailable (R8).
//!
//! WordPress matches REST routes ignoring case, so `SITES/12/` reaches the admit route too: the proof, not the
//! spelling, decides. The site comes only from the matched route, and is held to the member id rule (`MemberId`).
//!
//! Patterns: Registrar (the routes register themselves), Command (one [`Action`] per route), Gateway port
//! ([`FrontRequest`], the front's params as the PHP edge reads them), Application Service ([`AdmitService`]).

use std::rc::Rc;

use speedyspec_admin_contracts::{
    AdminCall, AdminError, AdminReply, AdminRoute, PlainRouteHandler, Registrar, RouteHandler,
    RouteName, with_unavailable,
};
use speedyspec_admin_members_contracts::{Connection, Link, MemberId, SecretRef};
use speedyspec_operation_contracts::Value;
use speedyspec_rest_contracts::RestMethod;

use crate::admit::AdmitService;
use crate::policy::{Admission, Viewer};

use super::{MembersStore, Out, Stop, error, int, member_not_found, path_param, unavailable};

/// The route name of the admit route.
pub const ADMIT_ROUTE: &str = "ss-admin-api/member-admit";
/// The route name of the launch route.
pub const LAUNCH_ROUTE: &str = "ss-admin-api/member-launch";
/// The route name of the link route.
pub const LINK_ROUTE: &str = "ss-admin-api/member-link";

/// The header the admit route answers its decision in. The front reads it only from its own admit request's answer
/// and never forwards it.
pub const ADMIT_HEADER: &str = "X-SS-Admit";

/// What the hub worker knows of the front's request (port): the params the front set, which `strip_reserved` keeps
/// clients from setting.
pub trait FrontRequest {
    /// Whether the request carries a front proof that verifies under this worker's front key and is fresh.
    fn proven(&self) -> bool;
    /// Whether the front marked the request as its admit request (`SPEEDYSPEC_ADMIT=1`).
    fn admitting(&self) -> bool;
    /// The blog of a connected network the request addresses (`SPEEDYSPEC_MEMBER_BLOG`).
    fn member_blog(&self) -> Option<u64>;
    /// The admin base the hub accepted for this request, if any.
    fn admin_base(&self) -> Option<String>;
}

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
}

#[derive(Clone, Copy)]
enum Action {
    Admit,
    Launch,
    Link,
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

impl PlainRouteHandler for Route {
    fn handle(&self, call: &AdminCall) -> Result<AdminReply, AdminError> {
        let result = from_the_front(&self.ports, self.action).and_then(|front| match self.action {
            Action::Admit => admit(&self.ports, front, call),
            Action::Launch => launch(&self.ports, call),
            Action::Link => link(&self.ports, call),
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

/// The front's request, when this request is one: otherwise WordPress's 404, saying `members` are unavailable when
/// no front started this worker.
fn from_the_front(ports: &FrontPorts, action: Action) -> Out<&dyn FrontRequest> {
    let Some(front) = ports.front.as_deref() else {
        let mut reply = no_route();
        reply.body = with_unavailable(reply.body, &["members"]);
        return Err(Stop::Reply(reply));
    };
    let admit_marked = !matches!(action, Action::Admit) || front.admitting();
    if admit_marked && front.proven() {
        Ok(front)
    } else {
        Err(Stop::Reply(no_route()))
    }
}

/// The `{site}` of the path under the member id rule; anything else matches no route.
fn site(call: &AdminCall) -> Out<u64> {
    path_param(call, "site")
        .and_then(|s| MemberId::parse(&s).ok())
        .map(MemberId::get)
        .ok_or(Stop::Reply(no_route()))
}

/// A `204` carrying the admit decision.
fn admitted(decision: String) -> AdminReply {
    AdminReply {
        status: 204,
        body: Value::Null,
        headers: vec![(ADMIT_HEADER.to_owned(), decision)],
    }
}

/// `sites/{site}/…`, any method: whether the signed-in viewer may reach the site, and how.
fn admit(ports: &FrontPorts, front: &dyn FrontRequest, call: &AdminCall) -> Out<AdminReply> {
    let site = site(call)?;
    let service = ports.admit.as_ref().ok_or_else(|| unavailable("members"))?;
    let viewer = call
        .user
        .filter(|u| *u > 0)
        .and_then(|user| (ports.viewer)(user));
    // The method after WordPress's override (`_method`, `X-HTTP-Method-Override`), as the REST server matched it.
    let write = !matches!(
        call.method,
        RestMethod::Get | RestMethod::Head | RestMethod::Options
    );
    let blog = front.member_blog();
    let admission = service
        .admit(
            viewer.as_ref(),
            site,
            blog,
            write,
            front.admin_base().as_deref(),
        )
        .map_err(Stop::Error)?;
    match admission {
        // A hub blog has no blogs of its own to address.
        Admission::HubBlog { .. } if blog.is_some() => {
            Err(error("ss_admin_member_not_found", "No such site.", 404))
        }
        Admission::HubBlog { blog } => Ok(admitted(format!(r#"{{"kind":"blog","blog":{blog}}}"#))),
        Admission::Database { member, assertion } => {
            let token = service.sign(&assertion).map_err(Stop::Error)?;
            Ok(admitted(format!(
                r#"{{"kind":"database","installation":"{}","revision":{},"assertion":"{token}"}}"#,
                member.installation.as_str(),
                member.revision,
            )))
        }
        Admission::Token { .. } => Err(unavailable("tokens")),
    }
}

/// The `{member}` of the path.
fn member(call: &AdminCall) -> Out<MemberId> {
    path_param(call, "member")
        .and_then(|s| MemberId::parse(&s).ok())
        .ok_or_else(member_not_found)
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

/// `GET members/{member}/launch`: what starting a database member's workers needs, its revealed password included.
/// The front alone asks, over its private socket.
fn launch(ports: &FrontPorts, call: &AdminCall) -> Out<AdminReply> {
    let store = store(ports)?;
    let id = member(call)?;
    let member = store.registry.get(id)?.ok_or_else(member_not_found)?;
    let Connection::Database(db) = &member.connection else {
        return Err(member_not_found());
    };
    let secret = store
        .secrets
        .reveal(&SecretRef::db_password(&member.installation))?
        .ok_or_else(failed)?;
    let password = std::str::from_utf8(secret.reveal()).map_err(|_| failed())?;
    let text = |s: &Option<String>| s.clone().map_or(Value::Null, Value::from);
    let network = member.network.as_ref().map_or(Value::Null, |n| {
        Value::map([
            ("subdomain_install", Value::Bool(n.subdomain_install)),
            ("domain", Value::from(n.domain.clone())),
            ("path", Value::from(n.path.clone())),
            ("site_id", int(n.site_id)),
            ("blog_id", int(n.blog_id)),
        ])
    });
    let access = match db.access {
        speedyspec_admin_members_contracts::Access::ReadWrite => "read-write",
        speedyspec_admin_members_contracts::Access::ReadOnly => "read-only",
    };
    Ok(AdminReply::ok(Value::map([
        ("installation", Value::from(member.installation.as_str())),
        ("revision", int(member.revision)),
        (
            "database",
            Value::map([
                ("host", Value::from(db.host.clone())),
                ("database", Value::from(db.database.clone())),
                ("user", Value::from(db.user.clone())),
                ("table_prefix", Value::from(db.table_prefix.clone())),
                ("charset", text(&db.charset)),
                ("collate", text(&db.collate)),
                ("access", Value::from(access)),
            ]),
        ),
        ("network", network),
        ("home", Value::from(member.home.clone())),
        ("site_url", Value::from(member.site_url.clone())),
        ("password", Value::from(password)),
        ("fingerprint", Value::from(secret.fingerprint())),
    ])))
}

/// `PUT members/{member}/links/{user}` with `{"localUser": n}`: the member linked hub user `user` to its local user
/// `n` (it said so in `X-SS-Member-Link`). The front alone records it.
fn link(ports: &FrontPorts, call: &AdminCall) -> Out<AdminReply> {
    let store = store(ports)?;
    let id = member(call)?;
    let user = path_param(call, "user")
        .and_then(|s| s.parse::<u64>().ok())
        .filter(|u| *u > 0)
        .ok_or_else(|| super::invalid_param("user", "not a valid user id"))?;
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
