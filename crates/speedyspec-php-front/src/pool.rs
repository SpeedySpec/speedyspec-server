//! A pool of `worker --spec-stdin` processes of one spec (Object Pool), as the [`crate::PoolSupervisor`] keeps one per
//! installation.
//!
//! A request leases a worker ([`Lease`]) and gives it back with what became of it ([`Fate`]). A lease dropped without
//! [`Lease::finish`] (a timeout, a client gone) counts as broken: the worker is stopped rather than given to the next
//! request mid-exchange. Each worker is started the way the server starts its own: the spec, secrets included, on
//! standard input only, and an environment of the allowlisted variables alone.
//!
//! Starts are rate-limited by a [`RestartGate`], with two separate policies (the same for every pool):
//!
//! - **Boot failures.** A worker that exits while it boots refuses the pool's next start for 1 s, then 2 s, 4 s … 60 s
//!   while boots keep failing; meanwhile a request needing a new worker is refused at once
//!   ([`FrontError::BackingOff`]).
//! - **Broken workers** (one that booted fine and later broke: a timeout, a client gone) are replaced through a token
//!   bucket: a burst of `max` immediate replacements, refilled at one per 250 ms; a replacement waiting for a token
//!   waits at most 1 s. So a client that keeps aborting cannot make a pool start more than about four workers a
//!   second, and an honest request is never held more than a second by it.

use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use speedyspec_fastcgi::Client;
use speedyspec_front_wire::process::PARENT_PID_ENV;
use speedyspec_runtime_contract::WorkerReport;
use tokio::sync::Notify;
use tokio::time::{Instant, timeout};

use crate::hop::HopSigner;
use crate::member_spec::SealedSpec;
use crate::settings::PoolSettings;
use crate::{FrontError, log};

/// The parts of the front's own environment a worker gets (as the server's pools pass them); the rest of a worker's
/// environment is its spec's.
const WORKER_ENV_ALLOWLIST: &[&str] = &["PATH", "HOME", "USER", "TMPDIR", "TZ", "LANG", "LC_ALL"];

/// How long a new worker has to answer `GET_VALUES`.
const READY_TIMEOUT: Duration = Duration::from_secs(20);

/// The broken-worker bucket refills one token this often.
const TOKEN_EVERY: Duration = Duration::from_millis(250);
/// The longest a replacement waits for a token.
const MAX_TOKEN_WAIT: Duration = Duration::from_secs(1);

/// The first delay after a failed boot.
const FIRST_DELAY: Duration = Duration::from_secs(1);
/// The longest delay.
const MAX_DELAY: Duration = Duration::from_secs(60);

/// The private directory the front's workers' sockets live in, beside the front's own socket. Removed when dropped.
pub(crate) struct WorkerDir(PathBuf);

impl WorkerDir {
    /// Creates `<socket>.workers`, mode `0700`, beside `socket`. A directory left there by an earlier front (the
    /// socket path is this front's now: it bound it) is removed first.
    pub(crate) fn create(socket: &Path) -> Result<WorkerDir, FrontError> {
        use std::os::unix::fs::DirBuilderExt;
        let mut name = socket
            .file_name()
            .ok_or_else(|| FrontError::Workers(format!("{} names no file", socket.display())))?
            .to_os_string();
        name.push(".workers");
        let dir = socket.with_file_name(name);
        match std::fs::symlink_metadata(&dir) {
            Ok(meta) if meta.is_dir() => std::fs::remove_dir_all(&dir),
            Ok(_) => std::fs::remove_file(&dir),
            Err(_) => Ok(()),
        }
        .and_then(|()| std::fs::DirBuilder::new().mode(0o700).create(&dir))
        .map_err(|err| FrontError::Workers(format!("creating {}: {err}", dir.display())))?;
        Ok(WorkerDir(dir))
    }

