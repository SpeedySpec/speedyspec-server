//! Admit: the hub decides, for every member request, whether its user may reach the site and how.
//!
//! The [`MemberDirectory`] port is the front's view of that decision. Its adapter, [`HubAdmit`], asks a hub worker in
//! up to three internal hops, each carrying a fresh front proof ([`crate::proof`]) that only this front can sign:
//!
//! 1. **admit**: the client's request as sent (method, headers, body, `REQUEST_URI`), plus `SPEEDYSPEC_ADMIT=1`, the
//!    proof and `SPEEDYSPEC_MEMBER_BLOG`. The hub's `ss-admin-api/member-admit` route runs authentication, CORS and
//!    the admin base as for any admin route, and answers `204` with `X-SS-Admit`, or refuses (that answer goes to the
//!    client as is);
//! 2. **launch** (only when no pool runs the member at the admitted revision): `GET …/members/{site}/launch`, with
//!    no client header and no body, whose answer (the connection and its password) never leaves the front;
//! 3. **link** (only when the member names a new local user): `PUT …/members/{site}/links/{hub user}`.
//!
//! `X-SS-Admit` is read only from the answer to hop 1. The decision must name the site the front routed: a blog
//! decision that very blog, a database decision an assertion (verified here under the front key) whose audience is
//! the decided installation and whose member and blog are the routed ones. So nothing in the request (a `rest_route`
//! in a POST body included) can send it to another member.
//!
//! Patterns: Gateway port ([`MemberDirectory`]) and its Adapter ([`HubAdmit`]); Value Objects ([`AdmitRequest`],
//! [`Admission`]).

use std::fmt;

use bytes::Bytes;
use futures_util::future::BoxFuture;
use serde::Deserialize;
use speedyspec_admin_members_contracts::{DatabaseConnection, InstallationId, NetworkFacts};
use speedyspec_fastcgi::{Client, Event};
use speedyspec_jws::{ASSERTION_CONTEXT, Hs256};
use speedyspec_secrets_contracts::Secret;
use std::sync::Arc;
use zeroize::Zeroizing;

use crate::cgi::{self, ADMIT_HEADER};
use crate::member_spec::MemberLaunch;
use crate::pool::Fate;
use crate::proof::{FRONT_PROOF_PARAM, mint};
use crate::route::normalized_prefix;
use crate::supervisor::{PoolKey, PoolSupervisor};
use crate::{FrontError, FrontKey};

/// The param that marks the admit request.
pub(crate) const ADMIT_PARAM: &str = "SPEEDYSPEC_ADMIT";
/// The param that names the addressed blog of a connected network.
pub(crate) const MEMBER_BLOG_PARAM: &str = "SPEEDYSPEC_MEMBER_BLOG";
/// The longest answer the front reads from a hub worker for itself.
const MAX_HUB_ANSWER: usize = 1024 * 1024;
/// The longest assertion read.
const MAX_ASSERTION: usize = 4096;
/// The client params an internal hop keeps: where the site is, never who asks.
const INTERNAL_KEEPS: &[&str] = &[
    "SPEEDYSPEC_MOUNT",
    "SCRIPT_FILENAME",
    "SCRIPT_NAME",
    "DOCUMENT_ROOT",
    "SERVER_NAME",
    "SERVER_PORT",
    "SERVER_ADDR",
    "SERVER_PROTOCOL",
    "SERVER_SOFTWARE",
    "GATEWAY_INTERFACE",
    "HTTPS",
    "REQUEST_SCHEME",
    "HTTP_HOST",
    "REMOTE_ADDR",
    "REMOTE_PORT",
];

/// A member request, as the front routed it, with its whole body.
pub struct AdmitRequest {
    /// The site the route named.
    pub site: u64,
    /// The blog of a connected network the route named.
    pub blog: Option<u64>,
    /// The client's params (through `strip_reserved`), not rewritten.
    pub params: Vec<(String, String)>,
    /// The client's body.
    pub body: Bytes,
}

