//! The scripts and styles a classic screen's callbacks enqueue (`wp_admin_capture_assets()` and
//! `_wp_admin_captured_assets()`), read through the `Dependencies` ports.
//!
//! Only what the run added to a queue is listed, with its dependencies, in load order. A URL is resolved as the
//! loaders resolve it (base URL, `ver`, the `script_loader_src` or `style_loader_src` filter); only http(s) URLs are
//! listed. Ruling R5: a URL on the site's origin is made root-relative only when the admin is served from the
//! site's origin, since an admin elsewhere has no proxy; otherwise it stays absolute.

use std::rc::Rc;

use speedyspec_admin_contracts::{CapturedAsset, CapturedAssets};
use speedyspec_hooks::{Key, Value};
use speedyspec_wp_scripts_contracts::{Dependencies, DependencyKind};

use super::capture::php;
use crate::wp::{is_string, php_bytes, text_of, truthy};

/// A URL's parts, as far as origins and root-relative URLs need them.
struct Url<'a> {
    scheme: String,
    host: String,
    port: u16,
    /// The path and query (no fragment); empty when the URL has no path.
    path_query: &'a str,
}

fn parse_url(url: &str) -> Option<Url<'_>> {
    let (scheme, rest) = url.split_once("://")?;
    if scheme.is_empty()
        || !scheme
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"+-.".contains(&b))
    {
        return None;
    }
    let scheme = scheme.to_ascii_lowercase();
    let end = rest.find(['/', '?', '#']).unwrap_or(rest.len());
    let (authority, tail) = rest.split_at(end);
    let host_port = authority.rsplit_once('@').map_or(authority, |(_, h)| h);
    // An IPv6 host is bracketed: its port follows the `]`.
    let port_at = match host_port.rfind(']') {
        Some(close) => host_port[close..].find(':').map(|i| close + i),
        None => host_port.rfind(':'),
    };
    let (host, port) = match port_at {
        Some(at) => (
            &host_port[..at],
            Some(host_port[at + 1..].parse::<u16>().ok()?),
        ),
        None => (host_port, None),
    };
    if host.is_empty() {
        return None;
    }
    let default = if scheme == "https" { 443 } else { 80 };
    let path_query = tail.split('#').next().unwrap_or("");
    Some(Url {
        scheme,
        host: host.to_ascii_lowercase(),
        port: port.unwrap_or(default),
        path_query,
    })
}

/// `_wp_admin_url_origin()`: `scheme://host:port`, lower case; empty when the URL has none.
fn origin(url: &str) -> String {
    parse_url(url).map_or_else(String::new, |u| {
        format!("{}://{}:{}", u.scheme, u.host, u.port)
    })
}

/// The site's origins and whether URLs on them are made root-relative.
struct Origins {
    site_scheme: String,
    site: Vec<String>,
    root_relative: bool,
}

impl Origins {
    fn new(admin_origin: Option<&str>) -> Self {
        let url_of = |name: &str| php(name, &[]).map(|v| text_of(&v)).unwrap_or_default();
        let site_url = url_of("site_url");
        let site_origin = origin(&site_url);
        let site: Vec<String> = [site_origin.clone(), origin(&url_of("home_url"))]
            .into_iter()
            .filter(|o| !o.is_empty())
            .collect();
        Origins {
            site_scheme: parse_url(&site_url).map_or_else(|| "http".into(), |u| u.scheme),
            root_relative: !site_origin.is_empty()
                && admin_origin.is_some_and(|admin| origin(admin) == site_origin),
            site,
        }
    }

    /// `_wp_admin_root_relative()` under Ruling R5: the URL to list and whether it is on the site's origin; `None`
    /// for a URL that is not http(s).
    fn resolve(&self, url: &str) -> Option<(String, bool)> {
        let url = match url.strip_prefix("//") {
            Some(rest) => format!("{}://{rest}", self.site_scheme),
            None => url.to_owned(),
        };
        let parsed = parse_url(&url)?;
        if parsed.scheme != "http" && parsed.scheme != "https" {
            return None;
        }
        let here = format!("{}://{}:{}", parsed.scheme, parsed.host, parsed.port);
        if !self.site.contains(&here) {
            return Some((url, false));
        }
        if !self.root_relative {
            return Some((url, true));
        }
        let path_query = if parsed.path_query.starts_with('/') {
            parsed.path_query.to_owned()
        } else {
            format!("/{}", parsed.path_query)
        };
        Some((path_query, true))
    }
}

