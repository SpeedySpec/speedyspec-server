//! `POST ss-admin-api/v1/users` (operation `ss-admin-api/users-create`; `create_item()`, `wp_admin_create_user()`):
//! the Add User form, as `user-new.php`'s `createuser` does, answered as where it redirects.
//!
//! On a single site the user is added ([`save_user`]); on a network they are signed up (`Signups`) and, with
//! `noconfirmation` from a network administrator, activated at once. An operation: the save fires
//! `user_contactmethods`, `check_passwords`, `illegal_user_logins`, `user_profile_update_errors` and
//! `edit_user_created_user`; the signup `pre_user_login` and swaps the `wpmu_signup_user_notification*` filters.

use std::collections::BTreeSet;

use speedyspec_admin::redirect_target;
use speedyspec_admin_contracts::{AdminCall, AdminError, AdminReply, PlainRouteHandler};
use speedyspec_admin_shell::errors::error;
use speedyspec_operation_contracts::Value;
use speedyspec_php_serialize::{PhpValue, from_hook_value};
use speedyspec_wp_users_contracts::UserId;

use crate::errors::{
    FormErrors, checked, failed, form_outcome, form_write, invalid_type, unavailable, write_failed,
};
use crate::form::{FormFields, array_get, editable_role, user_field_names, wp_slash};
use crate::permissions::check_capability;
use crate::ports::FormFilter;
use crate::save_user::save_user;
use crate::{UsersPorts, UsersPortsFactory, blogname, is_object, param, php_text};

/// The handler of `ss-admin-api/users-create`.
pub(crate) struct UsersCreate {
    pub ports: UsersPortsFactory,
}

impl PlainRouteHandler for UsersCreate {
    fn handle(&self, call: &AdminCall) -> Result<AdminReply, AdminError> {
        let p = (self.ports)();
        // `fields` (an object), checked before the permission, as `WP_REST_Server` does.
        if let Some(given) = param(call, "fields")
            && !is_object(given)
        {
            return Ok(invalid_type(&p, "fields", "object"));
        }
        let answer = create(&p, call);
        checked(&p, answer)
    }
}

/// `create_item_permissions_check()` (`create_users`), the areas the form needs (501 after the permission), the
/// form's fields (`user_field_names()` and `noconfirmation`, `user_login` posted empty when missing), then
/// `wp_admin_create_user()` inside the write scope, answered as `wp_admin_redirect_target( $location,
/// 'user-new.php' )`.
fn create(p: &UsersPorts, call: &AdminCall) -> Result<AdminReply, AdminError> {
    check_capability(
        p,
        call.user,
        "create_users",
        "Sorry, you are not allowed to create users.",
    )?;
    if p.writes.is_none() {
        return Err(unavailable("users"));
    }
    if p.multisite && p.signups.is_none() {
        return Err(unavailable("signups"));
    }
    let mut names = user_field_names(p, None)?;
    names.push("noconfirmation".to_owned());
    let names: Vec<&str> = names.iter().map(String::as_str).collect();
    let mut fields = FormFields::from_json(param(call, "fields").unwrap_or(&Value::Null), &names);
    fields.0.entry("user_login".to_owned()).or_default();

    let current = UserId(call.user.and_then(|u| i64::try_from(u).ok()).unwrap_or(0));
    let mut created = None;
    let written = form_write(p, &mut || {
        created = Some(create_user(p, current, &fields)?);
        Ok(Value::Bool(true))
    })?;
    let location = match form_outcome(p, written, created)? {
        Ok(location) => location,
        Err(reply) => return Ok(reply),
    };
    let target = redirect_target(&location, "user-new.php", p.helpers.as_ref());
    Ok(AdminReply::ok(target.to_value()))
}

