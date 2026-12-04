//! The native functions `user-write.php` and the prepared wp-admin/includes/user.php call for the user writes, and
//! the Rust surfaces bound at their keys: [`NativeUserWrites`] (`UserWrites`) and [`NativePasswordSetter`]
//! (`PasswordSetter`, pluggable.php's `wp_set_password()`).
//!
//! Each native converts its argument as RC2 does (`wp_insert_user()`'s and `wp_update_user()`'s objects, through
//! PHP, so a `WP_User` subclass's `to_array()` runs), calls the surface bound at its key, and turns a
//! `UserWriteError` into a `WP_Error`. The surfaces run the rules (`speedyspec-wp-users`) over the area's ports and
//! [`PhpWriteSteps`], resolving every port on every call.

use speedyspec_php_ext::Value;
use speedyspec_php_serialize::PhpValue;
use speedyspec_wp_hooks_contracts::HookValue;
use speedyspec_wp_users::{UserReadPorts, UserWritingPorts};
use speedyspec_wp_users_contracts::{PasswordSetter, UserError, UserWriteResult, UserWrites};

use crate::adapters::rust_entry;
use crate::native::{Native, R, a, back, call_helper, port_error, rust};
use crate::query_adapters::PhpUserQueryRoles;
use crate::query_native::QueryHooks;
use crate::user_native::wp_error;
use crate::write_steps::PhpWriteSteps;
use crate::{Shared, shared};

impl Shared {
    /// What the writes reach, for one call: the hooks as the rules read them (a filter's answer as plain values).
    pub(crate) fn write_ports<'a>(&'a self, hooks: &'a QueryHooks<'a>) -> UserWritingPorts<'a> {
        UserWritingPorts {
            read: UserReadPorts {
                hooks,
                cache: self.cache.as_ref(),
                meta: &self.metadata,
                users: self.repository.as_ref(),
                formatting: self.formatting.as_ref(),
                notices: self.notices.as_ref(),
                translator: self.translator.as_ref(),
                clock: self.clock.as_ref(),
                sites: self.sites.as_ref(),
            },
            options: &self.options,
            wpdb: self.wpdb.as_ref(),
            constants: self.constants.as_ref(),
            by_field: self.by_field.as_ref(),
            by_id: self.by_id.as_ref(),
            passwords: self.passwords.as_ref(),
            mailer: self.mailer.as_ref(),
            links: self.links.as_ref(),
            user_posts: self.user_posts.as_ref(),
            cleaners: self.cleaners.as_ref(),
            locales: self.locales.as_ref(),
            urls: self.urls.as_ref(),
            errors: self.error_objects.as_ref(),
            request: self.request.as_ref(),
            admin_notices: self.admin_notices.as_ref(),
            registration: self.registration.as_ref(),
            cookies: self.cookies.as_ref(),
            notifier: self.notifier.as_ref(),
            current: self.current.as_ref(),
            roles: &PhpUserQueryRoles,
        }
    }
}

/// Runs `body` over the write ports and steps, as a Rust caller's or a native's use of the area.
fn writes<T>(
    body: impl FnOnce(&PhpWriteSteps, &UserWritingPorts) -> Result<T, UserError>,
) -> Result<T, UserError> {
    rust_entry(|| {
        let shared = shared().map_err(|_| crate::user_native::unavailable())?;
        let hooks = QueryHooks(&shared.hooks);
        let ports = shared.write_ports(&hooks);
        body(&PhpWriteSteps, &ports)
    })
}

/// user.php's and wp-admin/includes/user.php's writing functions from Rust, over the rules.
pub struct NativeUserWrites;

