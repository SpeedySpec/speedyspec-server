//! The super admin's management routes for connected installations: `members` and `members/{member}/grants`.
//!
//! All plain routes over ports (no reference, no hooks of their own): a plugin replaces one by re-registering its
//! route name. The permission is injected ([`MembersPorts::is_super_admin`]) so this crate calls no PHP.
//!
//! Patterns: Registrar (the routes register themselves), Command (one [`Action`] per route over a shared handler),
//! Repository and Gateway ports (members, grants, links, secrets, users).

mod front;
mod grants;
mod members;
mod tokens;

use std::rc::Rc;

use speedyspec_admin_contracts::{
    AdminCall, AdminError, AdminReply, AdminRoute, PlainRouteHandler, Registrar, RouteHandler,
    RouteName, unavailable_reply,
};
use speedyspec_admin_members_contracts::{
    ConnectionSecrets, MemberGrants, MemberId, MemberLinks, MemberRegistry, MembersError,
};
use speedyspec_operation_contracts::Value;
use speedyspec_rest_contracts::RestMethod;
use speedyspec_wp_users_contracts::UserLookup;

pub use front::{
    ADMIT_ROUTE, FrontPorts, FrontRequest, LAUNCH_ROUTE, LINK_ROUTE, RouteNamer, front_registrar,
};
pub use tokens::{TokensPorts, tokens_registrar};

/// The stores the routes need together: a member without its secret is unusable, so they bind as one.
pub struct MembersStore {
    /// The members.
    pub registry: Rc<dyn MemberRegistry>,
    /// The grants.
    pub grants: Rc<dyn MemberGrants>,
    /// The links.
    pub links: Rc<dyn MemberLinks>,
    /// The connection secrets.
    pub secrets: Rc<dyn ConnectionSecrets>,
}

/// The ports the management routes work over.
pub struct MembersPorts {
    /// The member stores; `None` when the members area is unbound (every route answers 501 area `members`).
    pub store: Option<MembersStore>,
    /// Whether a hub user is a super admin (on a single-site hub, WordPress answers it with `delete_users`).
    pub is_super_admin: Rc<dyn Fn(u64) -> bool>,
    /// Whether a hub user exists; `None` when the users area is unbound.
    pub users: Option<Rc<dyn UserLookup>>,
}

const MEMBER: &str = "/members/(?P<member>[1-9][0-9]*)";
const GRANT: &str = "/members/(?P<member>[1-9][0-9]*)/grants/(?P<user>[1-9][0-9]*)";

#[derive(Clone, Copy)]
enum Action {
    List,
    Create,
    Show,
    Update,
    Delete,
    Grants,
    GrantPut,
    GrantDelete,
}

/// Registers the management routes; `ports` is shared by all of them.
pub fn registrar(ports: MembersPorts) -> Registrar {
    let ports = Rc::new(ports);
    Rc::new(move |_pages, routes| {
        let table = [
            ("members", "/members", RestMethod::Get, Action::List),
            (
                "members-create",
                "/members",
                RestMethod::Post,
                Action::Create,
            ),
            ("member", MEMBER, RestMethod::Get, Action::Show),
            ("member-update", MEMBER, RestMethod::Put, Action::Update),
            ("member-delete", MEMBER, RestMethod::Delete, Action::Delete),
            (
                "member-grants",
                "/members/(?P<member>[1-9][0-9]*)/grants",
                RestMethod::Get,
                Action::Grants,
            ),
            (
                "member-grant-update",
                GRANT,
                RestMethod::Put,
                Action::GrantPut,
            ),
            (
                "member-grant-delete",
                GRANT,
                RestMethod::Delete,
                Action::GrantDelete,
            ),
        ];
        for (name, route, method, action) in table {
            let route = AdminRoute {
                name: RouteName::new(&format!("ss-admin-api/{name}"))
                    .expect("the members route names are valid"),
                route: route.into(),
                methods: vec![method],
                handler: RouteHandler::Plain(Rc::new(Route {
                    ports: ports.clone(),
                    action,
                })),
                capability: None,
                hooks: Vec::new(),
            };
            // The members routes' own patterns always compile.
            let _ = routes.register(route);
        }
    })
}

struct Route {
    ports: Rc<MembersPorts>,
    action: Action,
}

impl PlainRouteHandler for Route {
    fn handle(&self, call: &AdminCall) -> Result<AdminReply, AdminError> {
        let result = authorize(&self.ports, call).and_then(|actor| {
            let store = self
                .ports
                .store
                .as_ref()
                .ok_or_else(|| unavailable("members"))?;
            match self.action {
                Action::List => members::list(store),
                Action::Create => members::create(store, call, actor),
                Action::Show => members::show(store, call),
                Action::Update => members::update(store, call, actor),
                Action::Delete => members::delete(store, call, actor),
                Action::Grants => grants::list(store, call),
                Action::GrantPut => grants::put(store, self.ports.users.as_deref(), call),
                Action::GrantDelete => grants::delete(store, call),
            }
        });
        match result {
            Ok(reply) | Err(Stop::Reply(reply)) => Ok(reply),
            Err(Stop::Error(error)) => Err(error),
        }
    }
}

