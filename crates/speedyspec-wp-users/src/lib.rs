//! WordPress's roles and capabilities rules, free of PHP (capabilities.php, class-wp-roles.php and class-wp-role.php,
//! WordPress 7.2-RC2).
//!
//! - [`roles`]: `WP_Roles`' methods as pure steps on a [`RolesState`](speedyspec_wp_users_contracts::RolesState).
//!   The caller runs the hooks and creates the `WP_Role` objects, and saves when a step answers
//!   [`RoleWrite::Save`].
//! - [`OptionRoleStore`]: the [`RoleStore`](speedyspec_wp_users_contracts::RoleStore) over the options contracts
//!   (Repository), and [`RolesMapper`] (Data Mapper) between the stored array and a
//!   [`RoleSet`](speedyspec_wp_users_contracts::RoleSet). [`RoleReader`] reads roles from Rust.
//! - [`MapMetaCap`]: `map_meta_cap()` as a table of rules (Strategy), each a Composed Method of reads through
//!   [`CapabilityPorts`], with its filters through the Hook API (Observer).
//! - [`has_cap_start`] and [`has_cap_finish`]: `WP_User::has_cap()`'s Specification around the `user_has_cap`
//!   filter.
//! - The super admins ([`super_admins`], [`is_super_admin`], [`grant_super_admin`], [`revoke_super_admin`]) and the
//!   `user_has_cap` defaults ([`grant_install_languages`], [`grant_resume_extensions`], [`grant_site_health`]).
//!
//! Patterns: Repository ([`OptionRoleStore`]), Data Mapper ([`RolesMapper`]), Strategy (the `map_meta_cap` table),
//! Specification (`has_cap`), Composed Method (each rule), Observer (the hooks), Command (each role step answers the
//! write it needs rather than doing it).

mod grants;
mod has_cap;
mod map_meta_cap;
mod php;
mod ports;
mod role_store;
mod roles;
mod roles_mapper;
mod super_admins;
mod values;

pub use grants::{
    grant_install_languages, grant_resume_extensions, grant_site_health, site_health_needs_check,
};
pub use has_cap::{HasCapStart, has_cap_finish, has_cap_start};
pub use map_meta_cap::{MapMetaCap, Reenter};
pub use ports::CapabilityPorts;
pub use role_store::{OptionRoleStore, RoleReader};
pub use roles::{
    RoleWrite, add_cap, add_role, finish_add_role, normalize_capabilities, remove_cap, remove_role,
    role_entries, role_key, role_names,
};
pub use roles_mapper::RolesMapper;
pub use super_admins::{grant_super_admin, is_super_admin, revoke_super_admin, super_admins};
