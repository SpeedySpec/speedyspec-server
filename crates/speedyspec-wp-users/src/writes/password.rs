//! `wp_create_user()` (user.php L3029-L3041) and pluggable.php's `wp_set_password()` (L3114-L3146).

use speedyspec_php_serialize::PhpValue;
use speedyspec_php_serialize::semantics::to_php_int;
use speedyspec_wp_users_contracts::{UserChanges, UserError, UserId, UserWriteResult};

use super::{UserWriteSteps, UserWritingPorts, action, insert_user, key, text, wp_slash};
use crate::php::hv;

/// `wp_create_user( $username, $password, $email )`: the login and email slashed, then `wp_insert_user()`.
pub fn create_user(
    username: &PhpValue,
    password: &PhpValue,
    email: &PhpValue,
    steps: &dyn UserWriteSteps,
    ports: &UserWritingPorts,
) -> Result<UserWriteResult, UserError> {
    let userdata = PhpValue::Array(vec![
        (key("user_login"), wp_slash(username)),
        (key("user_email"), wp_slash(email)),
        (key("user_pass"), password.clone()),
    ]);
    insert_user(&userdata, steps, ports)
}

/// `wp_set_password( $password, $user_id )`: the user as it was is read first; the hash and an empty
/// `user_activation_key` are written in one `UPDATE`; the cache is cleaned; `wp_set_password` gets the plaintext,
/// the id as given and the old user. A hash that can't be made stores nothing.
pub fn set_password(
    password: &PhpValue,
    user_id: &PhpValue,
    steps: &dyn UserWriteSteps,
    ports: &UserWritingPorts,
) -> Result<(), UserError> {
    let old = ports.by_id.get_userdata(&hv(user_id))?;
    let hash = ports.passwords.hash(password)?;
    ports.read.users.update(
        UserId(to_php_int(user_id)),
        &UserChanges(vec![
            (b"user_pass".to_vec(), hash),
            (b"user_activation_key".to_vec(), text(b"")),
        ]),
    )?;
    steps.clean_user_cache(&hv(user_id))?;
    action(
        &ports.read,
        "wp_set_password",
        vec![hv(password), hv(user_id), old],
    )?;
    Ok(())
}
