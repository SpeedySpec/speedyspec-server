//! `POST plugins/bulk` (operation `ss-admin-api/plugins-bulk`): a bulk action of the Plugins list, as `plugins.php`
//! runs it (`WP_REST_Admin_Plugins_Controller::bulk_items()`), answering where to go.
//!
//! - `activate-selected` (`wp_admin_activate_selected_plugins()`): each plugin activated under the guard
//!   ([`GuardContext::ActivateSelected`]); a fatal error stops there, the plugins before it active.
//! - `deactivate-selected` (`wp_admin_deactivate_selected_plugins()`): the deactivation hooks under the guard.
//! - `enable-auto-update-selected`, `disable-auto-update-selected` (`wp_admin_bulk_plugin_auto_updates()`): the
//!   `auto_update_plugins` site option, intersected with `all_plugins`.
//! - `update-selected`, `delete-selected`: refused (400); the page runs them per plugin.
//! - Any other action: the plugins' `handle_bulk_actions-plugins` handlers, each isolated, in phase 2's classic
//!   `plugins` screen (R8, through [`crate::BulkActions`]); a handler's redirect is the answer.
//!
//! The checks come in this order (R-ORD): the arguments; the signed-in user with `activate_plugins`, then a core
//! action's capability (for the auto-updates, the `updates` area tells whether they are on); every path
//! (`validate_file()`, then `validate_plugin()` in the `plugins` area); then the `screen` area, only for a plugin's
//! action that runs.

use std::cell::{Cell, RefCell};
use std::collections::BTreeMap;

use speedyspec_admin::redirect_target;
use speedyspec_admin_contracts::{
    AdminCall, AdminError, AdminReply, PlainRouteHandler, ScreenEntry,
};
use speedyspec_operation_contracts::Value;
use speedyspec_wp_hooks_contracts::{HookValue, Key};
use speedyspec_wp_plugins_contracts::PluginFile;
use speedyspec_wp_updates_contracts::ExtensionKind;

use super::guarded::{EXITED, GuardedRun, exit_answer_without_fatal, route_error};
use super::plugins::{
    Arg, ArgKind, Given, PREFIX, answered, check_args, check_path, check_screen,
    deactivate_guarded, fatal_error, forget_recently_activated, list_param, list_target, location,
    option_failed, param, php_array, plugin_error, remember_deactivated, string_param,
    valid_plugin,
};
use crate::builders::{add_query_arg, as_map, header};
use crate::{
    BulkOutcome, ExtError, ExtensionPorts, ExtensionPortsFactory, GuardContext, check_capability,
    list_query, plugin_list_location, require,
};

/// The handler of `ss-admin-api/plugins-bulk`.
pub(crate) struct BulkRoute {
    pub ports: ExtensionPortsFactory,
}

impl PlainRouteHandler for BulkRoute {
    fn handle(&self, call: &AdminCall) -> Result<AdminReply, AdminError> {
        let ports = (self.ports)();
        Ok(answered(&ports, bulk_items(&ports, call)))
    }
}

/// `plugins/bulk`'s arguments.
const BULK_ARGS: [Arg; 3] = [
    Arg {
        name: "action",
        kind: ArgKind::String,
        required: true,
    },
    Arg {
        name: "plugins",
        kind: ArgKind::StringList,
        required: false,
    },
    Arg {
        name: "list",
        kind: ArgKind::Object,
        required: false,
    },
];

/// `wp_admin_is_bulk_action()`: the select's placeholder (`-1`) and an empty action are none.
fn is_bulk_action(action: &str) -> bool {
    !action.is_empty() && action != "-1"
}

