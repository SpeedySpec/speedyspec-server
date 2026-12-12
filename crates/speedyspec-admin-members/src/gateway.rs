//! The token gateway: an admin call addressed to a token member, forwarded to that installation's own admin API with
//! the bearer token the hub holds for it.
//!
//! Patterns: Gateway ([`TokenGateway`] stands between the hub's admin API and another installation's), a port it owns
//! ([`RemoteAdminApi`], implemented over HTTP in `speedyspec-admin-members-http`), and the Remote Facade's coarse
//! call ([`ForwardedCall`] carries the whole request in one value). The gateway decides what crosses: which request
//! headers go out, which response headers come back, and that an answer from the remote never signs the user out.

use std::rc::Rc;
use std::time::Duration;

use speedyspec_admin_contracts::{AdminReply, unavailable_reply};
use speedyspec_admin_members_contracts::{
    Connection, ConnectionSecrets, Member, MembersError, SecretRef, TokenConnection,
};
use speedyspec_operation_contracts::Value;
use speedyspec_secrets_contracts::Secret;

/// How long the remote has to connect and answer in full.
pub const REMOTE_TIMEOUT: Duration = Duration::from_secs(15);

/// The largest answer the remote may send, in bytes (32 MiB).
pub const REMOTE_RESPONSE_LIMIT: usize = 32 * 1024 * 1024;

/// The admin API namespace on every installation, after its REST root.
pub const REMOTE_NAMESPACE: &str = "ss-admin-api/v1/";

/// The request headers forwarded to the remote, in this spelling. Nothing else goes: never a cookie, never the
/// caller's own `Authorization`.
pub const FORWARDED_REQUEST_HEADERS: [&str; 5] = [
    "Content-Type",
    "Accept",
    "Accept-Language",
    "If-Match",
    "If-None-Match",
];

/// The response headers passed back from the remote, in this spelling.
pub const RETURNED_RESPONSE_HEADERS: [&str; 6] = [
    "Content-Type",
    "X-WP-Total",
    "X-WP-TotalPages",
    "Link",
    "ETag",
    "Retry-After",
];

/// The header that tells the remote which admin address its links should point at.
pub const ADMIN_BASE_HEADER: &str = "X-SS-Admin-Base";

const UNREACHABLE_CODE: &str = "ss_admin_member_unreachable";
const UNREACHABLE_MESSAGE: &str = "The site is unreachable right now.";

/// An admin call on its way to a token member.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ForwardedCall {
    /// The HTTP method.
    pub method: String,
    /// The route after `sites/{site}/`; it may start with `sites/{blog}/`.
    pub path: String,
    /// The raw query string, without `?`; empty when there is none.
    pub query: String,
    /// The raw request body.
    pub body: Vec<u8>,
    /// The request headers; [`TokenGateway::forward`] keeps only [`FORWARDED_REQUEST_HEADERS`].
    pub headers: Vec<(String, String)>,
}

/// What the remote answered.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RemoteReply {
    /// The HTTP status.
    pub status: u16,
    /// The response headers.
    pub headers: Vec<(String, String)>,
    /// The raw response body.
    pub body: Vec<u8>,
}

/// Another installation's admin API, reached with a bearer token.
///
/// An implementation calls [`remote_url`] with `Authorization: Bearer <token>` and `call`'s method, headers and body,
/// over https with certificates verified, follows no redirect, gives up after [`REMOTE_TIMEOUT`] and refuses an answer
/// longer than [`REMOTE_RESPONSE_LIMIT`]. Every failure is an error with a fixed description: never the remote's
/// text, the URL's credentials or the token.
pub trait RemoteAdminApi {
    /// The remote's answer, whatever its status.
    fn call(
        &self,
        conn: &TokenConnection,
        token: &Secret,
        call: &ForwardedCall,
    ) -> Result<RemoteReply, MembersError>;
}

