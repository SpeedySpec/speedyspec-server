//! Hosted anywhere: the admin's origin allow list on `allowed_http_origins` and its hosts on `allowed_redirect_hosts`
//! (as the reference's `_wp_admin_allow_detached_origin()` and `_wp_admin_allow_detached_redirect_host()`), and, in the
//! admin API app only, the request's admin base URL (`X-SS-Admin-Base`) behind `admin_url()`, `network_admin_url()`
//! and `user_admin_url()`. Endpoints the static admin cannot serve ([`SITE_ENDPOINTS`]) stay on the site.
//!
//! The base is read once as each request starts (the URL filters must work outside any admin route) and is honoured
//! only when [`AdminBase::from_header`] accepts it (an http(s) URL on an allowed origin, without userinfo, query or
//! fragment) and its path is plain (no empty or dot segment, no character outside a URL path's). A refused base
//! leaves WordPress's URLs as they are. It is forgotten when the request ends.
//!
//! On a request an API token authenticated (R11), the base is trusted from any origin when it is an absolute `https`
//! URL that is otherwise as plain: the caller is the hub's server, not a browser, and the base points the answer's
//! admin links at the hub's admin. Such a base is kept aside as the request starts and used only once the token is
//! verified.
//!
//! A connected installation's worker ([`AdminHosting::with_member_admin_base`]) takes the base from the front's
//! [`ADMIN_BASE_PARAM`] instead, the base the hub accepted for this request, and never reads `X-SS-Admin-Base`: it
//! has no allow list of its own, and the param is one the front strips from every client request. The param must
//! still be a plain http(s) URL.

use std::cell::RefCell;

use speedyspec_admin::cors::{CorsPolicy, exact_origins};
use speedyspec_admin_contracts::{AdminBase, AdminError, AdminOrigins};
use speedyspec_front_wire::ADMIN_BASE_PARAM;
use speedyspec_hooks::{Key, Value};
use speedyspec_php::native::NativeError;

use crate::wp::{call, text_of, truthy};

/// The `allowed_http_origins` callback.
pub(crate) const ALLOWED_ORIGINS_FILTER: &str = "_ss_admin_allowed_http_origins";
/// The `admin_url` callback.
pub(crate) const ADMIN_URL_FILTER: &str = "_ss_admin_base_admin_url";
/// The `network_admin_url` callback.
pub(crate) const NETWORK_ADMIN_URL_FILTER: &str = "_ss_admin_base_network_admin_url";
/// The `user_admin_url` callback.
pub(crate) const USER_ADMIN_URL_FILTER: &str = "_ss_admin_base_user_admin_url";
/// The `allowed_redirect_hosts` callback.
pub(crate) const REDIRECT_HOSTS_FILTER: &str = "_ss_admin_allowed_redirect_hosts";

/// The `wp-admin` files only WordPress serves (AJAX, form posts, uploads, concatenated assets): their admin URLs keep
/// the site's base whatever the admin base.
pub const SITE_ENDPOINTS: [&str; 5] = [
    "admin-ajax.php",
    "admin-post.php",
    "async-upload.php",
    "load-scripts.php",
    "load-styles.php",
];

/// Where a request's admin base comes from.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum BaseSource {
    /// Nowhere: WordPress's admin URLs stay as they are.
    #[default]
    None,
    /// The client's `X-SS-Admin-Base`, on the allow list (the admin API app).
    Header,
    /// The front's [`ADMIN_BASE_PARAM`] (a connected installation's worker).
    FrontParam,
}

/// The origins the detached admin may be served from.
#[derive(Clone, Debug, Default)]
pub struct AdminHosting {
    origins: AdminOrigins,
    exact: Vec<String>,
    admin_base: BaseSource,
}

impl AdminHosting {
    /// The allow list `env` names (`SPEEDYSPEC_ADMIN_ORIGINS`); empty or unset allows nothing, a bad pattern is
    /// `Err(InvalidOrigin)`.
    pub fn from_env(env: &[(String, String)]) -> Result<Self, AdminError> {
        Ok(AdminHosting {
            origins: CorsPolicy::from_env(env)?.origins,
            exact: exact_origins(env)?,
            admin_base: BaseSource::None,
        })
    }

