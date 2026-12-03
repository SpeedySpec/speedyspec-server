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

/// One listed site: its id and name.
struct Listed {
    id: u64,
    name: Value,
}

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
    let mut sites: Vec<Listed> = Vec::new();
    if ports.multisite {
        match &ports.sites {
            Some(my_sites) => {
                sites.extend(my_sites.blogs_of_user(user).into_iter().map(|site| Listed {
                    id: site.id,
                    name: Value::from(site.name),
                }));
                if include > 0
                    && !sites.iter().any(|s| s.id == include)
                    && is_super_admin(ports, user, &mut unavailable)?
                    && let Some(site) = my_sites.site(include)
                {
                    sites.push(Listed {
                        id: site.id,
                        name: Value::from(site.name),
                    });
                }
            }
            None => unavailable.push("sites"),
        }
    } else {
        // A user without capabilities meta has no sites according to core, but still uses this one.
        let id = match &ports.user_sites {
            Some(user_sites) => user_sites.current_blog_id().map_err(|_| internal(ports))?,
            // A single site's blog is always the first.
            None => 1,
        };
        let name = ports
            .options
            .get_option("blogname", None)
            .map_err(|_| internal(ports))?;
        sites.push(Listed {
            id,
            name: hook_value(&name),
        });
    }

    let body = sites
        .into_iter()
        .map(|site| {
            let (home, rest_root) = match &ports.sites {
                Some(my_sites) => (my_sites.home_url(site.id), my_sites.rest_url(site.id)),
                // On a single site, get_home_url() and get_rest_url() are the current site's.
                None => (ports.helpers.home_url(""), ports.helpers.rest_url()),
            };
            Value::map([
                ("id", Value::Int(site.id as i64)),
                ("name", site.name),
                ("home", Value::from(home)),
                ("restRoot", Value::from(rest_root)),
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

/// `is_super_admin()` for `user`. Unbound capabilities say no, and `users` is unavailable.
fn is_super_admin(
    ports: &ShellPorts,
    user: UserId,
    unavailable: &mut Vec<&str>,
) -> Result<bool, AdminError> {
    let Some(capabilities) = &ports.capabilities else {
        unavailable.push("users");
        return Ok(false);
    };
    capabilities
        .is_super_admin(&PhpValue::Int(user.0))
        .map_err(|_| internal(ports))
}
