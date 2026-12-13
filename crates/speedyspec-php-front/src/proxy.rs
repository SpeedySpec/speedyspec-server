//! One request's hop to a worker: its route ([`route`]), its pool ([`PoolSupervisor`]), and its exchange with one
//! worker, all within the request timeout.
//!
//! A member route is admitted by the hub first ([`MemberDirectory`], whose adapter asks a hub worker): the front
//! holds the request's body for that, within one request's cap and the front-wide budget ([`BodyBudget`]), then
//! sends the request, rewritten, to the pool the hub's decision names. A token member's request the hub answers
//! itself in its admit answer, which the client gets as any answer of the hub's. Every answer a client gets loses the
//! front's own headers (`X-SS-Admit`, `X-SS-Member-Link`); a member's answer also loses its own CORS headers,
//! replaced by the hub's (the admit answer's), and its `Set-Cookie` headers, and a new local user it names is recorded
//! at the hub before the answer goes on. A member's request carries none of the client's credentials for the hub
//! ([`strip_client_credentials`]); the admit hop keeps them.
//!
//! A worker's after-request report (`WorkerReport`, a stderr record) decides whether its worker serves another request
//! (`memory_limit`, a poisoned engine). A hub worker's report then goes on to the client, as the worker sent it: under
//! speedyspec-server, the server's cron scheduler reads its `next_cron`. A member's report stops at the front: its
//! `next_cron` is the member's, not the hub app's.
//!
//! The server's own calls arrive on the internal socket with their lane ([`Proxy::open_internal`]) and go to that
//! lane's reserved hub worker, never routed to a member.

use std::collections::{HashMap, VecDeque};
use std::io;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use bytes::Bytes;
use futures_util::{Stream, StreamExt};
use speedyspec_admin_members_contracts::InstallationId;
use speedyspec_fastcgi::{Client, EndRequest, Event, Response};
use speedyspec_front_wire::server::Lane;
use speedyspec_runtime_contract::WorkerReport;
use tokio::time::{Instant, timeout_at};

use crate::admit::{Admission, AdmitRequest, MemberAdmission, MemberDirectory};
use crate::budget::{BodyBudget, Reservation};
use crate::cgi;
use crate::pool::Lease;
use crate::route::{FrontRoute, RewrittenRequest, route};
use crate::supervisor::{PoolKey, PoolSupervisor};
use crate::{FrontError, log, strip_client_credentials};
use speedyspec_front_wire::{
    ADMIN_BASE_PARAM, ASSERTION_PARAM, HUB_REST_ORIGIN_PARAM, MEMBER_BLOG_PARAM,
    MEMBER_LINK_HEADER, MEMBER_ROOT_PARAM,
};

/// How long the front answers 502 without fetching again a launch that came back older than the admitted revision.
const STALE_PAUSE: Duration = Duration::from_secs(1);
/// The longest answer head the front reads before passing an answer on.
const MAX_HEAD: usize = 64 * 1024;

/// Which pools' answer the front gives when it answers a request itself.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Scope {
    Hub,
    Member,
}

/// Why the front answered a request itself.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Gateway {
    /// The hub's worker could not be started, or broke off: 502 `ss_admin_unavailable`.
    Unavailable,
    /// The hub's request ran out of time, waiting for a worker or for its answer: 504 `ss_admin_unavailable`.
    Timeout,
    /// A member's worker could not be started, or broke off: 502 `ss_admin_member_unreachable`.
    MemberUnavailable,
    /// A member's request ran out of time: 504 `ss_admin_member_unreachable`.
    MemberTimeout,
    /// No member pool may start (members off, or every pool busy): 503 `ss_admin_member_unreachable`.
    MemberBusy,
    /// A member request's body is longer than `max_buffered_body`: 413 `ss_admin_request_too_large`.
    TooLarge,
    /// A member request's body would take the front past its `buffered_budget`: 503 `ss_admin_unavailable`, with
    /// `Retry-After: 1`.
    BodiesFull,
}

impl Gateway {
    fn unavailable(scope: Scope) -> Gateway {
        match scope {
            Scope::Hub => Gateway::Unavailable,
            Scope::Member => Gateway::MemberUnavailable,
        }
    }