/// `_wp_admin_asset_src()`: the URL as the loader resolves it; empty for a handle without a source.
fn asset_src(
    dependencies: &dyn Dependencies,
    handle: &str,
    src: &str,
    ver: Option<&str>,
) -> String {
    if src.is_empty() {
        return String::new();
    }
    let absolute =
        src.starts_with("//") || src.starts_with("http://") || src.starts_with("https://");
    let content_url = dependencies.content_url();
    let mut url = if absolute || (!content_url.is_empty() && src.starts_with(&content_url)) {
        src.to_owned()
    } else {
        format!("{}{src}", dependencies.base_url())
    };
    if let Some(ver) = ver {
        url = php(
            "add_query_arg",
            &[
                Value::Str("ver".into()),
                Value::Str(ver.to_owned()),
                Value::Str(url.clone()),
            ],
        )
        .map(|v| text_of(&v))
        .unwrap_or(url);
    }
    let filter = match dependencies.kind() {
        DependencyKind::Scripts => "script_loader_src",
        DependencyKind::Styles => "style_loader_src",
    };
    match php(
        "apply_filters",
        &[
            Value::Str(filter.into()),
            Value::Str(url),
            Value::Str(handle.to_owned()),
        ],
    ) {
        Ok(filtered) if is_string(&filtered) => {
            String::from_utf8_lossy(&php_bytes(&filtered)).into_owned()
        }
        _ => String::new(),
    }
}

/// `wp_styles()->$name( ...$args )` when the prepared release has that method; `None` otherwise.
fn styles_call(name: &str, args: &[Value]) -> Option<Value> {
    let exists = php("function_exists", &[Value::Str("wp_styles".into())]).ok()?;
    if !truthy(&exists) {
        return None;
    }
    let styles = php("wp_styles", &[]).ok()?;
    let has = php(
        "method_exists",
        &[styles.clone(), Value::Str(name.to_owned())],
    )
    .ok()?;
    if !truthy(&has) {
        return None;
    }
    speedyspec_php::call_catching(
        &Value::Array(vec![
            (Key::Int(0), styles),
            (Key::Int(1), Value::Str(name.to_owned())),
        ]),
        args,
    )
    .ok()
}

/// `wp_styles()->get_data( $handle, $key )` as text (empty when there is none).
fn style_data(handle: &str, key: &str) -> Value {
    styles_call(
        "get_data",
        &[Value::Str(handle.to_owned()), Value::Str(key.to_owned())],
    )
    .unwrap_or(Value::Null)
}

/// `_wp_admin_captured_rtl_style()`: the entries that replace a style's entry when the text direction is
/// right-to-left and it has a right-to-left stylesheet; `None` otherwise.
fn rtl_style(origins: &Origins, asset: &CapturedAsset) -> Option<Vec<CapturedAsset>> {
    let rtl_src = styles_call("get_rtl_src", &[Value::Str(asset.handle.clone())])?;
    if !is_string(&rtl_src) {
        return None;
    }
    let (src, same_origin) = origins.resolve(&text_of(&rtl_src))?;
    let mut rtl = CapturedAsset {
        src,
        same_origin,
        ..asset.clone()
    };
    if text_of(&style_data(&asset.handle, "rtl")) == "replace" {
        return Some(vec![rtl]);
    }
    rtl.handle = format!("{}-rtl", asset.handle);
    let ltr = CapturedAsset {
        after: String::new(),
        ..asset.clone()
    };
    Some(vec![ltr, rtl])
}

