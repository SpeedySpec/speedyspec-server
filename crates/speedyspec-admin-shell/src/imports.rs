//! The router's import map: `get_imports()` and `make_root_relative()`, with Ruling R5.
//!
//! The modules are those of the registered pages the user may open, of the winning replacements and of every slot,
//! as `wp_script_modules()->get_urls()` resolves them. Where the reference makes a URL root-relative for the admin's
//! proxy, this API does so only when the detached admin is served from the site's own origin (Ruling R5), which it is
//! when the request names no admin base (the site's own `/wp-admin/`, Jacob 2026-12-10): a static admin elsewhere has
//! no proxy, so its URLs stay absolute.

use std::collections::BTreeMap;

use speedyspec_admin_contracts::AdminPage;
use speedyspec_operation_contracts::Value;

use crate::ShellPorts;
use crate::router::page_capability;

/// `url`'s origin (`scheme://host:port`, lower case, the port always written) and the rest from its path; `None`
/// for a URL that is not absolute `http(s)`. A protocol-relative URL takes `default_scheme`.
fn origin_and_path(url: &str, default_scheme: &str) -> Option<(String, String)> {
    let (scheme, rest) = match url.strip_prefix("//") {
        Some(rest) => (default_scheme.to_ascii_lowercase(), rest),
        None => {
            let (scheme, rest) = url.split_once("://")?;
            (scheme.to_ascii_lowercase(), rest)
        }
    };
    let default_port = match scheme.as_str() {
        "http" => 80,
        "https" => 443,
        _ => return None,
    };
    let end = rest.find(['/', '?', '#']).unwrap_or(rest.len());
    let (authority, path) = rest.split_at(end);
    let host_port = authority.rsplit_once('@').map_or(authority, |(_, h)| h);
    // `[v6]:port`, `host:port`, or the host alone.
    let (host, port) = match host_port.strip_prefix('[') {
        Some(v6) => {
            let (inside, after) = v6.split_once(']')?;
            (&host_port[..inside.len() + 2], after.strip_prefix(':'))
        }
        None => match host_port.rsplit_once(':') {
            Some((host, port)) => (host, Some(port)),
            None => (host_port, None),
        },
    };
    let port = match port {
        None | Some("") => default_port,
        Some(port) => port.parse::<u16>().ok()?,
    };
    if host.is_empty() {
        return None;
    }
    let path = path.split('#').next().unwrap_or_default();
    let path = if path.starts_with('/') {
        path.to_owned()
    } else {
        format!("/{path}")
    };
    Some((
        format!("{scheme}://{}:{port}", host.to_ascii_lowercase()),
        path,
    ))
}

/// `make_root_relative()` under Ruling R5: root-relative when the admin is served from the site's origin (as it is
/// with no admin base, `admin_origin` `None`) and the URL is on that origin; otherwise the URL as it is.
fn root_relative(url: &str, site_url: &str, admin_origin: Option<&str>) -> String {
    let scheme = site_url.split_once("://").map_or("http", |(s, _)| s);
    let Some((site, _)) = origin_and_path(site_url, scheme) else {
        return url.to_owned();
    };
    let admin_here = admin_origin
        .is_none_or(|a| origin_and_path(a, scheme).is_some_and(|(origin, _)| origin == site));
    match origin_and_path(url, scheme) {
        Some((origin, path)) if admin_here && origin == site => path,
        _ => url.to_owned(),
    }
}

/// The module ids the user may load (`get_imports()`'s `$ids`): pages the user may open, then the replacements'
/// modules, then the slots'.
fn module_ids(
    ports: &ShellPorts,
    user: u64,
    pages: &[AdminPage],
    replacements: &Value,
    slots: &Value,
) -> Vec<String> {
    let mut ids = Vec::new();
    for page in pages {
        if let Some(module) = page.module.as_deref().filter(|m| !m.is_empty())
            && ports.identity.can(Some(user), &page_capability(page), &[])
        {
            ids.push(module.to_owned());
        }
    }
    let module_of = |entry: &Value| match entry.get("module") {
        Some(Value::String(module)) => Some(module.clone()),
        _ => None,
    };
    if let Value::Map(winners) = replacements {
        ids.extend(winners.values().filter_map(module_of));
    }
    if let Value::Map(contracts) = slots {
        for slots in contracts.values() {
            if let Value::Map(slots) = slots {
                for entries in slots.values() {
                    if let Value::List(entries) = entries {
                        ids.extend(entries.iter().filter_map(module_of));
                    }
                }
            }
        }
    }
    ids
}

/// The import map's `imports`, or `None` when no script module registry is bound (the `scripts` area).
pub(crate) fn imports(
    ports: &ShellPorts,
    user: u64,
    pages: &[AdminPage],
    replacements: &Value,
    slots: &Value,
) -> Option<Value> {
    let modules = ports.modules.as_ref()?;
    let ids = module_ids(ports, user, pages, replacements, slots);
    let urls: BTreeMap<String, String> = if ids.is_empty() {
        BTreeMap::new()
    } else {
        modules.urls(&ids)
    };
    let site_url = ports.helpers.site_url();
    let admin_origin = ports.helpers.admin_origin();
    Some(Value::map(urls.into_iter().map(|(id, url)| {
        let url = root_relative(&url, &site_url, admin_origin.as_deref());
        (id, Value::from(url))
    })))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn same_origin_only() {
        let site = "https://site.test";
        let url = "https://site.test/wp-content/plugins/a/m.js?ver=1";
        assert_eq!(
            root_relative(url, site, Some("https://site.test:443")),
            "/wp-content/plugins/a/m.js?ver=1"
        );
        assert_eq!(root_relative(url, site, Some("https://admin.test")), url);
        // No admin base: the admin is the site's own `/wp-admin/`.
        assert_eq!(
            root_relative(url, site, None),
            "/wp-content/plugins/a/m.js?ver=1"
        );
        assert_eq!(
            root_relative("https://cdn.test/m.js", site, None),
            "https://cdn.test/m.js"
        );
        assert_eq!(
            root_relative("https://cdn.test/m.js", site, Some(site)),
            "https://cdn.test/m.js"
        );
        assert_eq!(
            root_relative("//site.test/wp-includes/x.js", site, Some(site)),
            "/wp-includes/x.js"
        );
    }
}
