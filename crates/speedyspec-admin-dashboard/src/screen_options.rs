//! The Dashboard's Screen Options (`_wp_admin_dashboard_screen_options()`, [`screen_options`]), as
//! `WP_Screen::render_screen_options()` prints them, built in the entered Dashboard screen: the "Screen elements"
//! section (each box in the classic panel's order, then the Welcome checkbox on the site Dashboard), whether the boxes
//! may be rearranged, and the Layout option.
//!
//! Pattern: Transaction Script.

use speedyspec_admin_content::{ContentHelpers, ContentPorts};
use speedyspec_admin_contracts::AdminError;
use speedyspec_operation_contracts::Value;
use speedyspec_wp_dashboard_contracts::DashboardSetup;

use crate::dashboard::part_failed;
use crate::text::dashboard_text;
use crate::welcome::{has_welcome_panel, not_admin_email, welcome_option};

/// The boxes that cannot be hidden ("Submit box cannot be hidden").
const SUBMIT_BOXES: [&str; 2] = ["submitdiv", "linksubmitdiv"];

/// `_wp_admin_without_hide_if_js( $html )`: HTML that names no `hide-if-js` is answered as it is, without reading it;
/// otherwise `WP_HTML_Processor` reads it (through the helpers), the elements with that class removed with their
/// content.
pub fn without_hide_if_js(h: &dyn ContentHelpers, html: &str) -> String {
    if !html.contains("hide-if-js") {
        return html.to_owned();
    }
    h.without_hide_if_js(html)
}

/// PHP's `! $title`: `''` and `'0'` are falsy.
fn falsy(title: &str) -> bool {
    title.is_empty() || title == "0"
}

/// `_wp_admin_dashboard_screen_options( $screen, $columns )` for `user` on screen `screen`, `columns` being
/// `_wp_admin_dashboard_columns()`'s `{value, choices}`: `None` when the screen shows no Screen Options
/// (`screen_options_show_screen`). `sections` is empty when the screen has no boxes registered; `reordering` is
/// `null` without a box; `columns` is `null` without Layout choices.
pub fn screen_options(
    p: &ContentPorts,
    dashboard: &dyn DashboardSetup,
    user: u64,
    screen: &str,
    columns: &Value,
) -> Result<Option<Value>, AdminError> {
    if !dashboard.show_screen_options().map_err(|_| part_failed())? {
        return Ok(None);
    }

    let h = p.helpers.as_ref();
    let boxes = dashboard.screen_boxes(screen).map_err(|_| part_failed())?;
    let mut sections = Vec::new();

    if boxes.registered {
        let mut items: Vec<Value> = boxes
            .options
            .iter()
            .filter(|b| !falsy(&b.title) && !SUBMIT_BOXES.contains(&b.id.as_str()))
            .map(|b| {
                let label = dashboard_text(h, &h.strip_all_tags(&without_hide_if_js(h, &b.title)));
                Value::map([
                    ("id", Value::from(b.id.as_str())),
                    ("label", Value::from(label)),
                    ("checked", Value::Bool(!b.hidden)),
                ])
            })
            .collect();

        if screen == "dashboard" && has_welcome_panel(p, user) {
            let mut checked = welcome_option(p, user)?;
            if checked == 2 && not_admin_email(p, user)? {
                checked = 0;
            }
            items.push(Value::map([
                ("id", Value::from("wp_welcome_panel")),
                (
                    "label",
                    Value::from(h.translate_with_context("Welcome", "Welcome panel")),
                ),
                ("checked", Value::Bool(checked != 0)),
            ]));
        }

        let mut description = vec![
            h.translate("Some screen elements can be shown or hidden by using the checkboxes."),
            h.translate(
                "Expand or collapse the elements by clicking on their headings, and arrange them by dragging their headings or by clicking on the up and down arrows.",
            ),
        ];
        if boxes.any {
            description.push(h.translate(
                "Use the setting below to control whether screen elements can be rearranged.",
            ));
        }

        sections.push(Value::map([
            ("id", Value::from("metabox-prefs")),
            ("legend", Value::from(h.translate("Screen elements"))),
            ("description", Value::from(description.join(" "))),
            ("items", Value::List(items)),
        ]));
    }

    let reordering = if boxes.any {
        Value::Bool(dashboard.reordering_enabled().map_err(|_| part_failed())?)
    } else {
        Value::Null
    };
    let has_choices =
        matches!(columns.get("choices"), Some(Value::List(choices)) if !choices.is_empty());

    Ok(Some(Value::map([
        ("sections", Value::List(sections)),
        ("reordering", reordering),
        (
            "columns",
            if has_choices {
                columns.clone()
            } else {
                Value::Null
            },
        ),
    ])))
}