impl fmt::Debug for AdmitRequest {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("AdmitRequest")
            .field("site", &self.site)
            .field("blog", &self.blog)
            .finish_non_exhaustive()
    }
}

/// A CGI answer from the hub, read whole: zeroized on drop, never shown.
pub struct HubAnswer(Zeroizing<Vec<u8>>);

impl HubAnswer {
    /// An answer of these bytes (head and body).
    pub fn new(bytes: Vec<u8>) -> HubAnswer {
        HubAnswer(Zeroizing::new(bytes))
    }

    /// The bytes.
    pub fn bytes(&self) -> &[u8] {
        &self.0
    }

    /// The head's headers, and where the body starts.
    fn head(&self) -> (Vec<(String, String)>, usize) {
        match cgi::head_end(&self.0) {
            Some((len, body)) => (cgi::headers(&self.0[..len]), body),
            None => (cgi::headers(&self.0), self.0.len()),
        }
    }
}

impl fmt::Debug for HubAnswer {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "HubAnswer({} bytes)", self.0.len())
    }
}

/// A database member the hub admitted the request to.
pub struct MemberAdmission {
    pub installation: InstallationId,
    /// The member record's revision.
    pub revision: u64,
    /// The signed assertion the member's worker trusts.
    pub assertion: String,
    /// The admin base the hub accepted (`abs`).
    pub admin_base: Option<String>,
    /// The hub user the assertion is for (`sub`).
    pub hub_user: u64,
    /// The admit answer's `Access-Control-*` and `Vary` headers: the hub's CORS decision.
    pub cors: Vec<(String, String)>,
}

impl fmt::Debug for MemberAdmission {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("MemberAdmission")
            .field("installation", &self.installation)
            .field("revision", &self.revision)
            .finish_non_exhaustive()
    }
}

/// The hub's decision on a member request.
#[derive(Debug)]
pub enum Admission {
    /// The hub answered the request itself (signed out, forbidden, no such site, …): the client gets this answer.
    Answered(HubAnswer),
    /// One of the hub's own blogs: the hub serves the request, rewritten.
    Blog { blog: u64 },
    /// A database member: its pool serves the request, rewritten, with the assertion.
    Database(MemberAdmission),
}

/// Who may reach a member site, and what starting it needs (port; the hub knows its members).
pub trait MemberDirectory: Send + Sync {
    /// The hub's decision on `request`.
    fn admit<'a>(
        &'a self,
        request: &'a AdmitRequest,
    ) -> BoxFuture<'a, Result<Admission, FrontError>>;

    /// What starting the workers of `request`'s site needs: its connection, password revealed.
    fn launch<'a>(
        &'a self,
        request: &'a AdmitRequest,
    ) -> BoxFuture<'a, Result<MemberLaunch, FrontError>>;

    /// Records that the member linked `hub_user` to its local user `local_user`.
    fn record_link<'a>(
        &'a self,
        request: &'a AdmitRequest,
        hub_user: u64,
        local_user: i64,
    ) -> BoxFuture<'a, Result<(), FrontError>>;
}

/// [`MemberDirectory`] over the hub's own workers (Adapter): every hop is a proven internal request.
pub(crate) struct HubAdmit {
    pools: PoolSupervisor,
    key: Arc<FrontKey>,
    rest_prefix: String,
}

/// The decision in `X-SS-Admit`.
#[derive(Deserialize)]
#[serde(tag = "kind", rename_all = "lowercase")]
enum Decision {
    Blog {
        blog: u64,
    },
    Database {
        installation: InstallationId,
        revision: u64,
        assertion: String,
    },
}

/// The assertion's claims the front reads.
#[derive(Deserialize)]
struct AssertionView {
    aud: InstallationId,
    sub: u64,
    mem: u64,
    #[serde(default)]
    blg: Option<u64>,
    #[serde(default)]
    abs: Option<String>,
}

