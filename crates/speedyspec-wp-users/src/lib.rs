//! WordPress's roles and capabilities rules, free of PHP (capabilities.php, class-wp-roles.php and class-wp-role.php,
//! WordPress 7.2-RC2).
//!
//! - [`roles`]: `WP_Roles`' methods as pure steps on a [`RolesState`](speedyspec_wp_users_contracts::RolesState).
//!   The caller runs the hooks and creates the `WP_Role` objects, and saves when a step answers
//!   [`RoleWrite::Save`].
//! - [`OptionRoleStore`]: the [`RoleStore`](speedyspec_wp_users_contracts::RoleStore) over the options contracts
//!   (Repository), and [`RolesMapper`] (Data Mapper) between the stored array and a
//!   [`RoleSet`](speedyspec_wp_users_contracts::RoleSet). [`RoleReader`] reads roles from Rust.
//!
//! Patterns: Repository ([`OptionRoleStore`]), Data Mapper ([`RolesMapper`]), Command (each role step answers the
//! write it needs rather than doing it).

mod role_store;
mod roles;
mod roles_mapper;
mod values;

pub use role_store::{OptionRoleStore, RoleReader};
pub use roles::{
    RoleWrite, add_cap, add_role, finish_add_role, normalize_capabilities, remove_cap, remove_role,
    role_entries, role_key, role_names,
};
pub use roles_mapper::RolesMapper;
