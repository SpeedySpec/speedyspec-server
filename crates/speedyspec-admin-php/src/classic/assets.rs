//! The scripts and styles a classic screen's callbacks enqueue (`wp_admin_capture_assets()` and
//! `_wp_admin_captured_assets()`), read through the `Dependencies` ports.
//!
//! Only what the run added to a queue is listed, with its dependencies, in load order. A URL is resolved as the
//! loaders resolve it (base URL, `ver`, the `script_loader_src` or `style_loader_src` filter); only http(s) URLs are
//! listed. Ruling R5: a URL on the site's origin is made root-relative only when the admin is served from the
//! site's origin, since an admin elsewhere has no proxy; otherwise it stays absolute. With no admin base the admin is
//! the site's own `/wp-admin/`, so such URLs are root-relative (Jacob, 2026-12-10, superseding R5's absolute URLs
//! without a base).

use std::rc::Rc;

use speedyspec_admin_contracts::{CapturedAsset, CapturedAssets};
use speedyspec_hooks::Value;
use speedyspec_wp_scripts_contracts::{Dependencies, Dependency, DependencyKind};

use super::capture::php;
use crate::wp::{is_string, php_bytes, text_of};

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

/// The site's origins, and the one origin whose URLs are made root-relative.
///
/// `sameOrigin` counts the site's and the home's origins (not the admin's own, which under Ruling R5 is either the
/// site's or one with no proxy). A URL is made root-relative only when its origin is the site's and the admin is
/// served from that same origin (as it is with no admin base): a home origin that differs from the site's would
/// otherwise load from the admin's host.
pub(crate) struct Origins {
    site_scheme: String,
    site: Vec<String>,
    relative: Option<String>,
}

impl Origins {
    pub(crate) fn new(admin_origin: Option<&str>) -> Self {
        let url_of = |name: &str| php(name, &[]).map(|v| text_of(&v)).unwrap_or_default();
        let site_url = url_of("site_url");
        let site_origin = origin(&site_url);
        let site: Vec<String> = [site_origin.clone(), origin(&url_of("home_url"))]
            .into_iter()
            .filter(|o| !o.is_empty())
            .collect();
        let relative = relative_origin(&site_origin, admin_origin);
        Origins {
            site_scheme: parse_url(&site_url).map_or_else(|| "http".into(), |u| u.scheme),
            site,
            relative,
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
        let same_origin = self.site.contains(&here);
        if self.relative.as_ref() != Some(&here) {
            return Some((url, same_origin));
        }
        let path_query = if parsed.path_query.starts_with('/') {
            parsed.path_query.to_owned()
        } else {
            format!("/{}", parsed.path_query)
        };
        Some((path_query, true))
    }
}

/// The origin whose URLs are made root-relative: the site's (`site_origin`), when the admin is served from it, that is
/// when `admin_origin` (the request's admin base) is the site's or there is none.
fn relative_origin(site_origin: &str, admin_origin: Option<&str>) -> Option<String> {
    (!site_origin.is_empty() && admin_origin.is_none_or(|admin| origin(admin) == site_origin))
        .then(|| site_origin.to_owned())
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

/// `_wp_admin_captured_rtl_style()`: the entries that replace a style's entry when it has a right-to-left stylesheet
/// for the current text direction; `None` otherwise.
fn rtl_style(
    origins: &Origins,
    registered: &Dependency,
    asset: &CapturedAsset,
) -> Option<Vec<CapturedAsset>> {
    let (src, same_origin) = origins.resolve(registered.rtl_src.as_deref()?)?;
    let mut rtl = CapturedAsset {
        src,
        same_origin,
        ..asset.clone()
    };
    if registered.rtl_replace {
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
pub(crate) fn captured(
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
        if !scripts && !registered.conditional.is_empty() {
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
            if !scripts && let Some(entries) = rtl_style(origins, &registered, &asset) {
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
    if crate::exit_answer::exiting() {
        // The request is ending: PHP is not called into again.
        return CapturedAssets {
            scripts: Vec::new(),
            styles: Vec::new(),
            ajaxurl: String::new(),
        };
    }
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
    CapturedAssets {
        scripts: added(scripts, &scripts_before),
        styles: added(styles, &styles_before),
        ajaxurl: ajax_url(&origins),
    }
}

/// `_wp_admin_root_relative( admin_url( 'admin-ajax.php' ) )['url']`: the classic `ajaxurl`.
pub(crate) fn ajax_url(origins: &Origins) -> String {
    php("admin_url", &[Value::Str("admin-ajax.php".into())])
        .ok()
        .and_then(|url| origins.resolve(&text_of(&url)))
        .map(|(url, _)| url)
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn origins(root_relative: bool) -> Origins {
        Origins {
            site_scheme: "https".into(),
            site: vec![
                "https://example.test:443".into(),
                "https://www.example.test:443".into(),
            ],
            relative: root_relative.then(|| "https://example.test:443".into()),
        }
    }

    #[test]
    fn the_relative_origin_is_the_sites_unless_the_admin_is_elsewhere() {
        let site = "https://example.test:443";
        // No admin base: the admin is the site's own `/wp-admin/`.
        assert_eq!(relative_origin(site, None).as_deref(), Some(site));
        assert_eq!(
            relative_origin(site, Some("https://EXAMPLE.test/admin/")).as_deref(),
            Some(site)
        );
        assert_eq!(relative_origin(site, Some("https://admin.test")), None);
        assert_eq!(relative_origin("", None), None);
    }

    #[test]
    fn a_home_origin_apart_from_the_site_stays_absolute() {
        let home = "https://www.example.test/wp-content/x.js";
        assert_eq!(origins(true).resolve(home), Some((home.into(), true)));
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