impl UserWrites for NativeUserWrites {
    fn insert_user(&self, userdata: &PhpValue) -> Result<UserWriteResult, UserError> {
        writes(|steps, ports| speedyspec_wp_users::insert_user(userdata, steps, ports))
    }
    fn update_user(&self, userdata: &PhpValue) -> Result<UserWriteResult, UserError> {
        writes(|steps, ports| speedyspec_wp_users::update_user(userdata, steps, ports))
    }
    fn create_user(
        &self,
        username: &PhpValue,
        password: &PhpValue,
        email: &PhpValue,
    ) -> Result<UserWriteResult, UserError> {
        writes(|steps, ports| {
            speedyspec_wp_users::create_user(username, password, email, steps, ports)
        })
    }
    fn delete_user(&self, id: &PhpValue, reassign: &PhpValue) -> Result<bool, UserError> {
        writes(|steps, ports| speedyspec_wp_users::delete_user(id, reassign, steps, ports))
    }
    fn editable_roles(&self) -> Result<HookValue, UserError> {
        writes(|steps, ports| speedyspec_wp_users::editable_roles(steps, ports))
    }
    fn username_exists(&self, username: &PhpValue) -> Result<HookValue, UserError> {
        writes(|steps, ports| speedyspec_wp_users::username_exists(username, steps, ports))
    }
    fn email_exists(&self, email: &PhpValue) -> Result<HookValue, UserError> {
        writes(|steps, ports| speedyspec_wp_users::email_exists(email, steps, ports))
    }
    fn validate_username(&self, username: &PhpValue) -> Result<HookValue, UserError> {
        writes(|_, ports| speedyspec_wp_users::validate_username(username, ports))
    }
    fn register_new_user(
        &self,
        login: &PhpValue,
        email: &PhpValue,
    ) -> Result<HookValue, UserError> {
        writes(|steps, ports| speedyspec_wp_users::register_new_user(login, email, steps, ports))
    }
    fn send_new_user_notifications(
        &self,
        user_id: &PhpValue,
        notify: &PhpValue,
    ) -> Result<(), UserError> {
        writes(|_, ports| speedyspec_wp_users::send_new_user_notifications(user_id, notify, ports))
    }
    fn send_confirmation_on_profile_email(
        &self,
        user_id: &PhpValue,
    ) -> Result<PhpValue, UserError> {
        writes(|steps, ports| {
            speedyspec_wp_users::send_confirmation_on_profile_email(user_id, steps, ports)
        })
    }
    fn new_user_email_admin_notice(&self) -> Result<(), UserError> {
        writes(|_, ports| speedyspec_wp_users::new_user_email_admin_notice(ports))
    }
    fn register_persisted_preferences_meta(&self) -> Result<(), UserError> {
        writes(|_, ports| speedyspec_wp_users::register_persisted_preferences_meta(ports))
    }
}

/// pluggable.php's `wp_set_password()` from Rust, over the rule.
pub struct NativePasswordSetter;

impl PasswordSetter for NativePasswordSetter {
    fn set_password(&self, password: &PhpValue, user_id: &PhpValue) -> Result<(), UserError> {
        writes(|steps, ports| speedyspec_wp_users::set_password(password, user_id, steps, ports))
    }
}

/// A hook value as PHP sees it.
fn out(value: &HookValue) -> R {
    back(&rust(value)?)
}

/// A write's answer: the id, or a `WP_Error`.
fn result(answer: Result<UserWriteResult, UserError>) -> R {
    match answer.map_err(port_error)? {
        Ok(id) => Ok(Value::Int(id)),
        Err(error) => wp_error(&error),
    }
}

/// `wp_insert_user( $userdata )` (user.php L2252-L2746).
fn wp_insert_user(args: &[Value]) -> R {
    let data = rust(&call_helper("insert_data", &[a(args, 0)])?)?;
    result(shared()?.writes.insert_user(&data))
}

/// `wp_update_user( $userdata )` (user.php L2764-L3011).
fn wp_update_user(args: &[Value]) -> R {
    let data = rust(&call_helper("update_data", &[a(args, 0)])?)?;
    result(shared()?.writes.update_user(&data))
}

/// `wp_create_user( $username, $password, $email )` (user.php L3029-L3041).
fn wp_create_user(args: &[Value]) -> R {
    let (u, p, e) = (rust(&a(args, 0))?, rust(&a(args, 1))?, rust(&a(args, 2))?);
    result(shared()?.writes.create_user(&u, &p, &e))
}

/// `_get_additional_user_keys( $user )` (user.php L3055-L3058).
fn get_additional_user_keys(args: &[Value]) -> R {
    let keys = speedyspec_wp_users::additional_user_keys(&a(args, 0), &PhpWriteSteps)
        .map_err(port_error)?;
    back(&keys)
}

/// `username_exists( $username )` (user.php L2109-L2127).
fn username_exists(args: &[Value]) -> R {
    let answer = shared()?
        .writes
        .username_exists(&rust(&a(args, 0))?)
        .map_err(port_error)?;
    out(&answer)
}

