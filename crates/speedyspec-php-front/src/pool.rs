//! A pool of `worker --spec-stdin` processes of one spec (Object Pool), as the [`crate::PoolSupervisor`] keeps one per
//! installation.
//!
//! A request leases a worker ([`Lease`]) and gives it back with what became of it ([`Fate`]). A lease dropped without
//! [`Lease::finish`] (a timeout, a client gone) counts as broken: the worker is stopped rather than given to the next
//! request mid-exchange. Each worker is started the way the server starts its own: the spec, secrets included, on
//! standard input only, and an environment of the allowlisted variables alone.
//!
//! Starts are rate-limited by a [`RestartGate`] (the same bounds, 1 s doubling to 60 s, for every pool):
//!
//! - A worker that exits while it boots refuses the pool's next start for 1 s, then 2 s, 4 s … 60 s while boots keep
//!   failing; meanwhile a request needing a new worker is refused at once ([`FrontError::BackingOff`]).
//! - A worker stopped broken (a timeout, a client gone) is replaced at once when the pool has been quiet; another
//!   within the delay waits for it, and each such one doubles the delay (up to 60 s) until a quiet delay passes. So a
//!   client that keeps aborting cannot make a pool start workers faster than about one a second, while an occasional
//!   timeout costs nothing. A request waiting on the gate is still bounded by the request timeout.

use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use speedyspec_fastcgi::Client;
use tokio::sync::Notify;
use tokio::time::{Instant, timeout};

use crate::member_spec::SealedSpec;
use crate::settings::PoolSettings;
use crate::{FrontError, log};

/// The parts of the front's own environment a worker gets (as the server's pools pass them); the rest of a worker's
/// environment is its spec's.
const WORKER_ENV_ALLOWLIST: &[&str] = &["PATH", "HOME", "USER", "TMPDIR", "TZ", "LANG", "LC_ALL"];

/// How long a new worker has to answer `GET_VALUES`.
const READY_TIMEOUT: Duration = Duration::from_secs(20);

/// The first delay after a failed or broken worker.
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

/// The pool's start rate limit: the back-off after workers that fail to boot or are stopped broken.
#[derive(Debug, Default)]
pub(crate) struct RestartGate {
    /// No start before this instant.
    not_before: Option<Instant>,
    /// Whether the last start failed.
    failing: bool,
    /// The delay after the last failed boot.
    boot_delay: Duration,
    /// The delay after the last broken worker.
    broken_delay: Duration,
    /// Until when a broken worker counts as following the last one (and waits, rather than being replaced at once).
    broken_window: Option<Instant>,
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
    fn hold(&mut self, until: Instant) {
        self.not_before = Some(self.not_before.map_or(until, |at| at.max(until)));
    }

    /// A worker exited while it booted.
    pub(crate) fn boot_failed(&mut self, now: Instant) {
        self.boot_delay = if self.failing {
            doubled(self.boot_delay)
        } else {
            FIRST_DELAY
        };
        self.failing = true;
        self.hold(now + self.boot_delay);
    }

    /// A worker booted.
    pub(crate) fn booted(&mut self) {
        self.failing = false;
    }

    /// A worker was stopped broken (its exchange broke off), or died while idle.
    pub(crate) fn broken(&mut self, now: Instant) {
        match self.broken_window {
            Some(window) if now < window => {
                self.hold(window);
                self.broken_delay = doubled(self.broken_delay);
            }
            _ => self.broken_delay = FIRST_DELAY,
        }
        self.broken_window = Some(now + self.broken_delay);
    }

    pub(crate) fn check(&self, now: Instant) -> Gate {
        match self.not_before {
            Some(at) if at > now && self.failing => Gate::Refuse,
            Some(at) if at > now => Gate::Wait(at),
            _ => Gate::Open,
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
}

impl WorkerPool {
    /// A pool with no worker yet.
    pub(crate) fn new(config: PoolConfig) -> WorkerPool {
        WorkerPool {
            inner: Arc::new(PoolInner {
                config,
                state: Mutex::new(PoolState {
                    idle: Vec::new(),
                    total: 0,
                    gate: RestartGate::default(),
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
            if self.inner.retired.load(Ordering::SeqCst) {
                return Err(FrontError::Stopped);
            }
            let notified = self.inner.wake.notified();
            tokio::pin!(notified);
            notified.as_mut().enable();
            let mut dead = Vec::new();
            let next = {
                let mut state = self.inner.state.lock().unwrap();
                let now = Instant::now();
                state.last_used = now;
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
        self.inner.retired.store(true, Ordering::SeqCst);
        let idle = {
            let mut state = self.inner.state.lock().unwrap();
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
        let mut gate = RestartGate::default();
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
        let mut gate = RestartGate::default();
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
    fn a_broken_worker_after_a_quiet_spell_is_replaced_at_once() {
        let mut gate = RestartGate::default();
        let now = Instant::now();
        gate.broken(now);
        assert_eq!(gate.check(now), Gate::Open);
        let later = now + FIRST_DELAY;
        gate.broken(later);
        assert_eq!(gate.check(later), Gate::Open);
    }

    #[test]
    fn broken_workers_in_a_row_wait_one_two_four_up_to_sixty_seconds() {
        let mut gate = RestartGate::default();
        let mut now = Instant::now();
        let mut window: Option<Instant> = None;
        for delay in [1, 2, 4, 8, 16, 32, 60, 60] {
            gate.broken(now);
            // The first is replaced at once; each later one waits for the window the one before it opened.
            let opens = match window {
                None => {
                    assert_eq!(gate.check(now), Gate::Open);
                    now
                }
                Some(previous) => {
                    assert_eq!(gate.check(now), Gate::Wait(previous));
                    previous
                }
            };
            window = Some(now + Duration::from_secs(delay));
            // The replacement starts when the gate opens, and breaks 10 ms later.
            now = opens + Duration::from_millis(10);
        }
    }
}
