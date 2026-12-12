//! The front's pools (Object Pool): the hub's, started with the front, and one per member installation, started from
//! that member's connection on first use, stopped when idle, and drained when the member's revision changes.
//!
//! Each pool has its own queue, slots and restart gate, so a hub pool failure never blocks member pools or the
//! reverse.
//!
//! - A member pool starts with `min` workers (0: one on demand) and is stopped after `idle` without a request.
//! - At most `max_member_pools` member pools run. A new one stops the least recently used idle pool first; with none
//!   idle, it is refused ([`FrontError::PoolsFull`], a 503). `0` turns members off ([`FrontError::MembersOff`], a
//!   503 for every member route) while the hub works as before.
//! - With an internal socket (`SPEEDYSPEC_FRONT_INTERNAL_LISTEN`, set by speedyspec-server alone), three more hub
//!   pools of one worker each serve the server's own calls, one per [`Lane`] (probe, calls, cron), so a busy hub
//!   never starves a probe and a long cron run never holds the gate's calls. The probe and calls workers start with
//!   the front; the cron worker on first use. Without an internal socket none runs.
//! - A worker is replaced after `max_requests`, or when its report names more memory than `memory_limit` or a
//!   poisoned engine; a worker that exits while it boots closes its pool's restart gate
//!   (1 s, 2 s, 4 s … 60 s), and the pool answers [`FrontError::BackingOff`] (a 502) meanwhile.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, Weak};
use std::time::Duration;

use speedyspec_admin_members_contracts::InstallationId;
use speedyspec_front_wire::server::Lane;
use speedyspec_runtime_contract::WorkerSpec;
use tokio::time::Instant;

use crate::hop::HopSigner;
use crate::member_spec::{MemberLaunch, hub_spec, member_spec};
use crate::pool::{Fate, Lease, PoolConfig, WorkerPool};
use crate::settings::{FrontSettings, PoolSettings};
use crate::{FrontError, FrontKey, log};

/// The longest pause between two looks for idle member pools.
const MAX_SWEEP: Duration = Duration::from_secs(5);

/// Which pool a request goes to.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum PoolKey {
    Hub,
    Member(InstallationId),
    /// One of the hub's reserved workers for the server's own calls (internal socket only).
    Lane(Lane),
}

/// The front's pools.
#[derive(Clone)]
pub struct PoolSupervisor {
    inner: Arc<Inner>,
}

struct Inner {
    hub: WorkerPool,
    /// The reserved hub pools, in [`Lane::ALL`] order; `None` without an internal socket.
    lanes: Option<[WorkerPool; 3]>,
    members: Mutex<HashMap<InstallationId, MemberPool>>,
    settings: FrontSettings,
    key: Arc<FrontKey>,
    exe: PathBuf,
    /// The hub's spec, from which every member's is made.
    hub_spec: WorkerSpec,
    /// The private directory the workers' sockets go in.
    dir: PathBuf,
    /// Names member pools' sockets (`m1-0.sock`), short whatever the installation id.
    next_pool: AtomicU64,
}

struct MemberPool {
    pool: WorkerPool,
    revision: u64,
}

impl PoolSupervisor {
    /// Starts the hub pool from `hub_spec` (its `min` workers answering) with a new front key, and the sweep that
    /// stops idle member pools. Workers are `worker_exe worker --spec-stdin`, with sockets in `worker_dir` (a private
    /// directory the caller keeps).
    pub async fn start(
        hub_spec: WorkerSpec,
        settings: FrontSettings,
        worker_exe: PathBuf,
        worker_dir: PathBuf,
    ) -> Result<PoolSupervisor, FrontError> {
        let key = Arc::new(FrontKey::generate()?);
        PoolSupervisor::start_with_key(hub_spec, settings, worker_exe, worker_dir, key).await
    }