    fn timeout(scope: Scope) -> Gateway {
        match scope {
            Scope::Hub => Gateway::Timeout,
            Scope::Member => Gateway::MemberTimeout,
        }
    }

    /// The answer to a pool's refusal.
    fn of(err: &FrontError, scope: Scope) -> Gateway {
        match err {
            FrontError::MembersOff | FrontError::PoolsFull => Gateway::MemberBusy,
            FrontError::BodiesFull => Gateway::BodiesFull,
            _ => Gateway::unavailable(scope),
        }
    }

    /// The CGI response the client gets.
    pub(crate) fn cgi(self) -> Vec<u8> {
        const ADMIN: &str = "The admin is unavailable right now.";
        const SITE: &str = "The site is unreachable right now.";
        let (status, reason, code, message) = match self {
            Gateway::Unavailable => (502, "Bad Gateway", "ss_admin_unavailable", ADMIN),
            Gateway::BodiesFull => (503, "Service Unavailable", "ss_admin_unavailable", ADMIN),
            Gateway::Timeout => (504, "Gateway Timeout", "ss_admin_unavailable", ADMIN),
            Gateway::MemberUnavailable => (502, "Bad Gateway", "ss_admin_member_unreachable", SITE),
            Gateway::MemberTimeout => (504, "Gateway Timeout", "ss_admin_member_unreachable", SITE),
            Gateway::MemberBusy => (
                503,
                "Service Unavailable",
                "ss_admin_member_unreachable",
                SITE,
            ),
            Gateway::TooLarge => (
                413,
                "Content Too Large",
                "ss_admin_request_too_large",
                "The request is too large.",
            ),
        };
        let body = serde_json::json!({
            "code": code,
            "message": message,
            "data": { "status": status },
        })
        .to_string();
        let retry = if self == Gateway::BodiesFull {
            "Retry-After: 1\r\n"
        } else {
            ""
        };
        format!(
            "Status: {status} {reason}\r\n{retry}Content-Type: application/json; charset=UTF-8\r\nContent-Length: {}\r\n\r\n{body}",
            body.len()
        )
        .into_bytes()
    }
}

/// The limits on held member bodies: one request's, and all of them together.
pub(crate) struct HeldBodies {
    pub(crate) max_body: usize,
    /// The front-wide budget, which the hub's admit adapter holds token members' answers under too.
    pub(crate) budget: Arc<BodyBudget>,
}

/// Routes each request to its pool (Front Controller) and proxies it, within the request timeout.
pub(crate) struct Proxy {
    pools: PoolSupervisor,
    directory: Arc<dyn MemberDirectory>,
    timeout: Duration,
    /// The longest one of the server's own calls may take (at least `timeout`).
    internal_timeout: Duration,
    rest_prefix: String,
    /// The largest body of one member request.
    max_body: usize,
    /// The bytes of held bodies across the front.
    budget: Arc<BodyBudget>,
    /// Installations whose launch came back older than the admitted revision, and until when the front answers 502
    /// without fetching it again.
    stale: Mutex<HashMap<InstallationId, (u64, Instant)>>,
}

impl Proxy {
    pub(crate) fn new(
        pools: PoolSupervisor,
        directory: Arc<dyn MemberDirectory>,
        timeout: Duration,
        internal_timeout: Duration,
        rest_prefix: String,
        bodies: HeldBodies,
    ) -> Proxy {
        Proxy {
            pools,
            directory,
            timeout,
            internal_timeout: internal_timeout.max(timeout),
            rest_prefix,
            max_body: bodies.max_body,
            budget: bodies.budget,
            stale: Mutex::new(HashMap::new()),
        }
    }

    /// Routes the request (its params already through `strip_reserved`), leases a worker of its pool and sends it the
    /// request: `params` at once, `body` as it arrives (a member request's body is held whole first, for the hub).
    pub(crate) async fn open<B>(
        &self,
        params: Vec<(String, String)>,
        body: B,
    ) -> Result<Exchange, Gateway>
    where
        B: Stream<Item = io::Result<Bytes>> + Send + 'static,
    {
        let deadline = Instant::now() + self.timeout;
        match route(&params, &self.rest_prefix) {
            FrontRoute::Hub | FrontRoute::Preflight => {
                self.send(PoolKey::Hub, params, body, Policy::Hub, deadline)
                    .await
            }
            FrontRoute::Member {
                site,
                blog,
                rewritten,
            } => {
                self.member(site, blog, rewritten, params, body, deadline)
                    .await
            }
        }
    }

