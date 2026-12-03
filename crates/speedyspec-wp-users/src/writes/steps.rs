//! The PHP calls the writes make on `WP_User` objects (Template Method), filled by the PHP side so a subclass's
//! methods run.

use speedyspec_php_serialize::PhpValue;
use speedyspec_wp_hooks_contracts::HookValue;
use speedyspec_wp_users_contracts::UserError;

/// Each method is the RC2 call it stands for.
pub trait UserWriteSteps {
    /// `get_userdata( $id )`: the user, or `None`.
    fn user_data(&self, id: i64) -> Result<Option<HookValue>, UserError>;
    /// `new WP_User( $id )`.
    fn new_user(&self, id: i64) -> Result<HookValue, UserError>;
    /// `$user->$name`, through `__get()`.
    fn prop(&self, user: &HookValue, name: &str) -> Result<PhpValue, UserError>;
    /// `$user->$name = $value`, through `__set()`.
    fn set_prop(&self, user: &HookValue, name: &str, value: &PhpValue) -> Result<(), UserError>;
    /// `$user->exists()`.
    fn exists(&self, user: &HookValue) -> Result<bool, UserError>;
    /// `$user->to_array()`.
    fn to_array(&self, user: &HookValue) -> Result<PhpValue, UserError>;
    /// `$user->set_role( $role )`.
    fn set_role(&self, user: &HookValue, role: &PhpValue) -> Result<(), UserError>;
    /// `wp_get_user_contact_methods( $user )`.
    fn contact_methods(&self, user: &HookValue) -> Result<PhpValue, UserError>;
    /// `clean_user_cache( $user )`, given an id or a `WP_User`.
    fn clean_user_cache(&self, user: &HookValue) -> Result<(), UserError>;
    /// `remove_user_from_blog( $id, $site )`.
    fn remove_user_from_blog(&self, id: i64, site: u64) -> Result<HookValue, UserError>;
    /// `wp_roles()->roles`.
    fn roles(&self) -> Result<HookValue, UserError>;
}
