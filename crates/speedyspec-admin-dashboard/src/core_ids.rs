//! The core widgets the detached admin renders itself: `_wp_admin_dashboard_core_widgets()` ([`CORE_WIDGETS`]) and
//! `_wp_admin_dashboard_core_ids()` ([`core_ids`]). Every other box, a core id whose callback a plugin replaced
//! included, is a plugin's widget, captured on the classic screen.

use speedyspec_wp_dashboard_contracts::MetaBoxContext;

/// `_wp_admin_dashboard_core_widgets()`: each core widget's id and its core callback, in the reference's order.
pub const CORE_WIDGETS: [(&str, &str); 9] = [
    ("dashboard_browser_nag", "wp_dashboard_browser_nag"),
    ("dashboard_php_nag", "wp_dashboard_php_nag"),
    ("dashboard_site_health", "wp_dashboard_site_health"),
    ("dashboard_right_now", "wp_dashboard_right_now"),
    (
        "network_dashboard_right_now",
        "wp_network_dashboard_right_now",
    ),
    ("dashboard_activity", "wp_dashboard_site_activity"),
    (
        "dashboard_recent_comments",
        "wp_dashboard_recent_comments_widget",
    ),
    ("dashboard_quick_press", "wp_dashboard_quick_press"),
    ("dashboard_primary", "wp_dashboard_events_news"),
];

/// `_wp_admin_dashboard_core_ids( $screen_id )` over the boxes `_wp_admin_meta_box_contexts()` gives: the ids of the
/// core widgets whose callback is still core's (a string equal to it), in layout order. A removed widget is not in
/// `contexts`, so it is not listed.
pub fn core_ids(contexts: &[MetaBoxContext]) -> Vec<String> {
    contexts
        .iter()
        .flat_map(|context| &context.entries)
        .filter(|entry| {
            CORE_WIDGETS.iter().any(|(id, callback)| {
                *id == entry.id && entry.callback.as_deref() == Some(*callback)
            })
        })
        .map(|entry| entry.id.clone())
        .collect()
}
