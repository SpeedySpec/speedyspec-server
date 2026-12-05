//! The reference controller's permission checks (`WP_REST_Admin_Users_Controller::check_capability()` and
//! `check_user_edit()`) and `_wp_admin_user_edit_refusal()`, which `user-edit.php` checks before its update.
//!
//! They run before anything is read for the route, so a signed-out caller gets 401 and an unauthorised one 403
//! whatever is bound; an unbound area answers after them. Public so they are tested on their own, for users the
//! routes of this release do not reach yet.

use speedyspec_admin_contracts::AdminError;
use speedyspec_admin_shell::errors::error;
use speedyspec_admin_shell::truthy;
use speedyspec_operation_contracts::Value;
use speedyspec_wp_users_contracts::UserField;

use crate::UsersPorts;
use crate::errors::{failed, internal, not_logged_in, unavailable};

/// `check_capability( $capability, $message )`: 401 `rest_not_logged_in` when signed out, 403 `user_forbidden` with
/// `message` (`rest_authorization_required_code()` for a signed-in user) without `capability`. `message` is the
/// reference's English, translated here; an empty one stays empty.
pub fn check_capability(
    p: &UsersPorts,
    user: Option<u64>,
    capability: &str,
    message: &str,
) -> Result<(), AdminError> {
    let Some(user) = user.filter(|u| *u > 0) else {
        return Err(not_logged_in(p));
    };
    if p.identity.can(Some(user), capability, &[]) {
        return Ok(());
    }
    Err(error("user_forbidden", translated(p, message), 403))
}

/// `_wp_admin_user_edit_refusal( $user_id )`, for the caller `user`: `invalid_user` (404) when `target` is not a
/// user; on a network, `edit_user` (403) for another user when the caller lacks `manage_network_users` and
/// `enable_edit_any_user_configuration` answers false; `edit_user` (403) without `edit_user` on `target`. `None`
/// when the caller may edit `target`.
///
/// Telling whether `target` exists needs the users area: unbound, it answers 501 `users`.
pub fn user_edit_refusal(p: &UsersPorts, user: Option<u64>, target: i64) -> Option<AdminError> {
    let invalid = || error("invalid_user", p.helpers.translate("Invalid user ID."), 404);
    if target <= 0 {
        return Some(invalid());
    }
    let Some(users) = &p.users else {
        return Some(unavailable("users"));
    };
    match users.user_by(UserField::Id, target.to_string().as_bytes()) {
        Ok(Some(_)) => {}
        Ok(None) => return Some(invalid()),
        Err(_) => return Some(internal(p)),
    }
    let refused = || {
        error(
            "edit_user",
            p.helpers
                .translate("Sorry, you are not allowed to edit this user."),
            403,
        )
    };
    let own = user == u64::try_from(target).ok();
    if p.multisite && !p.identity.can(user, "manage_network_users", &[]) && !own {
        match p
            .hooks
            .apply_filters("enable_edit_any_user_configuration", &[Value::Bool(true)])
        {
            Err(failure) => return Some(failed(p, failure)),
            Ok(enabled) if !truthy(&enabled) => return Some(refused()),
            Ok(_) => {}
        }
    }
    if !p.identity.can(user, "edit_user", &[Value::Int(target)]) {
        return Some(refused());
    }
    None
}

/// `check_user_edit( $user_id, $message )`: signed in, then [`user_edit_refusal`]. A refusal keeps its code and
/// status; `message` (the reference's English, translated here) replaces its text when given.
pub fn check_user_edit(
    p: &UsersPorts,
    user: Option<u64>,
    target: i64,
    message: Option<&str>,
) -> Result<(), AdminError> {
    check_capability(p, user, "exist", "")?;
    match (user_edit_refusal(p, user, target), message) {
        (None, _) => Ok(()),
        (Some(AdminError::Handler { code, status, .. }), Some(message)) => {
            Err(AdminError::Handler {
                code,
                message: translated(p, message),
                status,
            })
        }
        (Some(refusal), _) => Err(refusal),
    }
}

/// `__( $message )`; `''` as the reference passes it, untranslated.
fn translated(p: &UsersPorts, message: &str) -> String {
    if message.is_empty() {
        String::new()
    } else {
        p.helpers.translate(message)
    }
}
