//! The auto-updates toggle (`wp_admin_toggle_auto_updates()`), for both kinds:
//!
//! - `POST plugins/auto-updates` (operation `ss-admin-api/plugins-auto-updates`,
//!   `WP_REST_Admin_Plugins_Controller::toggle_auto_updates()`): it fires `all_plugins` with the installed plugins.
//! - `POST themes/auto-updates` (plain, `WP_REST_Admin_Themes_Controller::toggle_auto_updates()`): the themes of
//!   `wp_get_themes()`, no hook; the next update's time only for a theme with a pending update.
//!
//! The checks come in this order (R-ORD): the arguments; the signed-in user with `update_plugins` (`update_themes`);
//! the `updates` area (auto-updates on for the kind) and a single site; the path (`validate_file()`, no area), then
//! the `plugins` (`themes`) area. The answer is `{enabled, text, nextUpdate, nextUpdateShown}`, `nextUpdate` through
//! the inline markup kses.
//!
//! Also here, shared with `plugins/bulk`'s auto-update actions: [`check_auto_updates`], [`all_plugins`] and PHP's
//! array functions over the `auto_update_*` site options.

use indexmap::IndexMap;
use speedyspec_admin_contracts::{AdminCall, AdminError, AdminReply, PlainRouteHandler};
use speedyspec_admin_shell::ShellFailure;
use speedyspec_operation_contracts::Value;
use speedyspec_php_serialize::{PhpKey, PhpValue};
use speedyspec_wp_hooks_contracts::{HookValue, Key};
use speedyspec_wp_plugins_contracts::Plugins;
use speedyspec_wp_updates_contracts::ExtensionKind;

use super::guarded::route_error;
use super::plugins::{
    Arg, ArgKind, Given, PREFIX as PLUGIN_PREFIX, answered, check_args, check_plugin,
    option_failed, php_array, string_param,
};
use super::themes::{PREFIX as THEME_PREFIX, check_theme};
use crate::builders::{INLINE_MARKUP, as_map, header};
use crate::{ExtError, ExtensionPorts, ExtensionPortsFactory, check_capability, require};

/// `state`'s schema: `enable` or `disable`, required.
const STATE: Arg = Arg {
    name: "state",
    kind: ArgKind::Enum(&["enable", "disable"]),
    required: true,
};

/// `plugins/auto-updates`' arguments.
const PLUGIN_ARGS: [Arg; 2] = [
    Arg {
        name: "plugin",
        kind: ArgKind::String,
        required: true,
    },
    STATE,
];

/// `themes/auto-updates`' arguments.
const THEME_ARGS: [Arg; 2] = [
    Arg {
        name: "stylesheet",
        kind: ArgKind::String,
        required: true,
    },
    STATE,
];

/// The handler of `ss-admin-api/plugins-auto-updates`.
pub(crate) struct PluginsRoute {
    pub ports: ExtensionPortsFactory,
}

impl PlainRouteHandler for PluginsRoute {
    fn handle(&self, call: &AdminCall) -> Result<AdminReply, AdminError> {
        let ports = (self.ports)();
        Ok(answered(&ports, toggle_plugin(&ports, call)))
    }
}

/// The handler of `ss-admin-api/themes-auto-updates`.
pub(crate) struct ThemesRoute {
    pub ports: ExtensionPortsFactory,
}

impl PlainRouteHandler for ThemesRoute {
    fn handle(&self, call: &AdminCall) -> Result<AdminReply, AdminError> {
        let ports = (self.ports)();
        Ok(answered(&ports, toggle_theme(&ports, call)))
    }
}

/// `WP_REST_Admin_Plugins_Controller::check_auto_updates()`: `update_plugins`, plugin auto-updates on (the `updates`
/// area), and a single site.
pub(crate) fn check_auto_updates(p: &ExtensionPorts, user: Option<u64>) -> Result<(), ExtError> {
    let refused = "Sorry, you are not allowed to manage plugins automatic updates.";
    check_capability(p, user, "update_plugins", &[], refused, "plugin_forbidden")?;
    let auto_updates = require(&p.auto_updates, "updates")?;
    if !auto_updates.enabled_for(ExtensionKind::Plugin) {
        return Err(ExtError::new(
            "auto_updates_forbidden",
            p.helpers.translate(refused, None),
            403,
        ));
    }
    if p.multisite {
        return Err(ExtError::new(
            "auto_updates_network",
            p.helpers.translate(
                "Please connect to your network admin to manage plugins automatic updates.",
                None,
            ),
            403,
        ));
    }
    Ok(())
}