    /// This hosting, honouring a request's `X-SS-Admin-Base` (only the admin API app does: elsewhere any client could
    /// move a public page's admin links, and a cache could keep them).
    pub fn with_admin_base(mut self) -> Self {
        self.admin_base = BaseSource::Header;
        self
    }

    /// This hosting, honouring the admin base the front sends a connected installation's worker
    /// ([`ADMIN_BASE_PARAM`]) and never a client's `X-SS-Admin-Base`.
    pub fn with_member_admin_base(mut self) -> Self {
        self.admin_base = BaseSource::FrontParam;
        self
    }

    /// Whether this is a connected installation's worker's hosting ([`AdminHosting::with_member_admin_base`]).
    pub(crate) fn is_member(&self) -> bool {
        matches!(self.admin_base, BaseSource::FrontParam)
    }

    /// Whether `origin` is on the allow list.
    pub fn allows(&self, origin: &str) -> bool {
        self.origins.allows(origin)
    }

    /// The CORS policy of this allow list.
    pub(crate) fn cors(&self) -> CorsPolicy {
        CorsPolicy {
            origins: self.origins.clone(),
        }
    }
}

thread_local! {
    /// The current request's admin base, `scheme://host[:port]/path/` normalised.
    static BASE: RefCell<Option<String>> = const { RefCell::new(None) };
    /// The current request's admin base off the allow list, honoured only if an API token authenticates it.
    static TOKEN_BASE: RefCell<Option<String>> = const { RefCell::new(None) };
}

/// The current request's admin base: the allow list's, else, on an API token request, the token caller's.
fn current_base() -> Option<String> {
    BASE.with(|b| b.borrow().clone()).or_else(|| {
        crate::auth::token_authenticated()
            .then(|| TOKEN_BASE.with(|b| b.borrow().clone()))
            .flatten()
    })
}

/// The current request's admin origin (`scheme://host[:port]`), from an accepted `X-SS-Admin-Base`.
pub fn request_admin_origin() -> Option<String> {
    current_base().map(|base| split(&base).0.to_owned())
}

/// The current request's accepted admin base (`scheme://host[:port]/path/`), from `X-SS-Admin-Base`.
pub(crate) fn request_admin_base() -> Option<String> {
    BASE.with(|b| b.borrow().clone())
}

/// `url` (`scheme://authority/path…`) as its origin and the rest from the path's `/`.
fn split(url: &str) -> (&str, &str) {
    let after = url.find("://").map_or(0, |i| i + 3);
    match url[after..].find('/') {
        Some(i) => url.split_at(after + i),
        None => (url, ""),
    }
}

/// Whether `path` (from its first `/`, ending with `/`) is plain: RFC 3986 path characters only (no quote, `<`, `>`
/// or space), and no empty, `.` or `..` segment, so that it can neither leave its origin nor break out of an
/// attribute.
fn plain_path(path: &str) -> bool {
    let allowed = |c: char| c.is_ascii_alphanumeric() || "-._~%!$&()*+,;=:@/".contains(c);
    let inner = path
        .strip_prefix('/')
        .and_then(|p| p.strip_suffix('/'))
        .unwrap_or_default();
    path.chars().all(allowed)
        && (path == "/"
            || inner
                .split('/')
                .all(|segment| !segment.is_empty() && segment != "." && segment != ".."))
}

/// The admin base `header` names, normalised (the origin as [`AdminBase::origin`] gives it, the path as sent), when
/// it is acceptable.
pub(crate) fn admin_base(header: &str, origins: &AdminOrigins) -> Option<String> {
    let base = AdminBase::from_header(header, origins)?;
    let (_, path) = split(&base.url);
    // `%2e` is a dot to a URL parser: refused as `.` and `..` are.
    (plain_path(path) && !path.to_ascii_lowercase().contains("%2e"))
        .then(|| format!("{}{path}", base.origin()))
}

