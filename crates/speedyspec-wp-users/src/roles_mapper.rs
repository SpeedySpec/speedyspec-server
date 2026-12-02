//! The stored role definitions to and from their typed view.

use speedyspec_php_serialize::PhpValue;
use speedyspec_wp_users_contracts::RoleSet;

/// The `{$prefix}user_roles` option's array to a [`RoleSet`] and back (Data Mapper). Lenient, as `init_roles()` is.
pub struct RolesMapper;

impl RolesMapper {
    /// The roles an option value holds.
    pub fn to_set(stored: &PhpValue) -> RoleSet {
        RoleSet::from_php(stored)
    }

    /// The array WordPress stores for `roles`.
    pub fn to_stored(roles: &RoleSet) -> PhpValue {
        roles.to_php()
    }
}
