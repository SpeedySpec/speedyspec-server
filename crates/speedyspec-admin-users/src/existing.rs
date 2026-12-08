//! `POST ss-admin-api/v1/users/existing` (operation `ss-admin-api/users-add-existing`; `add_existing_item()`,
//! `wp_admin_add_existing_user()`): the multisite Add Existing User form, as `user-new.php`'s `adduser` does, answered
//! as where it redirects.
//!
//! The user is found by their email, or by their login for a network administrator, and added to the site at once
//! with `noconfirmation` (which counts only with `manage_network_users`); otherwise they are invited: the invitation
//! is kept in the option `new_user_{key}` and mailed to them, in their own locale.
//!
//! An operation: the invitation fires `invite_user`, and its mail `invited_user_email`. Every refusal (a user the
//! caller may not promote, a role outside `get_editable_roles()`) comes before the first write or mail.

use speedyspec_admin::redirect_target;
use speedyspec_admin_contracts::{AdminCall, AdminError, AdminReply, PlainRouteHandler};
use speedyspec_admin_shell::errors::error;
use speedyspec_operation_contracts::Value;
use speedyspec_php_serialize::{PhpKey, PhpValue, to_hook_value};
use speedyspec_wp_users_contracts::{Mailer, User, UserField};

use crate::create_user::{role_forbidden, sprintf, url_host};
use crate::errors::{
    checked, failed, halt, invalid_params, not_of_type, run_write, unavailable, write_failed,
};
use crate::form::{array_get, editable_role};
use crate::permissions::check_capability;
use crate::save_user::{editable_roles, php_to_value};
use crate::{UsersPorts, UsersPortsFactory, blogname, param, php_text};
use speedyspec_admin_shell::area::rest_boolean;

/// The message the route and the form's refusals share.
const NOT_ALLOWED: &str = "Sorry, you are not allowed to add users to this network.";

/// The invitation mail's text untranslated: `%1$s` the site title, `%2$s` its URL, `%3$s` the role, `%4$s` the
/// confirmation URL.
const INVITATION: &str = "Hi,

You've been invited to join '%1$s' at
%2$s with the role of %3$s.

Please click the following link to confirm the invite:
%4$s";

/// The handler of `ss-admin-api/users-add-existing`.
pub(crate) struct AddExisting {
    pub ports: UsersPortsFactory,
}

impl PlainRouteHandler for AddExisting {
    fn handle(&self, call: &AdminCall) -> Result<AdminReply, AdminError> {
        let p = (self.ports)();
        let form = match Form::read(&p, call) {
            Ok(form) => form,
            Err(refused) => return Ok(refused),
        };
        let answer = add_existing(&p, call.user, &form);
        checked(&p, answer)
    }
}

/// The route's arguments, as `(string) $request['email']`, `(string) $request['role']` and the boolean
/// `noconfirmation` read them.
struct Form {
    email: String,
    role: String,
    noconfirmation: bool,
}

impl Form {
    /// The arguments as `WP_REST_Request::has_valid_params()` checks them, before the permission: `email` and `role`
    /// strings, `noconfirmation` a boolean (null is not given: its default). Every one refused is answered at once.
    fn read(p: &UsersPorts, call: &AdminCall) -> Result<Form, AdminReply> {
        let mut refused = Vec::new();
        let mut text = |name: &'static str| match param(call, name) {
            None | Some(Value::Null) => String::new(),
            Some(Value::String(text)) => text.clone(),
            Some(_) => {
                refused.push(not_of_type(p, name, "string"));
                String::new()
            }
        };
        let email = text("email");
        let role = text("role");
        let noconfirmation = match param(call, "noconfirmation") {
            None | Some(Value::Null) => false,
            Some(value) => rest_boolean(value).unwrap_or_else(|| {
                refused.push(not_of_type(p, "noconfirmation", "boolean"));
                false
            }),
        };
        if refused.is_empty() {
            Ok(Form {
                email,
                role,
                noconfirmation,
            })
        } else {
            Err(invalid_params(p, &refused))
        }
    }
}