    /// One of speedyspec-server's own calls, from the internal socket: sent to `lane`'s reserved hub worker, never
    /// routed to a member, within the internal timeout (a migration may run far longer than a visitor's request).
    pub(crate) async fn open_internal<B>(
        &self,
        lane: Lane,
        params: Vec<(String, String)>,
        body: B,
    ) -> Result<Exchange, Gateway>
    where
        B: Stream<Item = io::Result<Bytes>> + Send + 'static,
    {
        let deadline = Instant::now() + self.internal_timeout;
        self.send(PoolKey::Lane(lane), params, body, Policy::Hub, deadline)
            .await
    }

    /// Leases a worker of `key`'s pool and sends it the request.
    async fn send<B>(
        &self,
        key: PoolKey,
        params: Vec<(String, String)>,
        body: B,
        policy: Policy,
        deadline: Instant,
    ) -> Result<Exchange, Gateway>
    where
        B: Stream<Item = io::Result<Bytes>> + Send + 'static,
    {
        let scope = match key {
            PoolKey::Hub | PoolKey::Lane(_) => Scope::Hub,
            PoolKey::Member(_) => Scope::Member,
        };
        let lease = timeout_at(deadline, self.pools.acquire(&key))
            .await
            .map_err(|_| Gateway::timeout(scope))?
            .map_err(|err| Gateway::of(&err, scope))?;
        // A hub or lane worker serves the front's tagged requests alone.
        let mut params = params;
        lease.tag(&mut params);
        let params = params
            .into_iter()
            .map(|(name, value)| (name.into_bytes(), value.into_bytes()))
            .collect();
        let response = timeout_at(deadline, Client::request(lease.socket(), params, body))
            .await
            .map_err(|_| Gateway::timeout(scope))?
            .map_err(|_| Gateway::unavailable(scope))?;
        Ok(Exchange::new(
            Source::Worker {
                lease: Some(lease),
                response,
            },
            deadline,
            scope,
            policy,
        ))
    }

    /// A member route: held, admitted by the hub, then sent where the hub's decision says.
    async fn member<B>(
        &self,
        site: u64,
        blog: Option<u64>,
        rewritten: RewrittenRequest,
        params: Vec<(String, String)>,
        body: B,
        deadline: Instant,
    ) -> Result<Exchange, Gateway>
    where
        B: Stream<Item = io::Result<Bytes>> + Send + 'static,
    {
        if !self.pools.members_enabled() {
            return Err(Gateway::MemberBusy);
        }
        let declared = params
            .iter()
            .find(|(name, _)| name == "CONTENT_LENGTH")
            .and_then(|(_, value)| value.trim().parse::<usize>().ok());
        // Dropping the reservation gives its bytes back, on every path: answered, failed, timed out or abandoned.
        let (body, reservation) =
            timeout_at(deadline, hold(body, declared, self.max_body, &self.budget))
                .await
                .map_err(|_| Gateway::Timeout)??;
        let request = Arc::new(AdmitRequest {
            site,
            blog,
            params,
            member_root: rewritten.member_root.clone(),
            body,
        });
        let admission = match timeout_at(deadline, self.directory.admit(&request)).await {
            Err(_) => return Err(Gateway::Timeout),
            Ok(Err(err)) => {
                failed(site, "php_front_admit_failed", &err);
                return Err(Gateway::of(&err, Scope::Hub));
            }
            Ok(Ok(admission)) => admission,
        };
        match admission {
            Admission::Answered(answer) => {
                // A token member's answer stays reserved until the client has it, beside the request's body.
                let (bytes, held) = answer.into_held();
                let mut reservation = reservation;
                if let Some(held) = held {
                    reservation.absorb(held);
                }
                Ok(
                    Exchange::new(Source::Held(Some(bytes)), deadline, Scope::Hub, Policy::Hub)
                        .holding(reservation),
                )
            }
            Admission::Blog { blog } => {
                let params = rewrite(request.params.clone(), rewritten, Some(blog));
                let body = held(&request.body);
                self.send(PoolKey::Hub, params, body, Policy::Hub, deadline)
                    .await
                    .map(|exchange| exchange.holding(reservation))
            }
            Admission::Database(admitted) => {
                self.ensure(&request, &admitted, deadline).await?;
                let mut params = rewrite(request.params.clone(), rewritten, blog);
                // The member hop carries no client credential: the hub signed the user in, and the assertion says
                // who they are (P49).
                strip_client_credentials(&mut params);
                set(&mut params, ASSERTION_PARAM, admitted.assertion.clone());
                if let Some(base) = &admitted.admin_base {
                    set(&mut params, ADMIN_BASE_PARAM, base.clone());
                }
                if let Some(origin) = &admitted.hub_rest_origin {
                    set(&mut params, HUB_REST_ORIGIN_PARAM, origin.clone());
                }
                let body = held(&request.body);
                let policy = Policy::Member {
                    cors: admitted.cors.clone(),
                    link: LinkRecorder {
                        directory: self.directory.clone(),
                        request: request.clone(),
                        hub_user: admitted.hub_user,
                    },
                };
                self.send(
                    PoolKey::Member(admitted.installation),
                    params,
                    body,
                    policy,
                    deadline,
                )
                .await
                .map(|exchange| exchange.holding(reservation))
            }
        }
    }

