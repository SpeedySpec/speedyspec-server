//! What the Dashboard's help depends on (`_wp_admin_dashboard_help()`, [`help`]): the site and user Dashboards share
//! the classic screen's help, whose Content tab lists the boxes the user may have and whose sidebar links to the
//! version's page (none for a development version); the network Dashboard has its own tabs, which depend on nothing.
//!
//! Pattern: Transaction Script.

use speedyspec_admin_content::ContentPorts;
use speedyspec_admin_contracts::{AdminContext, AdminError};
use speedyspec_operation_contracts::Value;
use speedyspec_wp_dashboard_contracts::DashboardSetup;

use crate::dashboard::part_failed;

/// The reference's `preg_match( '/alpha|beta|RC/', $wp_version )`: a development version (case-sensitive).
fn development(version: &str) -> bool {
    ["alpha", "beta", "RC"]
        .iter()
        .any(|tag| version.contains(tag))
}

/// `_wp_admin_dashboard_help( $context )` for `user`: `{set: "network"}` on the network Dashboard; otherwise `set`
/// `site`, whether the Welcome, Site Health Status, At a Glance, Recent Comments and Quick Draft boxes are listed,
/// the version (`get_bloginfo( 'version', 'display' )`) and its documentation page. `_wp_dashboard_has_received_comments()`
/// may write its option, as in the reference.
pub fn help(
    p: &ContentPorts,
    dashboard: &dyn DashboardSetup,
    user: u64,
    context: AdminContext,
) -> Result<Value, AdminError> {
    if context == AdminContext::Network {
        return Ok(Value::map([("set", Value::from("network"))]));
    }

    let h = p.helpers.as_ref();
    let version = h.wp_version();
    let version_url = if development(&version) {
        Value::Null
    } else {
        // A format a gettext filter may rewrite: PHP's `sprintf()`.
        let format = h.esc_url(
            &h.translate("https://wordpress.org/documentation/wordpress-version/version-%s/"),
        );
        let title = h.sanitize_title(&version);
        Value::from(h.sprintf(&format, &[Value::from(title)]))
    };

    let me = Some(user);
    let welcome = p.identity.can(me, "edit_theme_options", &[]);
    let site_health = p.identity.can(me, "view_site_health_checks", &[]);
    let glance = p.identity.can(me, "edit_posts", &[]);
    let comments = dashboard
        .has_received_comments()
        .map_err(|_| part_failed())?;
    // `is_blog_admin()`: `WP_BLOG_ADMIN`, defined for the site context only.
    let quick_draft = context == AdminContext::Site && p.identity.can(me, "edit_posts", &[]);

    Ok(Value::map([
        ("set", Value::from("site")),
        ("welcome", Value::Bool(welcome)),
        ("siteHealth", Value::Bool(site_health)),
        ("glance", Value::Bool(glance)),
        ("comments", Value::Bool(comments)),
        ("quickDraft", Value::Bool(quick_draft)),
        ("version", Value::from(version)),
        ("versionUrl", version_url),
    ]))
}