/// `bulk_permissions_check()` then `bulk_items()`.
fn bulk_items(p: &ExtensionPorts, call: &AdminCall) -> Given {
    let ready = (|| {
        check_args(p, call, &BULK_ARGS)?;
        let user = call.user.filter(|u| *u > 0);
        check_screen(p, user)?;
        let action = string_param(call, "action", "");
        match action.as_str() {
            "activate-selected" => check_capability(
                p,
                user,
                "activate_plugins",
                &[],
                "Sorry, you are not allowed to activate plugins for this site.",
                "plugin_forbidden",
            )?,
            "deactivate-selected" => check_capability(
                p,
                user,
                "deactivate_plugins",
                &[],
                "Sorry, you are not allowed to deactivate plugins for this site.",
                "plugin_forbidden",
            )?,
            "enable-auto-update-selected" | "disable-auto-update-selected" => {
                check_auto_updates(p, user)?;
            }
            _ => {}
        }
        let files = list_param(call, "plugins");
        let valid = valid_plugins(p, &files)?;
        Ok((user, action, files, valid))
    })();
    let (user, action, files, valid) = match ready {
        Ok(checked) => checked,
        Err(error) => return Given::Checked(Err(error)),
    };
    let list = list_query(param(call, "list"));
    match action.as_str() {
        "update-selected" | "delete-selected" => Given::Checked(Err(ExtError::new(
            "plugin_bulk_per_plugin",
            p.helpers
                .translate("Invalid parameter(s): %s", None)
                .replacen("%s", "action", 1),
            400,
        ))),
        "activate-selected" => activate_selected(p, user, &valid, &list),
        "deactivate-selected" => deactivate_selected(p, user, &valid, &list),
        "enable-auto-update-selected" => auto_updates(p, &valid, true, &list),
        "disable-auto-update-selected" => auto_updates(p, &valid, false, &list),
        action => plugins_action(p, action, &files, &list),
    }
}