    /// Whether a launch for `admitted` came back stale within the last [`STALE_PAUSE`].
    fn recently_stale(&self, admitted: &MemberAdmission) -> bool {
        let mut stale = self.stale.lock().unwrap();
        let now = Instant::now();
        stale.retain(|_, (_, until)| *until > now);
        stale
            .get(&admitted.installation)
            .is_some_and(|(revision, _)| *revision == admitted.revision)
    }

    /// The admitted member's pool, running at the admitted revision or a newer one: started from the hub's launch
    /// when it does not run yet.
    async fn ensure(
        &self,
        request: &AdmitRequest,
        admitted: &MemberAdmission,
        deadline: Instant,
    ) -> Result<(), Gateway> {
        if self
            .pools
            .has_member(&admitted.installation, admitted.revision)
        {
            return Ok(());
        }
        let started = async {
            if self.recently_stale(admitted) {
                return Err(FrontError::StaleLaunch);
            }
            let launch = self.directory.launch(request).await?;
            if launch.installation != admitted.installation {
                return Err(FrontError::Member(
                    "the launch names another installation".into(),
                ));
            }
            // Revisions only move forward: a launch older than the admitted revision is refused, not retried, and
            // is not fetched again for a while.
            if launch.revision < admitted.revision {
                self.stale.lock().unwrap().insert(
                    admitted.installation,
                    (admitted.revision, Instant::now() + STALE_PAUSE),
                );
                return Err(FrontError::StaleLaunch);
            }
            self.pools.ensure_member(launch).await
        };
        match timeout_at(deadline, started).await {
            Err(_) => Err(Gateway::MemberTimeout),
            Ok(Ok(())) => Ok(()),
            Ok(Err(err)) => {
                failed(request.site, "php_front_member_failed", &err);
                Err(Gateway::of(&err, Scope::Member))
            }
        }
    }
}

/// Logs a member request's failure with a fixed description only: an adapter's message is not the front's to log.
fn failed(site: u64, event: &str, err: &FrontError) {
    log(
        event,
        serde_json::json!({ "site": site, "error": err.fixed_description() }),
    );
}

/// The whole of `body`, up to `max_body` bytes, and its bytes' reservation from `budget`.
///
/// The declared length (`CONTENT_LENGTH`) is checked and reserved before any of the body is read; a body longer
/// than declared reserves the rest as it arrives. Past `max_body`: [`Gateway::TooLarge`]; past the budget:
/// [`Gateway::BodiesFull`], and the rest of the body is not read.
async fn hold<B>(
    body: B,
    declared: Option<usize>,
    max_body: usize,
    budget: &Arc<BodyBudget>,
) -> Result<(Bytes, Reservation), Gateway>
where
    B: Stream<Item = io::Result<Bytes>> + Send,
{
    let declared = declared.unwrap_or(0);
    if declared > max_body {
        return Err(Gateway::TooLarge);
    }
    let mut reservation = budget.reserve(declared).ok_or(Gateway::BodiesFull)?;
    let mut body = std::pin::pin!(body);
    let mut held = Vec::new();
    while let Some(chunk) = body.next().await {
        // The client went away: nobody reads the answer.
        let chunk = chunk.map_err(|_| Gateway::Unavailable)?;
        let len = held.len() + chunk.len();
        if len > max_body {
            return Err(Gateway::TooLarge);
        }
        if !reservation.grow_to(len) {
            return Err(Gateway::BodiesFull);
        }
        held.extend_from_slice(&chunk);
    }
    // A body shorter than declared gives back what it did not use.
    reservation.shrink_to(held.len());
    Ok((Bytes::from(held), reservation))
}

