//! Admit: the hub decides, for every member request, whether its user may reach the site and how.
//!
//! The [`MemberDirectory`] port is the front's view of that decision. Its adapter, [`HubAdmit`], asks a hub worker in
//! up to three internal hops, each carrying a fresh front proof ([`crate::proof`]) that only this front can sign, bound
//! to that hop's purpose and site (P31), so the admit hop's proof is good for the admit route alone:
//!
//! 1. **admit**: the client's request as sent (method, headers, body, `REQUEST_URI`), plus `SPEEDYSPEC_ADMIT=1`, the
//!    proof and `SPEEDYSPEC_MEMBER_BLOG`. The hub's `ss-admin-api/member-admit` route runs authentication, CORS and
//!    the admin base as for any admin route, and answers `204` with `X-SS-Admit`, or refuses. Only a refusal (a
//!    status of 400 or more, without `X-SS-Admit`) goes to the client as is; any other answer without a decision is
//!    a 502 `ss_admin_unavailable`, nothing of it passed on;
//! 2. **launch** (only when no pool runs the member at the admitted revision): `GET …/members/{site}/launch`, with
//!    no client header and no body, whose answer (the connection, its password sealed to this front's launch proof)
//!    never leaves the front;
//! 3. **link** (only when the member names a new local user): `PUT …/members/{site}/links/{hub user}`.
//!
//! A token member is reached through its own admin API, and the hub does that itself, in hop 1: its admit answer is
//! the member's answer (of any status), marked with a token decision, and goes to the client as the hub's answer is.
//! No launch, no link, no member pool. The front sends the member's root (`SPEEDYSPEC_MEMBER_ROOT`) on hop 1 for
//! that, so the hub forwards under the very prefix the front routed.
//!
//! `X-SS-Admit` is read only from the answer to hop 1. The decision must name the site the front routed: a blog
//! decision that very blog, a token decision that very member, a database decision an assertion (verified here under the decided installation's own
//! key, derived from the front key) whose audience is that installation and whose member and blog are the routed
//! ones. So nothing in the request (a `rest_route`
//! in a POST body included) can send it to another member.
//!
//! Patterns: Gateway port ([`MemberDirectory`]) and its Adapter ([`HubAdmit`]); Value Objects ([`AdmitRequest`],
//! [`Admission`]); Published Language (the wire types of `speedyspec-front-wire`, read by [`read_admit_answer`] and
//! [`read_launch_answer`]).

use std::fmt;

use bytes::Bytes;
use futures_util::future::BoxFuture;
use speedyspec_admin_members_contracts::{AssertionClaims, InstallationId};
use speedyspec_fastcgi::{Client, Event};
use speedyspec_front_wire::{
    ADMIT_HEADER, ADMIT_PARAM, AdmitDecision, FRONT_PROOF_PARAM, LaunchAnswer, LinkBody,
    MAX_ASSERTION_LEN, MEMBER_BLOG_PARAM, MEMBER_ROOT_PARAM, Purpose, launch_associated_data,
    rest_origin,
};
use speedyspec_jws::{
    ASSERTION_CONTEXT, Hs256, LAUNCH_SEAL_CONTEXT, Sealer, member_assertion_secret,
};
use speedyspec_runtime_contract::WorkerReport;
use speedyspec_secrets_contracts::Secret;
use std::sync::Arc;
use zeroize::Zeroizing;

use crate::budget::{BodyBudget, Reservation};
use crate::cgi;
use crate::member_spec::MemberLaunch;
use crate::proof::mint_proof;
use crate::route::normalized_prefix;
use crate::supervisor::{PoolKey, PoolSupervisor};
use crate::{FrontError, FrontKey};
/// The longest answer the front reads from a hub worker for itself.
const MAX_HUB_ANSWER: usize = 1024 * 1024;
/// The longest admit answer that carries a token member's answer. The member's answer may be 32 MiB
/// (`speedyspec_admin_members::REMOTE_RESPONSE_LIMIT`) of JSON, which the hub decodes and writes out again as
/// WordPress does (`wp_json_encode()`), escaping it longer: `/` as `\/` (twice as long), a 3-byte character as
/// `\uXXXX` (twice), a 2-byte character as `\uXXXX` and a 4-byte one as a surrogate pair `\uXXXX\uXXXX` (three times).
/// So an answer of ASCII JSON fits up to the full 32 MiB, but one of non-ASCII text in 2- or 4-byte characters fits
/// only up to about 21 MiB: past that the hub's answer is too long, and the client gets 502. Every byte held counts
/// against the front-wide body budget too ([`BodyBudget`]).
const MAX_TOKEN_ANSWER: usize = 64 * 1024 * 1024;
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
    /// The client-visible prefix the route named, up to and including `sites/{site}/` (and `sites/{blog}/`).
    pub member_root: String,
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
pub struct HubAnswer(Zeroizing<Vec<u8>>, Option<Reservation>);

impl HubAnswer {
    /// An answer of these bytes (head and body).
    pub fn new(bytes: Vec<u8>) -> HubAnswer {
        HubAnswer(Zeroizing::new(bytes), None)
    }