/// `wp_admin_create_user( $fields )` for the current user `user`: where the form redirects, or its errors.
pub(crate) fn create_user(
    p: &UsersPorts,
    user: UserId,
    fields: &FormFields,
) -> Result<Result<String, FormErrors>, AdminError> {
    let caller = u64::try_from(user.0).ok().filter(|u| *u > 0);
    if !p.identity.can(caller, "create_users", &[]) {
        return Err(error(
            "create_users",
            p.helpers
                .translate("Sorry, you are not allowed to create users."),
            403,
        ));
    }

    if !p.multisite {
        let mut unavailable_areas = BTreeSet::new();
        let id = match save_user(p, Some(user), 0, fields, &mut unavailable_areas)? {
            Ok(id) => id,
            Err(errors) => return Ok(Err(errors)),
        };
        if p.identity.can(caller, "list_users", &[]) {
            return Ok(Ok(format!("users.php?update=add&id={id}")));
        }
        return Ok(Ok(p.helpers.add_query_arg("update", "add", "user-new.php")));
    }

    let Some(signups) = p.signups.clone() else {
        return Err(unavailable("signups"));
    };
    let Some(writes) = p.writes.clone() else {
        return Err(unavailable("users"));
    };
    let email = fields.get("email").unwrap_or_default().to_owned();
    let login = fields.get("user_login").unwrap_or_default().to_owned();
    let role = fields.get("role").unwrap_or_default().to_owned();

    let check = signups
        .validate_user(&wp_slash(&login), &email)
        .map_err(|_| write_failed(p))?;
    if !check.errors.is_empty() {
        let mut errors = FormErrors::default();
        for e in check.errors {
            errors.add(&e.code, e.message, e.field.as_deref());
        }
        return Ok(Err(errors));
    }

    let roles = writes.editable_roles().map_err(|_| write_failed(p))?;
    let roles = from_hook_value(&roles).map_err(|_| write_failed(p))?;
    let Some(entry) = editable_role(&roles, &role) else {
        return Err(role_forbidden(p));
    };

    let sanitized = p.people.sanitize_user(&login, true);
    let new_login = match p
        .hooks
        .apply_filters("pre_user_login", &[Value::from(sanitized)])
        .map_err(|failure| failed(p, failure))?
    {
        Value::String(text) => text,
        Value::Int(n) => n.to_string(),
        _ => String::new(),
    };
    let noconfirmation = fields.get("noconfirmation").is_some()
        && p.identity.can(caller, "manage_network_users", &[]);
    let membership = if noconfirmation {
        match p.membership.clone() {
            Some(membership) => Some(membership),
            None => return Err(unavailable("membership")),
        }
    } else {
        None
    };

    // The invitation text the classic screen sends through admin_created_user_email().
    const EMAIL_FILTER: &str = "wpmu_signup_user_notification_email";
    const SIGNUP: &str = "wpmu_signup_user_notification";
    const WELCOME: &str = "wpmu_welcome_user_notification";
    let invitation = if p
        .form_hooks
        .has_filter(EMAIL_FILTER, "admin_created_user_email")
    {
        None
    } else {
        let filter = FormFilter::Text(invitation_text(p, entry));
        p.form_hooks.add_filter(EMAIL_FILTER, &filter);
        Some(filter)
    };
    let muted = noconfirmation && !p.form_hooks.has_filter(SIGNUP, "__return_false");
    if noconfirmation {
        p.form_hooks.add_filter(SIGNUP, &FormFilter::ReturnFalse);
        p.form_hooks.add_filter(WELCOME, &FormFilter::ReturnFalse);
    }

    // The swapped filters are removed however the signup ends.
    let signed_up = (|| -> Result<String, AdminError> {
        signups
            .signup_user(&new_login, &email, p.current_blog, &role)
            .map_err(|_| write_failed(p))?;
        let Some(membership) = membership else {
            return Ok(p
                .helpers
                .add_query_arg("update", "newuserconfirmation", "user-new.php"));
        };
        let key = signups
            .activation_key(&new_login, &email)
            .map_err(|_| write_failed(p))?
            .unwrap_or_default();
        let new_user = match signups.activate(&key).map_err(|_| write_failed(p))? {
            Ok(new_user) => new_user,
            Err(_) => {
                return Ok(p
                    .helpers
                    .add_query_arg("update", "addnoconfirmation", "user-new.php"));
            }
        };
        if !membership
            .is_member(new_user, p.current_blog)
            .map_err(|_| write_failed(p))?
        {
            return Ok(p
                .helpers
                .add_query_arg("update", "created_could_not_add", "user-new.php"));
        }
        let url = p
            .helpers
            .add_query_arg("update", "addnoconfirmation", "user-new.php");
        Ok(p.helpers
            .add_query_arg("user_id", &new_user.0.to_string(), &url))
    })();

    if muted {
        p.form_hooks.remove_filter(SIGNUP, &FormFilter::ReturnFalse);
        p.form_hooks
            .remove_filter(WELCOME, &FormFilter::ReturnFalse);
    }
    if let Some(filter) = invitation {
        p.form_hooks.remove_filter(EMAIL_FILTER, &filter);
    }
    signed_up.map(Ok)
}

