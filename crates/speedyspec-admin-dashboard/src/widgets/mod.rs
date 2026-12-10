//! `_wp_admin_dashboard_widget_data( $id )`: each core widget's data, by id ([`widget_data`]), built in the entered
//! Dashboard screen ([`WidgetEnv`]). The nags ([`nags`]), Site Health ([`site_health`]), At a Glance ([`right_now`]),
//! the network Right Now ([`network_right_now`]) and the Quick Draft ([`quick_press`]) have their own modules; the
//! Events and News widget's is here. Activity and Recent Comments are ported by Task 8 and until then answer
//! [`WidgetOutcome::Unavailable`] (`dashboard`), which the Dashboard shows as a failed widget.
//!
//! Pattern: Strategy, selected by widget id (the reference's `switch`).

pub mod nags;
pub mod network_right_now;
pub mod quick_press;
pub mod right_now;
pub mod site_health;

use speedyspec_admin_content::ContentPorts;
use speedyspec_admin_contracts::{AdminCall, AdminContext, AdminError, ScreenScope};
use speedyspec_operation_contracts::Value;

/// The area a core widget names when what it needs of the Dashboard is not bound, or is not ported yet.
pub(crate) const AREA: &str = "dashboard";

/// What a core widget's data came to.
#[derive(Clone, Debug, PartialEq)]
pub enum WidgetOutcome {
    /// The widget's data, for `widgets`.
    Data(Value),
    /// The widget's data, for `widgets`, built without the areas listed (R5: a part of it answers its fallback, the
    /// areas are listed in `unavailable`).
    Partial(Value, Vec<&'static str>),
    /// A plugin callback the data runs failed (`_wp_admin_capture_value()` answered `null`): the widget is shown as a
    /// plugin widget that failed.
    Failed,
    /// The area the data needs is not bound (R5): the widget is shown as failed, and the area is listed in
    /// `unavailable`.
    Unavailable(&'static str),
}

/// What a core widget's data is built in: the request, the entered Dashboard screen (the actions a widget prints are
/// captured in it), the signed-in user and the Dashboard's context.
pub struct WidgetEnv<'a> {
    pub call: &'a AdminCall,
    pub scope: &'a dyn ScreenScope,
    pub user: u64,
    pub context: AdminContext,
}

/// `_wp_admin_dashboard_widget_data( $id )`.
pub fn widget_data(p: &ContentPorts, env: &WidgetEnv<'_>, id: &str) -> WidgetOutcome {
    match id {
        // Review Focus 3: the request's own User-Agent, `""` without one.
        "dashboard_browser_nag" => {
            nags::browser_nag(p, env.call.header("user_agent").unwrap_or(""))
        }
        "dashboard_php_nag" => nags::php_nag(p),
        "dashboard_site_health" => {
            site_health::site_health(p).map_or(WidgetOutcome::Failed, WidgetOutcome::Data)
        }
        "dashboard_right_now" => right_now::right_now(p, env),
        "network_dashboard_right_now" => network_right_now::network_right_now(p, env),
        "dashboard_quick_press" => quick_press::quick_press(p, env.user),
        "dashboard_activity" | "dashboard_recent_comments" => WidgetOutcome::Unavailable(AREA),
        // The Events and News widget: its content comes from its own routes, once the page shows (R4: they are the
        // `ss-admin-api/v1` routes).
        _ => WidgetOutcome::Data(Value::map([
            (
                "eventsRoute",
                Value::from("ss-admin-api/v1/dashboard/events"),
            ),
            ("newsRoute", Value::from("ss-admin-api/v1/dashboard/news")),
        ])),
    }
}

/// What an error met while a widget's data was built comes to: an unbound area its [`WidgetOutcome::Unavailable`],
/// anything else (a port or a callback that failed) [`WidgetOutcome::Failed`], as `_wp_admin_capture_value()`
/// answers `null`.
pub(crate) fn outcome_of(error: AdminError) -> WidgetOutcome {
    match error {
        AdminError::Unavailable { area } => match area.as_str() {
            "posts" => WidgetOutcome::Unavailable("posts"),
            "post-editing" => WidgetOutcome::Unavailable("post-editing"),
            "comments" => WidgetOutcome::Unavailable("comments"),
            "dashboard" => WidgetOutcome::Unavailable(AREA),
            _ => WidgetOutcome::Failed,
        },
        _ => WidgetOutcome::Failed,
    }
}

/// A port or a callback that failed while a widget's data was built: [`outcome_of`] makes it
/// [`WidgetOutcome::Failed`], as `_wp_admin_capture_value()` answers `null`; it never reaches the response.
pub(crate) fn widget_failed() -> AdminError {
    AdminError::Handler {
        code: "ss_admin_widget_failed".to_owned(),
        message: String::new(),
        status: 500,
    }
}

/// `_wp_admin_dashboard_actions_html( $hook_names )`: when one of the actions has a callback, each action captured in
/// turn (each callback on its own) and the HTML joined; `None` when none is hooked or they print nothing.
pub(crate) fn actions_html(
    p: &ContentPorts,
    scope: &dyn ScreenScope,
    hooks: &[&str],
) -> Option<String> {
    // `$hooked = $hooked || …`: the check stops at the first hooked action.
    if !hooks
        .iter()
        .any(|hook| p.helpers.has_other_callbacks(hook, &[]))
    {
        return None;
    }
    captured_html(scope, hooks, &[])
}

/// Each action of `hooks` captured in turn (`_wp_admin_capture_action( $hook, array(), $skip )`), the HTML of every
/// callback joined; `None` when it is empty.
pub(crate) fn captured_html(
    scope: &dyn ScreenScope,
    hooks: &[&str],
    skip: &[&str],
) -> Option<String> {
    let html: String = hooks
        .iter()
        .flat_map(|hook| scope.capture_action(hook, &[], skip))
        .map(|captured| captured.html)
        .collect();
    (!html.is_empty()).then_some(html)
}
