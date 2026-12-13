//! The wire between the PHP runtime's front and its hub worker: contracts only.
//!
//! The front (`speedyspec-php-front`) and the hub worker's admin routes (`speedyspec-admin-members`, over the PHP
//! edge in `speedyspec-admin-php`) agree on what is in this crate and on nothing else: the names of the params and
//! headers they exchange, the claims of the front's proof, the admit decision, the launch answer and the link body.
//! Each side serializes these types through serde, so a rename here is a rename on both sides. There is no I/O and
//! no cryptography here; the signing and sealing keys live in `speedyspec-jws`.
//!
//! The wire never leaves the server: it runs over the front's private worker sockets, as FastCGI params the front
//! strips from every client request.
//!
//! The [`server`] module is the other wire the front speaks: speedyspec-server's, when the server runs the front.
//! The [`process`] module is how a started runtime process knows its starter is gone. The [`hop`] module is the
//! per-request MAC that every request to a hub worker carries.
//!
//! Patterns: Published Language (one shared model of the front↔hub exchange), Value Objects (every type here).

pub mod hop;
pub mod internal;
pub mod process;
pub mod server;

use serde::{Deserialize, Serialize};
use speedyspec_admin_members_contracts::{DatabaseConnection, InstallationId, NetworkFacts};

/// The hub worker's environment variable that holds the front key, 64 hex characters. Only the hub's workers get it.
pub const FRONT_KEY_ENV: &str = "SPEEDYSPEC_FRONT_KEY";
/// A member worker's environment variable that holds its own assertion secret, 64 hex characters: the front key
/// derived for that installation (`speedyspec_jws::member_assertion_secret`). A member never gets the front key.
pub const MEMBER_ASSERTION_KEY_ENV: &str = "SPEEDYSPEC_MEMBER_ASSERTION_KEY";
/// A member worker's environment variable that names the hub's installation id, the issuer of its assertions.
pub const HUB_INSTALLATION_ID_ENV: &str = "SPEEDYSPEC_HUB_INSTALLATION_ID";
/// A member worker's environment variable that names its connection's access: `read-write` or `read-only`.
pub const MEMBER_ACCESS_ENV: &str = "SPEEDYSPEC_MEMBER_ACCESS";
/// A member worker's environment variable set to `1` when its database connection is read-only: its MySQL session is
/// opened read-only.
pub const DB_READ_ONLY_ENV: &str = "SPEEDYSPEC_DB_READ_ONLY";
/// A member worker's environment variable that holds its network's facts (the JSON of `NetworkFacts`), when the
/// member is a network.
pub const MEMBER_NETWORK_ENV: &str = "SPEEDYSPEC_MEMBER_NETWORK";

/// The param that carries the front's proof (a compact JWS over [`ProofClaims`]).
pub const FRONT_PROOF_PARAM: &str = "SPEEDYSPEC_FRONT_PROOF";
/// The param that marks the front's admit request (`1`).
pub const ADMIT_PARAM: &str = "SPEEDYSPEC_ADMIT";
/// The param that names the addressed blog of a connected network, or the hub blog the hub serves.
pub const MEMBER_BLOG_PARAM: &str = "SPEEDYSPEC_MEMBER_BLOG";
/// The param that carries the client-visible prefix of a member route, up to and including `sites/{site}/` (and
/// `sites/{blog}/` when a blog is addressed): mount, REST prefix and namespace, or the path and
/// `?rest_route=/ss-admin-api/v1/sites/{site}/` for a query route. The front sends it to a member's worker and on its
/// admit request, where the hub forwards a token member's call under it ([`AdmitDecision::Token`]).
pub const MEMBER_ROOT_PARAM: &str = "SPEEDYSPEC_MEMBER_ROOT";
/// The param that carries the hub's assertion to a member's worker.
pub const ASSERTION_PARAM: &str = "SPEEDYSPEC_ASSERTION";
/// The param that carries the admin base the hub accepted to a member's worker.
pub const ADMIN_BASE_PARAM: &str = "SPEEDYSPEC_ADMIN_BASE";
/// The param that carries the hub's REST origin ([`AdmitDecision::Database`]'s `hub_rest_origin`) to a member's
/// worker: where a connected network's blogs are served.
pub const HUB_REST_ORIGIN_PARAM: &str = "SPEEDYSPEC_HUB_REST_ORIGIN";

