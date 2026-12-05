//! `DELETE ss-admin-api/v1/users/me/email-change` (operation `ss-admin-api/users-email-change-dismiss`;
//! `dismiss_email_change()`, `wp_admin_dismiss_email_change()`): cancels the current user's pending email change, as
//! the `dismiss` link of `user-edit.php` does, and answers where it redirects, `profile.php?updated=true`.
//!
//! An operation: its permission check fires `enable_edit_any_user_configuration` on a network.

use speedyspec_admin::redirect_target;
use speedyspec_admin_contracts::{AdminCall, AdminError, AdminReply, PlainRouteHandler};
use speedyspec_operation_contracts::Value;
use speedyspec_wp_meta_contracts::{MetaKey, ObjectId};

use crate::errors::{WRITE_PREFIX, checked, text_error, write_failed};
use crate::permissions::check_user_edit;
use crate::{UsersPorts, UsersPortsFactory, user_meta_type};

/// The handler of `ss-admin-api/users-email-change-dismiss`.
pub(crate) struct EmailChangeDismiss {
    pub ports: UsersPortsFactory,
}

impl PlainRouteHandler for EmailChangeDismiss {
    fn handle(&self, call: &AdminCall) -> Result<AdminReply, AdminError> {
        let p = (self.ports)();
        let answer = dismiss(&p, call.user);
        checked(&p, answer.map(AdminReply::ok))
    }
}

/// `dismiss_email_change_permissions_check()` (`check_user_edit( get_current_user_id() )`), the dismissal inside the
/// write scope (its error made text, `_wp_admin_rest_text_error()`), then
/// `wp_admin_redirect_target( add_query_arg( updated=true, self_admin_url( 'profile.php' ) ), admin_url( 'profile.php' ) )`.
fn dismiss(p: &UsersPorts, user: Option<u64>) -> Result<Value, AdminError> {
    let current = user.and_then(|u| i64::try_from(u).ok()).unwrap_or(0);
    check_user_edit(p, user, current, None)?;
    p.writes_scope
        .run(WRITE_PREFIX, &mut || {
            dismiss_email_change(p, ObjectId(current as u64))?;
            Ok(Value::Bool(true))
        })
        .map_err(|e| text_error(p, e))?;
    let url = p
        .helpers
        .add_query_arg("updated", "true", &p.people.self_admin_url("profile.php"));
    let fallback = p.helpers.admin_url_to("profile.php");
    Ok(redirect_target(&url, &fallback, p.helpers.as_ref()).to_value())
}

/// `wp_admin_dismiss_email_change( $user_id )`: `delete_user_meta( $user_id, '_new_email' )`.
fn dismiss_email_change(p: &UsersPorts, user: ObjectId) -> Result<(), AdminError> {
    p.meta
        .delete(
            &user_meta_type(),
            user,
            &MetaKey::from("_new_email"),
            None,
            false,
        )
        .map(drop)
        .map_err(|_| write_failed(p))
}