    pub(crate) fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for WorkerDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// One running worker.
struct Worker {
    socket: PathBuf,
    child: Option<Child>,
    requests: u64,
}

impl Worker {
    fn alive(&mut self) -> bool {
        self.child
            .as_mut()
            .is_some_and(|child| matches!(child.try_wait(), Ok(None)))
    }
}

impl Drop for Worker {
    /// Asks the worker to exit (SIGTERM) and reaps it in the background.
    fn drop(&mut self) {
        if let Some(mut child) = self.child.take() {
            if let Ok(pid) = libc::pid_t::try_from(child.id())
                && matches!(child.try_wait(), Ok(None))
            {
                // SAFETY: signalling our own child process, not yet reaped, by its pid.
                unsafe { libc::kill(pid, libc::SIGTERM) };
            }
            std::thread::spawn(move || {
                let _ = child.wait();
            });
        }
        let _ = std::fs::remove_file(&self.socket);
    }
}

/// What a pool starts its workers from.
pub(crate) struct PoolConfig {
    /// The pool's name in logs and socket names (`hub`, `m1`, …).
    pub name: String,
    /// `speedyspec-php-runtime`.
    pub exe: PathBuf,
    /// The workers' spec, its secrets held apart; each worker gets its own socket.
    pub spec: SealedSpec,
    /// The private directory the sockets go in.
    pub dir: PathBuf,
    /// The signer of the front's hop tags, for a pool whose workers hold the front key (the hub's and the lanes'):
    /// they serve tagged requests alone. `None` for a member's pool.
    pub hop: Option<Arc<HopSigner>>,
    pub settings: PoolSettings,
}

/// Whether a pool may start a worker now.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Gate {
    Open,
    /// Not before this instant.
    Wait(Instant),
    /// The last start failed and the delay has not passed: answer at once.
    Refuse,
}

/// The pool's start rate limit: the back-off after workers that fail to boot, and the token bucket for replacing
/// broken ones.
#[derive(Debug)]
pub(crate) struct RestartGate {
    /// The broken-worker bucket's size: the pool's `max`.
    burst: u32,
    /// No start before this instant, after a failed boot.
    boot_until: Option<Instant>,
    /// Whether the last start failed.
    failing: bool,
    /// The delay after the last failed boot.
    boot_delay: Duration,
    /// No start before this instant, waiting for a replacement token.
    broken_until: Option<Instant>,
    /// The bucket's theoretical arrival time (GCRA): the bucket is full when this is not after now.
    tat: Option<Instant>,
}

/// `delay` doubled, from [`FIRST_DELAY`] up to [`MAX_DELAY`].
fn doubled(delay: Duration) -> Duration {
    if delay.is_zero() {
        FIRST_DELAY
    } else {
        (delay * 2).min(MAX_DELAY)
    }
}

impl RestartGate {
    /// A gate whose broken-worker bucket holds `burst` tokens (at least one).
    pub(crate) fn new(burst: usize) -> RestartGate {
        RestartGate {
            burst: u32::try_from(burst.max(1)).unwrap_or(u32::MAX),
            boot_until: None,
            failing: false,
            boot_delay: Duration::ZERO,
            broken_until: None,
            tat: None,
        }
    }

    /// A worker exited while it booted.
    pub(crate) fn boot_failed(&mut self, now: Instant) {
        self.boot_delay = if self.failing {
            doubled(self.boot_delay)
        } else {
            FIRST_DELAY
        };
        self.failing = true;
        self.boot_until = Some(now + self.boot_delay);
    }

    /// A worker booted.
    pub(crate) fn booted(&mut self) {
        self.failing = false;
    }

    /// A worker that had booted was stopped broken (its exchange broke off), or died while idle: its replacement takes
    /// a token, or waits for one (at most [`MAX_TOKEN_WAIT`]).
    pub(crate) fn broken(&mut self, now: Instant) {
        let burst = TOKEN_EVERY * self.burst;
        let tat = self.tat.map_or(now, |tat| tat.max(now)) + TOKEN_EVERY;
        // Never owe more than the longest wait: a flood does not push honest starts further out.
        self.tat = Some(tat.min(now + burst + MAX_TOKEN_WAIT));
        let ahead = tat.saturating_duration_since(now);
        if ahead > burst {
            let until = now + (ahead - burst).min(MAX_TOKEN_WAIT);
            self.broken_until = Some(self.broken_until.map_or(until, |at| at.max(until)));
        }
    }

