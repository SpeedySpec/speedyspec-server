//! The capabilities that gate the write functions, and the `map_meta_cap` filter that grants them.
//!
//! The [proposal](https://make.wordpress.org/core/2026/08/25/proposal-a-secrets-api-for-wordpress-7-2/)
//! ([Trac #66187](https://core.trac.wordpress.org/ticket/66187)) gates secrets behind capabilities. SpeedySpec names
//! them `speedyspec_manage_secrets` and `speedyspec_manage_network_secrets`, maps them through `map_meta_cap` (no
//! role is edited in the database), and checks them on writes only: reads are open, as `get_option()` is.

use speedyspec_hooks::{Key, Value};
use speedyspec_secrets_contracts::SecretsError;
use speedyspec_wp_hooks::WpHookApi;
use speedyspec_wp_hooks_contracts::{Callback, HookError, HookName};

use crate::adapters::{call_function, exists, truthy};

/// Set, delete and import a site's secrets: administrators on a single site, super admins on a multisite.
pub const MANAGE_SECRETS: &str = "speedyspec_manage_secrets";
/// Set and delete a network's secrets: super admins.
pub const MANAGE_NETWORK_SECRETS: &str = "speedyspec_manage_network_secrets";

/// The filter's callback id, so adding it again each request replaces it.
const CALLBACK_ID: &str = "SpeedySpec\\Secrets\\map_meta_cap";

/// `current_user_can( $capability )` for a write: [`SecretsError::Denied`] when the user lacks it, or when
/// `current_user_can()` is not declared (no user system: fail closed). An exception it throws travels whole.
pub(crate) fn require(network: bool) -> Result<(), SecretsError> {
    let capability = if network {
        MANAGE_NETWORK_SECRETS
    } else {
        MANAGE_SECRETS
    };
    if !exists("current_user_can") {
        return Err(SecretsError::Denied);
    }
    if truthy(&call_function(
        "current_user_can",
        &[Value::Str(capability.into())],
    )?) {
        Ok(())
    } else {
        Err(SecretsError::Denied)
    }
}

/// Adds the `map_meta_cap` filter.
pub(crate) fn add_filter(hooks: &WpHookApi) -> Result<bool, HookError> {
    hooks.add_filter(
        &HookName::from("map_meta_cap"),
        Callback::rust(CALLBACK_ID, map_meta_cap),
        &Value::Int(10),
        3,
    )
}

/// A PHP predicate over the user, `false` while it is not declared.
fn ask(name: &str, args: &[Value]) -> Result<bool, HookError> {
    if !exists(name) {
        return Ok(false);
    }
    match call_function(name, args) {
        Ok(value) => Ok(truthy(&value)),
        Err(SecretsError::Hook(err)) => Err(err),
        Err(other) => Err(HookError::message(other.to_string())),
    }
}

fn caps(names: &[&str]) -> Value {
    Value::Array(
        names
            .iter()
            .enumerate()
            .map(|(i, name)| (Key::Int(i as i64), Value::Str((*name).into())))
            .collect(),
    )
}

/// `map_meta_cap( $caps, $cap, $user_id )`:
///
/// | Capability | Single site | Multisite |
/// |---|---|---|
/// | `speedyspec_manage_secrets` | `manage_options` | super admins only (`is_super_admin()`) |
/// | `speedyspec_manage_network_secrets` | super admins (`is_super_admin()`, administrators there) | `manage_network_options` |
///
/// Any other capability passes through unchanged.
fn map_meta_cap(args: &[Value]) -> Result<Value, HookError> {
    let given = args.first().cloned().unwrap_or(Value::Null);
    let capability = match args.get(1).map(|v| v.read().into_owned()) {
        Some(Value::Str(cap)) => cap,
        _ => return Ok(given),
    };
    if capability != MANAGE_SECRETS && capability != MANAGE_NETWORK_SECRETS {
        return Ok(given);
    }
    let user = args.get(2).cloned().unwrap_or(Value::Int(0));
    let multisite = ask("is_multisite", &[])?;
    Ok(match (capability == MANAGE_SECRETS, multisite) {
        (true, false) => caps(&["manage_options"]),
        (false, true) => caps(&["manage_network_options"]),
        // A site's secrets on a multisite, and the network's on a single site: super admins.
        _ if ask("is_super_admin", &[user])? => caps(&["manage_options"]),
        _ => caps(&["do_not_allow"]),
    })
}
