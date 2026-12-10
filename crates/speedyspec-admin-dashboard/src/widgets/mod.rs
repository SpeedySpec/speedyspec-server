//! `_wp_admin_dashboard_widget_data( $id )`: each core widget's data, by id ([`widget_data`]). The Events and News
//! widget's is here; the other core widgets' are ported by their own modules (Tasks 7 and 8), and until then answer
//! [`WidgetOutcome::Unavailable`] (`dashboard`), which the Dashboard shows as a failed widget.
//!
//! Pattern: Strategy, selected by widget id (the reference's `switch`).

use speedyspec_admin_content::ContentPorts;
use speedyspec_admin_contracts::AdminCall;
use speedyspec_operation_contracts::Value;

/// The area a core widget whose data is not ported yet names.
const NOT_PORTED: &str = "dashboard";

/// What a core widget's data came to.
#[derive(Clone, Debug, PartialEq)]
pub enum WidgetOutcome {
    /// The widget's data, for `widgets`.
    Data(Value),
    /// A plugin callback the data runs failed (`_wp_admin_capture_value()` answered `null`): the widget is shown as a
    /// plugin widget that failed.
    Failed,
    /// The area the data needs is not bound (R5): the widget is shown as failed, and the area is listed in
    /// `unavailable`.
    Unavailable(&'static str),
}

/// `_wp_admin_dashboard_widget_data( $id )` for user `user`, in the entered Dashboard screen.
pub fn widget_data(_p: &ContentPorts, _call: &AdminCall, _user: u64, id: &str) -> WidgetOutcome {
    match id {
        "dashboard_browser_nag"
        | "dashboard_php_nag"
        | "dashboard_site_health"
        | "dashboard_right_now"
        | "network_dashboard_right_now"
        | "dashboard_activity"
        | "dashboard_recent_comments"
        | "dashboard_quick_press" => WidgetOutcome::Unavailable(NOT_PORTED),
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