    pub(crate) fn check(&self, now: Instant) -> Gate {
        let pending = |at: Option<Instant>| at.filter(|at| *at > now);
        match (pending(self.boot_until), pending(self.broken_until)) {
            (Some(_), _) if self.failing => Gate::Refuse,
            (boot, broken) => match boot.max(broken) {
                Some(at) => Gate::Wait(at),
                None => Gate::Open,
            },
        }
    }
}

struct PoolInner {
    config: PoolConfig,
    state: Mutex<PoolState>,
    /// Woken when a worker is given back or a slot frees.
    wake: Notify,
    next: AtomicU64,
    /// Set when the pool is stopped or replaced: its workers stop as they come back.
    retired: AtomicBool,
}

struct PoolState {
    idle: Vec<Worker>,
    /// Workers running or starting, idle or leased.
    total: usize,
    gate: RestartGate,
    /// When a worker was last leased or given back (or the pool started).
    last_used: Instant,
}

/// A pool of workers of one spec, up to `max` of them.
#[derive(Clone)]
pub(crate) struct WorkerPool {
    inner: Arc<PoolInner>,
}

/// What became of a leased worker.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Fate {
    /// It ended the request: it may serve another.
    Answered,
    /// It ended the request, but its after-request report says it should serve no more (the reason: past the pool's
    /// `memory_limit`, or a poisoned engine): it is replaced.
    Spent(&'static str),
    /// The exchange broke off: it is stopped.
    Broken,
}

/// A worker leased for one request. Dropped without [`Lease::finish`], its worker counts as broken.
pub struct Lease {
    pool: Arc<PoolInner>,
    worker: Option<Worker>,
}

impl Lease {
    /// The worker's FastCGI socket.
    pub fn socket(&self) -> &Path {
        &self
            .worker
            .as_ref()
            .expect("a lease holds its worker")
            .socket
    }

    /// Tags `params` for this worker when its pool's workers serve tagged requests alone (the hub's and the lanes':
    /// see `speedyspec_front_wire::hop`): call it last, once the params are final, right before they are sent. A
    /// member's worker asks for no tag, and `params` are left as they are.
    pub fn tag(&self, params: &mut Vec<(String, String)>) {
        if let Some(hop) = &self.pool.config.hop {
            hop.tag(self.socket(), params);
        }
    }

    /// Gives the worker back after it answered, with its after-request report (as the server's own pools read it):
    /// kept, or replaced when the report names more peak memory than the pool's `memory_limit`, or a poisoned engine.
    pub fn finish_reported(self, report: Option<&WorkerReport>) {
        let limit = self.pool.config.settings.memory_limit;
        let fate = match report {
            Some(report) if report.poisoned => Fate::Spent("poisoned"),
            Some(report) if report.memory > limit => Fate::Spent("memory_limit"),
            _ => Fate::Answered,
        };
        self.finish(fate);
    }

    /// Gives the worker back.
    pub fn finish(mut self, fate: Fate) {
        if let Some(worker) = self.worker.take() {
            give_back(&self.pool, worker, fate);
        }
    }
}

impl Drop for Lease {
    fn drop(&mut self) {
        if let Some(worker) = self.worker.take() {
            give_back(&self.pool, worker, Fate::Broken);
        }
    }
}

impl std::fmt::Debug for Lease {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Lease")
            .field("pool", &self.pool.config.name)
            .finish_non_exhaustive()
    }
}

/// A slot reserved for a worker being started, freed unless the start succeeds (also when the start is abandoned).
struct Slot<'a> {
    pool: &'a PoolInner,
    kept: bool,
}

impl Drop for Slot<'_> {
    fn drop(&mut self) {
        if !self.kept {
            self.pool.state.lock().unwrap().total -= 1;
            self.pool.wake.notify_one();
        }
    }
}

