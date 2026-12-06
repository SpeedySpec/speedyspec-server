//! The referer checks (pluggable.php, WordPress 7.2-RC2): `check_admin_referer()` (L1380-L1406) and
//! `check_ajax_referer()` (L1427-L1464), in RC2's order.
//!
//! The nonce is verified through the `wp_verify_nonce()` port, so a PHP rebinding is honoured, and a failed check
//! ends the request through the [`Die`](speedyspec_wp_users_contracts::Die) port.

use speedyspec_php_serialize::PhpValue;
use speedyspec_php_serialize::semantics::{is_empty, to_php_string};
use speedyspec_wp_hooks_contracts::{HookName, HookValue};
use speedyspec_wp_users_contracts::UserError;

use super::KeyPorts;
use super::salt::cache_slot;
use crate::php::{hook_error, hv, pv, truthy};

/// The `_doing_it_wrong()` message for a check without an action.
const SPECIFY: &str = "You should specify an action to be verified by using the first parameter.";

/// PHP's `E_DEPRECATED`.
const E_DEPRECATED: i64 = 8192;

/// `check_admin_referer( $action, $query_arg )`: the nonce in `$_REQUEST[ $query_arg ]`, verified, then the
/// `check_admin_referer` action. A failure calls `wp_nonce_ays( $action )` and `die()`, unless `$action` is the
/// int `-1` and the lowercased referer starts with the lowercased `admin_url()`.
pub fn check_admin_referer(
    action: &PhpValue,
    query_arg: &PhpValue,
    ports: &KeyPorts,
) -> Result<PhpValue, UserError> {
    let unnamed = is_minus_one(action);
    if unnamed {
        doing_it_wrong("check_admin_referer", "3.2.0", ports)?;
    }

    let adminurl = strtolower(&ports.redirects.admin_url()?, ports)?;
    let referer = strtolower(&ports.redirects.referer()?, ports)?;
    // isset( $_REQUEST[ $query_arg ] ) ? wp_verify_nonce( $_REQUEST[ $query_arg ], $action ) : false
    let result = match request(query_arg, ports)? {
        Some(nonce) => ports.verifier.wp_verify_nonce(&hv(&nonce), &hv(action))?,
        None => HookValue::Bool(false),
    };

    ports
        .hooks
        .do_action(
            &HookName::from("check_admin_referer"),
            vec![hv(action), result.clone()],
        )
        .map_err(hook_error)?;

    if !truthy(&result) && !(unnamed && referer.starts_with(&adminurl)) {
        ports.stops.nonce_ays(&hv(action))?;
        // die(), whose status defaults to 0.
        ports.stops.die(&PhpValue::Int(0))?;
    }
    answer(&result)
}

/// `check_ajax_referer( $action, $query_arg, $stop )`: the nonce from `$query_arg` (when it is truthy and set),
/// else `_ajax_nonce`, else `_wpnonce`, else `''`, verified, then the `check_ajax_referer` action. A `false`
/// result with `$stop` ends the request: `wp_die( -1, 403 )` during Ajax, else `die( '-1' )`.
pub fn check_ajax_referer(
    action: &PhpValue,
    query_arg: &PhpValue,
    stop: &PhpValue,
    ports: &KeyPorts,
) -> Result<PhpValue, UserError> {
    if is_minus_one(action) {
        doing_it_wrong("check_ajax_referer", "4.7.0", ports)?;
    }

    let mut nonce = None;
    if !is_empty(query_arg) {
        nonce = request(query_arg, ports)?;
    }
    for fallback in ["_ajax_nonce", "_wpnonce"] {
        if nonce.is_none() {
            nonce = request(&PhpValue::Str(fallback.into()), ports)?;
        }
    }
    let nonce = nonce.unwrap_or(PhpValue::Str(Vec::new()));

    let result = ports.verifier.wp_verify_nonce(&hv(&nonce), &hv(action))?;

    ports
        .hooks
        .do_action(
            &HookName::from("check_ajax_referer"),
            vec![hv(action), result.clone()],
        )
        .map_err(hook_error)?;

    // if ( $stop && false === $result )
    if !is_empty(stop) && matches!(pv(&result), Some(PhpValue::Bool(false))) {
        if ports.stops.doing_ajax()? {
            ports.stops.wp_die(&PhpValue::Int(-1), 403)?;
        } else {
            ports.stops.die(&PhpValue::Str(b"-1".to_vec()))?;
        }
    }
    answer(&result)
}

/// `-1 === $action`: only the int.
fn is_minus_one(action: &PhpValue) -> bool {
    matches!(action, PhpValue::Int(-1))
}

/// `_doing_it_wrong( __FUNCTION__, __( '…' ), $version )`.
fn doing_it_wrong(function: &str, version: &str, ports: &KeyPorts) -> Result<(), UserError> {
    let message = ports.translator.translate(SPECIFY, None)?;
    ports.notices.doing_it_wrong(function, &message, version)
}

/// `isset( $_REQUEST[ $key ] ) ? $_REQUEST[ $key ] : null`, with PHP's offset rules (an array or object key is a
/// `TypeError`).
fn request(key: &PhpValue, ports: &KeyPorts) -> Result<Option<PhpValue>, UserError> {
    let key = cache_slot(key)?;
    Ok(ports
        .request
        .request(&String::from_utf8_lossy(&key))?
        .filter(|value| !matches!(value, PhpValue::Null)))
}

/// `strtolower( $value )` without `strict_types`: ASCII only (PHP 8.2+), a scalar coerced, `null` as `''` with
/// PHP's deprecation, and an array or object PHP's `TypeError`.
fn strtolower(value: &PhpValue, ports: &KeyPorts) -> Result<Vec<u8>, UserError> {
    let text = match value {
        PhpValue::Null => {
            ports.notices.trigger_error(
                "",
                "strtolower(): Passing null to parameter #1 ($string) of type string is deprecated",
                E_DEPRECATED,
            )?;
            Vec::new()
        }
        PhpValue::Array(_) => {
            return Err(UserError::Type(
                "strtolower(): Argument #1 ($string) must be of type string, array given".into(),
            ));
        }
        PhpValue::Object { class, .. }
        | PhpValue::Custom { class, .. }
        | PhpValue::Enum { class, .. } => {
            return Err(UserError::Type(format!(
                "strtolower(): Argument #1 ($string) must be of type string, {class} given"
            )));
        }
        other => to_php_string(other),
    };
    Ok(text.to_ascii_lowercase())
}

/// The verifier's answer as the check returns it.
fn answer(result: &HookValue) -> Result<PhpValue, UserError> {
    pv(result).ok_or_else(|| {
        UserError::Hook(
            "wp_verify_nonce() answered a live object, which the Rust referer checks can't return"
                .into(),
        )
    })
}