/// `apply_filters( 'all_plugins', get_plugins() )`: the installed plugins by file, as the filter leaves them.
pub(crate) fn all_plugins(
    p: &ExtensionPorts,
    plugins: &dyn Plugins,
) -> Result<IndexMap<String, Value>, ExtError> {
    let installed = plugins
        .all()
        .iter()
        .map(|plugin| (plugin.file.clone(), header(plugin)))
        .collect();
    let all = p
        .hooks
        .apply_filters("all_plugins", &[Value::Map(installed)])
        .map_err(|failure| write_error(PLUGIN_PREFIX, failure))?;
    Ok(as_map(all))
}

/// A hook's failure inside a write: a `wp_die()` as `_wp_admin_die_as_error()` answers it, a throwable as a failed
/// write.
pub(crate) fn write_error(prefix: &str, failure: ShellFailure) -> ExtError {
    match failure {
        ShellFailure::Died { message, status } => ExtError::new(
            &format!("{prefix}_write_died"),
            message,
            if status >= 400 { status } else { 500 },
        ),
        ShellFailure::Thrown { detail } => ExtError::php_exception(detail),
    }
}

/// `auto_updates_permissions_check()` then `toggle_auto_updates()` of the plugins controller.
fn toggle_plugin(p: &ExtensionPorts, call: &AdminCall) -> Given {
    let ready = (|| {
        check_args(p, call, &PLUGIN_ARGS)?;
        check_auto_updates(p, call.user.filter(|u| *u > 0))?;
        let file = string_param(call, "plugin", "");
        check_plugin(p, None, &file, None)?;
        let plugins = require(&p.plugins, "plugins")?.clone();
        Ok((file, plugins))
    })();
    let (file, plugins) = match ready {
        Ok(ready) => ready,
        Err(error) => return Given::Checked(Err(error)),
    };
    let enable = string_param(call, "state", "") == "enable";
    let result = p.writes.run(PLUGIN_PREFIX, true, &mut || {
        let all = all_plugins(p, plugins.as_ref())?;
        let installed: Vec<String> = all.into_keys().collect();
        toggle(p, ExtensionKind::Plugin, &file, enable, &installed)
    });
    let answer = result.map(|mut answer| {
        let next_update = match answer.get("nextUpdate") {
            Some(Value::String(next)) => Value::from(p.helpers.kses(next, &INLINE_MARKUP)),
            _ => Value::Null,
        };
        shown(&mut answer, next_update);
        AdminReply::ok(answer)
    });
    Given::Checked(answer.map_err(|error| route_error(p, error)))
}

/// `auto_updates_permissions_check()` then `toggle_auto_updates()` of the themes controller.
fn toggle_theme(p: &ExtensionPorts, call: &AdminCall) -> Given {
    let ready = (|| {
        check_args(p, call, &THEME_ARGS)?;
        let state = string_param(call, "state", "");
        let refused = if state == "disable" {
            "Sorry, you are not allowed to disable themes automatic updates."
        } else {
            "Sorry, you are not allowed to enable themes automatic updates."
        };
        let user = call.user.filter(|u| *u > 0);
        check_capability(p, user, "update_themes", &[], refused, "theme_forbidden")?;
        let forbidden =
            || ExtError::new("theme_forbidden", p.helpers.translate(refused, None), 403);
        // The 403s come before the areas, as far as they can: a network needs no port.
        if p.multisite {
            return Err(forbidden());
        }
        if !require(&p.auto_updates, "updates")?.enabled_for(ExtensionKind::Theme) {
            return Err(forbidden());
        }
        // The answer reads the update checks: part of the same area.
        let update_checks = require(&p.update_checks, "updates")?.clone();
        let stylesheet = string_param(call, "stylesheet", "");
        check_theme(p, &stylesheet)?;
        let themes = require(&p.themes, "themes")?.clone();
        Ok((state == "enable", stylesheet, themes, update_checks))
    })();
    let (enable, stylesheet, themes, update_checks) = match ready {
        Ok(ready) => ready,
        Err(error) => return Given::Checked(Err(error)),
    };
    let result = p.writes.run(THEME_PREFIX, true, &mut || {
        let installed: Vec<String> = themes.all().into_iter().map(|t| t.stylesheet).collect();
        toggle(p, ExtensionKind::Theme, &stylesheet, enable, &installed)
    });
    let answer = result.map(|mut answer| {
        // As the setting's template: the time is there only for a theme with an update.
        let next_update = match answer.get("nextUpdate") {
            Some(Value::String(next))
                if has_update(update_checks.theme_updates().as_ref(), &stylesheet) =>
            {
                Value::from(p.helpers.kses(next, &INLINE_MARKUP))
            }
            _ => Value::Null,
        };
        shown(&mut answer, next_update);
        AdminReply::ok(answer)
    });
    Given::Checked(answer.map_err(|error| route_error(p, error)))
}