/// The launch answer.
#[derive(Deserialize)]
struct LaunchView {
    installation: InstallationId,
    revision: u64,
    database: DatabaseConnection,
    network: Option<NetworkFacts>,
    home: String,
    site_url: String,
    password: String,
    fingerprint: String,
}

/// The hub's admit answer is not one the front can act on.
fn unusable() -> FrontError {
    FrontError::Hub("the hub's admit answer is not usable")
}

/// The hub's launch answer is not one the front can act on. Fixed: it may sit beside a password.
fn no_launch() -> FrontError {
    FrontError::Member("the hub gave no usable launch".into())
}

/// Sets `name` to `value` in `params`, replacing any.
fn set(params: &mut Vec<(String, String)>, name: &str, value: String) {
    params.retain(|(key, _)| key != name);
    params.push((name.to_owned(), value));
}

impl HubAdmit {
    pub(crate) fn new(pools: PoolSupervisor, key: Arc<FrontKey>, rest_prefix: String) -> HubAdmit {
        HubAdmit {
            pools,
            key,
            rest_prefix,
        }
    }

    /// Sends one internal request to a hub worker and reads its whole answer.
    async fn ask(
        &self,
        params: Vec<(String, String)>,
        body: Bytes,
    ) -> Result<HubAnswer, FrontError> {
        let lease = self.pools.acquire(&PoolKey::Hub).await?;
        let params = params
            .into_iter()
            .map(|(name, value)| (name.into_bytes(), value.into_bytes()))
            .collect();
        let body = futures_util::stream::iter((!body.is_empty()).then_some(Ok(body)));
        let mut response = Client::request(lease.socket(), params, body)
            .await
            .map_err(|_| FrontError::Hub("the hub's worker did not answer"))?;
        let mut answer = Zeroizing::new(Vec::new());
        loop {
            match response.next().await {
                Some(Ok(Event::Stdout(bytes))) => {
                    if answer.len() + bytes.len() > MAX_HUB_ANSWER {
                        return Err(FrontError::Hub("the hub's answer is too long"));
                    }
                    answer.extend_from_slice(&bytes);
                }
                Some(Ok(Event::Stderr(_))) => {}
                Some(Ok(Event::End(_))) => {
                    lease.finish(Fate::Answered);
                    return Ok(HubAnswer(answer));
                }
                Some(Err(_)) | None => {
                    return Err(FrontError::Hub("the hub's worker did not answer"));
                }
            }
        }
    }

    /// An internal request's params: where the site is from the client's (never a cookie, credential or body), the
    /// method and the URI of `tail` under the site's members route, and a proof.
    fn internal(
        &self,
        request: &AdmitRequest,
        method: &str,
        tail: &str,
        content_type: Option<&str>,
        length: usize,
    ) -> Result<Vec<(String, String)>, FrontError> {
        let mut params: Vec<(String, String)> = request
            .params
            .iter()
            .filter(|(name, _)| INTERNAL_KEEPS.contains(&name.as_str()))
            .cloned()
            .collect();
        let mount = request
            .params
            .iter()
            .rev()
            .find(|(name, _)| name == "SPEEDYSPEC_MOUNT")
            .map_or("", |(_, value)| value.trim_end_matches('/'));
        let uri = format!(
            "{mount}{}ss-admin-api/v1/members/{}/{tail}",
            normalized_prefix(&self.rest_prefix),
            request.site
        );
        set(&mut params, "REQUEST_METHOD", method.to_owned());
        set(&mut params, "REQUEST_URI", uri);
        set(&mut params, "QUERY_STRING", String::new());
        set(&mut params, "CONTENT_LENGTH", length.to_string());
        if let Some(content_type) = content_type {
            set(&mut params, "CONTENT_TYPE", content_type.to_owned());
        }
        set(&mut params, FRONT_PROOF_PARAM, mint(&self.key)?);
        Ok(params)
    }

