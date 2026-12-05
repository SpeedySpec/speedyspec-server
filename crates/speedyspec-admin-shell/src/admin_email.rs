//! `POST ss-admin-api/v1/session/admin-email` (operation `ss-admin-api/session-admin-email`): the answer to the
//! administration email verification shown after sign-in (`wp_admin_confirm_admin_email()` and
//! `_wp_admin_save_admin_email_answer()`, `admin/sign-in.php`), and where it leads.

use speedyspec_admin::redirect_target;
use speedyspec_admin_contracts::{AdminCall, AdminError, AdminReply, PlainRouteHandler};
use speedyspec_operation_contracts::Value;
use speedyspec_wp_hooks_contracts::HookValue;

use crate::errors::{
    checked, error, failed, forbidden, internal, invalid_params, missing_params, not_logged_in,
};
use crate::session::{caller, param};
use crate::sign_in::{DAY_IN_SECONDS, MONTH_IN_SECONDS};
use crate::value::php_int;
use crate::{PortsFactory, ShellPorts};

/// The handler of `ss-admin-api/session-admin-email`.
pub(crate) struct AdminEmail {
    pub ports: PortsFactory,
}

impl PlainRouteHandler for AdminEmail {
    fn handle(&self, call: &AdminCall) -> Result<AdminReply, AdminError> {
        let ports = (self.ports)();
        let action = match param(call, "action") {
            None | Some(Value::Null) => return Ok(missing_params(&ports, &["action"])),
            Some(Value::String(a)) if a == "confirm" || a == "remind" => a.clone(),
            Some(_) => {
                let why = ports
                    .helpers
                    .translate("%1$s is not one of %2$l.")
                    .replacen("%1$s", "action", 1)
                    .replacen("%2$l", "confirm and remind", 1);
                return Ok(invalid_params(
                    &ports,
                    &[("action", "rest_not_in_enum", why)],
                ));
            }
        };
        let redirect_to = match param(call, "redirect_to") {
            None | Some(Value::Null) => String::new(),
            Some(Value::String(s)) => s.clone(),
            Some(_) => {
                let why = ports
                    .helpers
                    .translate("%1$s is not of type %2$s.")
                    .replacen("%1$s", "redirect_to", 1)
                    .replacen("%2$s", "string", 1);
                return Ok(invalid_params(
                    &ports,
                    &[("redirect_to", "rest_invalid_type", why)],
                ));
            }
        };
        let Some(user) = caller(call) else {
            return Err(not_logged_in(&ports));
        };
        let target = confirm_admin_email(&ports, user.0, &action, &redirect_to);
        checked(&ports, target.map(AdminReply::ok))
    }
}

/// `wp_admin_confirm_admin_email( $action, $redirect_to )`: `rest_forbidden` without `manage_options`; `confirm`
/// puts the next verification `admin_email_check_interval` ahead, `remind` `admin_email_remind_interval` ahead and
/// adds `admin_email_remind_later=1`; an interval of zero stores nothing. The target, as `wp_admin_redirect_target()`
/// gives it.
pub fn confirm_admin_email(
    ports: &ShellPorts,
    user: i64,
    action: &str,
    redirect_to: &str,
) -> Result<Value, AdminError> {
    let user = u64::try_from(user).ok().filter(|u| *u > 0);
    if !ports.identity.can(user, "manage_options", &[]) {
        return Err(forbidden(ports, "Sorry, you are not allowed to do that."));
    }
    let interval = match action {
        "remind" => ports.hooks.apply_filters(
            "admin_email_remind_interval",
            &[Value::Int(3 * DAY_IN_SECONDS)],
        ),
        "confirm" => ports.hooks.apply_filters(
            "admin_email_check_interval",
            &[Value::Int(6 * MONTH_IN_SECONDS)],
        ),
        _ => {
            let message = ports
                .helpers
                .translate("Action must be one of %s.")
                .replacen("%s", "confirm, remind", 1);
            return Err(error("rest_invalid_param", message, 400));
        }
    }
    .map_err(|f| failed(ports, f))?;
    let admin_url = ports.helpers.admin_url();
    let redirect_to = if redirect_to.is_empty() {
        admin_url.clone()
    } else {
        redirect_to.to_owned()
    };
    let url = save_answer(ports, action, &redirect_to, php_int(&interval))?;
    Ok(redirect_target(&url, &admin_url, ports.helpers.as_ref()).to_value())
}

/// `_wp_admin_save_admin_email_answer( $action, $redirect_to, $interval )`.
fn save_answer(
    ports: &ShellPorts,
    action: &str,
    redirect_to: &str,
    interval: i64,
) -> Result<String, AdminError> {
    if interval > 0 {
        ports
            .options
            .update_option(
                "admin_email_lifespan",
                HookValue::Int(ports.helpers.now().saturating_add(interval)),
                HookValue::Null,
            )
            .map_err(|_| internal(ports))?;
    }
    Ok(if action == "remind" {
        ports
            .helpers
            .add_query_arg("admin_email_remind_later", "1", redirect_to)
    } else {
        redirect_to.to_owned()
    })
}