/// Sets `nextUpdate`, and `nextUpdateShown` as `updates.js` shows the time after the toggle: there is one and
/// auto-updates are on.
fn shown(answer: &mut Value, next_update: Value) {
    let enabled = matches!(answer.get("enabled"), Some(Value::Bool(true)));
    let is_shown = !matches!(next_update, Value::Null) && enabled;
    if let Value::Map(map) = answer {
        map.insert("nextUpdate".into(), next_update);
        map.insert("nextUpdateShown".into(), Value::Bool(is_shown));
    }
}

/// `isset( get_site_transient( 'update_themes' )->response[ $stylesheet ] )`.
fn has_update(transient: Option<&PhpValue>, stylesheet: &str) -> bool {
    let entries = |value: &PhpValue| match value {
        PhpValue::Array(entries)
        | PhpValue::Object {
            properties: entries,
            ..
        } => Some(entries.clone()),
        _ => None,
    };
    let key_is = |key: &PhpKey, name: &str| match key {
        PhpKey::Str(bytes) => bytes.as_slice() == name.as_bytes(),
        PhpKey::Int(i) => i.to_string() == name,
    };
    transient
        .and_then(entries)
        .and_then(|props| props.into_iter().find(|(k, _)| key_is(k, "response")))
        .and_then(|(_, response)| entries(&response))
        .is_some_and(|response| {
            response
                .iter()
                .any(|(k, v)| key_is(k, stylesheet) && !matches!(v, PhpValue::Null))
        })
}

/// `wp_admin_toggle_auto_updates( $type, $asset, $enable )` inside the write, `all` being the kind's items (its
/// capability already checked by the route): the item must be one of them; then the site option
/// (`auto_update_plugins`, `auto_update_themes`) with the item added (`$items[] = $asset`, `array_unique()`) or
/// removed (`array_diff()`), the items no longer installed left out (`array_intersect()`), stored. The answer's
/// `nextUpdate` is `wp_get_auto_update_message()` when enabled, else `null`.
fn toggle(
    p: &ExtensionPorts,
    kind: ExtensionKind,
    asset: &str,
    enable: bool,
    all: &[String],
) -> Result<Value, ExtError> {
    if !all.iter().any(|item| item == asset) {
        return Err(ExtError::new(
            "auto_updates_invalid",
            p.helpers
                .translate("Invalid data. The item does not exist.", None),
            400,
        ));
    }
    let option = match kind {
        ExtensionKind::Plugin => "auto_update_plugins",
        ExtensionKind::Theme => "auto_update_themes",
    };
    let stored = p
        .network_options
        .get_network_option(None, option, Some(HookValue::Array(Vec::new())))
        .map(php_array)
        .map_err(option_failed)?;
    let updated = if enable {
        array_unique(array_push(stored, asset))
    } else {
        array_diff(&stored, &[asset.to_owned()])
    };
    let kept = array_intersect(updated, all);
    p.network_options
        .update_network_option(None, option, HookValue::Array(kept))
        .map_err(option_failed)?;
    let text = if enable {
        "Disable auto-updates"
    } else {
        "Enable auto-updates"
    };
    let next_update = match (enable, &p.auto_updates) {
        (true, Some(auto_updates)) => Value::from(auto_updates.message(kind)),
        _ => Value::Null,
    };
    Ok(Value::map([
        ("enabled", Value::Bool(enable)),
        ("text", Value::from(p.helpers.translate(text, None))),
        ("nextUpdate", next_update),
    ]))
}

/// `$items[] = $value`: the next integer key (one past the largest, else `0`).
fn array_push(mut items: Vec<(Key, HookValue)>, value: &str) -> Vec<(Key, HookValue)> {
    let next = items
        .iter()
        .filter_map(|(key, _)| match key {
            Key::Int(i) => Some(*i + 1),
            Key::Str(_) => None,
        })
        .max()
        .unwrap_or(0);
    items.push((Key::Int(next), HookValue::Str(value.to_owned())));
    items
}

/// `array_intersect( $items, $names )`: the items whose value (as a string) is one of `names`, with their keys.
pub(crate) fn array_intersect(
    items: Vec<(Key, HookValue)>,
    names: &[String],
) -> Vec<(Key, HookValue)> {
    items
        .into_iter()
        .filter(|(_, value)| names.contains(&php_string(value)))
        .collect()
}

/// `(string) $value` of an array item.
pub(crate) fn php_string(value: &HookValue) -> String {
    match value {
        HookValue::Str(s) => s.clone(),
        HookValue::Int(i) => i.to_string(),
        HookValue::Float(f) => crate::value::float_string(*f),
        HookValue::Bool(true) => "1".into(),
        HookValue::Bool(false) | HookValue::Null => String::new(),
        HookValue::Bytes(bytes) => String::from_utf8_lossy(bytes).into_owned(),
        HookValue::Array(_) => "Array".into(),
        // An object: never a plugin file.
        HookValue::Opaque(_) => String::new(),
    }
}

