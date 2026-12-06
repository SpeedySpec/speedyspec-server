//! One request's hop to a worker: its route ([`route`]), its pool ([`PoolSupervisor`]), and its exchange with one
//! worker, all within the request timeout.
//!
//! A member route needs to know which installation serves the site it names: the [`MemberDirectory`] port answers
//! that, and gives the member's connection when its pool must start (Task 12's adapter asks the hub). With no
//! directory bound, member routes go to the hub as sent.

use std::collections::HashMap;
use std::io;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use bytes::Bytes;
use futures_util::Stream;
use futures_util::future::BoxFuture;
use speedyspec_admin_members_contracts::InstallationId;
use speedyspec_fastcgi::{Client, Event, Response};
use tokio::time::{Instant, timeout_at};

use crate::member_spec::MemberLaunch;
use crate::pool::{Fate, Lease};
use crate::route::{FrontRoute, RewrittenRequest, route};
use crate::supervisor::{PoolKey, PoolSupervisor};
use crate::{FrontError, log};

/// How long the front answers 502 without fetching again a launch that came back older than the admitted revision.
const STALE_PAUSE: Duration = Duration::from_secs(1);

/// The installation that serves a member site, at its record's revision.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Admitted {
    pub installation: InstallationId,
    pub revision: u64,
}

/// Which installation serves a member site (port; the hub knows its members).
pub trait MemberDirectory: Send + Sync {
    /// The installation behind `site`; `None` when no member has that id (the hub then answers the request).
    fn admit(&self, site: u64) -> BoxFuture<'_, Result<Option<Admitted>, FrontError>>;

    /// What starting `site`'s workers needs: its connection, password revealed.
    fn launch(&self, site: u64) -> BoxFuture<'_, Result<MemberLaunch, FrontError>>;
}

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
            _ => Gateway::unavailable(scope),
        }
    }

    /// The CGI response the client gets.
    pub(crate) fn cgi(self) -> Vec<u8> {
        const ADMIN: &str = "The admin is unavailable right now.";
        const SITE: &str = "The site is unreachable right now.";
        let (status, reason, code, message) = match self {
            Gateway::Unavailable => (502, "Bad Gateway", "ss_admin_unavailable", ADMIN),
            Gateway::Timeout => (504, "Gateway Timeout", "ss_admin_unavailable", ADMIN),
            Gateway::MemberUnavailable => (502, "Bad Gateway", "ss_admin_member_unreachable", SITE),
            Gateway::MemberTimeout => (504, "Gateway Timeout", "ss_admin_member_unreachable", SITE),
            Gateway::MemberBusy => (
                503,
                "Service Unavailable",
                "ss_admin_member_unreachable",
                SITE,
            ),
        };
        let body = serde_json::json!({
            "code": code,
            "message": message,
            "data": { "status": status },
        })
        .to_string();
        format!(
            "Status: {status} {reason}\r\nContent-Type: application/json; charset=UTF-8\r\nContent-Length: {}\r\n\r\n{body}",
            body.len()
        )
        .into_bytes()
    }
}

/// Routes each request to its pool (Front Controller) and proxies it, within the request timeout.
pub(crate) struct Proxy {
    pools: PoolSupervisor,
    directory: Option<Arc<dyn MemberDirectory>>,
    timeout: Duration,
    rest_prefix: String,
    /// Installations whose launch came back older than the admitted revision, and until when the front answers 502
    /// without fetching it again.
    stale: Mutex<HashMap<InstallationId, (u64, Instant)>>,
}

impl Proxy {
    pub(crate) fn new(
        pools: PoolSupervisor,
        directory: Option<Arc<dyn MemberDirectory>>,
        timeout: Duration,
        rest_prefix: String,
    ) -> Proxy {
        Proxy {
            pools,
            directory,
            timeout,
            rest_prefix,
            stale: Mutex::new(HashMap::new()),
        }
    }

    /// Routes the request (its params already through `strip_reserved`), leases a worker of its pool and sends it the
    /// request: `params` at once, `body` as it arrives.
    pub(crate) async fn open<B>(
        &self,
        params: Vec<(String, String)>,
        body: B,
    ) -> Result<Exchange, Gateway>
    where
        B: Stream<Item = io::Result<Bytes>> + Send + 'static,
    {
        let deadline = Instant::now() + self.timeout;
        let (key, params) = match route(&params, &self.rest_prefix) {
            FrontRoute::Hub | FrontRoute::Preflight => (PoolKey::Hub, params),
            FrontRoute::Member {
                site,
                blog,
                rewritten,
            } => match self.member(site, deadline).await? {
                Some(installation) => (
                    PoolKey::Member(installation),
                    rewrite(params, rewritten, blog),
                ),
                None => (PoolKey::Hub, params),
            },
        };
        let scope = match key {
            PoolKey::Hub => Scope::Hub,
            PoolKey::Member(_) => Scope::Member,
        };
        let lease = timeout_at(deadline, self.pools.acquire(&key))
            .await
            .map_err(|_| Gateway::timeout(scope))?
            .map_err(|err| Gateway::of(&err, scope))?;
        let params = params
            .into_iter()
            .map(|(name, value)| (name.into_bytes(), value.into_bytes()))
            .collect();
        let response = timeout_at(deadline, Client::request(lease.socket(), params, body))
            .await
            .map_err(|_| Gateway::timeout(scope))?
            .map_err(|_| Gateway::unavailable(scope))?;
        Ok(Exchange {
            lease: Some(lease),
            response,
            deadline,
            scope,
        })
    }