/// `role_forbidden`, 403.
pub(crate) fn role_forbidden(p: &UsersPorts) -> AdminError {
    error(
        "role_forbidden",
        p.helpers
            .translate("Sorry, you are not allowed to give users that role."),
        403,
    )
}

/// The invitation text untranslated (`_wp_admin_user_invitation_text()`): `%1$s` the site title, `%2$s` its URL,
/// `%3$s` the role; `%%s` stands for the activation URL.
const INVITATION: &str = "Hi,
You've been invited to join '%1$s' at
%2$s with the role of %3$s.
If you do not want to join this site please ignore
this email. This invitation will expire in a few days.

Please click the following link to activate your user account:
%%s";

/// `_wp_admin_user_invitation_text( $role )`, for the role's `get_editable_roles()` entry.
fn invitation_text(p: &UsersPorts, role: &PhpValue) -> String {
    let blogname = blogname(p);
    let home = p.helpers.home_url("");
    let site_title = if blogname.is_empty() {
        url_host(&home)
    } else {
        p.people.wp_specialchars_decode_quotes(&blogname)
    };
    let name = array_get(role, "name").map(php_text).unwrap_or_default();
    let role_name = p
        .people
        .wp_specialchars_decode(&p.people.translate_user_role(&name));
    sprintf(
        &p.helpers.translate(INVITATION),
        &[&site_title, &home, &role_name],
    )
}

/// `parse_url( $url, PHP_URL_HOST )`, `''` without one.
pub(crate) fn url_host(url: &str) -> String {
    let Some((_, rest)) = url.split_once("://") else {
        return String::new();
    };
    let authority = rest.split(['/', '?', '#']).next().unwrap_or_default();
    let host = authority.rsplit('@').next().unwrap_or_default();
    match host.strip_prefix('[') {
        Some(v6) => format!("[{}", v6.split(']').next().unwrap_or_default()) + "]",
        None => host.split(':').next().unwrap_or_default().to_owned(),
    }
}

/// PHP's `sprintf()` for `%s`, `%n$s` and `%%`.
pub(crate) fn sprintf(format: &str, args: &[&str]) -> String {
    let mut out = String::with_capacity(format.len());
    let mut next = 0;
    let mut chars = format.chars().peekable();
    while let Some(c) = chars.next() {
        if c != '%' {
            out.push(c);
            continue;
        }
        if chars.peek() == Some(&'%') {
            chars.next();
            out.push('%');
            continue;
        }
        let mut digits = String::new();
        while let Some(d) = chars.peek().filter(|d| d.is_ascii_digit()) {
            digits.push(*d);
            chars.next();
        }
        let index = if !digits.is_empty() && chars.peek() == Some(&'$') {
            chars.next();
            digits.parse::<usize>().unwrap_or(1).saturating_sub(1)
        } else {
            let i = next;
            next += 1;
            i
        };
        if chars.peek() == Some(&'s') {
            chars.next();
        }
        out.push_str(args.get(index).copied().unwrap_or_default());
    }
    out
}