/// `_wp_admin_captured_assets()`: `handles` and their dependencies, in load order.
fn captured(
    dependencies: &dyn Dependencies,
    origins: &Origins,
    handles: &[String],
) -> Vec<CapturedAsset> {
    let scripts = dependencies.kind() == DependencyKind::Scripts;
    let mut assets = Vec::new();
    for handle in dependencies.load_order(handles) {
        let Some(registered) = dependencies.registered(&handle) else {
            continue;
        };
        if !scripts && truthy(&style_data(&handle, "conditional")) {
            // As WP_Styles::do_item(): conditional styles are not printed.
            continue;
        }
        let mut asset = CapturedAsset {
            handle: handle.clone(),
            src: String::new(),
            same_origin: true,
            data: String::new(),
            before: String::new(),
            after: registered.after.join("\n"),
            translations: String::new(),
            media: String::new(),
        };
        if scripts {
            asset.data = registered.data.clone();
            asset.before = registered.before.join("\n");
            asset.translations = dependencies.translations(&handle).unwrap_or_default();
        } else {
            asset.media = if registered.media.is_empty() {
                "all".into()
            } else {
                registered.media.clone()
            };
        }
        let src = asset_src(
            dependencies,
            &handle,
            &registered.src,
            registered.ver.as_deref(),
        );
        if !src.is_empty() {
            // Not an http(s) URL (`javascript:`, `data:`): not listed.
            let Some((url, same_origin)) = origins.resolve(&src) else {
                continue;
            };
            asset.src = url;
            asset.same_origin = same_origin;
            if !scripts && let Some(entries) = rtl_style(origins, &asset) {
                assets.extend(entries);
                continue;
            }
        } else if [
            &asset.data,
            &asset.before,
            &asset.after,
            &asset.translations,
        ]
        .iter()
        .all(|s| s.is_empty())
        {
            // A handle that only groups its dependencies.
            continue;
        }
        assets.push(asset);
    }
    assets
}

/// `wp_admin_capture_assets( $run )`: what `run` queued. A registry that is not bound lists nothing.
pub(crate) fn capture(
    scripts: Option<&Rc<dyn Dependencies>>,
    styles: Option<&Rc<dyn Dependencies>>,
    admin_origin: Option<&str>,
    run: &mut dyn FnMut(),
) -> CapturedAssets {
    let scripts_before = scripts.map(|d| d.queue()).unwrap_or_default();
    let styles_before = styles.map(|d| d.queue()).unwrap_or_default();
    run();
    let origins = Origins::new(admin_origin);
    let added = |dependencies: Option<&Rc<dyn Dependencies>>, before: &[String]| {
        dependencies.map_or_else(Vec::new, |d| {
            let new: Vec<String> = d
                .queue()
                .into_iter()
                .filter(|h| !before.contains(h))
                .collect();
            captured(d.as_ref(), &origins, &new)
        })
    };
    let ajaxurl = php("admin_url", &[Value::Str("admin-ajax.php".into())])
        .ok()
        .and_then(|url| origins.resolve(&text_of(&url)))
        .map(|(url, _)| url)
        .unwrap_or_default();
    CapturedAssets {
        scripts: added(scripts, &scripts_before),
        styles: added(styles, &styles_before),
        ajaxurl,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn origins(root_relative: bool) -> Origins {
        Origins {
            site_scheme: "https".into(),
            site: vec!["https://example.test:443".into()],
            root_relative,
        }
    }

    #[test]
    fn same_origin_is_root_relative_only_when_the_admin_is_there() {
        let url = "https://Example.test/wp-includes/js/a.js?ver=1#x";
        assert_eq!(
            origins(true).resolve(url),
            Some(("/wp-includes/js/a.js?ver=1".into(), true))
        );
        assert_eq!(origins(false).resolve(url), Some((url.into(), true)));
    }

    #[test]
    fn other_origins_stay_absolute_and_other_schemes_are_dropped() {
        assert_eq!(
            origins(true).resolve("https://cdn.test/a.js"),
            Some(("https://cdn.test/a.js".into(), false))
        );
        assert_eq!(
            origins(true).resolve("//example.test:443/a.js"),
            Some(("/a.js".into(), true))
        );
        assert_eq!(origins(true).resolve("javascript:alert(1)"), None);
        assert_eq!(origins(true).resolve("data://x"), None);
        assert_eq!(
            origins(true).resolve("https://example.test"),
            Some(("/".into(), true))
        );
    }

    #[test]
    fn origin_has_its_default_port() {
        assert_eq!(origin("http://A.test/x"), "http://a.test:80");
        assert_eq!(origin("https://a.test:8443"), "https://a.test:8443");
        assert_eq!(origin("/relative"), "");
    }
}
