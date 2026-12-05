//! `GET ss-admin-api/v1/notices` (operation `ss-admin-api/notices`): the classic admin notices of a native page
//! (`WP_REST_Admin_Notices_Controller::get_items()`, `wp_admin_get_page_notices()`).
//!
//! The page's classic screen is entered as its GET, its `screen_setup` runs, then the actions
//! `wp-admin/admin-header.php` fires, each callback captured on its own: `network_admin_notices` in the network
//! context, `user_admin_notices` in the user context, `admin_notices` otherwise, then `all_admin_notices`. A callback
//! that printed nothing but white space is left out; one that failed is kept, flagged. The scripts and styles they
//! queued are listed after the classic admin's baseline scripts, without the classic screens' own scripts. A classic
//! screen has no notices here: its document prints its own.
//!
//! Patterns: Ports and Adapters (the screen is entered through `ClassicEnvironment`, its hooks run through the
//! `ScreenScope`); Memento (the scope puts back what entering changed when it drops; the meta box globals are kept
//! and put back through [`crate::ShellHelpers::snapshot_globals`]).

use std::cell::RefCell;
use std::rc::Rc;

use speedyspec_admin_contracts::{
    AdminCall, AdminContext, AdminError, AdminReply, CapturedAsset, CapturedOutput,
    PlainRouteHandler,
};
use speedyspec_operation_contracts::Value;

use crate::errors::{checked, not_logged_in};
use crate::native_screen::{
    ExitAnswerGuard, META_BOX_GLOBALS, PageScreen, excluded_handles, exit_answer, finish, list,
    native_page_screen, run_screen_hook, script_value, scripts_unbound, strings, style_value,
    with_baseline, without_handles,
};
use crate::router::check_args;
use crate::session::caller;
use crate::{PortsFactory, ShellPorts};

/// The handler of `ss-admin-api/notices`.
pub(crate) struct Notices {
    pub ports: PortsFactory,
}

impl PlainRouteHandler for Notices {
    fn handle(&self, call: &AdminCall) -> Result<AdminReply, AdminError> {
        let ports = (self.ports)();
        let answer = get_items(&ports, call);
        checked(&ports, answer)
    }
}

/// The notice actions of a context, in the order `wp-admin/admin-header.php` fires them.
fn notice_hooks(context: AdminContext) -> [&'static str; 2] {
    let first = match context {
        AdminContext::Network => "network_admin_notices",
        AdminContext::User => "user_admin_notices",
        AdminContext::Site => "admin_notices",
    };
    [first, "all_admin_notices"]
}

/// PHP's `trim()`: spaces, tabs, line ends, NUL and vertical tabs only.
pub(crate) fn php_trim(text: &str) -> &str {
    text.trim_matches([' ', '\t', '\n', '\r', '\0', '\x0B'])
}

/// The answer: `{notices: [{html, error}], assets: {scripts, styles, ajaxurl, baseline}}`.
fn answer(
    notices: &[CapturedOutput],
    scripts: &[CapturedAsset],
    styles: &[CapturedAsset],
    ajaxurl: String,
    baseline: &[String],
) -> Value {
    let notices = notices
        .iter()
        .map(|notice| {
            Value::map([
                ("html", Value::from(notice.html.as_str())),
                ("error", Value::Bool(notice.error)),
            ])
        })
        .collect();
    Value::map([
        ("notices", Value::List(notices)),
        (
            "assets",
            Value::map([
                ("scripts", list(scripts, script_value)),
                ("styles", list(styles, style_value)),
                ("ajaxurl", Value::from(ajaxurl)),
                ("baseline", strings(baseline)),
            ]),
        ),
    ])
}

/// No notices (or, on an exit, those captured before it): `wp_admin_capture_assets( '__return_null' )` with an empty
/// `baseline`, or, `with_baseline`, after `_wp_admin_with_baseline_scripts()`.
fn empty(ports: &ShellPorts, with_baseline_scripts: bool, notices: &[CapturedOutput]) -> Value {
    let (scripts, baseline) = if with_baseline_scripts {
        with_baseline(ports, Vec::new())
    } else {
        (Vec::new(), Vec::new())
    };
    answer(notices, &scripts, &[], ports.helpers.ajax_url(), &baseline)
}

/// `get_items()`: the arguments as the router checks them, signed in, then `wp_admin_get_page_notices()`.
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
        // A classic screen: its document prints its own notices.
        return Ok(finish(empty(ports, false, &[]), &unavailable));
    };
    // A notice callback that exits ends the request: the client still gets this route's shape, with the notices
    // captured before it, as for a screen that could not be entered.
    let notices: Rc<RefCell<Vec<CapturedOutput>>> = Rc::default();
    let _exit = ExitAnswerGuard::set(ports, {
        let notices = notices.clone();
        exit_answer(ports, &unavailable, move |ports| {
            empty(ports, true, &notices.borrow())
        })
    });
    let scope = match ports.classic.enter_screen(&entry, None) {
        Ok(scope) => scope,
        Err(AdminError::Unavailable { .. }) => {
            unavailable.insert(0, "screen");
            return Ok(finish(empty(ports, false, &[]), &unavailable));
        }
        // A current_screen callback failed (or exited): the screen is not there to print notices.
        Err(_) => return Ok(finish(empty(ports, true, &[]), &unavailable)),
    };
    let restore_meta_boxes = ports.helpers.snapshot_globals(&META_BOX_GLOBALS);
    // As the classic screen's file: the screen is set up before admin-header.php prints the notices, so that notice
    // callbacks a plugin adds from its setup run.
    run_screen_hook(page.screen_setup.as_ref(), &entry);
    let assets = scope.capture_assets(&mut || {
        for hook in notice_hooks(args.context) {
            if scope.exited() {
                return;
            }
            notices.borrow_mut().extend(
                scope
                    .capture_action(hook, &[], &[])
                    .into_iter()
                    .filter(|notice| notice.error || !php_trim(&notice.html).is_empty()),
            );
        }
    });
    if scope.exited() {
        // The script is ending: the exit answer is the response, and nothing calls into PHP any more.
        drop(scope);
        return Ok(AdminReply::ok(Value::Null));
    }
    drop(scope);
    restore_meta_boxes();
    // As the screen assets: the classic screens' own scripts are never loaded on a native page.
    let scripts = without_handles(assets.scripts, &excluded_handles(&entry.screen_id));
    let (scripts, baseline) = with_baseline(ports, scripts);
    Ok(finish(
        answer(
            &notices.borrow(),
            &scripts,
            &assets.styles,
            assets.ajaxurl,
            &baseline,
        ),
        &unavailable,
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn trims_as_php() {
        assert_eq!(php_trim(" \t\n\r\0\x0B"), "");
        assert_eq!(php_trim("\u{a0}"), "\u{a0}");
    }

    #[test]
    fn hooks_per_context() {
        assert_eq!(
            notice_hooks(AdminContext::Network),
            ["network_admin_notices", "all_admin_notices"]
        );
        assert_eq!(
            notice_hooks(AdminContext::User),
            ["user_admin_notices", "all_admin_notices"]
        );
        assert_eq!(
            notice_hooks(AdminContext::Site),
            ["admin_notices", "all_admin_notices"]
        );
    }
}