/// A held body as a stream.
fn held(body: &Bytes) -> impl Stream<Item = io::Result<Bytes>> + Send + 'static {
    futures_util::stream::iter((!body.is_empty()).then(|| Ok(body.clone())))
}

/// Sets `name` to `value` in `params`, replacing any.
fn set(params: &mut Vec<(String, String)>, name: &str, value: String) {
    match params.iter_mut().find(|(key, _)| key == name) {
        Some((_, old)) => *old = value,
        None => params.push((name.to_string(), value)),
    }
}

/// A member's params: the rewritten request, where the client sees the member's root, and which of a member
/// network's blogs it addressed. The client cannot set these: `strip_reserved` removed every `SPEEDYSPEC_*` it sent.
fn rewrite(
    mut params: Vec<(String, String)>,
    rewritten: RewrittenRequest,
    blog: Option<u64>,
) -> Vec<(String, String)> {
    set(&mut params, "REQUEST_URI", rewritten.request_uri);
    set(&mut params, "QUERY_STRING", rewritten.query_string);
    if let Some(path_info) = rewritten.path_info {
        set(&mut params, "PATH_INFO", path_info);
    }
    set(&mut params, MEMBER_ROOT_PARAM, rewritten.member_root);
    if let Some(blog) = blog {
        set(&mut params, MEMBER_BLOG_PARAM, blog.to_string());
    }
    params
}

/// Records a member's new link at the hub.
struct LinkRecorder {
    directory: Arc<dyn MemberDirectory>,
    request: Arc<AdmitRequest>,
    hub_user: u64,
}

impl LinkRecorder {
    /// Records `local_user`; a failure is logged and the answer goes on (the member finds its link again).
    async fn record(&self, local_user: i64, deadline: Instant) {
        let recorded = timeout_at(
            deadline,
            self.directory
                .record_link(&self.request, self.hub_user, local_user),
        )
        .await;
        if !matches!(recorded, Ok(Ok(()))) {
            log(
                "php_front_link_failed",
                serde_json::json!({ "site": self.request.site }),
            );
        }
    }
}

/// What the front does to an answer's head before a client gets it.
enum Policy {
    /// The hub's answer: the front's own headers go.
    Hub,
    /// A member's answer: the front's own headers, the member's CORS headers and its `Set-Cookie` headers go, the
    /// hub's CORS headers come, and a new link is recorded.
    Member {
        cors: Vec<(String, String)>,
        link: LinkRecorder,
    },
}

impl Policy {
    /// `headers` as the client gets them, and the local user a member linked, if it named one.
    fn apply(&self, headers: Vec<(String, String)>) -> (Vec<(String, String)>, Option<i64>) {
        let linked = cgi::values(&headers, MEMBER_LINK_HEADER)
            .first()
            .and_then(|id| id.parse::<i64>().ok())
            .filter(|id| *id > 0);
        let mut kept: Vec<(String, String)> = headers
            .into_iter()
            .filter(|(name, _)| !cgi::is_internal(name))
            .collect();
        match self {
            Policy::Hub => (kept, None),
            Policy::Member { cors, .. } => {
                // A member's cookies would be set on the hub's origin: none reaches the client (P49).
                kept.retain(|(name, _)| !cgi::is_cors(name) && !cgi::is_set_cookie(name));
                kept.extend(cors.iter().cloned());
                (kept, linked)
            }
        }
    }
}

/// Where an answer comes from.
enum Source {
    /// A worker, as it answers.
    Worker {
        lease: Option<Lease>,
        response: Response,
    },
    /// An answer the front already holds; `None` once given.
    Held(Option<Vec<u8>>),
}

