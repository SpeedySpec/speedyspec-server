//! Member routing (Front Controller): which pool a request goes to, and how a member's request is rewritten.
//!
//! A member route names one member, and only one, in the client-visible request:
//!
//! - in the path, after `SPEEDYSPEC_MOUNT`: `{rest_prefix}ss-admin-api/v1/sites/{site}/{rest}` or
//!   `{rest_prefix}ss-admin-api/v1/sites/{site}/sites/{blog}/{rest}`, matched as sent, before any decoding;
//! - or in the query, when the path is not a member route: `rest_route=/ss-admin-api/v1/sites/{site}/…`, decoded as
//!   PHP decodes `$_GET` (`/` written raw or as `%2F`, nothing else encoded in the member part), its key named as
//!   PHP names it (see `php_query`).
//!
//! Each id is 1–20 ASCII digits with no leading zero that fit a `u64` (as `MemberId::parse`). Anything else is not a
//! member route, and goes to the hub, which answers it as WordPress would: `.` or `..` segments, an empty segment
//! (`//`), an encoded `/`, `.` or `\` in the path, any case variant, a missing slash after an id, a repeated
//! request param, a `rest_route` key PHP would read as an array, more than one `rest_route` pair, a query longer than
//! PHP's default `max_input_vars` that carries one, and a member path that also carries `rest_route` (WordPress would
//! let the query override the path).
//!
//! The rewrite removes `sites/{site}/` (and `sites/{blog}/`) and keeps everything else as sent, so the member's
//! worker sees an ordinary admin API request; a further `sites/…` in the rest is then an ordinary path to it.
//!
//! "One member" holds for the pool, not for the route the member's PHP ends up serving: WordPress also reads
//! `rest_route` from a form-encoded POST body, which the front never reads, so a body can name another route (even
//! `sites/{n}/…`) inside the member the URL named. The member's identity therefore comes only from the front's
//! assertion (Tasks 12 and 13), never from the route it serves, and a `sites/{n}/` there is an ordinary path to it.

use crate::php_query::{percent_decode, php_key};

/// The REST prefix when `SPEEDYSPEC_REST_PREFIX` is unset.
pub const DEFAULT_REST_PREFIX: &str = "/wp-json/";

/// The admin API's namespace, as it follows the REST prefix (or starts `rest_route` after its `/`).
const NAMESPACE: &str = "ss-admin-api/v1/";
/// The segment that introduces a member's (or a member network's blog's) id.
const SITES: &[u8] = b"sites/";
/// `rest_route`'s value for a member route starts with this.
const ROUTE_NAMESPACE: &str = "/ss-admin-api/v1/";
/// PHP's default `max_input_vars`: the `$_GET` entries PHP registers before it stops reading a query.
const MAX_INPUT_VARS: usize = 1000;

/// Where the front sends a request.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum FrontRoute {
    /// The hub's pool, as is.
    Hub,
    /// One member's pool (`site`, and `blog` in a member network), with its request rewritten.
    Member {
        site: u64,
        blog: Option<u64>,
        rewritten: RewrittenRequest,
    },
    /// An `OPTIONS` request on a member route: the hub's pool, as is, where the admin API's preflight answers it.
    Preflight,
}

/// A member's request as its worker sees it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RewrittenRequest {
    /// `REQUEST_URI` without `sites/{site}/` (and `sites/{blog}/`).
    pub request_uri: String,
    /// `PATH_INFO`, rewritten the same way when it carries the member part; `None` when the client sent none.
    pub path_info: Option<String>,
    /// `QUERY_STRING`: unchanged for a path route; with `rest_route` rewritten for a query route.
    pub query_string: String,
    /// The client-visible prefix up to and including `sites/{site}/` (and `sites/{blog}/`): mount, REST prefix and
    /// namespace for a path route, or the path and `?rest_route=/ss-admin-api/v1/sites/{site}/` for a query route.
    pub member_root: String,
}

/// The route of the request `params` describe; `rest_prefix` is `SPEEDYSPEC_REST_PREFIX` (default
/// [`DEFAULT_REST_PREFIX`]).
///
/// Run it on params already through [`crate::strip_reserved`], so `SPEEDYSPEC_MOUNT` is the web server's.
pub fn route(params: &[(String, String)], rest_prefix: &str) -> FrontRoute {
    let Some(request) = Request::from_params(params) else {
        return FrontRoute::Hub;
    };
    let prefix = normalized_prefix(rest_prefix);
    let rest_route = rest_route(request.query);
    let routed = match (path_member(&request, &prefix), rest_route) {
        (Some(found), RestRoute::Absent) => Some(found),
        (None, RestRoute::Value { pair, value }) => query_member(&request, pair, &value),
        _ => None,
    };
    match routed {
        Some(_) if request.method.eq_ignore_ascii_case("OPTIONS") => FrontRoute::Preflight,
        Some((site, blog, rewritten)) => FrontRoute::Member {
            site,
            blog,
            rewritten,
        },
        None => FrontRoute::Hub,
    }
}