    pub(crate) async fn start_with_key(
        hub: WorkerSpec,
        settings: FrontSettings,
        exe: PathBuf,
        dir: PathBuf,
        key: Arc<FrontKey>,
    ) -> Result<PoolSupervisor, FrontError> {
        // The hub's and the lanes' workers hold the front key, and serve the front's tagged requests alone.
        let hop = Arc::new(HopSigner::new(key.bytes()));
        let pool = WorkerPool::new(PoolConfig {
            name: "hub".into(),
            exe: exe.clone(),
            spec: hub_spec(hub.clone(), key.bytes()),
            dir: dir.clone(),
            hop: Some(hop.clone()),
            settings: settings.hub,
        });
        pool.fill().await?;
        let lanes = match settings.internal_listen {
            None => None,
            Some(_) => {
                let lane = |lane: Lane| {
                    WorkerPool::new(PoolConfig {
                        name: lane.as_str().into(),
                        exe: exe.clone(),
                        spec: hub_spec(hub.clone(), key.bytes()),
                        dir: dir.clone(),
                        hop: Some(hop.clone()),
                        settings: PoolSettings {
                            // The cron worker starts on first use, as the server's own cron lane does.
                            min: usize::from(lane != Lane::Cron),
                            max: 1,
                            ..settings.hub
                        },
                    })
                };
                let lanes = Lane::ALL.map(lane);
                for pool in &lanes {
                    pool.fill().await?;
                }
                Some(lanes)
            }
        };
        let inner = Arc::new(Inner {
            hub: pool,
            lanes,
            members: Mutex::new(HashMap::new()),
            settings,
            key,
            exe,
            hub_spec: hub,
            dir,
            next_pool: AtomicU64::new(1),
        });
        tokio::spawn(sweep(Arc::downgrade(&inner)));
        Ok(PoolSupervisor { inner })
    }

    /// Whether member pools may run at all (`max_member_pools` above 0).
    pub fn members_enabled(&self) -> bool {
        self.inner.settings.max_member_pools > 0
    }

    /// Leases a worker of `key`'s pool, starting one if the pool may. A member's pool must have been started by
    /// [`PoolSupervisor::ensure_member`].
    pub async fn acquire(&self, key: &PoolKey) -> Result<Lease, FrontError> {
        let installation = match key {
            PoolKey::Hub => return self.inner.hub.acquire().await,
            PoolKey::Lane(lane) => return self.lane(*lane)?.acquire().await,
            PoolKey::Member(installation) => installation,
        };
        if !self.members_enabled() {
            return Err(FrontError::MembersOff);
        }
        loop {
            let pool = self
                .inner
                .members
                .lock()
                .unwrap()
                .get(installation)
                .map(|member| member.pool.clone())
                .ok_or(FrontError::UnknownMember)?;
            match pool.acquire().await {
                // Replaced while this request waited: lease from the new pool.
                Err(FrontError::Stopped) => continue,
                other => return other,
            }
        }
    }

    /// Starts `launch`'s pool, or, when it runs at an older revision, starts a new one and drains the old (its idle
    /// workers stop now, its leased ones after their request). Nothing happens when it runs at this revision or a
    /// newer one: revisions only move forward, so a stale launch never rolls a member back.
    pub async fn ensure_member(&self, launch: MemberLaunch) -> Result<(), FrontError> {
        if !self.members_enabled() {
            return Err(FrontError::MembersOff);
        }
        let installation = launch.installation;
        if let Some(pool) = self.running(&installation, launch.revision) {
            pool.touch();
            return Ok(());
        }
        let spec = member_spec(
            &self.inner.hub_spec,
            &launch,
            &self.inner.settings,
            self.inner.key.bytes(),
        )
        .inspect_err(|err| {
            // member_spec's errors are the front's own fixed reasons and paths, never a secret.
            log(
                "php_front_member_spec_refused",
                serde_json::json!({ "installation": installation.as_str(), "error": err.to_string() }),
            );
        })?;
        let revision = launch.revision;
        drop(launch);
        let pool = WorkerPool::new(PoolConfig {
            name: format!("m{}", self.inner.next_pool.fetch_add(1, Ordering::SeqCst)),
            exe: self.inner.exe.clone(),
            spec,
            dir: self.inner.dir.clone(),
            hop: None,
            settings: self.inner.settings.member,
        });
        // Registered before it boots, so a member whose workers fail at boot keeps its restart gate between requests.
        let replaced = {
            let mut members = self.inner.members.lock().unwrap();
            match members.get(&installation) {
                // Revisions only move forward: this one, or a newer one, runs already (another request started it
                // meanwhile, or this launch is stale). The request uses the running pool.
                Some(member) if member.revision >= revision => {
                    member.pool.touch();
                    return Ok(());
                }
                Some(_) => {}
                // Only now, with the spec built, may an idle pool be stopped to make room.
                None => self.make_room(&mut members)?,
            }
            members.insert(
                installation,
                MemberPool {
                    pool: pool.clone(),
                    revision,
                },
            )
        };
        if let Some(old) = replaced {
            log(
                "php_front_member_drained",
                serde_json::json!({ "installation": installation.as_str(), "revision": old.revision }),
            );
            old.pool.retire();
        }
        pool.fill().await
    }