/// `add_existing_permissions_check()` (`promote_users`, then a single site refuses with the same text), the areas the
/// form needs (501 after the permission), then `wp_admin_add_existing_user()` inside the write scope, answered as
/// `wp_admin_redirect_target( $location, 'user-new.php' )`.
fn add_existing(p: &UsersPorts, user: Option<u64>, form: &Form) -> Result<AdminReply, AdminError> {
    check_capability(p, user, "promote_users", NOT_ALLOWED)?;
    if !p.multisite {
        return Err(error(
            "user_forbidden",
            p.helpers.translate(NOT_ALLOWED),
            403,
        ));
    }
    if p.users.is_none() || p.writes.is_none() {
        return Err(unavailable("users"));
    }
    if p.membership.is_none() {
        return Err(unavailable("membership"));
    }

    let mut location = String::new();
    run_write(p, &mut || {
        location = add_existing_user(p, user, form)?;
        Ok(Value::Bool(true))
    })?;
    let target = redirect_target(&location, "user-new.php", p.helpers.as_ref());
    Ok(AdminReply::ok(target.to_value()))
}

/// `wp_admin_add_existing_user( $fields )`: where the form redirects.
fn add_existing_user(
    p: &UsersPorts,
    caller: Option<u64>,
    form: &Form,
) -> Result<String, AdminError> {
    let (Some(users), Some(writes), Some(membership)) = (&p.users, &p.writes, &p.membership) else {
        return Err(unavailable("users"));
    };
    let redirect = |update: &str| p.helpers.add_query_arg("update", update, "user-new.php");
    if !p.identity.can(caller, "create_users", &[]) && !p.identity.can(caller, "promote_users", &[])
    {
        return Err(error(
            "promote_users",
            p.helpers.translate(NOT_ALLOWED),
            403,
        ));
    }

    let (field, network_admin) = if form.email.contains('@') {
        (UserField::Email, false)
    } else {
        (UserField::Login, true)
    };
    if network_admin && !p.identity.can(caller, "manage_network_users", &[]) {
        return Ok(redirect("enter_email"));
    }
    let details: Option<User> = users
        .user_by(field, form.email.as_bytes())
        .map_err(|_| write_failed(p))?;
    let Some(details) = details else {
        return Ok(redirect("does_not_exist"));
    };
    let id = details.id.0;
    if !p.identity.can(caller, "promote_user", &[Value::Int(id)]) {
        return Err(error("promote_user", p.helpers.translate(NOT_ALLOWED), 403));
    }

    let blogs = membership
        .blogs_of_user(details.id)
        .map_err(|_| write_failed(p))?;
    if blogs.contains(&p.current_blog) {
        return Ok(redirect("addexisting"));
    }

    let roles = editable_roles(p, writes.as_ref())?;
    let Some(role) = editable_role(&roles, &form.role) else {
        return Err(role_forbidden(p));
    };

    let manage_network = p.identity.can(caller, "manage_network_users", &[]);
    if form.noconfirmation && manage_network {
        // `wp_ensure_editable_role()`: the roles are asked again; a refusal is a `wp_die()`.
        let again = editable_roles(p, writes.as_ref())?;
        if editable_role(&again, &form.role).is_none() {
            return Err(error(
                "user_write_died",
                p.helpers
                    .translate("Sorry, you are not allowed to give users that role."),
                403,
            ));
        }
        halt(p)?;
        return Ok(
            match membership
                .add_existing(details.id, &form.role)
                .map_err(|_| write_failed(p))?
            {
                Err(_) => redirect("could_not_add"),
                Ok(()) => p.helpers.add_query_arg(
                    "user_id",
                    &id.to_string(),
                    &redirect("addnoconfirmation"),
                ),
            },
        );
    }

    invite(p, &details, &form.role, role)?;
    Ok(redirect("add"))
}