/// The params a route is decided on.
struct Request<'a> {
    method: &'a str,
    /// `REQUEST_URI` before its `?`, as sent.
    path: &'a str,
    /// `REQUEST_URI` after its `?`, as sent; `None` when it has no `?`.
    uri_query: Option<&'a str>,
    /// `QUERY_STRING` (what PHP's `$_GET` reads), or `REQUEST_URI` after its `?`.
    query: &'a str,
    mount: &'a str,
    path_info: Option<&'a str>,
}

impl<'a> Request<'a> {
    /// `None` (the hub) when `REQUEST_URI` is missing or any param routing reads is repeated: which copy PHP would
    /// read is not the front's to guess.
    fn from_params(params: &'a [(String, String)]) -> Option<Self> {
        let single = |name: &str| -> Result<Option<&'a str>, ()> {
            let mut found = params.iter().filter(|(k, _)| k == name);
            match (found.next(), found.next()) {
                (_, Some(_)) => Err(()),
                (one, None) => Ok(one.map(|(_, v)| v.as_str())),
            }
        };
        let uri = single("REQUEST_URI").ok()??;
        let (path, uri_query) = match uri.split_once('?') {
            Some((path, query)) => (path, Some(query)),
            None => (uri, None),
        };
        Some(Request {
            method: single("REQUEST_METHOD").ok()?.unwrap_or(""),
            path,
            uri_query,
            query: single("QUERY_STRING")
                .ok()?
                .unwrap_or(uri_query.unwrap_or("")),
            mount: single("SPEEDYSPEC_MOUNT").ok()?.unwrap_or(""),
            path_info: single("PATH_INFO").ok()?,
        })
    }
}

/// `/{prefix}/`, or `/` for an empty one, as the worker's preflight normalizes it.
pub(crate) fn normalized_prefix(rest_prefix: &str) -> String {
    match rest_prefix.trim_matches('/') {
        "" => "/".to_owned(),
        inner => format!("/{inner}/"),
    }
}

/// A member route's ids, from the bytes after the first `sites/`: `{site}/` or `{site}/sites/{blog}/`, and the
/// length of that member part (`sites/` excluded). A `sites/` after `{site}/`, in any case, must be a well-formed
/// blog part.
fn member_part(after_sites: &[u8]) -> Option<(u64, Option<u64>, usize)> {
    let (site, site_len) = id_then_slash(after_sites)?;
    let rest = &after_sites[site_len..];
    // WordPress matches REST routes ignoring case: a `Sites/` here is a blog part to it, and not one to us.
    let names_blog = rest
        .get(..SITES.len())
        .is_some_and(|start| start.eq_ignore_ascii_case(SITES));
    if !names_blog {
        return Some((site, None, site_len));
    }
    let after_blog_sites = rest.strip_prefix(SITES)?;
    let (blog, blog_len) = id_then_slash(after_blog_sites)?;
    Some((site, Some(blog), site_len + SITES.len() + blog_len))
}

/// `{id}/` at the start of `bytes`: the id and the length of the id and its slash.
fn id_then_slash(bytes: &[u8]) -> Option<(u64, usize)> {
    let digits = bytes.iter().position(|&b| b == b'/')?;
    Some((parse_id(&bytes[..digits])?, digits + 1))
}

/// 1–20 ASCII digits, no leading zero, that fit a `u64` (the rule of `MemberId::parse`).
fn parse_id(digits: &[u8]) -> Option<u64> {
    let canonical = !digits.is_empty()
        && digits.len() <= 20
        && digits[0] != b'0'
        && digits.iter().all(u8::is_ascii_digit);
    if !canonical {
        return None;
    }
    std::str::from_utf8(digits).ok()?.parse().ok()
}

/// Whether `route` (a path from its leading `/`) has a `.` or `..` segment, or an empty one before its last.
fn has_bad_segment(route: &[u8]) -> bool {
    let route = route.strip_prefix(b"/").unwrap_or(route);
    let segments: Vec<&[u8]> = route.split(|&b| b == b'/').collect();
    let last = segments.len() - 1;
    segments
        .iter()
        .enumerate()
        .any(|(i, s)| *s == b"." || *s == b".." || (s.is_empty() && i != last))
}

/// Whether `path` encodes a `/`, `.` or `\`, or has a raw `\`.
fn has_encoded_separator(path: &str) -> bool {
    let lower = path.to_ascii_lowercase();
    path.contains('\\') || ["%2f", "%2e", "%5c"].iter().any(|e| lower.contains(e))
}