/// The admin base `header` names on an API token request (R11): any origin, when it is an absolute `https` URL
/// [`admin_base`] would accept on that origin.
pub(crate) fn token_admin_base(header: &str) -> Option<String> {
    let scheme = "https://";
    if !header
        .get(..scheme.len())
        .is_some_and(|head| head.eq_ignore_ascii_case(scheme))
    {
        return None;
    }
    let end = header[scheme.len()..]
        .find(['/', '?', '#'])
        .map_or(header.len(), |at| scheme.len() + at);
    // Its own origin as the only allowed one: every other check is `admin_base`'s (a userinfo, wildcard or bad
    // host fails it).
    let origins = AdminOrigins::parse_list(&header[..end]).ok()?;
    admin_base(header, &origins)
}

/// The admin base the front sent a member worker (`scheme://host[:port]/path/`), when it is a plain http(s) URL with
/// no userinfo, query or fragment and a plain path; normalised to end with `/`.
pub(crate) fn member_admin_base(value: &str) -> Option<String> {
    let lower = value.to_ascii_lowercase();
    if !(lower.starts_with("https://") || lower.starts_with("http://")) {
        return None;
    }
    let (origin, path) = split(value);
    let authority = &origin[origin.find("://")? + 3..];
    let host_safe = |c: char| c.is_ascii_alphanumeric() || "-.:[]".contains(c);
    if authority.is_empty() || !authority.chars().all(host_safe) {
        return None;
    }
    let path = match path {
        "" => "/".to_owned(),
        p if p.ends_with('/') => p.to_owned(),
        p => format!("{p}/"),
    };
    (plain_path(&path) && !path.to_ascii_lowercase().contains("%2e"))
        .then(|| format!("{}{path}", origin.to_ascii_lowercase()))
}

/// `url` with its `/wp-admin/{section}` prefix (the first in its path) replaced by `base` + `section`; unchanged when
/// it has none.
pub(crate) fn rebase(url: &str, base: &str, section: &str) -> String {
    let (origin, path) = split(url);
    if origin.is_empty() || !origin.contains("://") {
        return url.to_owned();
    }
    let prefix = format!("/wp-admin/{section}");
    let Some(at) = path.find(&prefix) else {
        return url.to_owned();
    };
    let rest = &path[at + prefix.len()..];
    let file = rest[..rest.find(['?', '#']).unwrap_or(rest.len())].trim_start_matches('/');
    if SITE_ENDPOINTS.contains(&file) {
        return url.to_owned();
    }
    format!("{base}{section}{rest}")
}

fn exists(function: &str) -> bool {
    call("function_exists", &[Value::Str(function.to_owned())]).is_ok_and(|v| truthy(&v))
}

fn add_filter(hook: &str, callback: &str, priority: i64) {
    let _ = call(
        "add_filter",
        &[
            Value::Str(hook.to_owned()),
            Value::Str(callback.to_owned()),
            Value::Int(priority),
            Value::Int(1),
        ],
    );
}

/// A `$_SERVER` entry, read through the compiler so the JIT `$_SERVER` is filled.
pub(crate) fn server_var(name: &str) -> Option<String> {
    let code = format!("return $_SERVER['{name}'] ?? null;");
    match speedyspec_php::eval("speedyspec://admin/server", &code) {
        Ok(Value::Str(value)) => Some(value),
        _ => None,
    }
}

/// The request started: the allow list goes on `allowed_http_origins` and `allowed_redirect_hosts` (at 20, after
/// multisite's `redirect_this_site()`, as the reference), and, where the base is honoured, an accepted admin base on
/// the admin URL filters at `PHP_INT_MIN`.
pub(crate) fn request_start(hosting: &AdminHosting) {
    if !exists("add_filter") {
        return;
    }
    add_filter("allowed_http_origins", ALLOWED_ORIGINS_FILTER, 10);
    add_filter("allowed_redirect_hosts", REDIRECT_HOSTS_FILTER, 20);
    match hosting.admin_base {
        BaseSource::None => return,
        BaseSource::Header => {
            let Some(header) = server_var("HTTP_X_SS_ADMIN_BASE") else {
                return;
            };
            if let Some(base) = admin_base(&header, &hosting.origins) {
                BASE.with(|b| *b.borrow_mut() = Some(base));
            } else if let Some(base) = token_admin_base(&header) {
                TOKEN_BASE.with(|b| *b.borrow_mut() = Some(base));
            } else {
                return;
            }
        }
        BaseSource::FrontParam => {
            let Some(base) =
                server_var(ADMIN_BASE_PARAM).and_then(|param| member_admin_base(&param))
            else {
                return;
            };
            BASE.with(|b| *b.borrow_mut() = Some(base));
        }
    }
    for (hook, callback) in [
        ("admin_url", ADMIN_URL_FILTER),
        ("network_admin_url", NETWORK_ADMIN_URL_FILTER),
        ("user_admin_url", USER_ADMIN_URL_FILTER),
    ] {
        add_filter(hook, callback, i64::MIN);
    }
}

