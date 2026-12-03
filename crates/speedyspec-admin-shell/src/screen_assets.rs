//! `GET ss-admin-api/v1/screen-assets` (operation `ss-admin-api/screen-assets`): the scripts and styles a native
//! page's classic screen queues on `admin_enqueue_scripts` (`WP_REST_Admin_Screen_Assets_Controller::get_items()`,
//! `wp_admin_get_screen_assets()`).
//!
//! The page's classic screen is entered as its GET; in one capture its `screen_setup` runs, then its `screen_scripts`,
//! then `admin_enqueue_scripts` with the screen's hook suffix, each callback captured on its own (core's callbacks for
//! features the native pages do not have are not run), then its `screen_render`, whose output is discarded, so that a
//! script its output queues is listed. What the setup queued counts for `pluginScripts` but is not listed. Left out:
//! the classic screens' own scripts, and the stylesheets the detached admin's frame loads itself (inline CSS a callback
//! added to one of those is listed as a style without a file). The scripts start with the classic admin's baseline
//! scripts; `globals` are the screen's globals `wp-admin/admin-header.php` sets for its scripts. A classic screen has
//! no assets here.
//!
//! Patterns: Ports and Adapters (the screen through `ClassicEnvironment`, the registries through `Dependencies`, the
//! URL resolution through [`crate::ShellHelpers::captured_assets`]); Memento (the scope and the meta box globals are
//! put back).

use speedyspec_admin_contracts::{
    AdminCall, AdminError, AdminReply, CapturedAsset, PlainRouteHandler,
};
use speedyspec_operation_contracts::Value;
use speedyspec_wp_scripts_contracts::DependencyKind;

use crate::errors::{checked, not_logged_in};
use crate::native_screen::{
    ExitAnswerGuard, META_BOX_GLOBALS, PageScreen, excluded_handles, exit_answer, finish, list,
    native_page_screen, run_screen_hook, script_value, scripts_unbound, strings, style_value,
    with_baseline, without_handles,
};
use crate::router::check_args;
use crate::session::caller;
use crate::{PortsFactory, ShellPorts};

/// `_wp_admin_frame_stylesheets()`: the core stylesheets the detached admin's frame loads on every page.
const FRAME_STYLESHEETS: [&str; 6] = [
    "dashicons",
    "buttons",
    "common",
    "forms",
    "edit",
    "admin-menu",
];

/// `_wp_admin_screen_assets_skipped_callbacks()`: core's `admin_enqueue_scripts` callbacks for features the native
/// pages do not have, or have their own way; they do not run.
const SKIPPED_CALLBACKS: [&str; 6] = [
    "wp_auth_check_load",
    "wp_enqueue_command_palette_assets",
    "wp_enqueue_emoji_styles",
    "WP_Internal_Pointers::enqueue_scripts",
    "WP_Site_Health::enqueue_scripts",
    "wp_color_scheme_menu_icon_styles",
];

/// The handler of `ss-admin-api/screen-assets`.
pub(crate) struct ScreenAssets {
    pub ports: PortsFactory,
}

impl PlainRouteHandler for ScreenAssets {
    fn handle(&self, call: &AdminCall) -> Result<AdminReply, AdminError> {
        let ports = (self.ports)();
        let answer = get_items(&ports, call);
        checked(&ports, answer)
    }
}

/// What the answer is made of.
struct Assets {
    scripts: Vec<CapturedAsset>,
    styles: Vec<CapturedAsset>,
    ajaxurl: String,
    globals: Value,
    baseline: Vec<String>,
    plugin_scripts: bool,
}

impl Assets {
    /// `wp_admin_capture_assets( '__return_null' )` with no globals, an empty baseline and no plugin scripts.
    fn empty(ports: &ShellPorts) -> Self {
        Assets {
            scripts: Vec::new(),
            styles: Vec::new(),
            ajaxurl: ports.helpers.ajax_url(),
            globals: Value::Null,
            baseline: Vec::new(),
            plugin_scripts: false,
        }
    }

    /// `_wp_admin_with_baseline_scripts( $assets )`.
    fn with_baseline(mut self, ports: &ShellPorts) -> Self {
        (self.scripts, self.baseline) = with_baseline(ports, std::mem::take(&mut self.scripts));
        self
    }

    /// `{scripts, styles, ajaxurl, globals, baseline, pluginScripts}`.
    fn to_value(&self) -> Value {
        Value::map([
            ("scripts", list(&self.scripts, script_value)),
            ("styles", list(&self.styles, style_value)),
            ("ajaxurl", Value::from(self.ajaxurl.as_str())),
            ("globals", self.globals.clone()),
            ("baseline", strings(&self.baseline)),
            ("pluginScripts", Value::Bool(self.plugin_scripts)),
        ])
    }
}

