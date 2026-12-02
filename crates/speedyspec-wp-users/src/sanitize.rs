//! `sanitize_user_field()` (user.php L1929-L2028) and `WP_User`'s back-compat key map (class-wp-user.php
//! L139-L146).

use speedyspec_php_serialize::{PhpKey, PhpValue};
use speedyspec_wp_hooks_contracts::{HookName, HookValue};

use crate::get_data_by::UserReadPorts;
use crate::php::{hook_error, hv, is_numeric, pv, string_of};
use speedyspec_wp_users_contracts::UserError;

/// `(int) $value` on a hook value; an object is `1`.
fn int_value(value: &HookValue) -> HookValue {
    HookValue::Int(pv(value).map_or(1, |v| speedyspec_php_serialize::semantics::to_php_int(&v)))
}

fn escape(
    value: HookValue,
    run: impl FnOnce(&PhpValue) -> Result<PhpValue, UserError>,
) -> Result<HookValue, UserError> {
    match pv(&value) {
        Some(v) => Ok(hv(&run(&v)?)),
        None => Ok(value),
    }
}

/// `sanitize_user_field( $field, $value, $user_id, $context )`, with WordPress's quirks:
/// - `ID` is cast with `(int)` first and again last, so it stays an int through the escapes;
/// - `raw` answers the value, and a value that is neither a string nor numeric answers it unfiltered;
/// - "prefixed" means the name holds `user_` anywhere (`wp_user_level` counts);
/// - `edit` runs `edit_{$field}` or `edit_user_{$field}` with the user id, then `esc_html` for `description` and
///   `esc_attr` otherwise;
/// - `db` runs `pre_{$field}` or `pre_user_{$field}` with the value only;
/// - any other context runs `{$field}` or `user_{$field}` with the user id and context;
/// - `user_url` is `esc_url()`ed, then `attribute` is `esc_attr()`ed and `js` `esc_js()`ed.
pub fn sanitize_user_field(
    field: &PhpValue,
    value: HookValue,
    user_id: &PhpValue,
    context: &PhpValue,
    ports: &UserReadPorts,
) -> Result<HookValue, UserError> {
    let field_name = string_of(field);
    let is_id = matches!(field, PhpValue::Str(s) if s == b"ID");
    let mut value = if is_id { int_value(&value) } else { value };
    let context_is = |name: &[u8]| matches!(context, PhpValue::Str(s) if s == name);
    if context_is(b"raw") {
        return Ok(value);
    }
    let scalar = pv(&value).is_some_and(|v| matches!(v, PhpValue::Str(_)) || is_numeric(&v));
    if !scalar {
        return Ok(value);
    }
    let prefixed = field_name.windows(5).any(|w| w == b"user_");
    let named = |template: &[u8]| -> HookName {
        let mut name = template.to_vec();
        name.extend_from_slice(&field_name);
        crate::php::hook_name(&name)
    };
    let user = hv(user_id);
    if context_is(b"edit") {
        let hook = if prefixed {
            named(b"edit_")
        } else {
            named(b"edit_user_")
        };
        value = ports
            .hooks
            .apply_filters(&hook, value, vec![user])
            .map_err(hook_error)?;
        value = if field_name == b"description" {
            escape(value, |v| ports.formatting.esc_html(v))?
        } else {
            escape(value, |v| ports.formatting.esc_attr(v))?
        };
    } else if context_is(b"db") {
        let hook = if prefixed {
            named(b"pre_")
        } else {
            named(b"pre_user_")
        };
        value = ports
            .hooks
            .apply_filters(&hook, value, vec![])
            .map_err(hook_error)?;
    } else {
        let hook = if prefixed {
            named(b"")
        } else {
            named(b"user_")
        };
        value = ports
            .hooks
            .apply_filters(&hook, value, vec![user, hv(context)])
            .map_err(hook_error)?;
    }
    if field_name == b"user_url" {
        value = escape(value, |v| ports.formatting.esc_url(v))?;
    }
    if context_is(b"attribute") {
        value = escape(value, |v| ports.formatting.esc_attr(v))?;
    } else if context_is(b"js") {
        value = escape(value, |v| ports.formatting.esc_js(v))?;
    }
    if is_id {
        value = int_value(&value);
    }
    Ok(value)
}

/// `WP_User::$back_compat_keys` as the constructor builds it from `$wpdb->prefix` (class-wp-user.php L139-L146).
pub fn back_compat_keys(prefix: &[u8]) -> Vec<(PhpKey, PhpValue)> {
    let with = |a: &[u8], b: &[u8]| [a, b].concat();
    let s = |b: &[u8]| PhpValue::Str(b.to_vec());
    let k = |b: &[u8]| PhpKey::Str(b.to_vec());
    vec![
        (k(b"user_firstname"), s(b"first_name")),
        (k(b"user_lastname"), s(b"last_name")),
        (k(b"user_description"), s(b"description")),
        (k(b"user_level"), s(&with(prefix, b"user_level"))),
        (
            k(&with(prefix, b"usersettings")),
            s(&with(prefix, b"user-settings")),
        ),
        (
            k(&with(prefix, b"usersettingstime")),
            s(&with(prefix, b"user-settings-time")),
        ),
    ]
}