/// The request ended: its admin base is forgotten (its filters went with it).
pub(crate) fn request_end() {
    BASE.with(|b| *b.borrow_mut() = None);
    TOKEN_BASE.with(|b| *b.borrow_mut() = None);
}

/// `_ss_admin_base_*( $url )`: `$url` on the request's admin base.
pub(crate) fn base_url(section: &str, args: &[Value]) -> Result<Value, NativeError> {
    let url = args.first().cloned().unwrap_or(Value::Null);
    let Value::Str(text) = &*url.read() else {
        return Ok(url.clone());
    };
    Ok(match current_base() {
        Some(base) => Value::Str(rebase(text, &base, section)),
        None => Value::Str(text.clone()),
    })
}

/// `_ss_admin_allowed_http_origins( $origins )`: the allow list's exact origins added, and the request's `Origin`
/// when a pattern allows it, without duplicates (as `array_unique()`), re-indexed.
pub(crate) fn allowed_http_origins(
    hosting: &AdminHosting,
    args: &[Value],
) -> Result<Value, NativeError> {
    let mut items = list_of(args.first());
    items.extend(hosting.exact.iter().cloned().map(Value::Str));
    if let Some(origin) = server_var("HTTP_ORIGIN").filter(|o| hosting.origins.allows(o)) {
        items.push(Value::Str(origin));
    }
    Ok(unique(items))
}

/// `$value` as a list (`(array)`, values only).
fn list_of(value: Option<&Value>) -> Vec<Value> {
    match value.map(|v| v.read().into_owned()) {
        Some(Value::Array(items)) => items.into_iter().map(|(_, v)| v).collect(),
        Some(Value::Null) | None => Vec::new(),
        Some(other) => vec![other],
    }
}

/// `array_values( array_unique( $items ) )`.
fn unique(items: Vec<Value>) -> Value {
    let mut seen: Vec<String> = Vec::new();
    let mut out = Vec::new();
    for item in items {
        let text = text_of(&item);
        if !seen.contains(&text) {
            seen.push(text);
            out.push((Key::Int(out.len() as i64), item));
        }
    }
    Value::Array(out)
}

/// The host of `origin` (`scheme://host[:port]`).
fn host_of(origin: &str) -> String {
    let authority = split(origin).0;
    let authority = authority.split_once("://").map_or(authority, |(_, a)| a);
    authority
        .rsplit_once(':')
        .map_or(authority, |(host, _)| host)
        .to_ascii_lowercase()
}

/// `_ss_admin_allowed_redirect_hosts( $hosts )`: the hosts of the allow list's exact origins and of the request's
/// accepted admin base added, without duplicates, re-indexed. `wp_safe_redirect( admin_url( … ) )` and
/// `wp_get_referer()` then accept the admin's host.
pub(crate) fn allowed_redirect_hosts(
    hosting: &AdminHosting,
    args: &[Value],
) -> Result<Value, NativeError> {
    let mut items = list_of(args.first());
    let base = request_admin_origin();
    items.extend(
        hosting
            .exact
            .iter()
            .chain(base.iter())
            .map(|origin| Value::Str(host_of(origin))),
    );
    Ok(unique(items))
}

/// Test only: see `auth::soil`.
#[cfg(test)]
pub(crate) fn soil(dirty: bool) -> bool {
    if dirty {
        BASE.with(|b| *b.borrow_mut() = Some("https://admin.example.com/app/".into()));
        TOKEN_BASE.with(|b| *b.borrow_mut() = Some("https://hub.example.com/app/".into()));
    }
    BASE.with(|b| b.borrow().is_none()) && TOKEN_BASE.with(|b| b.borrow().is_none())
}

