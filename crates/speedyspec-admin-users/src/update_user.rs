//! `POST ss-admin-api/v1/users/{id}` (operation `ss-admin-api/users-update`; `update_item()`): the Profile and Edit
//! User form, as `user-edit.php`'s update does with `edit_user()`, answered as where it redirects.
//!
//! One's own email is never written here: a new address goes through [`request_email_change`] (the confirmation is
//! mailed to it) and the form is saved with the stored address. Another user's email is saved as given. One's own
//! role is never changed here, nor anyone's without `promote_user`.
//!
//! An operation: the permission check fires `enable_edit_any_user_configuration` on a network, the save
//! `user_contactmethods`, `check_passwords`, `illegal_user_logins` and `user_profile_update_errors`, the email change
//! `new_user_email_content`.

use std::collections::BTreeSet;

use speedyspec_admin::redirect_target;
use speedyspec_admin::text::urlencode;
use speedyspec_admin_contracts::{AdminCall, AdminError, AdminReply, PlainRouteHandler};
use speedyspec_admin_shell::errors::error;
use speedyspec_operation_contracts::Value;
use speedyspec_wp_users_contracts::UserId;

use crate::email_change::request_email_change;
use crate::errors::{
    checked, form_outcome, form_write, invalid_params, not_in_enum, not_of_type, unavailable,
    write_failed,
};
use crate::form::{FormFields, user_field_names};
use crate::permissions::check_user_edit;
use crate::save_user::save_user;
use crate::{UsersPorts, UsersPortsFactory, is_object, param, route_id, user_by_id};

/// The handler of `ss-admin-api/users-update`.
pub(crate) struct UsersUpdate {
    pub ports: UsersPortsFactory,
}

impl PlainRouteHandler for UsersUpdate {
    fn handle(&self, call: &AdminCall) -> Result<AdminReply, AdminError> {
        let p = (self.ports)();
        if let Some(refused) = refused_args(&p, call) {
            return Ok(refused);
        }
        let answer = update(&p, call);
        checked(&p, answer)
    }
}

/// The route's arguments as `WP_REST_Request::has_valid_params()` checks them, before the permission: `fields` an
/// object, `screen` one of `profile` and `user-edit`, `referer` a string (null is not given: its default). Every one
/// refused is answered at once, in the order the route registers them.
fn refused_args(p: &UsersPorts, call: &AdminCall) -> Option<AdminReply> {
    let mut refused = Vec::new();
    if let Some(given) = param(call, "fields")
        && !is_object(given)
    {
        refused.push(not_of_type(p, "fields", "object"));
    }
    match param(call, "screen") {
        None | Some(Value::Null) => {}
        Some(Value::String(screen)) if screen == "profile" || screen == "user-edit" => {}
        Some(Value::String(_)) => refused.push(not_in_enum(p, "screen", &["profile", "user-edit"])),
        Some(_) => refused.push(not_of_type(p, "screen", "string")),
    }
    match param(call, "referer") {
        None | Some(Value::Null) | Some(Value::String(_)) => {}
        Some(_) => refused.push(not_of_type(p, "referer", "string")),
    }
    (!refused.is_empty()).then(|| invalid_params(p, &refused))
}

/// `update_item_permissions_check()` (`check_user_edit()`), the users area (501 after the permission), then
/// `update_item()`: `IS_PROFILE_PAGE` defined from the ID, the form's fields, the role dropped as the form drops it,
/// the save inside the write scope, and the redirect.
fn update(p: &UsersPorts, call: &AdminCall) -> Result<AdminReply, AdminError> {
    let target = route_id(call);
    check_user_edit(p, call.user, target, None)?;
    if p.writes.is_none() {
        return Err(unavailable("users"));
    }
    let current = UserId(call.user.and_then(|u| i64::try_from(u).ok()).unwrap_or(0));
    let own = current.0 == target;
    if !p.profile_page.define(own) {
        return Err(error(
            "admin_profile_page_conflict",
            p.helpers.translate(
                "Another profile was already edited in this request. Please reload the page and try again.",
            ),
            500,
        ));
    }

    let names = user_field_names(p, None)?;
    let names: Vec<&str> = names.iter().map(String::as_str).collect();
    let mut fields = FormFields::from_json(param(call, "fields").unwrap_or(&Value::Null), &names);
    // As the form: no Role on one's own profile, nor without promote_user.
    if own
        || !p
            .identity
            .can(call.user, "promote_user", &[Value::Int(target)])
    {
        fields.0.remove("role");
    }

    let mut saved = None;
    let mut unavailable_areas = BTreeSet::new();
    let written = form_write(p, &mut || {
        let mut fields = fields.clone();
        if own {
            let email = fields.get("email").unwrap_or_default().to_owned();
            if let Err(errors) = request_email_change(p, current, target, &email)? {
                saved = Some(Err(errors));
                return Ok(Value::Bool(false));
            }
            // As send_confirmation_on_profile_email(): the form is saved with the stored address.
            let Some(me) = user_by_id(p, current.0)? else {
                return Err(write_failed(p));
            };
            fields.0.insert(
                "email".to_owned(),
                String::from_utf8_lossy(&me.email).into_owned(),
            );
        }
        saved = Some(save_user(
            p,
            Some(current),
            target,
            &fields,
            &mut unavailable_areas,
        )?);
        Ok(Value::Bool(true))
    })?;
    if let Err(reply) = form_outcome(p, written, saved)? {
        return Ok(reply);
    }

    let mut redirect =
        p.helpers
            .add_query_arg("updated", "1", &p.people.get_edit_user_link(UserId(target)));
    let referer = match param(call, "referer") {
        Some(Value::String(referer)) => p.people.sanitize_url(referer),
        _ => String::new(),
    };
    if !referer.is_empty() {
        let referer = p
            .helpers
            .remove_query_args(&["update", "delete_count", "user_id"], &referer);
        redirect = p
            .helpers
            .add_query_arg("wp_http_referer", &urlencode(&referer), &redirect);
    }
    let fallback = p.helpers.admin_url_to("profile.php");
    let mut body = redirect_target(&redirect, &fallback, p.helpers.as_ref()).to_value();
    if !unavailable_areas.is_empty()
        && let Value::Map(entries) = &mut body
    {
        entries.insert(
            "unavailable".to_owned(),
            Value::List(unavailable_areas.into_iter().map(Value::from).collect()),
        );
    }
    Ok(AdminReply::ok(body))
}