/// The invitation: kept as the option `new_user_{key}`, announced (`invite_user`), then mailed in the user's locale
/// (`invited_user_email`). `role_entry` is the role's `get_editable_roles()` entry.
fn invite(
    p: &UsersPorts,
    details: &User,
    role: &str,
    role_entry: &PhpValue,
) -> Result<(), AdminError> {
    // What the invitation needs is checked before it is kept: nothing is written for a mail that cannot be sent.
    let Some(passwords) = &p.passwords else {
        return Err(unavailable("passwords"));
    };
    let Some(mailer) = &p.mailer else {
        return Err(unavailable("mail"));
    };
    let id = details.id.0;
    let email = String::from_utf8_lossy(&details.email).into_owned();

    let key = passwords.generate(20, false).map_err(|_| write_failed(p))?;
    let key = php_text(&key);
    let text = |value: &str| PhpValue::Str(value.as_bytes().to_vec());
    let named = |name: &str| PhpKey::Str(name.as_bytes().to_vec());
    let invitation = PhpValue::Array(vec![
        (named("user_id"), PhpValue::Int(id)),
        (named("email"), text(&email)),
        (named("role"), text(role)),
    ]);
    // `add_option( $name, $value )`: the default `$deprecated` and `$autoload`.
    halt(p)?;
    p.options
        .add_option(
            &format!("new_user_{key}"),
            to_hook_value(&invitation),
            to_hook_value(&text("")),
            to_hook_value(&PhpValue::Null),
        )
        .map_err(|_| write_failed(p))?;

    let role_value = php_to_value(role_entry);
    p.hooks
        .do_action(
            "invite_user",
            &[
                Value::Int(id),
                role_value.clone(),
                Value::from(key.as_str()),
            ],
        )
        .map_err(|failure| failed(p, failure))?;

    let switched = match &p.locales {
        Some(locales) => locales
            .switch_to_user_locale(id)
            .map_err(|_| write_failed(p))?,
        None => false,
    };
    let sent = mail(
        p,
        mailer.as_ref(),
        id,
        &email,
        &key,
        role_entry,
        &role_value,
    );
    // The locale is put back however the mail went.
    let restored = match &p.locales {
        Some(locales) if switched => locales
            .restore_previous_locale()
            .map_err(|_| write_failed(p)),
        _ => Ok(()),
    };
    sent.and(restored)
}

/// The invitation mail, from the text, through `invited_user_email`, to `wp_mail()`.
fn mail(
    p: &UsersPorts,
    mailer: &dyn Mailer,
    id: i64,
    email: &str,
    key: &str,
    role_entry: &PhpValue,
    role_value: &Value,
) -> Result<(), AdminError> {
    let blogname = blogname(p);
    let home = p.helpers.home_url("");
    let site_title = if blogname.is_empty() {
        url_host(&home)
    } else {
        p.people.wp_specialchars_decode_quotes(&blogname)
    };
    let name = array_get(role_entry, "name")
        .map(php_text)
        .unwrap_or_default();
    let role_name = p
        .people
        .wp_specialchars_decode(&p.people.translate_user_role(&name));
    let subject = p
        .helpers
        .translate("[%s] Joining Confirmation")
        .replacen("%s", &site_title, 1);
    let message = sprintf(
        &p.helpers.translate(INVITATION),
        &[
            &blogname,
            &home,
            &role_name,
            &p.helpers.home_url(&format!("/newbloguser/{key}/")),
        ],
    );

    let filtered = p
        .hooks
        .apply_filters(
            "invited_user_email",
            &[
                Value::map([
                    ("to", Value::from(email)),
                    ("subject", Value::from(subject)),
                    ("message", Value::from(message)),
                    ("headers", Value::from("")),
                ]),
                Value::Int(id),
                role_value.clone(),
                Value::from(key),
            ],
        )
        .map_err(|failure| failed(p, failure))?;
    let part = |name: &str| {
        PhpValue::Str(
            match filtered.get(name) {
                Some(Value::String(text)) => text.clone(),
                Some(Value::Int(n)) => n.to_string(),
                _ => String::new(),
            }
            .into_bytes(),
        )
    };
    halt(p)?;
    mailer
        .mail(
            &part("to"),
            &part("subject"),
            &part("message"),
            &part("headers"),
        )
        .map_err(|_| write_failed(p))?;
    Ok(())
}
