//! `ss-admin-api/v1/sites` (`WP_REST_Admin_Sites_Controller`): the signed-in user's sites, each with its id, name,
//! home URL and REST root.
//!
//! On a single site it is the current site (users contracts' `Sites::current_blog_id`, its `blogname`). On a network
//! it is `MySites::blogs_of_user`, plus the `include` site for a super admin (`Capabilities::is_super_admin`), who may
//! enter every site of the network. The list is the whole body, so an unavailable area is named in the
//! `X-SS-Admin-Unavailable` header (R8): the sites area unbound on a network answers `[]` with `sites`. A live call
//! (`X-SS-Live`) carries no response headers, so there the body is `{"sites": [...], "unavailable": [...]}`, the
//! areas as a list, empty when every area answered.
//!
//! In a connected network's member worker the blogs' `adminRoot` is where the hub serves them
//! (`ShellHelpers::member_network`): the front's member root for the network's main blog, and `sites/{blog}/`
//! under it for the others. A member worker that was not told the hub's REST origin lists them without `adminRoot`.
//!
//! Connected installations follow the hub's blogs (`MemberSites`, ascending by id: all of them for a super admin, else
//! those the user holds a grant for). Every entry carries `kind`, `access` and `adminRoot`. With the members area
//! unbound the answer is the reference list and the header names `members`.
//!
//! On a request an API token authenticated, the list is what the user has that the token's scopes reach: the user's
//! blogs (and members, whose ids are blog ids) ∩ the scopes' `blogs`.
//!
//! Patterns: Ports and Adapters (the sites, users, options and the member listing are ports; the member listing's
//! adapter is composed in `speedyspec-admin-php`).

use speedyspec_admin_contracts::{AdminCall, AdminError, AdminReply, PlainRouteHandler};
use speedyspec_operation_contracts::Value;
use speedyspec_php_serialize::PhpValue;
use speedyspec_wp_tokens_contracts::{BlogScope, TokenScope};
use speedyspec_wp_users_contracts::UserId;

use crate::errors::{InvalidParam, checked, internal, invalid_param_details, not_logged_in};
use crate::session::{caller, param};
use crate::value::{hook_value, rest_integer};
use crate::{MemberNetwork, MemberSitesError, PortsFactory, ShellPorts};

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
    /// `None` for a connected network's blog when the hub's REST origin is unknown: omitted, never guessed.
    admin_root: Option<String>,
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
    let network = if ports.multisite {
        ports.helpers.member_network()
    } else {
        MemberNetwork::NotNetwork
    };
    let mut sites: Vec<Listed> = hub
        .into_iter()
        .map(|(id, name)| hub_site(ports, &network, current, id, name))
        .collect();
    match &ports.members {
        Some(members) => {
            let all = is_super_admin(ports, user, &mut super_admin, &mut unavailable)?;
            let hub_user = u64::try_from(user.0).map_err(|_| internal(ports))?;
            let admin_base = format!("{}{ADMIN_API}", ports.helpers.rest_url());
            match members.visible_to(hub_user, all, &admin_base) {
                Ok(listed) => sites.extend(listed.into_iter().map(|m| Listed {
                    id: m.id,
                    name: Value::from(m.name),
                    kind: m.kind,
                    access: m.access,
                    home: m.home,
                    rest_root: m.rest_root,
                    admin_root: Some(m.admin_root),
                })),
                Err(MemberSitesError::Unavailable { area }) => unavailable.push(area),
                Err(MemberSitesError::Failed) => return Err(internal(ports)),
            }
        }
        None => unavailable.push("members"),
    }
    if let Some(scopes) = &ports.token_scopes {
        sites.retain(|site| token_reaches(scopes, site.id));
    }

    let body = sites
        .into_iter()
        .map(|site| {
            let mut fields = vec![
                ("id", Value::Int(site.id as i64)),
                ("name", site.name),
                ("home", Value::from(site.home)),
                ("restRoot", Value::from(site.rest_root)),
                ("kind", Value::from(site.kind)),
                ("access", Value::from(site.access)),
            ];
            if let Some(admin_root) = site.admin_root {
                fields.push(("adminRoot", Value::from(admin_root)));
            }
            Value::map(fields)
        })
        .collect();
    if is_live(call) {
        let areas = unavailable.into_iter().map(Value::from).collect();
        return Ok(AdminReply::ok(Value::map([
            ("sites", Value::List(body)),
            ("unavailable", Value::List(areas)),
        ])));
    }
    let mut reply = AdminReply::ok(Value::List(body));
    if !unavailable.is_empty() {
        reply
            .headers
            .push((UNAVAILABLE_HEADER.into(), unavailable.join(", ")));
    }
    Ok(reply)
}

/// Whether any of an API token's `scopes` reaches blog `id`.
fn token_reaches(scopes: &[TokenScope], id: u64) -> bool {
    scopes.iter().any(|scope| match &scope.blogs {
        BlogScope::All => true,
        BlogScope::Only(ids) => ids.contains(&id),
    })
}

/// Whether `call` came over a live transport, whose answer carries no headers.
fn is_live(call: &AdminCall) -> bool {
    call.header(speedyspec_runtime_contract::live::LIVE_HEADER)
        .is_some_and(|value| !value.is_empty())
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
fn hub_site(
    ports: &ShellPorts,
    network: &MemberNetwork,
    current: Option<u64>,
    id: u64,
    name: Value,
) -> Listed {
    let (home, rest_root) = match &ports.sites {
        Some(my_sites) => (my_sites.home_url(id), my_sites.rest_url(id)),
        // On a single site, get_home_url() and get_rest_url() are the current site's.
        None => (ports.helpers.home_url(""), ports.helpers.rest_url()),
    };
    let admin_root = match (network, current) {
        // A connected network's blogs answer through the hub, under the front's member root.
        (MemberNetwork::Rooted(network), _) => Some(network.admin_root(id)),
        // Where the hub serves them is unknown: omitted, never a root that bypasses the hub.
        (MemberNetwork::Unrooted, _) => None,
        // Another blog of the network answers under its own REST root.
        (MemberNetwork::NotNetwork, current) if ports.multisite && current != Some(id) => {
            Some(format!("{rest_root}{ADMIN_API}"))
        }
        (MemberNetwork::NotNetwork, _) => Some(format!("{}{ADMIN_API}", ports.helpers.rest_url())),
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
