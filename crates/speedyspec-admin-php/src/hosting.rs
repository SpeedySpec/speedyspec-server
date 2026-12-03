//! Hosted anywhere: the admin's origin allow list on `allowed_http_origins`, and the request's admin base URL
//! (`X-SS-Admin-Base`) behind `admin_url()`, `network_admin_url()` and `user_admin_url()`.
//!
//! The base is read once as each request starts (the URL filters must work outside any admin route) and is honoured
//! only when [`AdminBase::from_header`] accepts it (an http(s) URL on an allowed origin, without userinfo, query or
//! fragment) and its path is plain (no empty or dot segment, no character outside a URL path's). A refused base
//! leaves WordPress's URLs as they are. It is forgotten when the request ends.

use std::cell::RefCell;

use speedyspec_admin::cors::{CorsPolicy, exact_origins};
use speedyspec_admin_contracts::{AdminBase, AdminError, AdminOrigins};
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

/// The origins the detached admin may be served from.
#[derive(Clone, Debug, Default)]
pub struct AdminHosting {
    origins: AdminOrigins,
    exact: Vec<String>,
}

impl AdminHosting {
    /// The allow list `env` names (`SPEEDYSPEC_ADMIN_ORIGINS`); empty or unset allows nothing, a bad pattern is
    /// `Err(InvalidOrigin)`.
    pub fn from_env(env: &[(String, String)]) -> Result<Self, AdminError> {
        Ok(AdminHosting {
            origins: CorsPolicy::from_env(env)?.origins,
            exact: exact_origins(env)?,
        })
    }
}

thread_local! {
    /// The current request's admin base, `scheme://host[:port]/path/` normalised.
    static BASE: RefCell<Option<String>> = const { RefCell::new(None) };
}

/// The current request's admin origin (`scheme://host[:port]`), from an accepted `X-SS-Admin-Base`.
pub fn request_admin_origin() -> Option<String> {
    BASE.with(|b| b.borrow().as_deref().map(|base| split(base).0.to_owned()))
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
    plain_path(path).then(|| format!("{}{path}", base.origin()))
}

/// `url` with its `/wp-admin/{section}` prefix (the first in its path) replaced by `base` + `section`; unchanged when
/// it has none.
pub(crate) fn rebase(url: &str, base: &str, section: &str) -> String {
    let (origin, path) = split(url);
    if origin.is_empty() || !origin.contains("://") {
        return url.to_owned();
    }
    let prefix = format!("/wp-admin/{section}");
    match path.find(&prefix) {
        Some(at) => format!("{base}{section}{}", &path[at + prefix.len()..]),
        None => url.to_owned(),
    }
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
fn server_var(name: &str) -> Option<String> {
    let code = format!("return $_SERVER['{name}'] ?? null;");
    match speedyspec_php::eval("speedyspec://admin/server", &code) {
        Ok(Value::Str(value)) => Some(value),
        _ => None,
    }
}

/// The request started: the allow list goes on `allowed_http_origins`, and an accepted admin base on the admin URL
/// filters at `PHP_INT_MIN`.
pub(crate) fn request_start(hosting: &AdminHosting) {
    if !exists("add_filter") {
        return;
    }
    add_filter("allowed_http_origins", ALLOWED_ORIGINS_FILTER, 10);
    let Some(base) =
        server_var("HTTP_X_SS_ADMIN_BASE").and_then(|header| admin_base(&header, &hosting.origins))
    else {
        return;
    };
    BASE.with(|b| *b.borrow_mut() = Some(base));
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
}

/// `_ss_admin_base_*( $url )`: `$url` on the request's admin base.
pub(crate) fn base_url(section: &str, args: &[Value]) -> Result<Value, NativeError> {
    let url = args.first().cloned().unwrap_or(Value::Null);
    let Value::Str(text) = &*url.read() else {
        return Ok(url.clone());
    };
    Ok(BASE.with(|b| match b.borrow().as_deref() {
        Some(base) => Value::Str(rebase(text, base, section)),
        None => Value::Str(text.clone()),
    }))
}

/// `_ss_admin_allowed_http_origins( $origins )`: the allow list's exact origins added, and the request's `Origin`
/// when a pattern allows it, without duplicates (as `array_unique()`), re-indexed.
pub(crate) fn allowed_http_origins(
    hosting: &AdminHosting,
    args: &[Value],
) -> Result<Value, NativeError> {
    let mut items: Vec<Value> = match args.first().map(|v| v.read().into_owned()) {
        Some(Value::Array(items)) => items.into_iter().map(|(_, v)| v).collect(),
        Some(Value::Null) | None => Vec::new(),
        Some(other) => vec![other],
    };
    items.extend(hosting.exact.iter().cloned().map(Value::Str));
    if let Some(origin) = server_var("HTTP_ORIGIN").filter(|o| hosting.origins.allows(o)) {
        items.push(Value::Str(origin));
    }
    let mut seen: Vec<String> = Vec::new();
    let mut unique = Vec::new();
    for item in items {
        let text = text_of(&item);
        if !seen.contains(&text) {
            seen.push(text);
            unique.push((Key::Int(unique.len() as i64), item));
        }
    }
    Ok(Value::Array(unique))
}

#[cfg(test)]
mod tests {
    use super::{admin_base, rebase};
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
        ] {
            assert_eq!(admin_base(bad, &origins), None, "{bad}");
        }
    }
}
