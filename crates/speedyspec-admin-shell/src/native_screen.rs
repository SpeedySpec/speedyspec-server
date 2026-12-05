//! What the notices and screen assets routes share: the classic screen of a native page
//! (`_wp_admin_native_page_screen()`), its screen hooks (`_wp_admin_run_screen_hook()`), and the asset lists'
//! baseline scripts, excluded handles and JSON shapes (`screen-capture.php`, `screen-assets.php`).
//!
//! The page is looked up as the router looks it up: its admin area must exist, the classic menu is loaded first (it
//! fires `admin_init`, where plugins register pages and add their hooks), then a registered page (refused without its
//! capability), else a classic screen the classic menu lets the user open, else 404.

use std::rc::Rc;

use speedyspec_admin_contracts::{
    AdminContext, AdminError, AdminPage, AdminReply, CapturedAsset, ScreenCallback, ScreenEntry,
    with_unavailable,
};
use speedyspec_operation_contracts::Value;
use speedyspec_wp_scripts_contracts::DependencyKind;

use crate::errors::{error_reply, failed, forbidden};
use crate::legacy::resolve_legacy;
use crate::router::{area_exists, area_path, not_found, page_capability};
use crate::{DataExitAnswer, ScreenExitAnswer, ShellPorts};

/// The globals a page's screen hooks may fill and the routes put back (`wp_admin_get_page_notices()`'s and
/// `wp_admin_get_screen_assets()`'s snapshot).
pub(crate) const META_BOX_GLOBALS: [&str; 2] = ["wp_meta_boxes", "wp_dashboard_control_callbacks"];

/// `_wp_admin_baseline_scripts()`: the scripts every classic screen loads before its notices and screen scripts.
pub(crate) const BASELINE_SCRIPTS: [&str; 4] = ["jquery", "hoverIntent", "utils", "wp-a11y"];

/// The classic screen a native page's capture runs in.
pub(crate) enum PageScreen {
    /// A classic screen (`core/legacy`): its own document runs its hooks.
    Classic,
    /// A registered page the user may open, and its classic screen (`_wp_admin_page_screen()`).
    Native {
        entry: Box<ScreenEntry>,
        page: Box<AdminPage>,
    },
}

/// `_wp_admin_native_page_screen( $path, $context )` for `user`: 404 `rest_admin_page_not_found` for no page (also for
/// the network and user areas of a single site), 403 `rest_forbidden` for a registered page the user may not open.
pub(crate) fn native_page_screen(
    ports: &ShellPorts,
    path: &str,
    context: AdminContext,
    user: u64,
) -> Result<PageScreen, AdminError> {
    if !area_exists(ports, context) {
        return Err(not_found(ports));
    }
    let lookup = area_path(path, context);
    // `wp_admin_load_classic_menu()`: building the menu cannot fail the lookup (the reference's has no failure).
    let _ = ports.menu.entries(Some(user));
    let Some(native) = ports.pages.find(&lookup) else {
        return match resolve_legacy(ports, &lookup, user) {
            Some(_) => Ok(PageScreen::Classic),
            None => Err(not_found(ports)),
        };
    };
    // `rest_authorization_required_code()`: the caller is signed in.
    if !ports
        .identity
        .can(Some(user), &page_capability(&native), &[])
    {
        return Err(forbidden(
            ports,
            "Sorry, you are not allowed to access this page.",
        ));
    }
    Ok(PageScreen::Native {
        entry: Box::new(ports.helpers.page_screen(&lookup, context)),
        page: Box::new(native),
    })
}

/// `_wp_admin_run_screen_hook()`: a page's `screen_setup` or `screen_scripts`, given the screen's id and query; one
/// that fails fails alone (the adapter discards what it prints and logs its failure). The screen must be entered.
pub(crate) fn run_screen_hook(hook: Option<&Rc<dyn ScreenCallback>>, entry: &ScreenEntry) {
    if let Some(hook) = hook {
        let _ = hook.call(&entry.screen_id, &entry.query);
    }
}

/// `_wp_admin_screen_assets_excluded_handles( $screen_id )`: the classic screens' own scripts no native page loads.
pub(crate) fn excluded_handles(screen_id: &str) -> Vec<&'static str> {
    let mut handles = vec![
        "admin-comments",
        "comment",
        "inline-edit-post",
        "media",
        "tags-suggest",
        "admin-tags",
        "inline-edit-tax",
        "link",
        "xfn",
        "user-profile",
        "user-suggest",
        "application-passwords",
        "auth-app",
        "updates",
        "theme",
        "wp-theme-plugin-editor",
    ];
    if ["plugins", "plugin-install", "import"].contains(&screen_id) {
        handles.push("plugin-install");
    }
    if [
        "options-privacy",
        "privacy-policy-guide",
        "export-personal-data",
        "erase-personal-data",
    ]
    .contains(&screen_id)
    {
        handles.push("privacy-tools");
    }
    handles
}

/// `_wp_admin_without_handles()`: the other assets, in order.
pub(crate) fn without_handles(assets: Vec<CapturedAsset>, handles: &[&str]) -> Vec<CapturedAsset> {
    assets
        .into_iter()
        .filter(|asset| !handles.contains(&asset.handle.as_str()))
        .collect()
}

