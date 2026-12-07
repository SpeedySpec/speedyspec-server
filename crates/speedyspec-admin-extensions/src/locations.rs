//! Where a write on the Plugins list returns to.

use std::collections::BTreeMap;

use crate::ExtensionHelpers;
use crate::value::{int_of, urlencode};

/// `wp_admin_plugin_list_location( $list_query, $args )`: `self_admin_url( 'plugins.php?<args>&plugin_status=…&paged=…&s=…' )`,
/// each of `args` as `key=urlencode(value)` in order, then the view (default `all`), the page (`max( 1, (int) paged )`,
/// default 1) and the search (default empty), url-encoded. `self_admin_url()` is `admin_url()` here: the REST path is
/// never in the network admin (R11).
pub fn plugin_list_location(
    helpers: &dyn ExtensionHelpers,
    list: &BTreeMap<String, String>,
    args: &[(&str, &str)],
) -> String {
    let mut query: Vec<String> = args
        .iter()
        .map(|(key, value)| format!("{key}={}", urlencode(value)))
        .collect();
    let status = list.get("plugin_status").map_or("all", String::as_str);
    let paged = list.get("paged").map_or(1, |p| int_of(p)).max(1);
    let search = list.get("s").map_or("", String::as_str);
    query.push(format!("plugin_status={}", urlencode(status)));
    query.push(format!("paged={paged}"));
    query.push(format!("s={}", urlencode(search)));
    helpers.admin_url_to(&format!("plugins.php?{}", query.join("&")))
}
