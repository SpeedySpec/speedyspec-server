//! `WP_User`'s role and capability methods as pure steps on a [`UserState`] (class-wp-user.php L509-L760). The
//! caller does the PHP dispatch (`$this->get_role_caps()` and the rest may be overridden), the meta writes and the
//! actions, in the order each step's doc names.

use speedyspec_php_serialize::semantics::{is_empty, to_php_string};
use speedyspec_php_serialize::{PhpKey, PhpValue};
use speedyspec_wp_users_contracts::{UserError, UserState};

use crate::php::{is_numeric, numeric_string};
use crate::values::{isset, key_of, set, unset};

/// `===` between two PHP values: the same type and the same value.
fn identical(a: &PhpValue, b: &PhpValue) -> bool {
    match (a, b) {
        (PhpValue::Float(x), PhpValue::Float(y)) => x == y,
        _ => std::mem::discriminant(a) == std::mem::discriminant(b) && a == b,
    }
}

/// `(array) $value`'s values.
fn as_list(value: &PhpValue) -> Vec<PhpValue> {
    match value {
        PhpValue::Array(items) => items.iter().map(|(_, v)| v.clone()).collect(),
        PhpValue::Null => Vec::new(),
        other => vec![other.clone()],
    }
}

/// `in_array( $value, $array, true )`.
fn in_array(value: &PhpValue, array: &PhpValue) -> bool {
    matches!(array, PhpValue::Array(items) if items.iter().any(|(_, v)| identical(v, value)))
}

/// `array_merge( (array) $a, (array) $b )`.
fn merge(a: &PhpValue, b: &PhpValue) -> PhpValue {
    let array = |v: &PhpValue| match v {
        PhpValue::Array(items) => items.clone(),
        PhpValue::Null => Vec::new(),
        other => vec![(PhpKey::Int(0), other.clone())],
    };
    PhpValue::Array(speedyspec_php_serialize::semantics::array_merge(
        array(a),
        array(b),
    ))
}

/// `get_role_caps()` after any site switch (L522-L548): when `caps` is an array, `roles` becomes the keys that are
/// roles (otherwise the old `roles` stay); `allcaps` is each role's capabilities merged, then `caps` merged over
/// them. A role `is_role()` names but whose object is gone (PHP reads a property of `null`, with a warning) adds
/// nothing. Answers `allcaps`.
pub fn role_caps(
    state: &mut UserState,
    is_role: &mut dyn FnMut(&PhpKey) -> Result<bool, UserError>,
    role_capabilities: &mut dyn FnMut(&PhpValue) -> Result<Option<PhpValue>, UserError>,
) -> Result<PhpValue, UserError> {
    if let PhpValue::Array(caps) = &state.caps {
        let mut roles = Vec::new();
        for (key, _) in caps {
            if is_role(key)? {
                let value = match key {
                    PhpKey::Int(i) => PhpValue::Int(*i),
                    PhpKey::Str(s) => PhpValue::Str(s.clone()),
                };
                roles.push((PhpKey::Int(roles.len() as i64), value));
            }
        }
        state.roles = PhpValue::Array(roles);
    }
    let mut allcaps = PhpValue::Array(Vec::new());
    for role in as_list(&state.roles) {
        let capabilities = role_capabilities(&role)?.unwrap_or(PhpValue::Null);
        allcaps = merge(&allcaps, &capabilities);
    }
    state.allcaps = merge(&allcaps, &state.caps);
    Ok(state.allcaps.clone())
}

/// `add_role( $role )` (L567-L593) up to its write: `false` for an empty role or one the user has; otherwise
/// `caps[ $role ] = true` and `true`, after which the caller writes `{cap_key}`, runs `get_role_caps()` and
/// `update_user_level_from_caps()`, and fires `add_user_role`.
pub fn add_role_change(state: &mut UserState, role: &PhpValue) -> bool {
    if is_empty(role) || in_array(role, &state.roles) {
        return false;
    }
    set(&mut state.caps, key_of(role), PhpValue::Bool(true));
    true
}

/// `remove_role( $role )` (L603-L623) up to its write: `false` unless the user has the role; otherwise the cap is
/// unset and `true`, after which the caller writes, recomputes and fires `remove_user_role`.
pub fn remove_role_change(state: &mut UserState, role: &PhpValue) -> bool {
    if !in_array(role, &state.roles) {
        return false;
    }
    unset(&mut state.caps, &key_of(role));
    true
}

/// `add_cap( $cap, $grant )` (L725-L731) up to its write: `caps[ $cap ] = $grant`.
pub fn add_cap_change(state: &mut UserState, cap: &PhpValue, grant: PhpValue) {
    set(&mut state.caps, key_of(cap), grant);
}