/// `_wp_admin_with_baseline_scripts()`: the baseline scripts (with their dependencies, in load order, whether or not
/// they were queued) first, the same handles dropped from the rest; and the baseline's handles as listed.
pub(crate) fn with_baseline(
    ports: &ShellPorts,
    scripts: Vec<CapturedAsset>,
) -> (Vec<CapturedAsset>, Vec<String>) {
    let wanted: Vec<String> = BASELINE_SCRIPTS.iter().map(|h| (*h).to_owned()).collect();
    let mut listed = ports
        .helpers
        .captured_assets(DependencyKind::Scripts, &wanted);
    let handles: Vec<String> = listed.iter().map(|a| a.handle.clone()).collect();
    listed.extend(scripts.into_iter().filter(|s| !handles.contains(&s.handle)));
    (listed, handles)
}

/// A script as `_wp_admin_captured_assets()` lists it: `{handle, src, sameOrigin, data, before, after,
/// translations}`.
pub(crate) fn script_value(asset: &CapturedAsset) -> Value {
    Value::map([
        ("handle", Value::from(asset.handle.as_str())),
        ("src", Value::from(asset.src.as_str())),
        ("sameOrigin", Value::Bool(asset.same_origin)),
        ("data", Value::from(asset.data.as_str())),
        ("before", Value::from(asset.before.as_str())),
        ("after", Value::from(asset.after.as_str())),
        ("translations", Value::from(asset.translations.as_str())),
    ])
}

/// A style as `_wp_admin_captured_assets()` lists it: `{handle, src, sameOrigin, media, after}`.
pub(crate) fn style_value(asset: &CapturedAsset) -> Value {
    Value::map([
        ("handle", Value::from(asset.handle.as_str())),
        ("src", Value::from(asset.src.as_str())),
        ("sameOrigin", Value::Bool(asset.same_origin)),
        ("media", Value::from(asset.media.as_str())),
        ("after", Value::from(asset.after.as_str())),
    ])
}

/// A list of scripts or styles as JSON.
pub(crate) fn list(assets: &[CapturedAsset], value: fn(&CapturedAsset) -> Value) -> Value {
    Value::List(assets.iter().map(value).collect())
}

/// A list of handles as JSON.
pub(crate) fn strings(handles: &[String]) -> Value {
    Value::List(handles.iter().map(|h| Value::from(h.as_str())).collect())
}

/// `body` with the areas that were not available, when any.
pub(crate) fn finish(body: Value, unavailable: &[&str]) -> AdminReply {
    AdminReply::ok(if unavailable.is_empty() {
        body
    } else {
        with_unavailable(body, unavailable)
    })
}

/// The route's answer if a plugin callback exits while the route runs the screen's hooks: `body` (built when the exit
/// happens, at shutdown) with the areas that were not available; the failure a helper met while building it instead,
/// as the normal path answers one.
pub(crate) fn exit_answer(
    ports: &ShellPorts,
    unavailable: &[&'static str],
    body: impl Fn(&ShellPorts) -> Value + 'static,
) -> DataExitAnswer {
    let (ports, unavailable) = (ports.clone(), unavailable.to_vec());
    Rc::new(move || {
        let body = body(&ports);
        let reply = match ports.helpers.take_failure() {
            Some(failure) => error_reply(failed(&ports, failure)),
            None => finish(body, &unavailable),
        };
        (reply.status, reply.body)
    })
}

/// Keeps the route's exit answer set while it lives (the classic environment latches it when a callback exits), and
/// unsets it when dropped, whichever way the route returns. Declared before the screen's scope, it outlives it.
pub(crate) struct ExitAnswerGuard<'a> {
    ports: &'a ShellPorts,
}

impl<'a> ExitAnswerGuard<'a> {
    /// `answer`, which does not need what the screen printed.
    pub(crate) fn set(ports: &'a ShellPorts, answer: DataExitAnswer) -> Self {
        Self::with_parts(ports, Rc::new(move |_: &[(String, String)]| answer()))
    }

    /// `answer`, built from what the screen's hooks printed before the exit.
    pub(crate) fn with_parts(ports: &'a ShellPorts, answer: ScreenExitAnswer) -> Self {
        ports.helpers.set_screen_exit_answer(Some(answer));
        ExitAnswerGuard { ports }
    }
}

impl Drop for ExitAnswerGuard<'_> {
    fn drop(&mut self) {
        self.ports.helpers.set_screen_exit_answer(None);
    }
}

/// Whether an area the routes read through is not bound: `screen` when the classic screen could not be entered for
/// it, `scripts` when the script or style registry is not.
pub(crate) fn scripts_unbound(ports: &ShellPorts) -> bool {
    ports.scripts.is_none() || ports.styles.is_none()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn excluded_handles_per_screen() {
        assert_eq!(excluded_handles("dashboard").len(), 16);
        assert!(excluded_handles("plugins").contains(&"plugin-install"));
        assert!(!excluded_handles("dashboard").contains(&"plugin-install"));
        assert!(excluded_handles("privacy-policy-guide").contains(&"privacy-tools"));
        assert!(!excluded_handles("tools").contains(&"privacy-tools"));
    }
}