/// The URL a forwarded call goes to: `{adminApi}{restRoot}ss-admin-api/v1/{path}`, then `?{query}` when there is one.
pub fn remote_url(conn: &TokenConnection, call: &ForwardedCall) -> String {
    let origin = conn.admin_api.trim_end_matches('/');
    let root = conn.rest_root.trim_matches('/');
    let mut url = String::with_capacity(origin.len() + root.len() + call.path.len() + 32);
    url.push_str(origin);
    url.push('/');
    if !root.is_empty() {
        url.push_str(root);
        url.push('/');
    }
    url.push_str(REMOTE_NAMESPACE);
    url.push_str(&call.path);
    if !call.query.is_empty() {
        url.push('?');
        url.push_str(&call.query);
    }
    url
}

/// Forwards admin calls to token members.
pub struct TokenGateway {
    remote: Rc<dyn RemoteAdminApi>,
    secrets: Rc<dyn ConnectionSecrets>,
}

impl TokenGateway {
    /// A gateway that reaches members through `remote` with the tokens `secrets` holds.
    pub fn new(remote: Rc<dyn RemoteAdminApi>, secrets: Rc<dyn ConnectionSecrets>) -> Self {
        Self { remote, secrets }
    }

    /// Forwards `call` to `member`'s admin API and answers with what it said.
    ///
    /// `admin_base` is the admin address the hub accepted for this request; when there is one, the remote is told
    /// `{admin_base}{member_root relative part}` in `X-SS-Admin-Base`. `member_root` is the client-visible prefix up to
    /// and including `sites/{site}/` (and `sites/{blog}/`); a `sites` answer's `adminRoot`s are rewritten under it.
    ///
    /// A path that would leave the remote's admin namespace, or a query or form-encoded body with a key that would make
    /// the remote pick another route or method, answers 404 `rest_no_route` and calls nothing.
    ///
    /// A transport failure, a timeout, an answer too long or not JSON, or a redirect answers 502
    /// `ss_admin_member_unreachable`. So does a remote 401, with `data.reason` `"token"`: the token is the hub's, not
    /// the user's, so it must not sign the user out.
    pub fn forward(
        &self,
        member: &Member,
        call: ForwardedCall,
        admin_base: Option<&str>,
        member_root: &str,
    ) -> AdminReply {
        let Connection::Token(conn) = &member.connection else {
            return unreachable(None);
        };
        if !safe_path(&call.path) || !safe_query(&call.query) || !safe_form_body(&call) {
            return no_route();
        }
        let token = match self.secrets.reveal(&SecretRef::token(&member.installation)) {
            Ok(Some(token)) => token,
            Ok(None) | Err(MembersError::Secrets(_)) => return unreachable(Some("token")),
            Err(MembersError::Unavailable { area }) => return unavailable_reply(area),
            Err(_) => return unreachable(None),
        };
        let sites = call.path == "sites";
        let mut headers: Vec<(String, String)> = call
            .headers
            .iter()
            .filter_map(|(name, value)| {
                FORWARDED_REQUEST_HEADERS
                    .iter()
                    .find(|allowed| allowed.eq_ignore_ascii_case(name))
                    .map(|allowed| ((*allowed).to_owned(), value.clone()))
            })
            .collect();
        if let Some(base) = admin_base {
            headers.push((
                ADMIN_BASE_HEADER.to_owned(),
                format!(
                    "{}/{}",
                    base.trim_end_matches('/'),
                    relative_root(member_root)
                ),
            ));
        }
        let call = ForwardedCall { headers, ..call };
        let reply = match self.remote.call(conn, &token, &call) {
            Ok(reply) => reply,
            Err(_) => return unreachable(None),
        };
        drop(token);
        answer(reply, sites, member_root)
    }
}

/// The remote's answer as the hub's: its status, the returned headers, and its JSON body.
fn answer(reply: RemoteReply, sites: bool, member_root: &str) -> AdminReply {
    match reply.status {
        401 => return unreachable(Some("token")),
        // 304 answers a conditional request; any other 3xx is a redirect the hub does not follow.
        300..=399 if reply.status != 304 => return unreachable(None),
        _ => {}
    }
    let body = if reply.body.iter().all(u8::is_ascii_whitespace) {
        Value::Null
    } else {
        match serde_json::from_slice::<serde_json::Value>(&reply.body) {
            Ok(json) => from_json(&json),
            Err(_) => return unreachable(None),
        }
    };
    let body = if sites && (200..300).contains(&reply.status) {
        rewrite_admin_roots(body, member_root)
    } else {
        body
    };
    let headers = reply
        .headers
        .into_iter()
        .filter_map(|(name, value)| {
            RETURNED_RESPONSE_HEADERS
                .iter()
                .find(|allowed| allowed.eq_ignore_ascii_case(&name))
                .map(|allowed| ((*allowed).to_owned(), value))
        })
        .collect();
    AdminReply {
        status: reply.status,
        body,
        headers,
    }
}

