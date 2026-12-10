//! The network Dashboard's Right Now: `_wp_admin_dashboard_network_right_now()` ([`network_right_now`]). What plugins
//! print on `wpmuadminresult` and on `mu_rightnow_end` and `mu_activity_box_end` is captured in the entered screen,
//! only when they have callbacks.
//!
//! Pattern: Transaction Script.

use speedyspec_admin::text::sprintf;
use speedyspec_admin_content::ContentPorts;
use speedyspec_operation_contracts::Value;

use super::{WidgetEnv, WidgetOutcome, actions_html};
use crate::text::dashboard_text;

/// `_wp_admin_dashboard_network_right_now()` for the signed-in `env.user`: `{actions, text, search, resultHtml,
/// endHtml}`. `actions` holds Create a New Site and Create a New User for the users who may use them; `text` the
/// network's site and user counts.
pub fn network_right_now(p: &ContentPorts, env: &WidgetEnv<'_>) -> WidgetOutcome {
    let h = p.helpers.as_ref();
    let user = Some(env.user);

    let mut actions = Vec::with_capacity(2);
    for (cap, key, text, url) in [
        (
            "create_sites",
            "create-site",
            "Create a New Site",
            "network/site-new.php",
        ),
        (
            "create_users",
            "create-user",
            "Create a New User",
            "network/user-new.php",
        ),
    ] {
        if p.identity.can(user, cap, &[]) {
            actions.push(Value::map([
                ("key", Value::from(key)),
                ("text", Value::from(h.translate(text))),
                ("url", Value::from(url)),
            ]));
        }
    }

    let (users, blogs) = h.network_counts();
    let user_text = sprintf(
        &h.translate_plural("%s user", "%s users", users),
        &[&h.number_format_i18n(users)],
    );
    let blog_text = sprintf(
        &h.translate_plural("%s site", "%s sites", blogs),
        &[&h.number_format_i18n(blogs)],
    );
    let text = dashboard_text(
        h,
        &sprintf(
            &h.translate("You have %1$s and %2$s."),
            &[&blog_text, &user_text],
        ),
    );

    let result_html = actions_html(p, env.scope, &["wpmuadminresult"]);
    let end_html = actions_html(p, env.scope, &["mu_rightnow_end", "mu_activity_box_end"]);

    WidgetOutcome::Data(Value::map([
        ("actions", Value::List(actions)),
        ("text", Value::from(text)),
        (
            "search",
            Value::map([
                ("users", Value::from("network/users.php")),
                ("sites", Value::from("network/sites.php")),
            ]),
        ),
        ("resultHtml", result_html.map_or(Value::Null, Value::from)),
        ("endHtml", end_html.map_or(Value::Null, Value::from)),
    ]))
}
