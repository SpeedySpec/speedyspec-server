//! `POST ss-admin-api/v1/users/delete` (`ss-admin-api/users-delete`, plain; `delete_items()`): the confirmed Delete
//! Users form, as `users.php`'s `dodelete` does ([`delete_users`]), answered as where it redirects: the referer
//! without its messages (or the list), with `delete_count` and `update`.
//!
//! Refused on a network for everyone, after `list_users` and before `delete_users`. Every ID is checked before anyone
//! is deleted: one refused ID refuses the batch, and a user's missing option sends the browser back to the
//! confirmation with `error=true`, with nobody deleted. The caller is never deleted.

use speedyspec_admin_contracts::{AdminCall, AdminError, AdminReply, PlainRouteHandler};
use speedyspec_admin_shell::errors::error;
use speedyspec_operation_contracts::Value;
use speedyspec_php_serialize::PhpValue;
use speedyspec_wp_users_contracts::UserId;

use speedyspec_admin_shell::area::RouteArgs;

use crate::bulk::{
    CANNOT_LIST, IdMap, absint, caller, current_user, delete_refused, id_int, ids, strval,
};
use crate::errors::{checked, halt, run_write, unavailable, write_failed};
use crate::list_path::{confirmation_path, form_redirect, redirect_reply};
use crate::permissions::check_capability;
use crate::{UsersPorts, UsersPortsFactory};

/// The handler of `ss-admin-api/users-delete`.
pub(crate) struct UsersDelete {
    pub ports: UsersPortsFactory,
}

impl PlainRouteHandler for UsersDelete {
    fn handle(&self, call: &AdminCall) -> Result<AdminReply, AdminError> {
        let p = (self.ports)();
        let mut args = RouteArgs::new(p.helpers.as_ref(), call);
        let ids = ids(&mut args);
        let options = args.object("options");
        let reassign = args.object("reassign");
        let referer = args.text("referer");
        if let Err(refused) = args.finish() {
            return Ok(refused);
        }
        let form = DeleteForm {
            user: current_user(call),
            ids,
            options: IdMap::read(&options, strval),
            reassign: IdMap::read(&reassign, absint),
            referer,
        };
        let answer = delete(&p, &form);
        checked(&p, answer)
    }
}

/// The confirmed form, read.
struct DeleteForm {
    user: UserId,
    ids: Vec<u64>,
    options: IdMap<String>,
    reassign: IdMap<u64>,
    referer: String,
}

/// `delete_permissions_check()` (`list_users`, then a network refuses with 400, then `delete_users`), then
/// `delete_items()`.
fn delete(p: &UsersPorts, form: &DeleteForm) -> Result<AdminReply, AdminError> {
    let caller = caller(form.user);
    check_capability(p, caller, "list_users", CANNOT_LIST)?;
    if p.multisite {
        return Err(delete_refused(p));
    }
    check_capability(
        p,
        caller,
        "delete_users",
        "Sorry, you are not allowed to delete users.",
    )?;

    let fallback = p.helpers.admin_url_to("users.php");
    let redirect = form_redirect(p, &form.referer, &fallback);
    // As dodelete: back without users.
    if form.ids.is_empty() {
        return Ok(redirect_reply(p, &redirect, &fallback));
    }
    let missing_option = || {
        let url = p.helpers.admin_url_to(&format!(
            "{}&error=true",
            confirmation_path("delete", &form.ids)
        ));
        redirect_reply(p, &url, &fallback)
    };
    if form.options.is_empty() {
        return Ok(missing_option());
    }
    if p.writes.is_none() {
        return Err(unavailable("users"));
    }

    let mut deleted = None;
    let written = run_write(p, &mut || {
        deleted = Some(delete_users(
            p,
            form.user,
            &form.ids,
            &form.options,
            &form.reassign,
        )?);
        Ok(Value::Bool(true))
    });
    match written {
        Err(AdminError::Handler { code, .. }) if code == "missing_option" => {
            return Ok(missing_option());
        }
        Err(other) => return Err(other),
        Ok(_) => {}
    }
    let Some((update, count)) = deleted else {
        return Err(write_failed(p));
    };
    let url = p
        .helpers
        .add_query_arg("delete_count", &count.to_string(), &redirect);
    let url = p.helpers.add_query_arg("update", &update, &url);
    Ok(redirect_reply(p, &url, &fallback))
}

/// `wp_admin_delete_users( $ids, $options, $reassign )`: `(update, count)`, `update` being `del`, `err_admin_del`
/// (the caller was among them, and kept) or `err_missing_reassign` (a reassignment without a user, skipped).
///
/// Refused on a network (400 `delete_users`) and without `delete_users` (403). Every ID is checked for `delete_user`
/// (403 `delete_user`), then every ID but the caller's for its option (`missing_option`, 400, which the route answers
/// as the confirmation again), before anyone is deleted.
pub(crate) fn delete_users(
    p: &UsersPorts,
    user: UserId,
    ids: &[u64],
    options: &IdMap<String>,
    reassign: &IdMap<u64>,
) -> Result<(String, u64), AdminError> {
    let Some(writes) = &p.writes else {
        return Err(unavailable("users"));
    };
    if p.multisite {
        return Err(delete_refused(p));
    }
    let caller = caller(user);
    if !p.identity.can(caller, "delete_users", &[]) {
        return Err(error(
            "delete_users",
            p.helpers
                .translate("Sorry, you are not allowed to delete users."),
            403,
        ));
    }
    for id in ids {
        if !p
            .identity
            .can(caller, "delete_user", &[Value::Int(id_int(*id))])
        {
            return Err(error(
                "delete_user",
                p.helpers
                    .translate("Sorry, you are not allowed to delete that user."),
                403,
            ));
        }
    }
    let is_caller = |id: u64| id_int(id) == user.0;
    for id in ids {
        let chosen = options.get(*id).map(String::as_str);
        if !is_caller(*id) && !matches!(chosen, Some("delete" | "reassign")) {
            return Err(error(
                "missing_option",
                p.helpers.translate("Please select an option."),
                400,
            ));
        }
    }

    let mut update = "del";
    let mut count = 0;
    for id in ids {
        if is_caller(*id) {
            update = "err_admin_del";
            continue;
        }
        let to = reassign.get(*id).copied().filter(|to| *to > 0);
        let gets = match options.get(*id).map(String::as_str) {
            Some("reassign") => match to {
                Some(to) => PhpValue::Int(id_int(to)),
                None => {
                    update = "err_missing_reassign";
                    continue;
                }
            },
            _ => PhpValue::Null,
        };
        halt(p)?;
        writes
            .delete_user(&PhpValue::Int(id_int(*id)), &gets)
            .map_err(|_| write_failed(p))?;
        count += 1;
    }
    Ok((update.to_owned(), count))
}