/// Each `sites` entry's `adminRoot` as `{member_root}sites/{id}/`, so the admin reaches the member's blogs through
/// the hub. An entry without an integer id loses the remote's `adminRoot` rather than keep an address off the hub.
fn rewrite_admin_roots(body: Value, member_root: &str) -> Value {
    let Value::List(entries) = body else {
        return body;
    };
    Value::List(
        entries
            .into_iter()
            .map(|entry| {
                let Value::Map(mut map) = entry else {
                    return entry;
                };
                match map.get("id") {
                    Some(Value::Int(id)) if *id > 0 => {
                        let root = format!("{member_root}sites/{id}/");
                        map.insert("adminRoot".to_owned(), Value::String(root));
                    }
                    _ => {
                        map.shift_remove("adminRoot");
                    }
                }
                Value::Map(map)
            })
            .collect(),
    )
}

/// The part of `member_root` after the admin API namespace, such as `sites/12/`.
fn relative_root(member_root: &str) -> &str {
    match member_root.find(REMOTE_NAMESPACE) {
        Some(at) => &member_root[at + REMOTE_NAMESPACE.len()..],
        None => member_root.trim_start_matches('/'),
    }
}

/// Whether `path` stays inside the remote's admin namespace: no leading `/`, no empty, `.` or `..` segment, nothing
/// percent-encoded that a server could decode into one, and only characters a URL path carries as they are.
fn safe_path(path: &str) -> bool {
    let lower = path.to_ascii_lowercase();
    !path.is_empty()
        && !path.starts_with('/')
        && !path.contains("//")
        && path
            .split('/')
            .all(|segment| segment != "." && segment != "..")
        && path.bytes().all(|b| b == b'/' || path_byte(b))
        && !["%2e", "%2f", "%5c"]
            .iter()
            .any(|encoded| lower.contains(encoded))
}

/// Whether `query` goes into the URL as it is: no fragment, no space, nothing outside printable ASCII, and no key
/// that would make the remote pick another route or method, or wrap its answer (see [`REFUSED_QUERY_KEYS`]).
fn safe_query(query: &str) -> bool {
    query.bytes().all(|b| b.is_ascii_graphic() && b != b'#') && safe_keys(query)
}

/// Whether no key of the `&`-separated, form-encoded `pairs` is one PHP would register as a [`REFUSED_QUERY_KEYS`]
/// key, nor holds a NUL byte (PHP registers a key only up to its first NUL; no admin client sends one, so it is
/// refused outright).
fn safe_keys(pairs: &str) -> bool {
    pairs.split('&').all(|pair| {
        let key = percent_decode(pair.split_once('=').map_or(pair, |(key, _)| key));
        !key.contains('\0')
            && !php_key_names(&key)
                .iter()
                .any(|name| REFUSED_QUERY_KEYS.contains(&name.as_str()))
    })
}

/// Whether `call`'s body goes to the remote as it is: anything but a form body PHP parses into `$_POST`, and such a
/// body whose field names pass: a form-encoded one (`application/x-www-form-urlencoded`) whose keys pass [`safe_keys`], and
/// a `multipart/form-data` one whose part names pass [`safe_multipart`]. PHP fills the remote's `$_POST` from either,
/// and WordPress lets a POST `rest_route` win over the path: the hub would have admitted one route and the remote run
/// another.
fn safe_form_body(call: &ForwardedCall) -> bool {
    call.headers
        .iter()
        .filter(|(name, _)| name.eq_ignore_ascii_case("Content-Type"))
        .all(|(_, value)| {
            // PHP's SAPI cuts the media type at the first `;`, `,` or space before it matches a form type.
            let media = value
                .trim_start()
                .split([';', ',', ' '])
                .next()
                .unwrap_or_default();
            if media.eq_ignore_ascii_case("application/x-www-form-urlencoded") {
                safe_keys(&String::from_utf8_lossy(&call.body))
            } else if media.eq_ignore_ascii_case("multipart/form-data") {
                safe_multipart(value, &call.body)
            } else {
                true
            }
        })
}

