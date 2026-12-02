//! `WP_Roles`' methods as pure steps on the state (class-wp-roles.php, WordPress 7.2-RC2).
//!
//! The steps change only what WordPress's method changes before it saves. The caller does the rest in WordPress's
//! order: saves when a step answers [`RoleWrite::Save`], creates the `WP_Role` objects in PHP, and fires the hooks.

use speedyspec_php_serialize::semantics::{is_empty, to_array_key};
use speedyspec_php_serialize::{PhpKey, PhpValue};
use speedyspec_wp_users_contracts::RolesState;

use crate::values::{entry, isset, key_of, set, slot_mut, unset};

/// The write a role step needs: none, or `update_option( $role_key, $roles, $autoload )`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RoleWrite {
    /// Nothing to save: the step changed nothing, or `use_db` is false.
    None,
    /// Save `roles` to the role option, with `$autoload` (`None` where WordPress passes none).
    Save {
        /// `update_option()`'s `$autoload`.
        autoload: Option<bool>,
    },
}

fn save_if(state: &RolesState, autoload: Option<bool>) -> RoleWrite {
    if is_empty(&state.use_db) {
        RoleWrite::None
    } else {
        RoleWrite::Save { autoload }
    }
}

/// `wp_is_numeric_array( $caps ) ? array_fill_keys( $caps, true ) : $caps` (class-wp-roles.php L153-L155): a list
/// of capability names becomes each name granted. A value PHP can't use as a key is skipped.
pub fn normalize_capabilities(caps: &PhpValue) -> PhpValue {
    let PhpValue::Array(items) = caps else {
        return caps.clone();
    };
    if !items.iter().all(|(k, _)| matches!(k, PhpKey::Int(_))) {
        return caps.clone();
    }
    let mut out = PhpValue::Array(Vec::new());
    for (_, name) in items {
        if let Some(key) = to_array_key(name) {
            set(&mut out, key, PhpValue::Bool(true));
        }
    }
    out
}

/// `WP_Roles::add_role()` up to its save (L148-L162): `null` for an `empty()` role or one `roles` already has;
/// otherwise the role is added to `roles` with its capabilities normalized, and those capabilities are answered for
/// the new `WP_Role`. Call [`finish_add_role`] after the save, as WordPress sets `role_names` after it.
pub fn add_role(
    state: &mut RolesState,
    role: &PhpValue,
    display_name: &PhpValue,
    capabilities: &PhpValue,
) -> (Option<PhpValue>, RoleWrite) {
    let key = key_of(role);
    if is_empty(role) || isset(&state.roles, &key) {
        return (None, RoleWrite::None);
    }
    let capabilities = normalize_capabilities(capabilities);
    let entry = PhpValue::Array(vec![
        (PhpKey::Str(b"name".to_vec()), display_name.clone()),
        (PhpKey::Str(b"capabilities".to_vec()), capabilities.clone()),
    ]);
    set(&mut state.roles, key, entry);
    (Some(capabilities), save_if(state, Some(true)))
}

/// `add_role()`'s last step (L164-L165): `role_names[ $role ] = $display_name`. The caller sets `role_objects`.
pub fn finish_add_role(state: &mut RolesState, role: &PhpValue, display_name: &PhpValue) {
    set(&mut state.role_names, key_of(role), display_name.clone());
}

/// `WP_Roles::remove_role()` up to its save (L177-L193): nothing unless `role_objects` has the role; otherwise it is
/// dropped from `role_objects`, `role_names` and `roles`. The caller then checks `default_role` (L195-L197).
pub fn remove_role(state: &mut RolesState, role: &PhpValue) -> (bool, RoleWrite) {
    let key = key_of(role);
    if !isset(&state.role_objects, &key) {
        return (false, RoleWrite::None);
    }
    unset(&mut state.role_objects, &key);
    unset(&mut state.role_names, &key);
    unset(&mut state.roles, &key);
    (true, save_if(state, None))
}

/// `WP_Roles::add_cap()` (L210-L216): `roles[ $role ]['capabilities'][ $cap ] = $grant` when `roles` has the role.
pub fn add_cap(
    state: &mut RolesState,
    role: &PhpValue,
    cap: &PhpValue,
    grant: &PhpValue,
) -> RoleWrite {
    let key = key_of(role);
    if !isset(&state.roles, &key) {
        return RoleWrite::None;
    }
    let caps = slot_mut(
        slot_mut(&mut state.roles, key),
        PhpKey::Str(b"capabilities".to_vec()),
    );
    set(caps, key_of(cap), grant.clone());
    save_if(state, None)
}

/// `WP_Roles::remove_cap()` (L230-L237): `unset( roles[ $role ]['capabilities'][ $cap ] )` when `roles` has the role.
pub fn remove_cap(state: &mut RolesState, role: &PhpValue, cap: &PhpValue) -> RoleWrite {
    let key = key_of(role);
    if !isset(&state.roles, &key) {
        return RoleWrite::None;
    }
    let caps = slot_mut(
        slot_mut(&mut state.roles, key),
        PhpKey::Str(b"capabilities".to_vec()),
    );
    unset(caps, &key_of(cap));
    save_if(state, None)
}

/// `init_roles()`' loop (L280-L289): each role and its capabilities, for its `WP_Role`. Empty when `empty( $roles )`,
/// where WordPress returns before the loop and fires no `wp_roles_init`.
pub fn role_entries(roles: &PhpValue) -> Vec<(PhpKey, PhpValue)> {
    field_of_each(roles, b"capabilities")
}

/// `init_roles()`' loop: each role's display name, for `role_names`.
pub fn role_names(roles: &PhpValue) -> Vec<(PhpKey, PhpValue)> {
    field_of_each(roles, b"name")
}

fn field_of_each(roles: &PhpValue, field: &[u8]) -> Vec<(PhpKey, PhpValue)> {
    if is_empty(roles) {
        return Vec::new();
    }
    let PhpValue::Array(items) = roles else {
        return Vec::new();
    };
    items
        .iter()
        .map(|(key, role)| {
            let value = entry(role, &PhpKey::Str(field.to_vec()))
                .cloned()
                .unwrap_or(PhpValue::Null);
            (key.clone(), value)
        })
        .collect()
}

/// `$wpdb->get_blog_prefix( $site_id ) . 'user_roles'` (L322).
pub fn role_key(prefix: &[u8]) -> Vec<u8> {
    [prefix, b"user_roles"].concat()
}
