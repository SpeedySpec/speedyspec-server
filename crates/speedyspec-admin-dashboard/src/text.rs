//! The reference's small text helpers of the Dashboard (`dashboard-page.php`).

use speedyspec_admin_content::ContentHelpers;

/// `_wp_admin_dashboard_path( $url )`: an admin URL made a path relative to `wp-admin/` (`network/…` for the network
/// admin, `user/…` for the user admin, both only on a multisite); a path that is already relative is kept, a URL
/// elsewhere is kept absolute.
pub fn dashboard_path(h: &dyn ContentHelpers, multisite: bool, url: &str) -> String {
    let mut bases: Vec<(&str, String)> = Vec::with_capacity(3);
    if multisite {
        bases.push(("network/", h.network_admin_url()));
        bases.push(("user/", h.user_admin_url()));
    }
    bases.push(("", h.admin_url("")));
    for (prefix, base) in bases {
        // `str_starts_with()` is true for an empty base, as `strip_prefix` is.
        if let Some(rest) = url.strip_prefix(base.as_str()) {
            return format!("{prefix}{rest}");
        }
    }
    url.to_owned()
}

/// `_wp_admin_dashboard_text( $text )`: escaped text's character references decoded
/// (`html_entity_decode( $text, ENT_QUOTES | ENT_HTML5, 'UTF-8' )`).
pub fn dashboard_text(h: &dyn ContentHelpers, text: &str) -> String {
    h.entity_decode(text)
}
