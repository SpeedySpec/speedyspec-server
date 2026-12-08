//! `GET ss-admin-api/v1/users/generate-password` (`generate_password()`): a new password, as
//! `wp_ajax_generate_password()` gives it, `wp_generate_password( 24 )` through its `random_password` filter (fired
//! inside the `Passwords` port).
//!
//! The password is held as `Redacted` until the one place it goes into the body, so it never reaches a log or
//! `Debug`.

use speedyspec_admin_contracts::{AdminCall, AdminError, AdminReply, PlainRouteHandler};
use speedyspec_operation_contracts::Value;
use speedyspec_php_serialize::PhpValue;
use speedyspec_wp_users_contracts::Redacted;

use crate::errors::{checked, unavailable, write_failed};
use crate::permissions::check_capability;
use crate::{UsersPorts, UsersPortsFactory};

/// The handler of `ss-admin-api/users-generate-password`.
pub(crate) struct GeneratePassword {
    pub ports: UsersPortsFactory,
}

impl PlainRouteHandler for GeneratePassword {
    fn handle(&self, call: &AdminCall) -> Result<AdminReply, AdminError> {
        let p = (self.ports)();
        let answer = generate_password(&p, call.user);
        checked(&p, answer)
    }
}

/// `generate_password_permissions_check()`, then `{password}`. `Passwords` unbound answers 501 `passwords`.
///
/// `wp_generate_password()` cannot fail in the reference; a port's infrastructure error answers `user_write_failed`
/// (500), as a write's would.
fn generate_password(p: &UsersPorts, user: Option<u64>) -> Result<AdminReply, AdminError> {
    check_capability(p, user, "exist", "")?;
    let Some(passwords) = &p.passwords else {
        return Err(unavailable("passwords"));
    };
    let password = passwords
        .generate(24, true)
        .map(|value| Redacted::new(php_string(value)))
        .map_err(|_| write_failed(p))?;
    Ok(AdminReply::ok(Value::map([(
        "password",
        Value::from(String::from_utf8_lossy(password.expose()).into_owned()),
    )])))
}

/// PHP's `(string)` of a scalar the `random_password` filter answered; anything else is `""`.
fn php_string(value: PhpValue) -> Vec<u8> {
    match value {
        PhpValue::Str(bytes) => bytes,
        PhpValue::Int(n) => n.to_string().into_bytes(),
        PhpValue::Bool(true) => b"1".to_vec(),
        _ => Vec::new(),
    }
}
