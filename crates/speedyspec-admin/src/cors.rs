//! The admin origin allow list (`SPEEDYSPEC_ADMIN_ORIGINS`) and the CORS answers it gives: an allowed origin gets
//! its own origin back with credentials, anything else gets no CORS header at all (only `Vary: Origin`). Never `*`.
//!
//! Pure Rust: the worker answers preflights with it before PHP runs, and the REST adapter takes a closure over
//! [`CorsPolicy::response_headers`] (no dependency on this crate).

use speedyspec_admin_contracts::{AdminError, AdminOrigins, OriginPattern};

/// The worker environment variable naming the admin's origins: [`OriginPattern`]s separated by commas or whitespace.
pub const ADMIN_ORIGINS_ENV: &str = "SPEEDYSPEC_ADMIN_ORIGINS";

/// The response headers an allowed origin may read.
pub const EXPOSED_HEADERS: &str = "X-WP-Total, X-WP-TotalPages, Link, ETag, X-SS-Admin-Unavailable";
/// The methods a preflight allows.
pub const ALLOWED_METHODS: &str = "GET, POST, PUT, PATCH, DELETE";
/// The request headers a preflight allows.
pub const ALLOWED_HEADERS: &str =
    "Authorization, Content-Type, X-WP-Nonce, X-SS-Admin-Base, If-None-Match";
/// How long, in seconds, a browser may keep a preflight's answer.
pub const MAX_AGE: &str = "600";

/// The allow list text in `env`: empty when unset.
fn list(env: &[(String, String)]) -> &str {
    env.iter()
        .find(|(k, _)| k == ADMIN_ORIGINS_ENV)
        .map_or("", |(_, v)| v.as_str())
}

/// The allow list's exact origins, normalised (`scheme://host[:port]`, lower case, no default port), in list order;
/// subdomain patterns are left out. A bad pattern is `Err(InvalidOrigin)`.
pub fn exact_origins(env: &[(String, String)]) -> Result<Vec<String>, AdminError> {
    let mut exact = Vec::new();
    for part in list(env)
        .split(|c: char| c == ',' || c.is_whitespace())
        .filter(|part| !part.is_empty())
    {
        if let OriginPattern::Exact(origin) = OriginPattern::parse(part)? {
            exact.push(origin);
        }
    }
    Ok(exact)
}

fn pair(name: &str, value: &str) -> (String, String) {
    (name.to_owned(), value.to_owned())
}

/// Which origins may call the admin API from a browser, and the CORS headers they get.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct CorsPolicy {
    pub origins: AdminOrigins,
}

impl CorsPolicy {
    /// The policy `env` configures with [`ADMIN_ORIGINS_ENV`]. Empty or unset allows nothing; a bad pattern is
    /// `Err(InvalidOrigin)`.
    pub fn from_env(env: &[(String, String)]) -> Result<Self, AdminError> {
        AdminOrigins::parse_list(list(env)).map(|origins| CorsPolicy { origins })
    }

    /// `origin` when it is a request's `Origin` this policy allows.
    fn allowed<'a>(&self, origin: Option<&'a str>) -> Option<&'a str> {
        origin.filter(|origin| self.origins.allows(origin))
    }

    /// The CORS headers of a response to a request from `origin` (its `Origin` header): for an allowed origin,
    /// `Access-Control-Allow-Origin` (that origin), `Access-Control-Allow-Credentials: true`, `Vary: Origin` and
    /// `Access-Control-Expose-Headers`; for any other, or none, only `Vary: Origin` (not a CORS header: the answer
    /// differs by `Origin`, so a shared cache must not serve one origin's answer to another).
    pub fn response_headers(&self, origin: Option<&str>) -> Vec<(String, String)> {
        let Some(origin) = self.allowed(origin) else {
            return vec![pair("Vary", "Origin")];
        };
        vec![
            pair("Access-Control-Allow-Origin", origin),
            pair("Access-Control-Allow-Credentials", "true"),
            pair("Vary", "Origin"),
            pair("Access-Control-Expose-Headers", EXPOSED_HEADERS),
        ]
    }

    /// The answer to an `OPTIONS` request from `origin` asking for `method` (`Access-Control-Request-Method`) and
    /// `headers` (`Access-Control-Request-Headers`): `None` when `method` is empty (not a preflight); otherwise `204`,
    /// with [`CorsPolicy::response_headers`] plus the allowed methods, headers and max age when the origin is allowed
    /// and `method` is one of [`ALLOWED_METHODS`], and with only `Vary: Origin` otherwise. `headers` is reserved and not
    /// checked: the browser compares the requested headers with `Access-Control-Allow-Headers` itself.
    pub fn preflight(
        &self,
        origin: Option<&str>,
        method: &str,
        headers: &str,
    ) -> Option<(u16, Vec<(String, String)>)> {
        let _ = headers;
        let method = method.trim();
        if method.is_empty() {
            return None;
        }
        if !ALLOWED_METHODS.split(", ").any(|allowed| allowed == method) {
            return Some((204, vec![pair("Vary", "Origin")]));
        }
        let mut answer = self.response_headers(origin);
        if self.allowed(origin).is_some() {
            answer.extend([
                pair("Access-Control-Allow-Methods", ALLOWED_METHODS),
                pair("Access-Control-Allow-Headers", ALLOWED_HEADERS),
                pair("Access-Control-Max-Age", MAX_AGE),
            ]);
        }
        Some((204, answer))
    }
}
