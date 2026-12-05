//! `ss-admin-api/v1/sites` (`WP_REST_Admin_Sites_Controller`): the signed-in user's sites, each with its id, name,
//! home URL and REST root.
//!
//! On a single site it is the current site (users contracts' `Sites::current_blog_id`, its `blogname`). On a network
//! it is `MySites::blogs_of_user`, plus the `include` site for a super admin (`Capabilities::is_super_admin`), who may
//! enter every site of the network. The list is the whole body, so an unavailable area is named in the
//! `X-SS-Admin-Unavailable` header (R8): the sites area unbound on a network answers `[]` with `sites`.
//!
//! Patterns: Ports and Adapters (the sites, users and options are ports).

use speedyspec_admin_contracts::{AdminCall, AdminError, AdminReply, PlainRouteHandler};
use speedyspec_admin_members::MembersStore;
use speedyspec_admin_members::is_read_only;
use speedyspec_admin_members_contracts::{Connection, MembersError};
use speedyspec_operation_contracts::Value;
use speedyspec_php_serialize::PhpValue;
use speedyspec_wp_users_contracts::UserId;

use crate::errors::{InvalidParam, checked, internal, invalid_param_details, not_logged_in};
use crate::session::{caller, param};
use crate::value::{hook_value, rest_integer};
use crate::{PortsFactory, ShellPorts};

/// The header naming the areas a list answer could not read.
pub(crate) const UNAVAILABLE_HEADER: &str = "X-SS-Admin-Unavailable";

/// `GET ss-admin-api/v1/sites`.
pub(crate) struct SitesRoute {
    pub ports: PortsFactory,
}

impl PlainRouteHandler for SitesRoute {
    fn handle(&self, call: &AdminCall) -> Result<AdminReply, AdminError> {
        let ports = (self.ports)();
        let answer = get_items(&ports, call);
        checked(&ports, answer)
    }
}

/// One listed site: a hub blog or a connected installation.
struct Listed {
    id: u64,
    name: Value,
    kind: &'static str,
    access: &'static str,
    home: String,
    rest_root: String,
    admin_root: String,
}

/// The path of the admin API under a REST root.
const ADMIN_API: &str = "ss-admin-api/v1/";

/// `get_items()`, after the argument checks and `get_items_permissions_check()`.
fn get_items(ports: &ShellPorts, call: &AdminCall) -> Result<AdminReply, AdminError> {
    let include = match include(ports, call) {
        Ok(include) => include,
        Err(reply) => return Ok(reply),
    };
    let Some(user) = caller(call) else {
        return Err(not_logged_in(ports));
    };
    let mut unavailable: Vec<&str> = Vec::new();
    // Asked at most once per request, and only when the answer is needed.
    let mut super_admin: Option<bool> = None;
    let mut hub: Vec<(u64, Value)> = Vec::new();
    if ports.multisite {
        match &ports.sites {
            Some(my_sites) => {
                hub.extend(
                    my_sites
                        .blogs_of_user(user)
                        .into_iter()
                        .map(|site| (site.id, Value::from(site.name))),
                );
                if include > 0
                    && !hub.iter().any(|s| s.0 == include)
                    && is_super_admin(ports, user, &mut super_admin, &mut unavailable)?
                    && let Some(site) = my_sites.site(include)
                {
                    hub.push((site.id, Value::from(site.name)));
                }
            }
            None => unavailable.push("sites"),
        }
    } else {
        // A user without capabilities meta has no sites according to core, but still uses this one.
        let id = current_blog(ports)?.unwrap_or(1);
        let name = ports
            .options
            .get_option("blogname", None)
            .map_err(|_| internal(ports))?;
        hub.push((id, hook_value(&name)));
    }

    let current = if ports.multisite {
        current_blog(ports)?
    } else {
        None
    };
    let mut sites: Vec<Listed> = hub
        .into_iter()
        .map(|(id, name)| hub_site(ports, current, id, name))
        .collect();
    match &ports.members {
        Some(store) => match members(ports, store, user, &mut super_admin, &mut unavailable) {
            Ok(listed) => sites.extend(listed),
            Err(MembersError::Unavailable { area }) => unavailable.push(area),
            Err(_) => return Err(internal(ports)),
        },
        None => unavailable.push("members"),
    }

    let body = sites
        .into_iter()
        .map(|site| {
            Value::map([
                ("id", Value::Int(site.id as i64)),
                ("name", site.name),
                ("home", Value::from(site.home)),
                ("restRoot", Value::from(site.rest_root)),
                ("kind", Value::from(site.kind)),
                ("access", Value::from(site.access)),
                ("adminRoot", Value::from(site.admin_root)),
            ])
        })
        .collect();
    let mut reply = AdminReply::ok(Value::List(body));
    if !unavailable.is_empty() {
        reply
            .headers
            .push((UNAVAILABLE_HEADER.into(), unavailable.join(", ")));
    }
    Ok(reply)
}