/// What `acquire` found to do, decided under the pool's lock.
enum Next {
    Lease(Worker),
    Start,
    Wait(Option<Instant>),
    Refuse,
    Stopped,
}

impl WorkerPool {
    /// A pool with no worker yet.
    pub(crate) fn new(config: PoolConfig) -> WorkerPool {
        let gate = RestartGate::new(config.settings.max);
        WorkerPool {
            inner: Arc::new(PoolInner {
                config,
                state: Mutex::new(PoolState {
                    idle: Vec::new(),
                    total: 0,
                    gate,
                    last_used: Instant::now(),
                }),
                wake: Notify::new(),
                next: AtomicU64::new(0),
                retired: AtomicBool::new(false),
            }),
        }
    }

    /// Starts workers until `min` run, and waits until they answer. A worker that fails to boot closes the gate.
    pub(crate) async fn fill(&self) -> Result<(), FrontError> {
        loop {
            let slot = {
                let mut state = self.inner.state.lock().unwrap();
                if state.total >= self.inner.config.settings.min {
                    return Ok(());
                }
                if state.gate.check(Instant::now()) != Gate::Open {
                    return Err(FrontError::BackingOff);
                }
                state.total += 1;
                Slot {
                    pool: &self.inner,
                    kept: false,
                }
            };
            let worker = self.start_worker().await?;
            self.keep_idle(slot, worker);
        }
    }

    fn keep_idle(&self, mut slot: Slot<'_>, worker: Worker) {
        slot.kept = true;
        self.inner.state.lock().unwrap().idle.push(worker);
        self.inner.wake.notify_one();
    }

    /// Leases an idle worker, starting one when none is idle, fewer than `max` run and the gate is open, or waits for
    /// one. A retired pool answers [`FrontError::Stopped`].
    pub(crate) async fn acquire(&self) -> Result<Lease, FrontError> {
        loop {
            let notified = self.inner.wake.notified();
            tokio::pin!(notified);
            notified.as_mut().enable();
            let mut dead = Vec::new();
            let next = {
                let mut state = self.inner.state.lock().unwrap();
                let now = Instant::now();
                state.last_used = now;
                // `retire` sets the flag under this lock: no worker starts on a retired pool's spec.
                let retired = self.inner.retired.load(Ordering::SeqCst);
                let mut found = None;
                while let Some(mut worker) = state.idle.pop() {
                    if worker.alive() {
                        found = Some(worker);
                        break;
                    }
                    state.total -= 1;
                    state.gate.broken(now);
                    dead.push(worker);
                }
                match found {
                    _ if retired => Next::Stopped,
                    Some(worker) => Next::Lease(worker),
                    None if state.total >= self.inner.config.settings.max => Next::Wait(None),
                    None => match state.gate.check(now) {
                        Gate::Open => {
                            state.total += 1;
                            Next::Start
                        }
                        Gate::Wait(at) => Next::Wait(Some(at)),
                        Gate::Refuse => Next::Refuse,
                    },
                }
            };
            drop(dead);
            match next {
                Next::Lease(worker) => return Ok(self.lease(worker)),
                Next::Refuse => return Err(FrontError::BackingOff),
                Next::Stopped => return Err(FrontError::Stopped),
                Next::Start => {
                    let mut slot = Slot {
                        pool: &self.inner,
                        kept: false,
                    };
                    let worker = self.start_worker().await?;
                    slot.kept = true;
                    return Ok(self.lease(worker));
                }
                Next::Wait(None) => notified.await,
                Next::Wait(Some(at)) => {
                    tokio::select! {
                        () = notified => {}
                        () = tokio::time::sleep_until(at) => {}
                    }
                }
            }
        }
    }

    fn lease(&self, worker: Worker) -> Lease {
        Lease {
            pool: self.inner.clone(),
            worker: Some(worker),
        }
    }