#[cfg(test)]
mod tests {
    use super::{admin_base, member_admin_base, rebase, token_admin_base};
    use speedyspec_admin_contracts::AdminOrigins;

    #[test]
    fn rebase_replaces_the_first_admin_prefix() {
        let base = "https://admin.example.com/app/";
        assert_eq!(
            rebase(
                "https://site.example/wp/wp-admin/edit.php?x=/wp-admin/",
                base,
                ""
            ),
            "https://admin.example.com/app/edit.php?x=/wp-admin/"
        );
        assert_eq!(
            rebase(
                "https://site.example/wp-admin/network/sites.php",
                base,
                "network/"
            ),
            "https://admin.example.com/app/network/sites.php"
        );
        assert_eq!(
            rebase("https://site.example/elsewhere/", base, ""),
            "https://site.example/elsewhere/"
        );
        assert_eq!(rebase("wp-admin/x", base, ""), "wp-admin/x");
        for endpoint in [
            "https://site.example/wp-admin/admin-ajax.php",
            "https://site.example/wp-admin/admin-post.php?action=x",
            "https://site.example/wp-admin/async-upload.php",
            "https://site.example/wp-admin/load-scripts.php?load[]=a",
            "https://site.example/wp-admin/load-styles.php#x",
        ] {
            assert_eq!(rebase(endpoint, base, ""), endpoint);
        }
    }

    #[test]
    fn a_member_admin_base_is_a_plain_http_url() {
        assert_eq!(
            member_admin_base("https://Admin.example.com/app/").as_deref(),
            Some("https://admin.example.com/app/")
        );
        assert_eq!(
            member_admin_base("http://admin.example.com:8080").as_deref(),
            Some("http://admin.example.com:8080/")
        );
        assert_eq!(
            member_admin_base("https://admin.example.com/a/b").as_deref(),
            Some("https://admin.example.com/a/b/")
        );
        for bad in [
            "",
            "javascript:alert(1)//",
            "ftp://admin.example.com/",
            "https://",
            "https://user@admin.example.com/",
            "https://admin.example.com/a?x=1",
            "https://admin.example.com/a#x",
            "https://admin.example.com/a/../",
            "https://admin.example.com//",
            "https://admin.example.com/%2e/",
            "https://admin.example.com/a'b/",
            "https://admin example.com/",
        ] {
            assert_eq!(member_admin_base(bad), None, "{bad}");
        }
    }

    #[test]
    fn admin_base_is_normalised_and_plain() {
        let origins = AdminOrigins::parse_list("https://admin.example.com").unwrap();
        assert_eq!(
            admin_base("HTTPS://ADMIN.example.com:443", &origins).as_deref(),
            Some("https://admin.example.com/")
        );
        assert_eq!(
            admin_base("https://admin.example.com/a/b", &origins).as_deref(),
            Some("https://admin.example.com/a/b/")
        );
        for bad in [
            "https://admin.example.com//x/",
            "https://admin.example.com/./",
            "https://admin.example.com/a/../",
            "https://admin.example.com/a'b/",
            "https://admin.example.com/%2E%2e/",
        ] {
            assert_eq!(admin_base(bad, &origins), None, "{bad}");
        }
    }

    #[test]
    fn token_admin_base_is_any_plain_https_origin() {
        assert_eq!(
            token_admin_base("HTTPS://Hub.Example:443/wp-json/ss-admin-api/v1/sites/12").as_deref(),
            Some("https://hub.example/wp-json/ss-admin-api/v1/sites/12/")
        );
        assert_eq!(
            token_admin_base("https://hub.example:8443").as_deref(),
            Some("https://hub.example:8443/")
        );
        for bad in [
            "http://hub.example/",
            "https://user@hub.example/",
            "https://user:pw@hub.example/",
            "https://hub.example/?x=1",
            "https://hub.example/#x",
            "https://*.hub.example/",
            "https://hub.example,evil.example/",
            "https://hub.example evil.example/",
            "https://hub.example/a/../",
            "https:/hub.example/",
            "https://",
            "/relative/",
            "",
        ] {
            assert_eq!(token_admin_base(bad), None, "{bad}");
        }
    }
}