    /// Whether a launch for `admitted` came back stale within the last [`STALE_PAUSE`].
    fn recently_stale(&self, admitted: &Admitted) -> bool {
        let mut stale = self.stale.lock().unwrap();
        let now = Instant::now();
        stale.retain(|_, (_, until)| *until > now);
        stale
            .get(&admitted.installation)
            .is_some_and(|(revision, _)| *revision == admitted.revision)
    }

    /// The installation whose pool serves `site`, that pool running at the directory's revision; `None` when no
    /// directory is bound or no member has that id (the hub answers).
    async fn member(
        &self,
        site: u64,
        deadline: Instant,
    ) -> Result<Option<InstallationId>, Gateway> {
        if !self.pools.members_enabled() {
            return Err(Gateway::MemberBusy);
        }
        let Some(directory) = &self.directory else {
            return Ok(None);
        };
        let found = async {
            let Some(admitted) = directory.admit(site).await? else {
                return Ok(None);
            };
            if !self
                .pools
                .has_member(&admitted.installation, admitted.revision)
            {
                if self.recently_stale(&admitted) {
                    return Err(FrontError::StaleLaunch);
                }
                let launch = directory.launch(site).await?;
                if launch.installation != admitted.installation {
                    return Err(FrontError::Member(format!(
                        "site {site}'s launch names another installation"
                    )));
                }
                // Revisions only move forward: a launch older than the admitted revision is refused, not retried,
                // and is not fetched again for a while.
                if launch.revision < admitted.revision {
                    self.stale.lock().unwrap().insert(
                        admitted.installation,
                        (admitted.revision, Instant::now() + STALE_PAUSE),
                    );
                    return Err(FrontError::StaleLaunch);
                }
                self.pools.ensure_member(launch).await?;
            }
            Ok(Some(admitted.installation))
        };
        match timeout_at(deadline, found).await {
            Err(_) => Err(Gateway::MemberTimeout),
            Ok(Ok(found)) => Ok(found),
            Ok(Err(err)) => {
                // A fixed description only: a directory adapter's message is not the front's to log.
                log(
                    "php_front_member_failed",
                    serde_json::json!({ "site": site, "error": err.fixed_description() }),
                );
                Err(Gateway::of(&err, Scope::Member))
            }
        }
    }
}

/// A member's params: the rewritten request, where the client sees the member's root, and which of a member
/// network's blogs it addressed. The client cannot set these: `strip_reserved` removed every `SPEEDYSPEC_*` it sent.
fn rewrite(
    mut params: Vec<(String, String)>,
    rewritten: RewrittenRequest,
    blog: Option<u64>,
) -> Vec<(String, String)> {
    let mut set = |name: &str, value: String| match params.iter_mut().find(|(key, _)| key == name) {
        Some((_, old)) => *old = value,
        None => params.push((name.to_string(), value)),
    };
    set("REQUEST_URI", rewritten.request_uri);
    set("QUERY_STRING", rewritten.query_string);
    if let Some(path_info) = rewritten.path_info {
        set("PATH_INFO", path_info);
    }
    set("SPEEDYSPEC_MEMBER_ROOT", rewritten.member_root);
    if let Some(blog) = blog {
        set("SPEEDYSPEC_MEMBER_BLOG", blog.to_string());
    }
    params
}

/// One request's answer, read from its worker as it comes.
pub(crate) struct Exchange {
    lease: Option<Lease>,
    response: Response,
    deadline: Instant,
    scope: Scope,
}

impl Exchange {
    /// The next part of the answer; after `End`, the worker is back in its pool.
    pub(crate) async fn next(&mut self) -> Result<Event, Gateway> {
        let event = match timeout_at(self.deadline, self.response.next()).await {
            Err(_) => Err(Gateway::timeout(self.scope)),
            Ok(Some(Ok(event))) => Ok(event),
            Ok(Some(Err(_)) | None) => Err(Gateway::unavailable(self.scope)),
        };
        match &event {
            Ok(Event::End(_)) => {
                if let Some(lease) = self.lease.take() {
                    lease.finish(Fate::Answered);
                }
            }
            Ok(_) => {}
            Err(_) => drop(self.lease.take()),
        }
        event
    }
}