    /// The bytes.
    pub fn bytes(&self) -> &[u8] {
        &self.0
    }

    /// The bytes, and their reservation from the front's body budget when they were held under it.
    pub(crate) fn into_held(mut self) -> (Vec<u8>, Option<Reservation>) {
        (std::mem::take(&mut *self.0), self.1.take())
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
    /// The hub's REST origin from its decision, when it is a plain origin (`speedyspec_front_wire::rest_origin`).
    pub hub_rest_origin: Option<String>,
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
    /// The hub answered the request itself (signed out, forbidden, no such site, …, or a token member's answer it
    /// forwarded): the client gets this answer.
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
    /// The front-wide budget a token member's answer is held under.
    budget: Arc<BodyBudget>,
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

/// The hub's answer to the admit request for `site` (and `blog`), read with the front key: a refusal (400 or more,
/// no decision) or a token member's answer (a token decision, any status) for the client, or a decision checked
/// against the routed site.
///
/// # Errors
///
/// [`FrontError::Hub`] for any other answer: a 2xx or 3xx without a decision, a blog or database decision in anything
/// but a `204`, more than one decision, or one that does not name the routed site (or whose assertion does not
/// verify).
pub fn read_admit_answer(
    front_key: &[u8],
    site: u64,
    blog: Option<u64>,
    answer: HubAnswer,
) -> Result<Admission, FrontError> {
    let (headers, _) = answer.head();
    let status = cgi::status(&headers);
    let decision = match cgi::values(&headers, ADMIT_HEADER).as_slice() {
        // Only a refusal reaches the client: the admit hop carries a client's request, so whatever else the hub
        // dispatched (a `rest_route` in its body, say) must not.
        [] if status >= 400 => return Ok(Admission::Answered(answer)),
        [one] => serde_json::from_str::<AdmitDecision>(one).map_err(|_| unusable())?,
        _ => return Err(unusable()),
    };
    // Only the admit route answers with a decision, and only for the routed site (its proof says so): a token
    // decision for the routed site, in a request that names no blog of the hub's own, is the member's answer, which
    // the client gets whatever its status.
    if let AdmitDecision::Token { site: decided } = decision {
        return if decided == site {
            Ok(Admission::Answered(answer))
        } else {
            Err(unusable())
        };
    }
    if status != 204 {
        return Err(unusable());
    }
    let cors: Vec<(String, String)> = headers
        .into_iter()
        .filter(|(name, _)| cgi::is_cors(name))
        .collect();
    match decision {
        AdmitDecision::Blog { blog: decided } if decided == site && blog.is_none() => {
            Ok(Admission::Blog { blog: decided })
        }
        AdmitDecision::Blog { .. } | AdmitDecision::Token { .. } => Err(unusable()),
        AdmitDecision::Database {
            installation,
            revision,
            assertion,
            hub_rest_origin,
        } => {
            let secret = member_assertion_secret(front_key, &installation.as_str());
            let claims: AssertionClaims = Hs256::derive(secret.as_slice(), ASSERTION_CONTEXT)
                .verify(&assertion, MAX_ASSERTION_LEN)
                .map_err(|_| unusable())?;
            if claims.audience != installation || claims.member.get() != site || claims.blog != blog
            {
                return Err(unusable());
            }
            Ok(Admission::Database(MemberAdmission {
                installation,
                revision,
                assertion,
                admin_base: claims.admin_base,
                // Only exactly a plain origin: anything else is not passed on (the member then lists no network
                // admin roots, and says so).
                hub_rest_origin: hub_rest_origin
                    .filter(|origin| rest_origin(origin).as_deref() == Some(origin.as_str())),
                hub_user: claims.hub_user,
                cors,
            }))
        }
    }
}

/// The hub's answer to the launch proof `jti` for `site`, its password opened with the front key.
///
/// # Errors
///
/// [`FrontError::Member`] with a fixed description for any answer but a `200` launch whose password opens for this
/// very launch.
pub fn read_launch_answer(
    front_key: &[u8],
    site: u64,
    jti: &str,
    answer: &HubAnswer,
) -> Result<MemberLaunch, FrontError> {
    let (headers, body) = answer.head();
    if cgi::status(&headers) != 200 {
        return Err(no_launch());
    }
    let launch: LaunchAnswer =
        serde_json::from_slice(&answer.bytes()[body..]).map_err(|_| no_launch())?;
    let password = Sealer::derive(front_key, LAUNCH_SEAL_CONTEXT)
        .open(&launch.sealed_password, &launch_associated_data(site, jti))
        .map_err(|_| no_launch())?;
    Ok(MemberLaunch {
        installation: launch.installation,
        revision: launch.revision,
        database: launch.database,
        password: Secret::new(password, launch.fingerprint),
        network: launch.network,
        home: launch.home,
        site_url: launch.site_url,
    })
}

/// Whether `headers` carry exactly one admit decision, and it is a token member's for `site`.
fn is_token_decision(headers: &[(String, String)], site: u64) -> bool {
    matches!(
        cgi::values(headers, ADMIT_HEADER).as_slice(),
        [one] if serde_json::from_str::<AdmitDecision>(one)
            .is_ok_and(|d| d == AdmitDecision::Token { site })
    )
}

impl HubAdmit {
    pub(crate) fn new(
        pools: PoolSupervisor,
        key: Arc<FrontKey>,
        rest_prefix: String,
        budget: Arc<BodyBudget>,
    ) -> HubAdmit {
        HubAdmit {
            pools,
            key,
            rest_prefix,
            budget,
        }
    }

    /// Sends one internal request to a hub worker and reads its whole answer: up to [`MAX_HUB_ANSWER`], or, when
    /// `forwards` names the routed site and the answer's head carries a token decision for it, up to
    /// [`MAX_TOKEN_ANSWER`], every byte of it reserved from the front's body budget as it arrives
    /// ([`FrontError::BodiesFull`] past it).
    async fn ask(
        &self,
        params: Vec<(String, String)>,
        body: Bytes,
        forwards: Option<u64>,
    ) -> Result<HubAnswer, FrontError> {
        let lease = self.pools.acquire(&PoolKey::Hub).await?;
        let mut params = params;
        lease.tag(&mut params);
        let params = params
            .into_iter()
            .map(|(name, value)| (name.into_bytes(), value.into_bytes()))
            .collect();
        let body = futures_util::stream::iter((!body.is_empty()).then_some(Ok(body)));
        let mut response = Client::request(lease.socket(), params, body)
            .await
            .map_err(|_| FrontError::Hub("the hub's worker did not answer"))?;
        let mut answer = Zeroizing::new(Vec::new());
        let mut limit = MAX_HUB_ANSWER;
        let mut head_read = false;
        let mut held: Option<Reservation> = None;
        let mut report = None;
        loop {
            match response.next().await {
                Some(Ok(Event::Stdout(bytes))) => {
                    if answer.len() + bytes.len() > MAX_TOKEN_ANSWER {
                        return Err(FrontError::Hub("the hub's answer is too long"));
                    }
                    answer.extend_from_slice(&bytes);
                    if let Some(site) = forwards
                        && !head_read
                        && let Some((len, _)) = cgi::head_end(&answer)
                    {
                        head_read = true;
                        if is_token_decision(&cgi::headers(&answer[..len]), site) {
                            limit = MAX_TOKEN_ANSWER;
                            held = Some(self.budget.reserve(0).ok_or(FrontError::BodiesFull)?);
                        }
                    }
                    if answer.len() > limit {
                        return Err(FrontError::Hub("the hub's answer is too long"));
                    }
                    if let Some(held) = &mut held
                        && !held.grow_to(answer.len())
                    {
                        return Err(FrontError::BodiesFull);
                    }
                }
                Some(Ok(Event::Stderr(bytes))) => {
                    report = WorkerReport::decode(&bytes).or(report);
                }
                Some(Ok(Event::End(_))) => {
                    lease.finish_reported(report.as_ref());
                    return Ok(HubAnswer(answer, held));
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
        proof: String,
    ) -> Vec<(String, String)> {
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
        set(&mut params, FRONT_PROOF_PARAM, proof);
        params
    }

    async fn admit_request(&self, request: &AdmitRequest) -> Result<Admission, FrontError> {
        let proof = mint_proof(self.key.bytes(), Purpose::Admit, request.site, None)?;
        let mut params = request.params.clone();
        set(&mut params, ADMIT_PARAM, "1".into());
        set(&mut params, FRONT_PROOF_PARAM, proof.token);
        set(&mut params, MEMBER_ROOT_PARAM, request.member_root.clone());
        if let Some(blog) = request.blog {
            set(&mut params, MEMBER_BLOG_PARAM, blog.to_string());
        }
        let answer = self
            .ask(params, request.body.clone(), Some(request.site))
            .await?;
        read_admit_answer(self.key.bytes(), request.site, request.blog, answer)
    }

    async fn launch_request(&self, request: &AdmitRequest) -> Result<MemberLaunch, FrontError> {
        let proof = mint_proof(self.key.bytes(), Purpose::Launch, request.site, None)?;
        let params = self.internal(request, "GET", "launch", None, 0, proof.token);
        let answer = self.ask(params, Bytes::new(), None).await?;
        read_launch_answer(self.key.bytes(), request.site, &proof.jti, &answer)
    }

    async fn link_request(
        &self,
        request: &AdmitRequest,
        hub_user: u64,
        local_user: i64,
    ) -> Result<(), FrontError> {
        let body = serde_json::to_vec(&LinkBody { local_user })
            .map(Bytes::from)
            .map_err(|_| FrontError::Hub("the member's link does not serialize"))?;
        let proof = mint_proof(
            self.key.bytes(),
            Purpose::Link,
            request.site,
            Some(hub_user),
        )?;
        let params = self.internal(
            request,
            "PUT",
            &format!("links/{hub_user}"),
            Some("application/json"),
            body.len(),
            proof.token,
        );
        let answer = self.ask(params, body, None).await?;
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
