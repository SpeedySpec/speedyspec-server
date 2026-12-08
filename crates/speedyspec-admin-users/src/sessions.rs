//! `DELETE ss-admin-api/v1/users/{id}/sessions` (operation `ss-admin-api/users-sessions-destroy`;
//! `destroy_sessions()`, `wp_admin_destroy_sessions()`): Log Out Everywhere Else for oneself, Log Out Everywhere for
//! another user, as `wp_ajax_destroy_sessions()` does after its nonce.
//!
//! An operation: its permission check fires `enable_edit_any_user_configuration` on a network.

use speedyspec_admin_contracts::{AdminCall, AdminError, AdminReply, PlainRouteHandler};
use speedyspec_admin_shell::errors::error;
use speedyspec_operation_contracts::Value;
use speedyspec_wp_users_contracts::{UserId, UserSessions};

use crate::errors::{checked, halt, run_write, unavailable, write_failed};
use crate::permissions::check_user_edit;
use crate::{UsersPorts, UsersPortsFactory, display_name, route_id, user_by_id};

/// The verifier `WP_Session_Tokens::destroy_others( '' )` keeps (`hash( 'sha256', '' )`): no session has it, so a
/// request without a session of its own (an application password) keeps none, as WordPress does.
const NO_SESSION: &str = "e3b0c44298fc1c149afbe4c8996fb92427ae41e4649b934ca495991b7852b855";

/// The handler of `ss-admin-api/users-sessions-destroy`.
pub(crate) struct SessionsDestroy {
    pub ports: UsersPortsFactory,
}

impl PlainRouteHandler for SessionsDestroy {
    fn handle(&self, call: &AdminCall) -> Result<AdminReply, AdminError> {
        let p = (self.ports)();
        let answer = destroy(&p, call.user, route_id(call));
        checked(&p, answer.map(AdminReply::ok))
    }
}

/// `destroy_sessions_permissions_check()`, then `wp_admin_destroy_sessions( $id )` inside the write scope
/// ([`run_write`]), answered as `{message}`. `UserSessions` unbound answers 501 `sessions`, after the permission.
fn destroy(p: &UsersPorts, user: Option<u64>, target: i64) -> Result<Value, AdminError> {
    check_user_edit(
        p,
        user,
        target,
        Some("Could not log out user sessions. Please try again."),
    )?;
    let Some(sessions) = p.sessions.clone() else {
        return Err(unavailable("sessions"));
    };
    let message = run_write(p, &mut || {
        destroy_sessions(p, sessions.as_ref(), user, target).map(Value::from)
    })?;
    Ok(Value::map([("message", message)]))
}

/// `wp_admin_destroy_sessions( $user_id )`: `destroy_sessions` (403) for a user that is not there or not editable;
/// for oneself every session but the request's (`destroy_others( wp_get_session_token() )`), for another user every
/// session; the classic message.
fn destroy_sessions(
    p: &UsersPorts,
    sessions: &dyn UserSessions,
    user: Option<u64>,
    target: i64,
) -> Result<String, AdminError> {
    let found = user_by_id(p, target)?;
    let Some(found) = found.filter(|_| p.identity.can(user, "edit_user", &[Value::Int(target)]))
    else {
        return Err(error(
            "destroy_sessions",
            p.helpers
                .translate("Could not log out user sessions. Please try again."),
            403,
        ));
    };
    if user.and_then(|u| i64::try_from(u).ok()) == Some(found.id.0) {
        let keep = p.current_session.as_deref().unwrap_or(NO_SESSION);
        halt(p)?;
        sessions
            .destroy_others(UserId(found.id.0), keep)
            .map_err(|_| write_failed(p))?;
        return Ok(p
            .helpers
            .translate("You are now logged out everywhere else."));
    }
    halt(p)?;
    sessions
        .destroy_all(UserId(found.id.0))
        .map_err(|_| write_failed(p))?;
    Ok(p.helpers
        .translate("%s has been logged out.")
        .replacen("%s", &display_name(&found), 1))
}