/// `remove_cap( $cap )` (L740-L748) up to its write: `false` when `caps[ $cap ]` isn't set; otherwise it is unset.
pub fn remove_cap_change(state: &mut UserState, cap: &PhpValue) -> bool {
    let key = key_of(cap);
    if !isset(&state.caps, &key) {
        return false;
    }
    unset(&mut state.caps, &key);
    true
}

/// `set_role( $role )` up to its write (L634-L653): `None` when the user has exactly one role and it is `$role`
/// (strictly); otherwise every old role is unset from `caps`, `$role` set (or nothing for an empty role), `roles`
/// becomes `array( $role => true )` or `array()`, and the old roles are answered.
pub fn set_role_start(state: &mut UserState, role: &PhpValue) -> Option<PhpValue> {
    let roles = as_list(&state.roles);
    if roles.len() == 1 && identical(&roles[0], role) {
        return None;
    }
    for old in &roles {
        unset(&mut state.caps, &key_of(old));
    }
    let old_roles = state.roles.clone();
    if is_empty(role) {
        state.roles = PhpValue::Array(Vec::new());
    } else {
        set(&mut state.caps, key_of(role), PhpValue::Bool(true));
        state.roles = PhpValue::Array(vec![(key_of(role), PhpValue::Bool(true))]);
    }
    Some(old_roles)
}

/// The actions `set_role()` fires after its write (L655-L683).
#[derive(Debug, Clone, PartialEq)]
pub struct SetRoleActions {
    /// `remove_user_role` for each old role that is truthy and not `$role`, in order.
    pub removed: Vec<PhpValue>,
    /// Whether `add_user_role` fires: `$role` is truthy and wasn't an old role.
    pub added: bool,
}

/// The actions `set_role()` fires; `set_user_role` always fires after them.
pub fn set_role_actions(old_roles: &PhpValue, role: &PhpValue) -> SetRoleActions {
    let removed = as_list(old_roles)
        .into_iter()
        .filter(|old| !is_empty(old) && !identical(old, role))
        .collect();
    let added = !is_empty(role) && !in_array(role, old_roles);
    SetRoleActions { removed, added }
}

/// PHP 8's `max( $a, $b )` for the values `level_reduction()` sees: numbers compare numerically, a non-numeric
/// string with a number as strings.
fn php_max(a: &PhpValue, b: &PhpValue) -> PhpValue {
    let number = |v: &PhpValue| match v {
        PhpValue::Int(i) => Some(*i as f64),
        PhpValue::Float(f) => Some(*f),
        PhpValue::Bool(x) => Some(f64::from(u8::from(*x))),
        PhpValue::Null => Some(0.0),
        PhpValue::Str(s) if numeric_string(s) => std::str::from_utf8(s)
            .ok()
            .and_then(|t| t.trim().parse::<f64>().ok()),
        _ => None,
    };
    let greater = match (number(a), number(b)) {
        (Some(x), Some(y)) => y > x,
        _ => to_php_string(b) > to_php_string(a),
    };
    if greater { b.clone() } else { a.clone() }
}

/// `level_reduction( $max, $item )` (L688-L696): `/^level_(10|[0-9])$/i` (where `$` also matches before a final
/// newline), then `max( $max, $level )`; any other item answers `$max`.
pub fn level_reduction(max: &PhpValue, item: &PhpValue) -> PhpValue {
    let text = to_php_string(item);
    let body = text.strip_suffix(b"\n").unwrap_or(&text);
    let level = body
        .get(..6)
        .filter(|p| p.eq_ignore_ascii_case(b"level_"))
        .map(|_| &body[6..])
        .and_then(|digits| match digits {
            b"10" => Some(10),
            [d] if d.is_ascii_digit() => Some(i64::from(d - b'0')),
            _ => None,
        });
    match level {
        Some(level) => php_max(max, &PhpValue::Int(level)),
        None => max.clone(),
    }
}

/// `is_numeric( $site_id ) && $site_id > 0`, as `user_can_for_site()` checks it (capabilities.php).
pub fn valid_site_id(site: &PhpValue) -> bool {
    if !is_numeric(site) {
        return false;
    }
    match site {
        PhpValue::Int(i) => *i > 0,
        PhpValue::Float(f) => *f > 0.0,
        PhpValue::Str(s) => std::str::from_utf8(s)
            .ok()
            .and_then(|t| t.trim().parse::<f64>().ok())
            .is_some_and(|n| n > 0.0),
        _ => false,
    }
}