/// The member a path route names, and its rewrite.
fn path_member(
    request: &Request<'_>,
    prefix: &str,
) -> Option<(u64, Option<u64>, RewrittenRequest)> {
    let path = request.path;
    if has_encoded_separator(path) {
        return None;
    }
    let relative = mount_relative(path, request.mount)?;
    if has_bad_segment(relative.as_bytes()) {
        return None;
    }
    let after_sites = relative.strip_prefix(prefix)?.strip_prefix(NAMESPACE)?;
    let after_sites = after_sites.as_bytes().strip_prefix(SITES)?;
    let (site, blog, member_len) = member_part(after_sites)?;
    // Byte offsets in `path`: the namespace ends where `sites/` starts; the rest starts after the member part.
    let namespace_end = path.len() - after_sites.len() - SITES.len();
    let rest_start = path.len() - after_sites.len() + member_len;
    let member = &path[namespace_end..rest_start];
    let mut request_uri = format!("{}{}", &path[..namespace_end], &path[rest_start..]);
    if let Some(query) = request.uri_query {
        request_uri.push('?');
        request_uri.push_str(query);
    }
    // PATH_INFO is not what routes the request, but WordPress prefers it to the request path when it is set. With
    // stock Nginx it is empty here; when a server sets it to the same path, it gets the same rewrite. Otherwise it is
    // passed on unchanged: whatever it says is served inside this member's pool, never another's.
    let path_info = request.path_info.map(|info| {
        let needle = format!("{NAMESPACE}{member}");
        match info.find(&needle) {
            Some(at) => format!("{}{NAMESPACE}{}", &info[..at], &info[at + needle.len()..]),
            None => info.to_owned(),
        }
    });
    Some((
        site,
        blog,
        RewrittenRequest {
            request_uri,
            path_info,
            query_string: request.query.to_owned(),
            member_root: path[..rest_start].to_owned(),
        },
    ))
}

/// The path relative to the mount (from its `/`), or `None` when the path is not under it.
fn mount_relative<'a>(path: &'a str, mount: &str) -> Option<&'a str> {
    let mount = mount.trim_end_matches('/');
    if mount.is_empty() {
        return Some(path);
    }
    path.strip_prefix(mount)
        .filter(|rest| rest.is_empty() || rest.starts_with('/'))
}

/// What the query says of `rest_route`, as PHP's `$_GET` reads it.
enum RestRoute {
    /// No `rest_route` key.
    Absent,
    /// Not the front's to read: a `rest_route` that PHP makes an array, more than one `rest_route` pair, or a query
    /// PHP may stop reading before its `rest_route`.
    Ambiguous,
    /// The one `rest_route` pair: its index among the `&`-separated pairs, and its decoded value.
    Value { pair: usize, value: Vec<u8> },
}

fn rest_route(query: &str) -> RestRoute {
    let mut found = RestRoute::Absent;
    let mut pairs = 0;
    for (index, pair) in query.split('&').enumerate() {
        pairs += 1;
        let (key, value) = pair.split_once('=').unwrap_or((pair, ""));
        let (name, array) = php_key(&percent_decode(key));
        if name != b"rest_route" {
            continue;
        }
        found = match (found, array) {
            (RestRoute::Absent, false) => RestRoute::Value {
                pair: index,
                value: percent_decode(value),
            },
            _ => RestRoute::Ambiguous,
        };
    }
    match found {
        RestRoute::Value { .. } if pairs > MAX_INPUT_VARS => RestRoute::Ambiguous,
        found => found,
    }
}

/// `bytes` with everything but unreserved characters and `/` percent-encoded, so PHP decodes it back exactly.
fn percent_encode(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len());
    for &b in bytes {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'.' | b'_' | b'~' | b'/') {
            out.push(char::from(b));
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

/// The member a `rest_route` query names (pair `pair`, decoded `value`), and its rewrite. The pair is rewritten as
/// `rest_route=…` whatever spelling of the key the client used.
fn query_member(
    request: &Request<'_>,
    pair: usize,
    value: &[u8],
) -> Option<(u64, Option<u64>, RewrittenRequest)> {
    if has_bad_segment(value) || value.contains(&b'\\') {
        return None;
    }
    let after_sites = value
        .strip_prefix(ROUTE_NAMESPACE.as_bytes())?
        .strip_prefix(SITES)?;
    let (site, blog, member_len) = member_part(after_sites)?;
    let member_end = value.len() - after_sites.len() + member_len;
    // Decoded, the member part is canonical ASCII; sent, only its `/` may be encoded.
    let canonical = std::str::from_utf8(&value[..member_end]).ok()?;
    let raw = request.query.split('&').nth(pair)?;
    let raw_value = raw.split_once('=').map_or("", |(_, value)| value);
    if !raw_value
        .replace("%2F", "/")
        .replace("%2f", "/")
        .starts_with(canonical)
    {
        return None;
    }
    let rest = &value[member_end..];
    let query_string = request
        .query
        .split('&')
        .enumerate()
        .map(|(index, original)| {
            if index == pair {
                format!("rest_route={ROUTE_NAMESPACE}{}", percent_encode(rest))
            } else {
                original.to_owned()
            }
        })
        .collect::<Vec<_>>()
        .join("&");
    Some((
        site,
        blog,
        RewrittenRequest {
            request_uri: format!("{}?{query_string}", request.path),
            path_info: request.path_info.map(str::to_owned),
            member_root: format!("{}?rest_route={canonical}", request.path),
            query_string,
        },
    ))
}