    async fn admit_request(&self, request: &AdmitRequest) -> Result<Admission, FrontError> {
        let mut params = request.params.clone();
        set(&mut params, ADMIT_PARAM, "1".into());
        set(&mut params, FRONT_PROOF_PARAM, mint(&self.key)?);
        if let Some(blog) = request.blog {
            set(&mut params, MEMBER_BLOG_PARAM, blog.to_string());
        }
        let answer = self.ask(params, request.body.clone()).await?;
        let (headers, _) = answer.head();
        let decisions = cgi::values(&headers, ADMIT_HEADER);
        let decision = match (cgi::status(&headers), decisions.as_slice()) {
            (_, []) => return Ok(Admission::Answered(answer)),
            (204, [one]) => serde_json::from_str::<Decision>(one).map_err(|_| unusable())?,
            _ => return Err(unusable()),
        };
        let cors: Vec<(String, String)> = headers
            .into_iter()
            .filter(|(name, _)| cgi::is_cors(name))
            .collect();
        match decision {
            Decision::Blog { blog } if blog == request.site && request.blog.is_none() => {
                Ok(Admission::Blog { blog })
            }
            Decision::Blog { .. } => Err(unusable()),
            Decision::Database {
                installation,
                revision,
                assertion,
            } => {
                let view: AssertionView = Hs256::derive(self.key.bytes(), ASSERTION_CONTEXT)
                    .verify(&assertion, MAX_ASSERTION)
                    .map_err(|_| unusable())?;
                if view.aud != installation || view.mem != request.site || view.blg != request.blog
                {
                    return Err(unusable());
                }
                Ok(Admission::Database(MemberAdmission {
                    installation,
                    revision,
                    assertion,
                    admin_base: view.abs,
                    hub_user: view.sub,
                    cors,
                }))
            }
        }
    }

    async fn launch_request(&self, request: &AdmitRequest) -> Result<MemberLaunch, FrontError> {
        let params = self.internal(request, "GET", "launch", None, 0)?;
        let answer = self.ask(params, Bytes::new()).await?;
        let (headers, body) = answer.head();
        if cgi::status(&headers) != 200 {
            return Err(no_launch());
        }
        let view: LaunchView =
            serde_json::from_slice(&answer.bytes()[body..]).map_err(|_| no_launch())?;
        Ok(MemberLaunch {
            installation: view.installation,
            revision: view.revision,
            database: view.database,
            password: Secret::new(Zeroizing::new(view.password.into_bytes()), view.fingerprint),
            network: view.network,
            home: view.home,
            site_url: view.site_url,
        })
    }

    async fn link_request(
        &self,
        request: &AdmitRequest,
        hub_user: u64,
        local_user: i64,
    ) -> Result<(), FrontError> {
        let body = Bytes::from(format!(r#"{{"localUser":{local_user}}}"#));
        let params = self.internal(
            request,
            "PUT",
            &format!("links/{hub_user}"),
            Some("application/json"),
            body.len(),
        )?;
        let answer = self.ask(params, body).await?;
        let (headers, _) = answer.head();
        if (200..300).contains(&cgi::status(&headers)) {
            Ok(())
        } else {
            Err(FrontError::Hub("the hub did not record the member's link"))
        }
    }
}

impl MemberDirectory for HubAdmit {
    fn admit<'a>(
        &'a self,
        request: &'a AdmitRequest,
    ) -> BoxFuture<'a, Result<Admission, FrontError>> {
        Box::pin(self.admit_request(request))
    }

    fn launch<'a>(
        &'a self,
        request: &'a AdmitRequest,
    ) -> BoxFuture<'a, Result<MemberLaunch, FrontError>> {
        Box::pin(self.launch_request(request))
    }

    fn record_link<'a>(
        &'a self,
        request: &'a AdmitRequest,
        hub_user: u64,
        local_user: i64,
    ) -> BoxFuture<'a, Result<(), FrontError>> {
        Box::pin(self.link_request(request, hub_user, local_user))
    }
}