    /// Whether `installation`'s pool runs at `revision` or a newer one (revisions only move forward).
    pub fn has_member(&self, installation: &InstallationId, revision: u64) -> bool {
        self.running(installation, revision).is_some()
    }

    /// `installation`'s pool, when it runs at `revision` or a newer one.
    fn running(&self, installation: &InstallationId, revision: u64) -> Option<WorkerPool> {
        self.inner
            .members
            .lock()
            .unwrap()
            .get(installation)
            .filter(|member| member.revision >= revision)
            .map(|member| member.pool.clone())
    }

    /// Gives a leased worker back.
    pub fn release(&self, lease: Lease, fate: Fate) {
        lease.finish(fate);
    }

    /// `lane`'s reserved pool, when the front has an internal socket.
    fn lane(&self, lane: Lane) -> Result<&WorkerPool, FrontError> {
        let index = Lane::ALL
            .iter()
            .position(|each| *each == lane)
            .expect("every lane is in Lane::ALL");
        self.inner
            .lanes
            .as_ref()
            .map(|lanes| &lanes[index])
            .ok_or(FrontError::Hub("the front has no internal socket"))
    }

    /// Stops every pool (the front is draining): idle workers now, leased ones as their requests end.
    pub fn retire_all(&self) {
        self.inner.hub.retire();
        for pool in self.inner.lanes.iter().flatten() {
            pool.retire();
        }
        let members: Vec<MemberPool> = self
            .inner
            .members
            .lock()
            .unwrap()
            .drain()
            .map(|(_, member)| member)
            .collect();
        for member in members {
            member.pool.retire();
        }
    }

    /// Stops the least recently used idle member pool when `max_member_pools` run; refuses when none is idle.
    fn make_room(
        &self,
        members: &mut HashMap<InstallationId, MemberPool>,
    ) -> Result<(), FrontError> {
        while members.len() >= self.inner.settings.max_member_pools {
            let oldest = members
                .iter()
                .filter_map(|(id, member)| member.pool.idle_since().map(|since| (since, *id)))
                .min()
                .map(|(_, id)| id)
                .ok_or(FrontError::PoolsFull)?;
            if let Some(member) = members.remove(&oldest) {
                log(
                    "php_front_member_stopped",
                    serde_json::json!({ "installation": oldest.as_str(), "why": "least recently used" }),
                );
                member.pool.retire();
            }
        }
        Ok(())
    }
}

/// Stops member pools idle for longer than `idle`, until the supervisor is gone.
async fn sweep(inner: Weak<Inner>) {
    let every = match inner.upgrade() {
        Some(inner) => (inner.settings.idle / 4).min(MAX_SWEEP),
        None => return,
    };
    loop {
        tokio::time::sleep(every).await;
        let Some(inner) = inner.upgrade() else { return };
        let now = Instant::now();
        let stopped: Vec<(InstallationId, MemberPool)> = {
            let mut members = inner.members.lock().unwrap();
            let idle: Vec<InstallationId> = members
                .iter()
                .filter(|(_, member)| {
                    member
                        .pool
                        .idle_since()
                        .is_some_and(|since| now.duration_since(since) >= inner.settings.idle)
                })
                .map(|(id, _)| *id)
                .collect();
            idle.into_iter()
                .filter_map(|id| members.remove(&id).map(|member| (id, member)))
                .collect()
        };
        for (id, member) in stopped {
            log(
                "php_front_member_stopped",
                serde_json::json!({ "installation": id.as_str(), "why": "idle" }),
            );
            member.pool.retire();
        }
    }
}