/// The `boundary` parameter of a `multipart/form-data` content type, unquoted; `None` when there is none, or it is
/// empty.
fn multipart_boundary(content_type: &str) -> Option<String> {
    content_type.split(';').skip(1).find_map(|param| {
        let (name, value) = param.split_once('=')?;
        if !name.trim().eq_ignore_ascii_case("boundary") {
            return None;
        }
        let value = value.trim();
        let value = value
            .strip_prefix('"')
            .and_then(|v| v.strip_suffix('"'))
            .unwrap_or(value);
        (!value.is_empty()).then(|| value.to_owned())
    })
}

/// Whether no part of a `multipart/form-data` `body` is named, as PHP could register it in `$_POST` (or `$_FILES`), a
/// [`REFUSED_QUERY_KEYS`] key, nor holds a NUL byte in its name. Fails closed: a content type without a boundary, or
/// a body that never opens a part with it, is refused.
///
/// Rather than parse parts as PHP does (and differ from it somewhere), every `Content-Disposition` line anywhere in
/// the body is checked, folded lines joined, each `;`-separated parameter named `name` (or `name*`), with and without
/// its quotes and backslashes: a superset of the names PHP reads. A file whose contents hold such a line is refused
/// too; no admin client uploads one through a member route.
fn safe_multipart(content_type: &str, body: &[u8]) -> bool {
    let Some(boundary) = multipart_boundary(content_type) else {
        return false;
    };
    let body = String::from_utf8_lossy(body);
    if !body.contains(&format!("--{boundary}")) {
        return false;
    }
    let mut lines: Vec<String> = Vec::new();
    for line in body.split('\n') {
        let line = line.strip_suffix('\r').unwrap_or(line);
        match lines.last_mut() {
            Some(last) if line.starts_with([' ', '\t']) => last.push_str(line),
            _ => lines.push(line.to_owned()),
        }
    }
    lines.iter().all(|line| {
        let Some((header, value)) = line.split_once(':') else {
            return true;
        };
        if !header.trim().eq_ignore_ascii_case("Content-Disposition") {
            return true;
        }
        value.split(';').all(|param| {
            let Some((key, name)) = param.split_once('=') else {
                return true;
            };
            let key = key.trim().to_ascii_lowercase();
            if key != "name" && key != "name*" {
                return true;
            }
            let name = name.trim();
            let unquoted = name.trim_matches(['"', '\'']);
            [
                name.to_owned(),
                unquoted.to_owned(),
                unquoted.replace('\\', ""),
            ]
            .iter()
            .all(|name| {
                !name.contains('\0')
                    && !php_key_names(name)
                        .iter()
                        .any(|key| REFUSED_QUERY_KEYS.contains(&key.as_str()))
            })
        })
    })
}

/// `query` without its `rest_route` pairs (as PHP names a key), the rest as it was: what a token member gets of an
/// admit request's query. On a path route the front routed there is none; on a query route the one there named the
/// member route the hub matched, and the forwarded path already says where it goes.
pub(crate) fn forwarded_query(query: &str) -> String {
    query
        .split('&')
        .filter(|pair| !pair.is_empty())
        .filter(|pair| {
            let key = percent_decode(pair.split_once('=').map_or(pair, |(key, _)| key));
            !php_key_names(&key).iter().any(|name| name == "rest_route")
        })
        .collect::<Vec<_>>()
        .join("&")
}

/// Query keys WordPress's REST server reads for itself: `rest_route` names the route (and wins over the path when the
/// REST root is not under `/wp-json`), `_method` turns a read into a write after the hub's read-only check, `_envelope`
/// turns a 401 into a 200, and `_jsonp` wraps the answer.
const REFUSED_QUERY_KEYS: [&str; 4] = ["rest_route", "_method", "_envelope", "_jsonp"];