    /// Stops the pool: its idle workers now, its leased ones as they come back.
    pub(crate) fn retire(&self) {
        let idle = {
            let mut state = self.inner.state.lock().unwrap();
            self.inner.retired.store(true, Ordering::SeqCst);
            let idle = std::mem::take(&mut state.idle);
            state.total -= idle.len();
            idle
        };
        drop(idle);
        self.inner.wake.notify_waiters();
    }

    /// Since when no worker of the pool has been leased or starting; `None` while one is.
    pub(crate) fn idle_since(&self) -> Option<Instant> {
        let state = self.inner.state.lock().unwrap();
        (state.total == state.idle.len()).then_some(state.last_used)
    }

    /// Counts as a use, for idleness and least-recently-used order.
    pub(crate) fn touch(&self) {
        self.inner.state.lock().unwrap().last_used = Instant::now();
    }

    /// Starts one worker and waits until it answers `GET_VALUES`; the gate learns how it went.
    async fn start_worker(&self) -> Result<Worker, FrontError> {
        let started = start_worker(&self.inner).await;
        let mut state = self.inner.state.lock().unwrap();
        match &started {
            Ok(_) => state.gate.booted(),
            Err(_) => state.gate.boot_failed(Instant::now()),
        }
        started
    }
}

/// Takes a worker back: kept idle after an answer, under `max_requests`, while it runs and its pool is not retired;
/// stopped otherwise. A broken worker counts against the restart gate.
fn give_back(pool: &Arc<PoolInner>, mut worker: Worker, fate: Fate) {
    worker.requests += 1;
    let keep = fate == Fate::Answered
        && worker.requests < pool.config.settings.max_requests
        && !pool.retired.load(Ordering::SeqCst)
        && worker.alive();
    if let Fate::Spent(reason) = fate {
        log(
            "php_front_worker_recycled",
            serde_json::json!({ "pool": pool.config.name, "reason": reason }),
        );
    }
    let retired = {
        let mut state = pool.state.lock().unwrap();
        let now = Instant::now();
        state.last_used = now;
        if fate == Fate::Broken {
            state.gate.broken(now);
        }
        if keep {
            state.idle.push(worker);
            None
        } else {
            state.total -= 1;
            Some(worker)
        }
    };
    pool.wake.notify_one();
    drop(retired);
}