/// `array_merge( $stored, $names )`: integer keys renumbered, a string key keeping its place with the later value.
pub(crate) fn array_merge(stored: &[(Key, HookValue)], names: &[String]) -> Vec<(Key, HookValue)> {
    let mut merged: Vec<(Key, HookValue)> = Vec::with_capacity(stored.len() + names.len());
    let mut next = 0;
    let items = stored.iter().cloned().chain(
        names
            .iter()
            .map(|n| (Key::Int(0), HookValue::Str(n.clone()))),
    );
    for (key, value) in items {
        match key {
            Key::Int(_) => {
                merged.push((Key::Int(next), value));
                next += 1;
            }
            Key::Str(name) => match merged
                .iter_mut()
                .find(|(k, _)| *k == Key::Str(name.clone()))
            {
                Some(entry) => entry.1 = value,
                None => merged.push((Key::Str(name), value)),
            },
        }
    }
    merged
}

/// `array_unique()`: the first of each value (compared as strings) kept, with its key.
pub(crate) fn array_unique(items: Vec<(Key, HookValue)>) -> Vec<(Key, HookValue)> {
    let mut seen: Vec<String> = Vec::with_capacity(items.len());
    items
        .into_iter()
        .filter(|(_, value)| {
            let text = php_string(value);
            let first = !seen.contains(&text);
            seen.push(text);
            first
        })
        .collect()
}

/// `array_diff( $stored, $names )`: the items whose value (as a string) is not one of `names`, with their keys.
pub(crate) fn array_diff(stored: &[(Key, HookValue)], names: &[String]) -> Vec<(Key, HookValue)> {
    stored
        .iter()
        .filter(|(_, value)| !names.contains(&php_string(value)))
        .cloned()
        .collect()
}

/// `$a == $b` for two arrays of names: the same keys with the same values, in any order.
pub(crate) fn loosely_equal(a: &[(Key, HookValue)], b: &[(Key, HookValue)]) -> bool {
    a.len() == b.len()
        && a.iter().all(|(key, value)| {
            b.iter()
                .any(|(other, theirs)| other == key && php_string(theirs) == php_string(value))
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn names(items: &[(Key, HookValue)]) -> Vec<(Key, String)> {
        items
            .iter()
            .map(|(k, v)| (k.clone(), php_string(v)))
            .collect()
    }

    fn list(items: &[(i64, &str)]) -> Vec<(Key, HookValue)> {
        items
            .iter()
            .map(|(k, v)| (Key::Int(*k), HookValue::Str((*v).to_owned())))
            .collect()
    }

    #[test]
    fn merge_unique_diff_as_php() {
        let stored = list(&[(3, "a"), (7, "b")]);
        let merged = array_unique(array_merge(&stored, &["b".into(), "c".into()]));
        assert_eq!(
            names(&merged),
            vec![
                (Key::Int(0), "a".into()),
                (Key::Int(1), "b".into()),
                (Key::Int(3), "c".into())
            ]
        );
        assert_eq!(
            names(&array_diff(&stored, &["a".into()])),
            vec![(Key::Int(7), "b".into())]
        );
        assert!(loosely_equal(
            &list(&[(0, "a"), (1, "b")]),
            &list(&[(1, "b"), (0, "a")])
        ));
        assert!(!loosely_equal(
            &list(&[(0, "a"), (1, "b")]),
            &list(&[(0, "b"), (1, "a")])
        ));
    }

    #[test]
    fn push_and_intersect_as_php() {
        let pushed = array_push(list(&[(3, "a"), (7, "b")]), "c");
        assert_eq!(names(&pushed)[2], (Key::Int(8), "c".into()));
        assert_eq!(
            names(&array_push(Vec::new(), "a")),
            vec![(Key::Int(0), "a".into())]
        );
        assert_eq!(
            names(&array_intersect(pushed, &["c".into(), "a".into()])),
            vec![(Key::Int(3), "a".into()), (Key::Int(8), "c".into())]
        );
    }

    #[test]
    fn a_pending_update_is_a_set_response_entry() {
        let transient = PhpValue::Object {
            class: "stdClass".into(),
            properties: vec![(
                PhpKey::Str(b"response".to_vec()),
                PhpValue::Array(vec![
                    (PhpKey::Str(b"one".to_vec()), PhpValue::Bool(true)),
                    (PhpKey::Str(b"two".to_vec()), PhpValue::Null),
                ]),
            )],
        };
        assert!(has_update(Some(&transient), "one"));
        assert!(!has_update(Some(&transient), "two"));
        assert!(!has_update(Some(&transient), "three"));
        assert!(!has_update(None, "one"));
    }
}
