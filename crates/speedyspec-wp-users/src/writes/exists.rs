//! `username_exists()`, `email_exists()` and `validate_username()` (user.php L2109-L2183).

use speedyspec_php_serialize::PhpValue;
use speedyspec_php_serialize::semantics::is_empty;
use speedyspec_wp_hooks_contracts::HookValue;
use speedyspec_wp_users_contracts::UserError;

use super::{UserWriteSteps, UserWritingPorts, filter};
use crate::php::{hv, truthy};

/// `$user->ID` of a `get_user_by()` answer (read through PHP, so a live object's `__get()` runs), or `false` when it
/// found no one.
fn found_id(user: HookValue, steps: &dyn UserWriteSteps) -> Result<HookValue, UserError> {
    if !truthy(&user) {
        return Ok(HookValue::Bool(false));
    }
    Ok(hv(&steps.prop(&user, "ID")?))
}

/// `get_user_by( $field, $value )`'s id, then the filter `hook` with the value as given.
fn exists_by(
    field: &str,
    hook: &str,
    value: &PhpValue,
    steps: &dyn UserWriteSteps,
    ports: &UserWritingPorts,
) -> Result<HookValue, UserError> {
    let user = ports
        .by_field
        .get_user_by(&HookValue::Str(field.into()), &hv(value))?;
    filter(&ports.read, hook, found_id(user, steps)?, vec![hv(value)])
}

/// `username_exists( $username )`: the user's id or `false`, as the `username_exists` filter answers it.
pub fn username_exists(
    username: &PhpValue,
    steps: &dyn UserWriteSteps,
    ports: &UserWritingPorts,
) -> Result<HookValue, UserError> {
    exists_by("login", "username_exists", username, steps, ports)
}

/// `email_exists( $email )`: the user's id or `false`, as the `email_exists` filter answers it.
pub fn email_exists(
    email: &PhpValue,
    steps: &dyn UserWriteSteps,
    ports: &UserWritingPorts,
) -> Result<HookValue, UserError> {
    exists_by("email", "email_exists", email, steps, ports)
}

/// `validate_username( $username )`: whether `sanitize_user( $username, true )` is identical to it and not empty,
/// as the `validate_username` filter answers it.
pub fn validate_username(
    username: &PhpValue,
    ports: &UserWritingPorts,
) -> Result<HookValue, UserError> {
    let sanitized = ports.read.formatting.sanitize_user(username, true)?;
    let valid = sanitized == *username && !is_empty(&sanitized);
    filter(
        &ports.read,
        "validate_username",
        HookValue::Bool(valid),
        vec![hv(username)],
    )
}