/// Why a route stopped: a WordPress-style error, or a finished answer (the unavailable one).
pub(crate) enum Stop {
    Error(AdminError),
    Reply(AdminReply),
}

pub(crate) type Out<T> = Result<T, Stop>;

pub(crate) fn error(code: &str, message: &str, status: u16) -> Stop {
    Stop::Error(AdminError::Handler {
        code: code.to_owned(),
        message: message.to_owned(),
        status,
    })
}

/// `rest_invalid_param`, 400.
pub(crate) fn invalid_param(name: &str, what: &str) -> Stop {
    error(
        "rest_invalid_param",
        &format!("Invalid parameter(s): {name}: {what}"),
        400,
    )
}

pub(crate) fn unavailable(area: &str) -> Stop {
    Stop::Reply(unavailable_reply(area))
}

pub(crate) fn member_not_found() -> Stop {
    error("ss_admin_member_not_found", "No such member.", 404)
}

impl From<MembersError> for Stop {
    fn from(e: MembersError) -> Stop {
        match e {
            MembersError::NotFound => member_not_found(),
            MembersError::Conflict => error(
                "ss_admin_conflict",
                "The record changed or already exists.",
                409,
            ),
            MembersError::Unavailable { area } => unavailable(area),
            MembersError::InvalidId(_) | MembersError::InvalidInstallation(_) => {
                invalid_param("id", "not a valid id")
            }
            MembersError::Storage(_)
            | MembersError::Secrets(_)
            | MembersError::LocalUser { .. } => error(
                "ss_admin_members_failed",
                "The connected sites could not be changed.",
                500,
            ),
        }
    }
}

/// The caller, when a super admin.
fn authorize(ports: &MembersPorts, call: &AdminCall) -> Out<u64> {
    let Some(user) = call.user.filter(|u| *u > 0) else {
        return Err(error(
            "rest_not_logged_in",
            "You are not currently logged in.",
            401,
        ));
    };
    if (ports.is_super_admin)(user) {
        Ok(user)
    } else {
        Err(error(
            "rest_forbidden",
            "Sorry, you are not allowed to do that.",
            403,
        ))
    }
}

/// A path parameter as text (a router may hand it over as a string or an integer).
pub(crate) fn path_param(call: &AdminCall, name: &str) -> Option<String> {
    match call.path_params.get(name)? {
        Value::String(s) => Some(s.clone()),
        Value::Int(n) => Some(n.to_string()),
        _ => None,
    }
}

/// The `{member}` of the path; the route's pattern already allows only canonical ids.
pub(crate) fn member_id(call: &AdminCall) -> Out<MemberId> {
    path_param(call, "member")
        .and_then(|s| MemberId::parse(&s).ok())
        .ok_or_else(member_not_found)
}

/// The `{user}` of the path.
pub(crate) fn user_id(call: &AdminCall) -> Out<u64> {
    path_param(call, "user")
        .and_then(|s| s.parse::<u64>().ok())
        .filter(|n| *n > 0)
        .ok_or_else(|| invalid_param("user", "not a valid user id"))
}

/// A non-empty string field.
pub(crate) fn string_field(body: &Value, key: &str) -> Out<String> {
    match body.get(key) {
        Some(Value::String(s)) if !s.is_empty() => Ok(s.clone()),
        _ => Err(invalid_param(key, "a non-empty string is required")),
    }
}

/// An optional non-empty string field: absent is `None`.
pub(crate) fn optional_string(body: &Value, key: &str) -> Out<Option<String>> {
    match body.get(key) {
        None => Ok(None),
        Some(Value::String(s)) if !s.is_empty() => Ok(Some(s.clone())),
        Some(_) => Err(invalid_param(key, "a non-empty string is required")),
    }
}

/// A positive integer field (an integer or its digits).
pub(crate) fn positive_field(value: Option<&Value>, key: &str) -> Out<u64> {
    let n = match value {
        Some(Value::Int(n)) if *n > 0 => Some(*n as u64),
        Some(Value::String(s)) => s.parse::<u64>().ok().filter(|n| *n > 0),
        _ => None,
    };
    n.ok_or_else(|| invalid_param(key, "a positive integer is required"))
}

/// An `i64`-safe copy for a response body.
pub(crate) fn int(n: u64) -> Value {
    Value::Int(i64::try_from(n).unwrap_or(i64::MAX))
}
