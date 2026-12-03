//! A classic screen's page (`core/legacy`): `wp_admin_resolve_legacy_page()` through `ClassicAdmin::resolve_legacy`
//! (which checks access with the classic menu), answered as the router's `get_page()` answers it.
//!
//! Ruling R1: a plugin page (a `page` query argument) also names its plugin screen route, `legacy.screen` =
//! `screens/<page>`, for the static admin to load; core classic screens keep `legacy.src` alone.

use speedyspec_admin_contracts::MenuTree;
use speedyspec_operation_contracts::Value;

use crate::ShellPorts;
use crate::page_lookup::parse_query;

/// `wp_admin_resolve_legacy_page( $lookup )` for `user`: `{path, title, component, legacy, menuCurrent?}`, or
/// `None` when it is no classic screen the user may open.
pub(crate) fn resolve_legacy(ports: &ShellPorts, lookup: &str, user: u64) -> Option<Value> {
    ports.classic_admin.resolve_legacy(lookup, Some(user))
}

/// The router's page for a classic screen `legacy` resolved for the requested `path` (`lookup` with its area's
/// prefix).
pub(crate) fn legacy_page(
    ports: &ShellPorts,
    path: &str,
    lookup: &str,
    legacy: &Value,
    tree: &MenuTree,
) -> Value {
    let text = |key: &str| match legacy.get(key) {
        Some(Value::String(s)) => s.clone(),
        _ => String::new(),
    };
    let mut title = ports.helpers.strip_tags(&text("title"));
    if title.is_empty() {
        title = parent_label(ports, tree, &text("path"));
    }
    let mut screen = legacy.get("legacy").cloned().unwrap_or_else(empty_map);
    if let (Value::Map(fields), Some(page)) = (&mut screen, plugin_page(lookup)) {
        fields.insert(
            "screen".to_owned(),
            Value::from(format!("screens/{}", path_segment(&page))),
        );
    }
    let mut page = Value::map([
        ("path", Value::from(path)),
        ("title", Value::from(title)),
        (
            "component",
            legacy.get("component").cloned().unwrap_or(Value::Null),
        ),
        ("textDomains", Value::List(vec![Value::from("default")])),
        ("data", empty_map()),
        ("legacy", screen),
    ]);
    if let (Value::Map(fields), Some(current)) = (&mut page, legacy.get("menuCurrent")) {
        fields.insert("menuCurrent".to_owned(), current.clone());
    }
    page
}

/// `{}`.
pub(crate) fn empty_map() -> Value {
    Value::map(Vec::<(String, Value)>::new())
}

/// The plugin page a path names: its `page` query argument, when it is a non-empty string.
fn plugin_page(lookup: &str) -> Option<String> {
    let (_, query) = lookup.split_once('?')?;
    parse_query(query)
        .into_iter()
        .find(|(key, _)| key == "page")
        .and_then(|(_, value)| value)
        .filter(|page| !page.is_empty())
}

/// `page` as one path segment of the plugin screen route (`ss-admin-api/v1/screens/{page}`): every byte but the
/// unreserved ones percent-encoded, `/` included.
fn path_segment(page: &str) -> String {
    page.bytes()
        .map(|b| match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                (b as char).to_string()
            }
            b => format!("%{b:02X}"),
        })
        .collect()
}

/// `get_parent_label()`: the label of the menu item at `path`, else of the top-level item whose child it is, else
/// "Administration".
fn parent_label(ports: &ShellPorts, tree: &MenuTree, path: &str) -> String {
    if let Some(item) = tree
        .0
        .iter()
        .find(|item| item.path.as_str() == path && !item.label.is_empty())
    {
        return ports.helpers.strip_tags(&item.label);
    }
    for item in &tree.0 {
        if !item.label.is_empty() && item.children.iter().any(|c| c.path.as_str() == path) {
            return ports.helpers.strip_tags(&item.label);
        }
    }
    ports.helpers.translate("Administration")
}
