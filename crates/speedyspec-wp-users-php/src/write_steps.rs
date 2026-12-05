//! The PHP calls the user writes make on `WP_User` objects (`UserWriteSteps`, Template Method): each is the PHP call
//! RC2 makes, so a subclass's methods and `__get()`/`__set()` run, and `get_userdata()`, `clean_user_cache()` and
//! `remove_user_from_blog()` are reached through their PHP functions (the area's natives, or what a plugin bound).

use speedyspec_php_ext::Value;
use speedyspec_php_serialize::PhpValue;
use speedyspec_wp_hooks_contracts::HookValue;
use speedyspec_wp_users::UserWriteSteps;
use speedyspec_wp_users_contracts::UserError;

use crate::adapters::{call_helper, call_method, call_php, php_value, rust_value, truthy};
use crate::write_adapters::live;

/// The steps through PHP, for one call.
pub(crate) struct PhpWriteSteps;

fn word(text: &str) -> Value {
    Value::Str(text.into())
}

impl UserWriteSteps for PhpWriteSteps {
    fn user_data(&self, id: i64) -> Result<Option<HookValue>, UserError> {
        let user = call_php("get_userdata", &[Value::Int(id)])?;
        Ok(truthy(&user).then_some(user))
    }

    fn new_user(&self, id: i64) -> Result<HookValue, UserError> {
        call_helper("make_user", &[Value::Int(id)])
    }

    fn prop(&self, user: &HookValue, name: &str) -> Result<PhpValue, UserError> {
        rust_value(&call_helper("prop", &[live(user)?, word(name)])?)
    }

    fn set_prop(&self, user: &HookValue, name: &str, value: &PhpValue) -> Result<(), UserError> {
        call_helper("set_prop", &[live(user)?, word(name), php_value(value)?]).map(|_| ())
    }

    fn exists(&self, user: &HookValue) -> Result<bool, UserError> {
        Ok(truthy(&call_method(&live(user)?, "exists", &[])?))
    }

    fn to_array(&self, user: &HookValue) -> Result<PhpValue, UserError> {
        rust_value(&call_method(&live(user)?, "to_array", &[])?)
    }

    fn set_role(&self, user: &HookValue, role: &PhpValue) -> Result<(), UserError> {
        call_method(&live(user)?, "set_role", &[php_value(role)?]).map(|_| ())
    }

    fn contact_methods(&self, user: &HookValue) -> Result<PhpValue, UserError> {
        rust_value(&call_php("wp_get_user_contact_methods", &[live(user)?])?)
    }

    fn clean_user_cache(&self, user: &HookValue) -> Result<(), UserError> {
        call_php("clean_user_cache", &[live(user)?]).map(|_| ())
    }

    fn remove_user_from_blog(&self, id: i64, site: u64) -> Result<HookValue, UserError> {
        call_php(
            "remove_user_from_blog",
            &[Value::Int(id), Value::Int(i64::try_from(site).unwrap_or(0))],
        )
    }

    fn roles(&self) -> Result<HookValue, UserError> {
        let roles = call_php("wp_roles", &[])?;
        call_helper("prop", &[roles, word("roles")])
    }
}
