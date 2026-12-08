//! `POST ss-admin-api/v1/users/remove` (`ss-admin-api/users-remove`, plain; `remove_items()`): the confirmed Remove
//! Users from Site form on a network, as `users.php`'s `doremove` does ([`remove_users`]), answered as where it
//! redirects: the referer without its messages (or the list), with `update`.
//!
//! Refused on a single site, after `list_users` and before `remove_users`. As on the classic screen, a user the
//! caller may not remove is skipped (`err_admin_remove`) and the others are removed.

use speedyspec_admin_contracts::{AdminCall, AdminError, AdminReply, PlainRouteHandler};
use speedyspec_admin_shell::errors::error;
use speedyspec_operation_contracts::Value;
use speedyspec_wp_users_contracts::UserId;

use speedyspec_admin_shell::area::RouteArgs;

use crate::bulk::{CANNOT_LIST, caller, current_user, id_int, ids, remove_refused};
use crate::errors::{checked, halt, run_write, unavailable, write_failed};
use crate::list_path::{form_redirect, redirect_reply};
use crate::permissions::check_capability;
use crate::{UsersPorts, UsersPortsFactory};

/// The handler of `ss-admin-api/users-remove`.
pub(crate) struct UsersRemove {
    pub ports: UsersPortsFactory,
}

impl PlainRouteHandler for UsersRemove {
    fn handle(&self, call: &AdminCall) -> Result<AdminReply, AdminError> {
        let p = (self.ports)();
        let mut args = RouteArgs::new(p.helpers.as_ref(), call);
        let ids = ids(&mut args);
        let referer = args.text("referer");
        if let Err(refused) = args.finish() {
            return Ok(refused);
        }
        let answer = remove(&p, current_user(call), &ids, &referer);
        checked(&p, answer)
    }
}

/// `remove_permissions_check()` (`list_users`, then a single site refuses with 400, then `remove_users`), then
/// `remove_items()`.
fn remove(
    p: &UsersPorts,
    user: UserId,
    ids: &[u64],
    referer: &str,
) -> Result<AdminReply, AdminError> {
    let caller = caller(user);
    check_capability(p, caller, "list_users", CANNOT_LIST)?;
    if !p.multisite {
        return Err(remove_refused(p));
    }
    check_capability(
        p,
        caller,
        "remove_users",
        "Sorry, you are not allowed to remove users.",
    )?;

    let fallback = p.helpers.admin_url_to("users.php");
    let redirect = form_redirect(p, referer, &fallback);
    // As doremove: back without users.
    if ids.is_empty() {
        return Ok(redirect_reply(p, &redirect, &fallback));
    }
    if p.membership.is_none() {
        return Err(unavailable("membership"));
    }
    let mut update = String::new();
    run_write(p, &mut || {
        update = remove_users(p, user, ids)?;
        Ok(Value::Bool(true))
    })?;
    let url = p.helpers.add_query_arg("update", &update, &redirect);
    Ok(redirect_reply(p, &url, &fallback))
}

/// `wp_admin_remove_users( $ids )`: `remove`, or `err_admin_remove` when an ID the caller may not remove
/// (`remove_user`) was skipped; the others are removed from the current site. Refused on a single site (400
/// `remove_users`) and without `remove_users` (403).
pub(crate) fn remove_users(
    p: &UsersPorts,
    user: UserId,
    ids: &[u64],
) -> Result<String, AdminError> {
    let Some(membership) = &p.membership else {
        return Err(unavailable("membership"));
    };
    if !p.multisite {
        return Err(remove_refused(p));
    }
    let caller = caller(user);
    if !p.identity.can(caller, "remove_users", &[]) {
        return Err(error(
            "remove_users",
            p.helpers
                .translate("Sorry, you are not allowed to remove users."),
            403,
        ));
    }
    let mut update = "remove";
    for id in ids.iter().map(|id| id_int(*id)) {
        if !p.identity.can(caller, "remove_user", &[Value::Int(id)]) {
            update = "err_admin_remove";
            continue;
        }
        halt(p)?;
        membership
            .remove_from_blog(UserId(id), p.current_blog)
            .map_err(|_| write_failed(p))?;
    }
    Ok(update.to_owned())
}