/// `check_auto_updates()`: `update_plugins`, plugin auto-updates on (the `updates` area), and a single site.
fn check_auto_updates(p: &ExtensionPorts, user: Option<u64>) -> Result<(), ExtError> {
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

/// `_wp_admin_valid_plugins()`: every file checked (`validate_file()`, then `validate_plugin()`, which needs the
/// `plugins` area), the first error answered with status 400.
fn valid_plugins(p: &ExtensionPorts, files: &[String]) -> Result<Vec<PluginFile>, ExtError> {
    files
        .iter()
        .map(|file| {
            check_path(p, None, file, None)?;
            valid_plugin(p, file)
        })
        .collect()
}

/// `wp_admin_activate_selected_plugins( $plugins, $list )` under the guard, answering the target of where it goes.
fn activate_selected(
    p: &ExtensionPorts,
    user: Option<u64>,
    files: &[PluginFile],
    list: &BTreeMap<String, String>,
) -> Given {
    let h = p.helpers.as_ref();
    let list_location = plugin_list_location(h, list, &[]);
    if files.is_empty() {
        return Given::Checked(Ok(list_target(p, &list_location)));
    }
    let plugins = match require(&p.plugins, "plugins") {
        Ok(plugins) => plugins.clone(),
        Err(error) => return Given::Checked(Err(error.into())),
    };
    // The last plugin's run: its answers are the write's.
    let last: RefCell<Option<GuardedRun>> = RefCell::new(None);
    let result = p.writes.run(PREFIX, true, &mut || {
        // As classic: an active plugin, a network-only one on a network, and one the user may not activate are
        // skipped.
        let selected: Vec<&PluginFile> = files
            .iter()
            .filter(|file| {
                !(plugins.is_active(file) || (p.multisite && plugins.is_network_only(file)))
                    && p.identity
                        .can(user, "activate_plugin", &[Value::from(file.as_str())])
            })
            .collect();
        if selected.is_empty() {
            return Ok(Value::from(list_location.as_str()));
        }
        for file in &selected {
            let fatal = fatal_error(p, file.as_str(), list, GuardContext::ActivateSelected);
            let run = GuardedRun::new(
                p,
                GuardContext::ActivateSelected,
                fatal,
                list_location.clone(),
                &list_location,
                h.admin_url(),
            );
            let activated = run.code(&mut || {
                plugins
                    .activate(file, false)
                    .map(|()| Value::Null)
                    .map_err(plugin_error)
            });
            let exited = run.exited();
            *last.borrow_mut() = Some(run);
            match activated {
                // A fatal error stops the selection; the plugins before it stay active. A thrown exception ends
                // the write. Any other error is ignored, as classic ignores it.
                Err(error)
                    if exited || error.code == "plugin_activation_fatal" || error.is_thrown() =>
                {
                    return Err(error);
                }
                _ => {}
            }
        }
        let tried: Vec<&str> = selected.iter().map(|file| file.as_str()).collect();
        forget_recently_activated(p, &tried)?;
        Ok(Value::from(plugin_list_location(
            h,
            list,
            &[("activate-multi", "true")],
        )))
    });
    match last.into_inner() {
        Some(run) if run.exited() => Given::Guarded(run.answer(result)),
        Some(run) => {
            let answer = result.map(|location| {
                redirect_target(
                    &crate::value::scalar_string(&location).unwrap_or_default(),
                    &list_location,
                    h,
                )
                .to_value()
            });
            Given::Checked(Ok(run.answer(answer)))
        }
        None => Given::Checked(location(p, result, &list_location)),
    }
}

/// `wp_admin_deactivate_selected_plugins( $plugins, $list )`: the active ones (not network-active, and that the user
/// may deactivate) deactivated under the guard and put first in `recently_activated`.
fn deactivate_selected(
    p: &ExtensionPorts,
    user: Option<u64>,
    files: &[PluginFile],
    list: &BTreeMap<String, String>,
) -> Given {
    let h = p.helpers.as_ref();
    let list_location = plugin_list_location(h, list, &[]);
    if files.is_empty() {
        return Given::Checked(Ok(list_target(p, &list_location)));
    }
    let plugins = match require(&p.plugins, "plugins") {
        Ok(plugins) => plugins.clone(),
        Err(error) => return Given::Checked(Err(error.into())),
    };
    let exited = Cell::new(false);
    let result = p.writes.run(PREFIX, true, &mut || {
        let active: Vec<PluginFile> = files
            .iter()
            .filter(|file| {
                plugins.is_active(file)
                    && !plugins.is_active_for_network(file)
                    && p.identity
                        .can(user, "deactivate_plugin", &[Value::from(file.as_str())])
            })
            .cloned()
            .collect();
        if active.is_empty() {
            return Ok(Value::from(list_location.as_str()));
        }
        deactivate_guarded(p, plugins.as_ref(), &active, &list_location, &exited)?;
        let names: Vec<&str> = active.iter().map(PluginFile::as_str).collect();
        remember_deactivated(p, &names)?;
        Ok(Value::from(plugin_list_location(
            h,
            list,
            &[("deactivate-multi", "true")],
        )))
    });
    if exited.get() {
        return Given::Guarded(list_target(p, &list_location));
    }
    Given::Checked(location(p, result, &list_location))
}

/// `wp_admin_bulk_plugin_auto_updates( $plugins, $enable, $list )`.
fn auto_updates(
    p: &ExtensionPorts,
    files: &[PluginFile],
    enable: bool,
    list: &BTreeMap<String, String>,
) -> Given {
    let h = p.helpers.as_ref();
    let list_location = plugin_list_location(h, list, &[]);
    if files.is_empty() {
        return Given::Checked(Ok(list_target(p, &list_location)));
    }
    let plugins = match require(&p.plugins, "plugins") {
        Ok(plugins) => plugins.clone(),
        Err(error) => return Given::Checked(Err(error.into())),
    };
    let result = p.writes.run(PREFIX, true, &mut || {
        let stored = p
            .network_options
            .get_network_option(
                None,
                "auto_update_plugins",
                Some(HookValue::Array(Vec::new())),
            )
            .map(php_array)
            .map_err(option_failed)?;
        let names: Vec<String> = files.iter().map(|f| f.as_str().to_owned()).collect();
        let (updated, flag) = if enable {
            (
                array_unique(array_merge(&stored, &names)),
                "enabled-auto-update-multi",
            )
        } else {
            (array_diff(&stored, &names), "disabled-auto-update-multi")
        };
        // Loosely equal (the order does not count): nothing changes.
        if loosely_equal(&updated, &stored) {
            return Ok(Value::from(list_location.as_str()));
        }
        let installed = plugins
            .all()
            .iter()
            .map(|plugin| (plugin.file.clone(), header(plugin)))
            .collect();
        let all = p
            .hooks
            .apply_filters("all_plugins", &[Value::Map(installed)])
            .map_err(write_error)?;
        let all = as_map(all);
        // The plugins that no longer exist are left out.
        let kept = updated
            .into_iter()
            .filter(|(_, value)| all.contains_key(&php_string(value)))
            .collect();
        p.network_options
            .update_network_option(None, "auto_update_plugins", HookValue::Array(kept))
            .map_err(option_failed)?;
        Ok(Value::from(add_query_arg(&list_location, flag, "true")))
    });
    Given::Checked(location(p, result, &list_location))
}

/// A hook's failure inside a write: a `wp_die()` as `_wp_admin_die_as_error()` answers it, a throwable as a failed
/// write.
fn write_error(failure: speedyspec_admin_shell::ShellFailure) -> ExtError {
    match failure {
        speedyspec_admin_shell::ShellFailure::Died { message, status } => ExtError::new(
            &format!("{PREFIX}_write_died"),
            message,
            if status >= 400 { status } else { 500 },
        ),
        speedyspec_admin_shell::ShellFailure::Thrown { detail } => ExtError::php_exception(detail),
    }
}

/// `(string) $value` of an array item.
fn php_string(value: &HookValue) -> String {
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
fn array_merge(stored: &[(Key, HookValue)], names: &[String]) -> Vec<(Key, HookValue)> {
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
fn array_unique(items: Vec<(Key, HookValue)>) -> Vec<(Key, HookValue)> {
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
fn array_diff(stored: &[(Key, HookValue)], names: &[String]) -> Vec<(Key, HookValue)> {
    stored
        .iter()
        .filter(|(_, value)| !names.contains(&php_string(value)))
        .cloned()
        .collect()
}

/// `$a == $b` for two arrays of names: the same keys with the same values, in any order.
fn loosely_equal(a: &[(Key, HookValue)], b: &[(Key, HookValue)]) -> bool {
    a.len() == b.len()
        && a.iter().all(|(key, value)| {
            b.iter()
                .any(|(other, theirs)| other == key && php_string(theirs) == php_string(value))
        })
}

/// A plugin's bulk action (`apply_filters( 'handle_bulk_actions-plugins', $path, $action, $plugins )` in
/// `wp_admin_bulk_in_screen( 'plugins', …, $list )`), run with plugins only: a handler's redirect is the answer, else
/// the location the handlers gave, else the list.
fn plugins_action(
    p: &ExtensionPorts,
    action: &str,
    files: &[String],
    list: &BTreeMap<String, String>,
) -> Given {
    let h = p.helpers.as_ref();
    let path = plugin_list_location(h, list, &[]);
    if !is_bulk_action(action) || files.is_empty() {
        return Given::Checked(Ok(list_target(p, &path)));
    }
    // R8 and M2: the classic screen needs the `screen` area, refused before it is entered.
    if let Err(error) = require(&p.screens, "screen") {
        return Given::Checked(Err(error.into()));
    }
    let entry = ScreenEntry {
        screen_id: "plugins".into(),
        query: list.clone(),
        pagenow: Some("plugins.php".into()),
        hook_suffix: Some("plugins.php".into()),
        plugin_page: None,
        title: None,
        parent_file: None,
        submenu_file: None,
        typenow: None,
        page_hook: None,
    };
    let exit_answer = exit_answer_without_fatal(p, &path);
    let done: RefCell<BulkOutcome> = RefCell::default();
    let result = p.writes.run(PREFIX, false, &mut || {
        let scope = p.classic.enter_screen(&entry, None)?;
        let outcome = p
            .bulk
            .run(scope.as_ref(), &path, action, files, exit_answer.clone());
        let exited = outcome.exited;
        *done.borrow_mut() = outcome;
        if exited {
            return Err(ExtError::new(EXITED, "", 500));
        }
        Ok(Value::Null)
    });
    let done = done.into_inner();
    if done.exited {
        return Given::Guarded(list_target(p, &path));
    }
    if let Err(error) = result {
        return Given::Checked(Err(route_error(p, error)));
    }
    let url = match (done.redirect, done.location) {
        (Some(redirect), _) => redirect,
        (None, Some(location)) if !location.is_empty() => location,
        _ => path.clone(),
    };
    Given::Checked(Ok(AdminReply::ok(
        redirect_target(&url, &path, h).to_value(),
    )))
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
    fn bulk_actions_are_not_the_placeholder() {
        assert!(is_bulk_action("mine"));
        assert!(!is_bulk_action(""));
        assert!(!is_bulk_action("-1"));
    }
}
