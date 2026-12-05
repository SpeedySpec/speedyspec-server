//! `POST ss-admin-api/v1/users/me/color-scheme` (`save_color_scheme()`, `wp_admin_save_color_scheme()`): the
//! signed-in user's admin color scheme, as `wp_ajax_save_user_color_scheme()` stores it, answered as the body classes
//! of the previous and the new scheme.
//!
//! The schemes are those registered without `admin_init` (core's, registered when missing, and those plugins
//! register earlier), through [`ColorSchemes`](crate::ColorSchemes).

use speedyspec_admin_contracts::{AdminCall, AdminError, AdminReply, PlainRouteHandler};
use speedyspec_admin_shell::errors::error;
use speedyspec_operation_contracts::Value;
use speedyspec_php_serialize::PhpValue;
use speedyspec_wp_meta_contracts::{MetaKey, ObjectId};

use crate::errors::{
    WRITE_PREFIX, checked, invalid_type, missing_params, text_error, write_failed,
};
use crate::permissions::check_capability;
use crate::{UsersPorts, UsersPortsFactory, param, php_text, user_meta_type};

/// The handler of `ss-admin-api/users-color-scheme`.
pub(crate) struct ColorScheme {
    pub ports: UsersPortsFactory,
}

impl PlainRouteHandler for ColorScheme {
    fn handle(&self, call: &AdminCall) -> Result<AdminReply, AdminError> {
        let p = (self.ports)();
        // `scheme` (string, required), checked before the permission, as `WP_REST_Server` does.
        let scheme = match param(call, "scheme") {
            None | Some(Value::Null) => return Ok(missing_params(&p, &["scheme"])),
            Some(Value::String(scheme)) => scheme.clone(),
            Some(_) => return Ok(invalid_type(&p, "scheme", "string")),
        };
        let answer = save(&p, call.user, &scheme);
        checked(&p, answer.map(AdminReply::ok))
    }
}

/// `save_color_scheme_permissions_check()`, then `wp_admin_save_color_scheme( $scheme )` inside the write scope, its
/// error made text (`_wp_admin_rest_text_error()`).
fn save(p: &UsersPorts, user: Option<u64>, scheme: &str) -> Result<Value, AdminError> {
    check_capability(p, user, "exist", "")?;
    let user = ObjectId(user.unwrap_or_default());
    p.writes_scope
        .run(WRITE_PREFIX, &mut || save_color_scheme(p, user, scheme))
        .map_err(|e| text_error(p, e))
}

/// `wp_admin_save_color_scheme( $scheme )` for the current user: `invalid_color_scheme` (400) for a scheme not
/// registered; otherwise the previous `admin_color` is read, the new one stored, and both answered as
/// `admin-color-{key}`.
fn save_color_scheme(p: &UsersPorts, user: ObjectId, scheme: &str) -> Result<Value, AdminError> {
    let registered = p.color_schemes.registered();
    let scheme = p.helpers.sanitize_key(scheme);
    if !registered.contains(&scheme) {
        return Err(error(
            "invalid_color_scheme",
            p.helpers.translate("That color scheme is not available."),
            400,
        ));
    }
    let key = MetaKey::from("admin_color");
    let previous = p
        .meta
        .get(&user_meta_type(), user, Some(&key), true)
        .map_err(|_| write_failed(p))?;
    p.meta
        .update(
            &user_meta_type(),
            user,
            &key,
            PhpValue::Str(scheme.clone().into_bytes()),
            None,
        )
        .map_err(|_| write_failed(p))?;
    Ok(Value::map([
        (
            "previousScheme",
            Value::from(format!("admin-color-{}", php_text(&previous))),
        ),
        (
            "currentScheme",
            Value::from(format!("admin-color-{scheme}")),
        ),
    ]))
}