/// `email_exists( $email )` (user.php L2141-L2159).
fn email_exists(args: &[Value]) -> R {
    let answer = shared()?
        .writes
        .email_exists(&rust(&a(args, 0))?)
        .map_err(port_error)?;
    out(&answer)
}

/// `validate_username( $username )` (user.php L2170-L2183).
fn validate_username(args: &[Value]) -> R {
    let answer = shared()?
        .writes
        .validate_username(&rust(&a(args, 0))?)
        .map_err(port_error)?;
    out(&answer)
}

/// `register_new_user( $user_login, $user_email )` (user.php L3580-L3694).
fn register_new_user(args: &[Value]) -> R {
    let (login, email) = (rust(&a(args, 0))?, rust(&a(args, 1))?);
    let answer = shared()?
        .writes
        .register_new_user(&login, &email)
        .map_err(port_error)?;
    out(&answer)
}

/// `wp_send_new_user_notifications( $user_id, $notify )` (user.php L3710-L3712).
fn wp_send_new_user_notifications(args: &[Value]) -> R {
    let (id, notify) = (rust(&a(args, 0))?, rust(&a(args, 1))?);
    shared()?
        .writes
        .send_new_user_notifications(&id, &notify)
        .map_err(port_error)?;
    Ok(Value::Null)
}

/// `send_confirmation_on_profile_email( $user_id )` (user.php L3898-L4006).
fn send_confirmation_on_profile_email(args: &[Value]) -> R {
    let answer = shared()?
        .writes
        .send_confirmation_on_profile_email(&rust(&a(args, 0))?)
        .map_err(port_error)?;
    back(&answer)
}

/// `new_user_email_admin_notice()` (user.php L4021-L4041).
fn new_user_email_admin_notice(_: &[Value]) -> R {
    shared()?
        .writes
        .new_user_email_admin_notice()
        .map_err(port_error)?;
    Ok(Value::Null)
}

/// `wp_register_persisted_preferences_meta()` (user.php L5274-L5307).
fn wp_register_persisted_preferences_meta(_: &[Value]) -> R {
    shared()?
        .writes
        .register_persisted_preferences_meta()
        .map_err(port_error)?;
    Ok(Value::Null)
}

/// `wp_set_password( $password, $user_id )` (pluggable.php L3114-L3146), through the port bound at its key.
fn wp_set_password(args: &[Value]) -> R {
    let (password, id) = (rust(&a(args, 0))?, rust(&a(args, 1))?);
    shared()?
        .password_setter
        .set_password(&password, &id)
        .map_err(port_error)?;
    Ok(Value::Null)
}

/// `wp_delete_user( $id, $reassign )` (wp-admin/includes/user.php L351-L472).
fn wp_delete_user(args: &[Value]) -> R {
    let (id, reassign) = (rust(&a(args, 0))?, rust(&a(args, 1))?);
    let deleted = shared()?
        .writes
        .delete_user(&id, &reassign)
        .map_err(port_error)?;
    Ok(Value::Bool(deleted))
}

/// `get_editable_roles()` (wp-admin/includes/user.php L274-L287).
fn get_editable_roles(_: &[Value]) -> R {
    let roles = shared()?.writes.editable_roles().map_err(port_error)?;
    out(&roles)
}

/// The native functions, by their names under [`crate::NATIVE`].
pub(crate) const ENTRIES: &[(&str, Native)] = &[
    ("wp_insert_user", wp_insert_user),
    ("wp_update_user", wp_update_user),
    ("wp_create_user", wp_create_user),
    ("_get_additional_user_keys", get_additional_user_keys),
    ("username_exists", username_exists),
    ("email_exists", email_exists),
    ("validate_username", validate_username),
    ("register_new_user", register_new_user),
    (
        "wp_send_new_user_notifications",
        wp_send_new_user_notifications,
    ),
    (
        "send_confirmation_on_profile_email",
        send_confirmation_on_profile_email,
    ),
    ("new_user_email_admin_notice", new_user_email_admin_notice),
    (
        "wp_register_persisted_preferences_meta",
        wp_register_persisted_preferences_meta,
    ),
    ("wp_set_password", wp_set_password),
    ("wp_delete_user", wp_delete_user),
    ("get_editable_roles", get_editable_roles),
];