/// The hub's current blog; `None` when the users contracts' `Sites` is unbound.
fn current_blog(ports: &ShellPorts) -> Result<Option<u64>, AdminError> {
    match &ports.user_sites {
        Some(user_sites) => user_sites
            .current_blog_id()
            .map(Some)
            .map_err(|_| internal(ports)),
        None => Ok(None),
    }
}

/// One of the hub's own blogs: always read-write; its admin API is under its own REST root.
fn hub_site(ports: &ShellPorts, current: Option<u64>, id: u64, name: Value) -> Listed {
    let (home, rest_root) = match &ports.sites {
        Some(my_sites) => (my_sites.home_url(id), my_sites.rest_url(id)),
        // On a single site, get_home_url() and get_rest_url() are the current site's.
        None => (ports.helpers.home_url(""), ports.helpers.rest_url()),
    };
    let admin_root = match (ports.multisite, current) {
        // Another blog of the network answers under its own REST root.
        (true, current) if current != Some(id) => format!("{rest_root}{ADMIN_API}"),
        _ => format!("{}{ADMIN_API}", ports.helpers.rest_url()),
    };
    Listed {
        id,
        name,
        kind: "site",
        access: "read-write",
        home,
        rest_root,
        admin_root,
    }
}

/// The connected installations the user may enter, by id: all of them for a super admin, else those with a grant.
fn members(
    ports: &ShellPorts,
    store: &MembersStore,
    user: UserId,
    super_admin: &mut Option<bool>,
    unavailable: &mut Vec<&str>,
) -> Result<Vec<Listed>, MembersError> {
    let hub_user = u64::try_from(user.0).map_err(|_| MembersError::Storage("the user id"))?;
    let all = match is_super_admin(ports, user, super_admin, unavailable) {
        Ok(all) => all,
        Err(_) => return Err(MembersError::Storage("the super admin check failed")),
    };
    // A grant narrows access even for a super admin who holds one.
    let grants = store.grants.for_user(hub_user)?;
    let mut members = store.registry.list()?;
    members.sort_by_key(|m| m.id.get());
    let hub_rest = ports.helpers.rest_url();
    Ok(members
        .into_iter()
        .filter_map(|member| {
            let grant = grants.iter().find(|g| g.member == member.id);
            if !all && grant.is_none() {
                return None;
            }
            let id = member.id.get();
            let (kind, access, rest_root) = match &member.connection {
                Connection::Database(_) => {
                    let home = member.home.trim_end_matches('/');
                    let kind = if member.network.is_some() {
                        "network"
                    } else {
                        "installation"
                    };
                    let access = if is_read_only(&member, grant) {
                        "read-only"
                    } else {
                        "read-write"
                    };
                    (kind, access, format!("{home}/wp-json/"))
                }
                Connection::Token(token) => (
                    "token",
                    "token",
                    format!("{}{}", token.admin_api, token.rest_root),
                ),
            };
            Some(Listed {
                id,
                name: Value::from(member.name),
                kind,
                access,
                home: member.home,
                rest_root,
                admin_root: format!("{hub_rest}{ADMIN_API}sites/{id}/"),
            })
        })
        .collect())
}

/// `include` (`integer`, `minimum` 1) as `rest_validate_request_arg()` checks it, as `(int)`; 0 when absent.
fn include(ports: &ShellPorts, call: &AdminCall) -> Result<u64, AdminReply> {
    let value = match param(call, "include") {
        None | Some(Value::Null) => return Ok(0),
        Some(value) => value,
    };
    let refusal = match rest_integer(value) {
        Some(n) if n >= 1 => return Ok(n as u64),
        Some(_) => InvalidParam {
            name: "include".into(),
            code: "rest_out_of_bounds".into(),
            message: ports
                .helpers
                .translate("%1$s must be greater than or equal to %2$d")
                .replacen("%1$s", "include", 1)
                .replacen("%2$d", "1", 1),
            data: Value::Null,
        },
        None => InvalidParam {
            name: "include".into(),
            code: "rest_invalid_type".into(),
            message: ports
                .helpers
                .translate("%1$s is not of type %2$s.")
                .replacen("%1$s", "include", 1)
                .replacen("%2$s", "integer", 1),
            data: Value::map([("param", Value::from("include"))]),
        },
    };
    Err(invalid_param_details(ports, &[refusal]))
}

/// `is_super_admin()` for `user`, asked once. Unbound capabilities say no, and `users` is unavailable.
fn is_super_admin(
    ports: &ShellPorts,
    user: UserId,
    known: &mut Option<bool>,
    unavailable: &mut Vec<&str>,
) -> Result<bool, AdminError> {
    if let Some(answer) = *known {
        return Ok(answer);
    }
    let Some(capabilities) = &ports.capabilities else {
        unavailable.push("users");
        *known = Some(false);
        return Ok(false);
    };
    let answer = capabilities
        .is_super_admin(&PhpValue::Int(user.0))
        .map_err(|_| internal(ports))?;
    *known = Some(answer);
    Ok(answer)
}