/// Starts one worker and waits until it answers `GET_VALUES`.
async fn start_worker(pool: &PoolInner) -> Result<Worker, FrontError> {
    let config = &pool.config;
    let id = pool.next.fetch_add(1, Ordering::SeqCst);
    let socket = config.dir.join(format!("{}-{id}.sock", config.name));
    let _ = std::fs::remove_file(&socket);
    let json = config.spec.to_json(&socket)?;
    // The spec (the front key and the app's credentials) goes on stdin, never in argv; the worker gets only the
    // allowlisted parts of the front's environment, and its app's own (in the spec).
    let mut child = Command::new(&config.exe)
        .arg("worker")
        .arg("--spec-stdin")
        .env_clear()
        .envs(
            WORKER_ENV_ALLOWLIST
                .iter()
                .filter_map(|key| std::env::var_os(key).map(|value| (key, value))),
        )
        // Not a secret: the worker exits if this process is gone, even before it first looks.
        .env(PARENT_PID_ENV, std::process::id().to_string())
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::inherit())
        .spawn()
        .map_err(|err| failed(config, format!("starting {}: {err}", config.exe.display())))?;
    let written = child.stdin.take().map_or(Ok(()), |mut stdin| {
        stdin.write_all(json.reveal().as_bytes())
    });
    drop(json);
    let mut worker = Worker {
        socket,
        child: Some(child),
        requests: 0,
    };
    written.map_err(|err| failed(config, format!("passing the worker its spec: {err}")))?;
    let deadline = Instant::now() + READY_TIMEOUT;
    loop {
        if !worker.alive() {
            return Err(failed(config, "the worker exited while starting".into()));
        }
        if ready(&worker.socket).await {
            return Ok(worker);
        }
        if Instant::now() > deadline {
            return Err(failed(
                config,
                format!("the worker did not answer within {READY_TIMEOUT:?}"),
            ));
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
}

/// Whether a worker answers `GET_VALUES` on `socket`.
async fn ready(socket: &Path) -> bool {
    matches!(
        timeout(
            Duration::from_secs(2),
            Client::get_values(socket, &["FCGI_MPXS_CONNS"])
        )
        .await,
        Ok(Ok(_))
    )
}

fn failed(config: &PoolConfig, why: String) -> FrontError {
    log(
        "php_front_worker_failed",
        serde_json::json!({ "pool": config.name, "error": why }),
    );
    FrontError::Workers(why)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_gate_backs_off_one_two_four_up_to_sixty_seconds() {
        let mut gate = RestartGate::new(1);
        let start = Instant::now();
        assert_eq!(gate.check(start), Gate::Open);
        let mut now = start;
        for want in [1, 2, 4, 8, 16, 32, 60, 60] {
            gate.boot_failed(now);
            assert_eq!(gate.check(now), Gate::Refuse);
            let open = now + Duration::from_secs(want);
            assert_eq!(gate.check(open - Duration::from_millis(1)), Gate::Refuse);
            assert_eq!(gate.check(open), Gate::Open, "after {want} s");
            now = open;
        }
    }

    #[test]
    fn a_booted_worker_starts_the_boot_delays_over() {
        let mut gate = RestartGate::new(1);
        let now = Instant::now();
        gate.boot_failed(now);
        gate.boot_failed(now);
        assert_eq!(gate.check(now), Gate::Refuse);
        gate.booted();
        assert_eq!(gate.check(now), Gate::Wait(now + 2 * FIRST_DELAY));
        // The delay is one second again; the hold already set still stands.
        let later = now + 2 * FIRST_DELAY;
        gate.boot_failed(later);
        assert_eq!(gate.check(later), Gate::Refuse);
        assert_eq!(gate.check(later + FIRST_DELAY), Gate::Open);
    }

    #[test]
    fn broken_workers_take_a_burst_of_max_tokens_at_once() {
        let mut gate = RestartGate::new(4);
        let now = Instant::now();
        for _ in 0..4 {
            gate.broken(now);
            assert_eq!(gate.check(now), Gate::Open);
        }
        // The fifth waits for the next token.
        gate.broken(now);
        assert_eq!(gate.check(now), Gate::Wait(now + TOKEN_EVERY));
        // A broken worker never refuses: only a failed boot does.
        assert_ne!(gate.check(now), Gate::Refuse);
    }

    #[test]
    fn the_bucket_refills_one_token_every_250_ms() {
        let mut gate = RestartGate::new(1);
        let now = Instant::now();
        gate.broken(now);
        assert_eq!(gate.check(now), Gate::Open);
        let later = now + TOKEN_EVERY;
        gate.broken(later);
        assert_eq!(gate.check(later), Gate::Open);
    }

    #[test]
    fn a_flood_never_makes_a_start_wait_more_than_a_second() {
        let mut gate = RestartGate::new(2);
        let mut now = Instant::now();
        for _ in 0..1000 {
            gate.broken(now);
            if let Gate::Wait(at) = gate.check(now) {
                assert!(at - now <= MAX_TOKEN_WAIT, "{:?}", at - now);
            }
            now += Duration::from_millis(1);
        }
        // Once the flood stops, the wait it left runs out within the second.
        assert_eq!(gate.check(now + MAX_TOKEN_WAIT), Gate::Open);
    }

    #[test]
    fn boot_failures_and_broken_workers_are_separate_policies() {
        let mut gate = RestartGate::new(1);
        let now = Instant::now();
        gate.broken(now);
        gate.broken(now);
        assert_eq!(gate.check(now), Gate::Wait(now + TOKEN_EVERY));
        gate.boot_failed(now);
        assert_eq!(gate.check(now), Gate::Refuse);
        gate.booted();
        assert_eq!(gate.check(now), Gate::Wait(now + FIRST_DELAY));
    }
}