/// The queue of a registry; empty when it is not bound.
fn queue(ports: &ShellPorts, kind: DependencyKind) -> Vec<String> {
    let registry = match kind {
        DependencyKind::Scripts => &ports.scripts,
        DependencyKind::Styles => &ports.styles,
    };
    registry.as_ref().map(|r| r.queue()).unwrap_or_default()
}

/// `_wp_admin_frame_inline_styles()`: the inline CSS of each frame stylesheet, in [`FRAME_STYLESHEETS`] order.
fn frame_inline_styles(ports: &ShellPorts) -> Vec<Vec<String>> {
    FRAME_STYLESHEETS
        .iter()
        .map(|handle| {
            ports
                .styles
                .as_ref()
                .and_then(|styles| styles.registered(handle))
                .map(|style| style.after)
                .unwrap_or_default()
        })
        .collect()
}

/// `_wp_admin_has_plugin_scripts()`: whether a script has a file that is not one of WordPress's own (under
/// `/wp-includes/` or `/wp-admin/`); a handle without a file is not counted.
fn has_plugin_scripts(ports: &ShellPorts, scripts: &[CapturedAsset]) -> bool {
    let Some(registry) = &ports.scripts else {
        return false;
    };
    scripts.iter().any(|script| {
        let src = registry
            .registered(&script.handle)
            .map(|r| r.src)
            .unwrap_or_default();
        !src.is_empty() && !src.starts_with("/wp-includes/") && !src.starts_with("/wp-admin/")
    })
}

/// The hook suffix as `wp-admin/admin-header.php` makes it a class: runs of anything but letters, digits, `_` and
/// `-` become one `-`.
fn admin_page_class(hook_suffix: &str) -> String {
    let mut out = String::with_capacity(hook_suffix.len());
    let mut in_run = false;
    for c in hook_suffix.chars() {
        if c.is_ascii_alphanumeric() || c == '_' || c == '-' {
            out.push(c);
            in_run = false;
        } else if !in_run {
            out.push('-');
            in_run = true;
        }
    }
    out
}

/// `_wp_admin_screen_globals_for_scripts( $hook_suffix )`: `{pagenow, typenow, adminpage, thousandsSeparator,
/// decimalPoint, isRtl}`. The screen must be entered.
fn screen_globals(ports: &ShellPorts, hook_suffix: &str) -> Value {
    let screen = ports.screens.as_ref().and_then(|s| s.current());
    let (pagenow, typenow) = screen.map_or_else(Default::default, |s| (s.id, s.post_type));
    let (thousands, decimal) = ports.helpers.number_format();
    Value::map([
        ("pagenow", Value::from(pagenow)),
        ("typenow", Value::from(typenow)),
        ("adminpage", Value::from(admin_page_class(hook_suffix))),
        ("thousandsSeparator", Value::from(thousands)),
        ("decimalPoint", Value::from(decimal)),
        ("isRtl", Value::Int(i64::from(ports.helpers.is_rtl()))),
    ])
}

