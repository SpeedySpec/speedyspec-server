//! The super admins (capabilities.php L1163-L1295, WordPress 7.2-RC2).

use speedyspec_php_serialize::semantics::is_empty;
use speedyspec_php_serialize::{PhpKey, PhpValue};
use speedyspec_wp_users_contracts::UserError;

use crate::CapabilityPorts;
use crate::php::{contains_str, hook_error, hook_name, hv, pv};

fn options_error(e: impl std::fmt::Display) -> UserError {
    UserError::Options(e.to_string())
}

/// `get_site_option( 'site_admins', array( 'admin' ) )`.
fn site_admins(ports: &CapabilityPorts) -> Result<PhpValue, UserError> {
    let default = PhpValue::Array(vec![(PhpKey::Int(0), PhpValue::Str(b"admin".to_vec()))]);
    let value = ports
        .network
        .get_network_option(None, "site_admins", Some(hv(&default)))
        .map_err(options_error)?;
    Ok(pv(&value).unwrap_or(PhpValue::Null))
}

/// `get_super_admins()`: the `$super_admins` global, or the `site_admins` network option.
pub fn super_admins(ports: &CapabilityPorts) -> Result<PhpValue, UserError> {
    match &ports.super_admins {
        Some(global) if !matches!(global, PhpValue::Null) => Ok(global.clone()),
        _ => site_admins(ports),
    }
}

/// `is_super_admin( $user )`; a falsy `user` is the current user. On multisite the user's login is in
/// `get_super_admins()`, compared strictly; on a single site the user has `delete_users`.
pub fn is_super_admin(user: &PhpValue, ports: &CapabilityPorts) -> Result<bool, UserError> {
    let Some(login) = ports.users.user_login(user)? else {
        return Ok(false);
    };
    if ports.sites.is_multisite()? {
        let admins = super_admins(ports)?;
        if contains_str(&admins, &login) {
            return Ok(true);
        }
    } else if ports.users.has_cap(user, b"delete_users")? {
        return Ok(true);
    }
    Ok(false)
}

fn login_of(user_id: &PhpValue, ports: &CapabilityPorts) -> Result<Option<Vec<u8>>, UserError> {
    // get_userdata( $user_id ): a falsy id is no user (not the current one).
    if is_empty(user_id) {
        return Ok(None);
    }
    ports.users.user_login(user_id)
}

fn global_set(ports: &CapabilityPorts) -> bool {
    matches!(&ports.super_admins, Some(v) if !matches!(v, PhpValue::Null))
}

fn action(ports: &CapabilityPorts, hook: &[u8], user_id: &PhpValue) -> Result<(), UserError> {
    ports
        .hooks
        .do_action(&hook_name(hook), vec![hv(user_id)])
        .map_err(hook_error)
}

fn save(ports: &CapabilityPorts, admins: Vec<(PhpKey, PhpValue)>) -> Result<(), UserError> {
    ports
        .network
        .update_network_option(None, "site_admins", hv(&PhpValue::Array(admins)))
        .map_err(options_error)?;
    Ok(())
}

fn admins_array(value: PhpValue) -> Result<Vec<(PhpKey, PhpValue)>, UserError> {
    match value {
        PhpValue::Array(items) => Ok(items),
        _ => Err(UserError::Type(
            "in_array(): Argument #2 ($haystack) must be of type array".into(),
        )),
    }
}

/// `grant_super_admin( $user_id )` (L1211-L1245): `false` when the `$super_admins` global is set or on a single site;
/// otherwise `grant_super_admin` fires, and a user not yet listed is added to `site_admins` and
/// `granted_super_admin` fires.
pub fn grant_super_admin(user_id: &PhpValue, ports: &CapabilityPorts) -> Result<bool, UserError> {
    if global_set(ports) || !ports.sites.is_multisite()? {
        return Ok(false);
    }
    action(ports, b"grant_super_admin", user_id)?;
    let admins = site_admins(ports)?;
    let Some(login) = login_of(user_id, ports)? else {
        return Ok(false);
    };
    let mut admins = admins_array(admins)?;
    if admins
        .iter()
        .any(|(_, v)| matches!(v, PhpValue::Str(s) if *s == login))
    {
        return Ok(false);
    }
    let next = admins
        .iter()
        .filter_map(|(k, _)| match k {
            PhpKey::Int(i) => Some(i + 1),
            PhpKey::Str(_) => None,
        })
        .max()
        .unwrap_or(0)
        .max(0);
    admins.push((PhpKey::Int(next), PhpValue::Str(login)));
    save(ports, admins)?;
    action(ports, b"granted_super_admin", user_id)?;
    Ok(true)
}

/// `revoke_super_admin( $user_id )` (L1259-L1295): `false` when the `$super_admins` global is set or on a single
/// site; otherwise `revoke_super_admin` fires, and a listed user is removed from `site_admins` and
/// `revoked_super_admin` fires.
pub fn revoke_super_admin(user_id: &PhpValue, ports: &CapabilityPorts) -> Result<bool, UserError> {
    if global_set(ports) || !ports.sites.is_multisite()? {
        return Ok(false);
    }
    action(ports, b"revoke_super_admin", user_id)?;
    let admins = site_admins(ports)?;
    let Some(login) = login_of(user_id, ports)? else {
        return Ok(false);
    };
    let mut admins = match admins {
        PhpValue::Array(items) => items,
        _ => {
            return Err(UserError::Type(
                "array_search(): Argument #2 ($haystack) must be of type array".into(),
            ));
        }
    };
    let Some(at) = admins
        .iter()
        .position(|(_, v)| matches!(v, PhpValue::Str(s) if *s == login))
    else {
        return Ok(false);
    };
    admins.remove(at);
    save(ports, admins)?;
    action(ports, b"revoked_super_admin", user_id)?;
    Ok(true)
}