/// The params that carry a client's credentials for the hub, which the front removes from every request it sends to
/// a member's worker (any case of each name). The admit hop to the hub keeps them: the hub signs the user in from
/// them. A member's worker learns who the user is from the hub's assertion ([`ASSERTION_PARAM`]) alone.
///
/// - `HTTP_COOKIE`: the hub's `wordpress_logged_in_*` cookie and the admin's `ss_admin_session_*` carrier cookie.
/// - `HTTP_AUTHORIZATION` and `REDIRECT_HTTP_AUTHORIZATION` (Apache's copy after a rewrite): the detached admin's
///   bearer token for the hub, or Basic credentials.
/// - `PHP_AUTH_USER`, `PHP_AUTH_PW` and `PHP_AUTH_DIGEST`: Basic or Digest credentials as the web server decoded them.
/// - `AUTH_TYPE` and `REMOTE_USER`: the web server's own sign-in of the client.
/// - `HTTP_X_WP_NONCE`: the hub's REST nonce, which with the cookie authenticates a hub request.
///
/// Member PHP is any plugin's code, and these are hub credentials: a member that saw them could replay them against
/// the hub.
pub const CLIENT_CREDENTIAL_PARAMS: [&str; 9] = [
    "HTTP_COOKIE",
    "HTTP_AUTHORIZATION",
    "REDIRECT_HTTP_AUTHORIZATION",
    "PHP_AUTH_USER",
    "PHP_AUTH_PW",
    "PHP_AUTH_DIGEST",
    "AUTH_TYPE",
    "REMOTE_USER",
    "HTTP_X_WP_NONCE",
];

/// The header the hub's admit route answers its [`AdmitDecision`] in (as JSON). The front reads it only from the
/// answer to its own admit request, and removes it from every answer a client gets.
pub const ADMIT_HEADER: &str = "X-SS-Admit";
/// The header a member's worker names a new local user's id in; the front records it at the hub and removes it.
pub const MEMBER_LINK_HEADER: &str = "X-SS-Member-Link";

/// How long a proof is good for after its `iat`, in seconds.
pub const PROOF_TTL_SECS: i64 = 30;
/// How far ahead of the hub worker's clock a proof may be issued, in seconds.
pub const PROOF_LEEWAY_SECS: i64 = 5;
/// The longest proof a hub worker reads.
pub const MAX_PROOF_LEN: usize = 512;
/// The longest assertion the hub signs, and the front and a member's worker read: room for the API token scopes it
/// may carry (`speedyspec_admin_members::ScopedAssertionSigner`).
pub const MAX_ASSERTION_LEN: usize = 16 * 1024;

/// What a proof is for. A proof for one purpose is refused by every other route.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Purpose {
    /// The admit request (`sites/{site}/…`, with [`ADMIT_PARAM`]).
    Admit,
    /// `members/{site}/launch`.
    Launch,
    /// `members/{site}/links/{user}`.
    Link,
}

/// The claims of the front's proof: when it was made, its id, and the one request it is good for.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProofClaims {
    /// The Unix second it was made.
    pub iat: i64,
    /// 16 random bytes as hex. The launch answer binds its sealed secret to it.
    pub jti: String,
    /// The route it is good for.
    pub purpose: Purpose,
    /// The site (member id or hub blog) that route names.
    pub site: u64,
    /// The hub user a link records; only for [`Purpose::Link`].
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub user: Option<u64>,
}

impl ProofClaims {
    /// Whether the proof is fresh at `now` (Unix seconds): issued at most [`PROOF_LEEWAY_SECS`] ahead and at most
    /// [`PROOF_TTL_SECS`] ago.
    pub fn fresh_at(&self, now: i64) -> bool {
        self.iat <= now.saturating_add(PROOF_LEEWAY_SECS)
            && now.saturating_sub(self.iat) <= PROOF_TTL_SECS
    }