/// `get_items()`: the arguments as the router checks them, signed in, then `wp_admin_get_screen_assets()`.
fn get_items(ports: &ShellPorts, call: &AdminCall) -> Result<AdminReply, AdminError> {
    let args = match check_args(ports, call) {
        Ok(args) => args,
        Err(reply) => return Ok(reply),
    };
    let Some(user) = caller(call) else {
        return Err(not_logged_in(ports));
    };
    let path = args.path.unwrap_or_default();
    let screen = native_page_screen(ports, &path, args.context, user.0 as u64)?;
    let mut unavailable = Vec::new();
    if scripts_unbound(ports) {
        unavailable.push("scripts");
    }
    let PageScreen::Native { entry, page } = screen else {
        // A classic screen: its document loads its own assets.
        return Ok(finish(Assets::empty(ports).to_value(), &unavailable));
    };
    // A callback that exits ends the request: the client still gets this route's shape, as for a screen that could
    // not be entered.
    let _exit = ExitAnswerGuard::set(
        ports,
        exit_answer(ports, &unavailable, |ports| {
            Assets::empty(ports).with_baseline(ports).to_value()
        }),
    );
    let scope = match ports.classic.enter_screen(&entry, None) {
        Ok(scope) => scope,
        Err(AdminError::Unavailable { .. }) => {
            unavailable.insert(0, "screen");
            return Ok(finish(Assets::empty(ports).to_value(), &unavailable));
        }
        // A current_screen callback failed (or exited): the screen is not there to queue assets.
        Err(_) => {
            let assets = Assets::empty(ports).with_baseline(ports);
            return Ok(finish(assets.to_value(), &unavailable));
        }
    };
    let frame_inline = frame_inline_styles(ports);
    let restore_meta_boxes = ports.helpers.snapshot_globals(&META_BOX_GLOBALS);
    // `_wp_admin_page_screen()` always sets the hook suffix (`$screen['globals']['hook_suffix']`).
    debug_assert!(
        entry.hook_suffix.is_some(),
        "a page's screen has a hook suffix"
    );
    let hook_suffix = entry.hook_suffix.clone().unwrap_or_default();
    let mut after_setup = (Vec::new(), Vec::new());
    let all = scope.capture_assets(&mut || {
        // As the classic screen's file, before admin-header.php: callbacks a plugin adds from there run.
        run_screen_hook(page.screen_setup.as_ref(), &entry);
        if scope.exited() {
            return;
        }
        after_setup = (
            queue(ports, DependencyKind::Scripts),
            queue(ports, DependencyKind::Styles),
        );
        // As the classic screen's file queues them before admin-header.php fires the action.
        run_screen_hook(page.screen_scripts.as_ref(), &entry);
        if scope.exited() {
            return;
        }
        scope.capture_action(
            "admin_enqueue_scripts",
            &[Value::from(hook_suffix.as_str())],
            &SKIPPED_CALLBACKS,
        );
        if scope.exited() {
            return;
        }
        // As the classic screen renders after the action and prints what is queued then in its footer: a plugin's
        // output may queue a script registered on the action.
        run_screen_hook(page.screen_render.as_ref(), &entry);
    });
    if scope.exited() {
        // The script is ending: the exit answer is the response, and nothing calls into PHP any more.
        drop(scope);
        return Ok(AdminReply::ok(Value::Null));
    }
    // What the setup queued counts for `pluginScripts`; the list is what was queued after it.
    let queued_after = |kind: DependencyKind, before: &[String]| -> Vec<String> {
        queue(ports, kind)
            .into_iter()
            .filter(|handle| !before.contains(handle))
            .collect()
    };
    let scripts = ports.helpers.captured_assets(
        DependencyKind::Scripts,
        &queued_after(DependencyKind::Scripts, &after_setup.0),
    );
    let styles = ports.helpers.captured_assets(
        DependencyKind::Styles,
        &queued_after(DependencyKind::Styles, &after_setup.1),
    );
    let globals = screen_globals(ports, &hook_suffix);
    drop(scope);
    restore_meta_boxes();

    let excluded = excluded_handles(&entry.screen_id);
    let scripts = without_handles(scripts, &excluded);
    let all_scripts = without_handles(all.scripts, &excluded);
    let styles = styles
        .into_iter()
        .filter(|style| {
            let handle = style.handle.as_str();
            !FRAME_STYLESHEETS.contains(&handle)
                && !FRAME_STYLESHEETS
                    .iter()
                    .any(|frame| handle.strip_suffix("-rtl") == Some(frame))
        })
        .collect();
    let mut assets = Assets {
        scripts,
        styles,
        ajaxurl: all.ajaxurl,
        globals,
        baseline: Vec::new(),
        plugin_scripts: false,
    }
    .with_baseline(ports);
    assets.plugin_scripts = has_plugin_scripts(ports, &all_scripts);
    // Inline CSS a callback added to a stylesheet the frame loads: it applies to the frame's file.
    for ((handle, code), before) in FRAME_STYLESHEETS
        .iter()
        .zip(frame_inline_styles(ports))
        .zip(&frame_inline)
    {
        let added = code.get(before.len()..).unwrap_or_default();
        if !added.is_empty() {
            assets.styles.push(CapturedAsset {
                handle: (*handle).to_owned(),
                src: String::new(),
                same_origin: true,
                data: String::new(),
                before: String::new(),
                after: added.join("\n"),
                translations: String::new(),
                media: "all".into(),
            });
        }
    }
    Ok(finish(assets.to_value(), &unavailable))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn admin_page_class_as_admin_header() {
        assert_eq!(admin_page_class("index.php"), "index-php");
        assert_eq!(
            admin_page_class("toplevel_page_acme/x y.php"),
            "toplevel_page_acme-x-y-php"
        );
        assert_eq!(admin_page_class("é!!a"), "-a");
    }
}