/// One request's answer, read from its worker as it comes, its head rewritten by the front's policy.
pub(crate) struct Exchange {
    source: Source,
    deadline: Instant,
    scope: Scope,
    policy: Policy,
    /// The head as it arrives; `None` once it has been passed on.
    head: Option<Vec<u8>>,
    /// Events ready for the client.
    ready: VecDeque<Event>,
    /// The budget held for the request's body, given back when the exchange ends.
    held: Option<Reservation>,
    /// The worker's after-request report, once it arrives.
    report: Option<WorkerReport>,
}

impl Exchange {
    fn new(source: Source, deadline: Instant, scope: Scope, policy: Policy) -> Exchange {
        Exchange {
            source,
            deadline,
            scope,
            policy,
            head: Some(Vec::new()),
            ready: VecDeque::new(),
            held: None,
            report: None,
        }
    }

    /// The exchange, holding `reservation` until it ends: the request's body lives as long as the exchange.
    fn holding(mut self, reservation: Reservation) -> Exchange {
        self.held = Some(reservation);
        self
    }

    /// The next part of the answer; after `End`, the worker is back in its pool.
    pub(crate) async fn next(&mut self) -> Result<Event, Gateway> {
        loop {
            if let Some(event) = self.ready.pop_front() {
                return Ok(event);
            }
            let event = self.read().await?;
            // A member's report stays here: the client (the server's scheduler) must not read it as the hub's.
            if self.scope == Scope::Member
                && matches!(&event, Event::Stderr(bytes) if WorkerReport::decode(bytes).is_some())
            {
                continue;
            }
            let Some(head) = &mut self.head else {
                return Ok(event);
            };
            match event {
                Event::Stdout(bytes) => {
                    head.extend_from_slice(&bytes);
                    if let Some((len, body)) = cgi::head_end(head) {
                        let held = std::mem::take(head);
                        self.head = None;
                        let out = self.pass(&held[..len], &held[body..]).await;
                        self.ready.push_back(Event::Stdout(out.into()));
                    } else if head.len() > MAX_HEAD {
                        self.source = Source::Held(None);
                        return Err(Gateway::unavailable(self.scope));
                    }
                }
                Event::Stderr(bytes) => return Ok(Event::Stderr(bytes)),
                Event::End(end) => {
                    // The answer ended within its head: what arrived is its head.
                    let held = std::mem::take(head);
                    self.head = None;
                    if !held.is_empty() {
                        let out = self.pass(&held, &[]).await;
                        self.ready.push_back(Event::Stdout(out.into()));
                    }
                    self.ready.push_back(Event::End(end));
                }
            }
        }
    }

    /// The head `head` under the policy, followed by the start of the body; a link the member named is recorded
    /// first.
    async fn pass(&self, head: &[u8], body: &[u8]) -> Vec<u8> {
        let (headers, linked) = self.policy.apply(cgi::headers(head));
        if let (Policy::Member { link, .. }, Some(local_user)) = (&self.policy, linked) {
            link.record(local_user, self.deadline).await;
        }
        let mut out = cgi::write_head(&headers);
        out.extend_from_slice(body);
        out
    }

    /// The next event from the source.
    async fn read(&mut self) -> Result<Event, Gateway> {
        let (lease, response) = match &mut self.source {
            Source::Held(bytes) => {
                return Ok(match bytes.take() {
                    Some(bytes) => Event::Stdout(bytes.into()),
                    None => Event::End(EndRequest {
                        app_status: 0,
                        protocol_status: 0,
                    }),
                });
            }
            Source::Worker { lease, response } => (lease, response),
        };
        let event = match timeout_at(self.deadline, response.next()).await {
            Err(_) => Err(Gateway::timeout(self.scope)),
            Ok(Some(Ok(event))) => Ok(event),
            Ok(Some(Err(_)) | None) => Err(Gateway::unavailable(self.scope)),
        };
        match &event {
            Ok(Event::Stderr(bytes)) => {
                if let Some(report) = WorkerReport::decode(bytes) {
                    self.report = Some(report);
                }
            }
            Ok(Event::End(_)) => {
                if let Some(lease) = lease.take() {
                    lease.finish_reported(self.report.as_ref());
                }
            }
            Ok(_) => {}
            Err(_) => drop(lease.take()),
        }
        event
    }
}