    /// Whether the proof is for `purpose` on `site` (and, for a link, `user`; for anything else, no user).
    pub fn is_for(&self, purpose: Purpose, site: u64, user: Option<u64>) -> bool {
        self.purpose == purpose && self.site == site && self.user == user
    }
}

/// The hub's decision on an admit request, in [`ADMIT_HEADER`]: of a `204`, or of a token member's answer.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "lowercase")]
pub enum AdmitDecision {
    /// One of the hub's own blogs: the hub serves the request.
    Blog { blog: u64 },
    /// A database member: its own workers serve the request, with the assertion.
    Database {
        installation: InstallationId,
        /// The member record's revision.
        revision: u64,
        /// The assertion, signed under the installation's own secret.
        assertion: String,
        /// The origin (`scheme://host[:port]`, [`rest_origin`]) of the hub's own `rest_url()`, from its options:
        /// where a connected network's blogs are served through the hub. Absent from an older hub's decision.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        hub_rest_origin: Option<String>,
    },
    /// A token member: the hub forwarded the request to the member's own admin API itself, and its admit answer is
    /// that call's answer, of whatever status, for the client as it is. `site` is the member the hub admitted, which
    /// the front holds to the site it routed, as it holds a [`AdmitDecision::Blog`]'s `blog`.
    Token { site: u64 },
}

/// The origin of `url`, `scheme://host[:port]` lowercased, when it is a plain `http` or `https` URL: a host name,
/// IPv4 or bracketed IPv6 address and an optional port, with no userinfo. `None` for anything else. The hub stamps
/// its REST URL's origin through this, and the front and the member check the one they are given against it.
pub fn rest_origin(url: &str) -> Option<String> {
    let lower = url.to_ascii_lowercase();
    let rest = lower
        .strip_prefix("https://")
        .map(|rest| ("https", rest))
        .or_else(|| lower.strip_prefix("http://").map(|rest| ("http", rest)));
    let (scheme, rest) = rest?;
    let authority = &rest[..rest.find(['/', '?', '#']).unwrap_or(rest.len())];
    let host_safe = |c: char| c.is_ascii_alphanumeric() || "-.:[]".contains(c);
    if authority.is_empty() || !authority.chars().all(host_safe) {
        return None;
    }
    Some(format!("{scheme}://{authority}"))
}

/// The launch answer: what starting a database member's workers needs. Its password is sealed to the front
/// (`speedyspec_jws::Sealer` under `LAUNCH_SEAL_CONTEXT`, associated data [`launch_associated_data`]), so nothing
/// on the hub that sees the response sees the password.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LaunchAnswer {
    pub installation: InstallationId,
    /// The member record's revision.
    pub revision: u64,
    pub database: DatabaseConnection,
    pub network: Option<NetworkFacts>,
    pub home: String,
    pub site_url: String,
    /// The database password, sealed: `nonce.ciphertext`, base64url.
    pub sealed_password: String,
    /// The password's fingerprint, as the secrets store gives it.
    pub fingerprint: String,
}

impl std::fmt::Debug for LaunchAnswer {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("LaunchAnswer")
            .field("installation", &self.installation)
            .field("revision", &self.revision)
            .finish_non_exhaustive()
    }
}

/// The associated data the launch answer's password is sealed with: the bytes of `ss-front launch v1`, a `0x00`,
/// the site in decimal, a `0x00`, then the launch proof's `jti`. A sealed password opens only for the launch it was
/// asked for.
pub fn launch_associated_data(site: u64, jti: &str) -> Vec<u8> {
    let mut out = b"ss-front launch v1".to_vec();
    out.push(0);
    out.extend_from_slice(site.to_string().as_bytes());
    out.push(0);
    out.extend_from_slice(jti.as_bytes());
    out
}

/// The body of `PUT members/{site}/links/{user}`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct LinkBody {
    /// The member's local user the hub user is linked to.
    #[serde(rename = "localUser")]
    pub local_user: i64,
}
