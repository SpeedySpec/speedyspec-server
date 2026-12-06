//! `POST ss-admin-api/v1/users/{id}/password-reset` (operation `ss-admin-api/users-password-reset`;
//! `send_password_reset()`, `wp_admin_send_password_reset()`): Send Reset Link, as `wp_ajax_send_password_reset()`
//! does after its nonce.
//!
//! An operation: its permission check fires `enable_edit_any_user_configuration` on a network.

use speedyspec_admin_contracts::{AdminCall, AdminError, AdminReply, PlainRouteHandler};
use speedyspec_admin_shell::errors::error;
use speedyspec_operation_contracts::Value;
use speedyspec_wp_users_contracts::PasswordReset;

use crate::errors::{checked, halt, run_write, unavailable, wp_error, write_failed};
use crate::permissions::check_user_edit;
use crate::{UsersPorts, UsersPortsFactory, display_name, route_id, user_by_id};

/// The handler of `ss-admin-api/users-password-reset`.
pub(crate) struct PasswordResetSend {
    pub ports: UsersPortsFactory,
}

impl PlainRouteHandler for PasswordResetSend {
    fn handle(&self, call: &AdminCall) -> Result<AdminReply, AdminError> {
        let p = (self.ports)();
        let answer = send(&p, call.user, route_id(call));
        checked(&p, answer.map(AdminReply::ok))
    }
}

/// `send_password_reset_permissions_check()`, then `wp_admin_send_password_reset( $id )` inside the write scope
/// ([`run_write`]), answered as `{message}`; `retrieve_password()`'s error is made text by the scope's
/// `_wp_admin_rest_text_error()`. `PasswordReset` unbound answers 501 `password-reset`, after the permission.
fn send(p: &UsersPorts, user: Option<u64>, target: i64) -> Result<Value, AdminError> {
    check_user_edit(
        p,
        user,
        target,
        Some("Cannot send password reset, permission denied."),
    )?;
    let Some(reset) = p.reset.clone() else {
        return Err(unavailable("password-reset"));
    };
    let message = run_write(p, &mut || {
        send_password_reset(p, reset.as_ref(), user, target).map(Value::from)
    })?;
    Ok(Value::map([("message", message)]))
}

/// `wp_admin_send_password_reset( $user_id )`: `edit_user` (403) without `edit_user`, `invalid_user` (404) for a
/// user that is not there, `retrieve_password()`'s error, else the classic message.
fn send_password_reset(
    p: &UsersPorts,
    reset: &dyn PasswordReset,
    user: Option<u64>,
    target: i64,
) -> Result<String, AdminError> {
    if !p.identity.can(user, "edit_user", &[Value::Int(target)]) {
        return Err(error(
            "edit_user",
            p.helpers
                .translate("Cannot send password reset, permission denied."),
            403,
        ));
    }
    let Some(found) = user_by_id(p, target)? else {
        return Err(error(
            "invalid_user",
            p.helpers.translate("Invalid user ID."),
            404,
        ));
    };
    let login = String::from_utf8_lossy(&found.login).into_owned();
    halt(p)?;
    reset
        .retrieve_password(&login)
        .map_err(|_| write_failed(p))?
        .map_err(wp_error)?;
    Ok(p.helpers
        .translate("A password reset link was emailed to %s.")
        .replacen("%s", &display_name(&found), 1))
}