/// The names PHP could register a decoded query key under in `$_GET`: cut at the first NUL (PHP takes the name's
/// `strlen`), leading spaces dropped, `.` and ` ` turned into `_`, and the part before `[` (an array key). An
/// unmatched `[` PHP turns into `_` instead, so that spelling is returned too. The same rule as `speedyspec-php-runtime`'s preflight (`AdminRestRoute`).
fn php_key_names(key: &str) -> [String; 2] {
    let key = key.split('\0').next().unwrap_or_default();
    let normalized = key.trim_start_matches(' ').replace(['.', ' '], "_");
    let before_bracket = normalized
        .split_once('[')
        .map_or(normalized.as_str(), |(name, _)| name)
        .to_owned();
    let bracket_as_underscore = normalized.replacen('[', "_", 1);
    [before_bracket, bracket_as_underscore]
}

/// `application/x-www-form-urlencoded` decoding: `+` is a space and `%XX` a byte; a malformed escape stays as it is.
fn percent_decode(s: &str) -> String {
    let bytes = s.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        match bytes[i] {
            b'+' => out.push(b' '),
            b'%' if i + 2 < bytes.len() => {
                let hex = std::str::from_utf8(&bytes[i + 1..i + 3]).ok();
                match hex.and_then(|h| u8::from_str_radix(h, 16).ok()) {
                    Some(b) => {
                        out.push(b);
                        i += 2;
                    }
                    None => out.push(b'%'),
                }
            }
            b => out.push(b),
        }
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn path_byte(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b"-._~%!$&'()*+,;=:@".contains(&b)
}

/// A `serde_json` value as a neutral value.
fn from_json(json: &serde_json::Value) -> Value {
    use serde_json::Value as Json;
    match json {
        Json::Null => Value::Null,
        Json::Bool(b) => Value::Bool(*b),
        Json::Number(n) => n
            .as_i64()
            .map_or_else(|| Value::Float(n.as_f64().unwrap_or(f64::NAN)), Value::Int),
        Json::String(s) => Value::String(s.clone()),
        Json::Array(items) => Value::List(items.iter().map(from_json).collect()),
        Json::Object(map) => {
            Value::Map(map.iter().map(|(k, v)| (k.clone(), from_json(v))).collect())
        }
    }
}

/// 502 `ss_admin_member_unreachable`, with `data.reason` when there is one. Never the remote's text.
fn unreachable(reason: Option<&str>) -> AdminReply {
    let mut data = vec![("status", Value::Int(502))];
    if let Some(reason) = reason {
        data.push(("reason", Value::from(reason)));
    }
    AdminReply {
        status: 502,
        body: Value::map([
            ("code", Value::from(UNREACHABLE_CODE)),
            ("message", Value::from(UNREACHABLE_MESSAGE)),
            ("data", Value::map(data)),
        ]),
        headers: Vec::new(),
    }
}

/// 404 `rest_no_route`: a path that would leave the remote's admin namespace.
fn no_route() -> AdminReply {
    AdminReply {
        status: 404,
        body: Value::map([
            ("code", Value::from("rest_no_route")),
            (
                "message",
                Value::from("No route was found matching the URL and request method."),
            ),
            ("data", Value::map([("status", Value::Int(404))])),
        ]),
        headers: Vec::new(),
    }
}

#[cfg(test)]
mod tests {
    use super::{forwarded_query, php_key_names};

    #[test]
    fn a_forwarded_query_loses_its_rest_route_pairs_only() {
        assert_eq!(
            forwarded_query("rest_route=%2Fss-admin-api%2Fv1%2Fsites%2F12%2Fx&context=edit&page=2"),
            "context=edit&page=2"
        );
        assert_eq!(forwarded_query("rest.route=/a&a=1"), "a=1");
        assert_eq!(forwarded_query(""), "");
        assert_eq!(forwarded_query("a=1&&b=2"), "a=1&b=2");
    }

    /// The cut holds on its own, should the NUL refusal in `safe_query` ever be relaxed.
    #[test]
    fn a_key_is_cut_at_its_first_nul_as_php_cuts_it() {
        assert_eq!(php_key_names("rest_route\0x")[0], "rest_route");
        assert_eq!(php_key_names("_method\0")[0], "_method");
        assert_eq!(php_key_names(" rest.route[]")[0], "rest_route");
        assert_eq!(php_key_names("rest[route")[1], "rest_route");
    }
}
