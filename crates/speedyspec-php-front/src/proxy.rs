//! The hop to the workers: a pool of `worker --spec-stdin` processes, and one request's exchange with one of them.
//!
//! [`WorkerPool`] is an Object Pool of worker processes: a request leases a worker ([`Lease`]), and gives it back with
//! what became of it ([`Fate`]). A lease dropped without [`Lease::finish`] (a timeout, a client gone) counts as
//! broken: the worker is stopped rather than given to the next request mid-exchange. Each pool owns one private socket
//! directory and starts its workers the way the server does: the spec, the front key included, on standard input
//! only, and an environment of the allowlisted variables alone.

use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use bytes::Bytes;
use futures_util::Stream;
use speedyspec_fastcgi::{Client, Event, Response};
use speedyspec_runtime_contract::WorkerSpec;
use tokio::sync::Notify;
use tokio::time::{Instant, timeout, timeout_at};
use zeroize::Zeroize;

use crate::settings::PoolSettings;
use crate::{FRONT_KEY_ENV, FrontError, FrontKey, log};

/// The parts of the front's own environment a worker gets (as the server's pools pass them); the rest of a worker's
/// environment is its spec's.
const WORKER_ENV_ALLOWLIST: &[&str] = &["PATH", "HOME", "USER", "TMPDIR", "TZ", "LANG", "LC_ALL"];

/// How long a new worker has to answer `GET_VALUES`.
const READY_TIMEOUT: Duration = Duration::from_secs(20);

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
    /// The pool's name in logs and socket names (`hub`).
    pub name: &'static str,
    /// `speedyspec-php-runtime`.
    pub exe: PathBuf,
    /// The workers' spec; each worker gets its own socket and the front key.
    pub spec: WorkerSpec,
    pub key: Arc<FrontKey>,
    /// The private directory the sockets go in.
    pub dir: PathBuf,
    pub settings: PoolSettings,
}

struct PoolInner {
    config: PoolConfig,
    state: Mutex<PoolState>,
    /// Woken when a worker is given back or a slot frees.
    wake: Notify,
    next: AtomicU64,
}

struct PoolState {
    idle: Vec<Worker>,
    /// Workers running or starting, idle or leased.
    total: usize,
}

/// A pool of workers of one spec, between `min` and `max` of them.
#[derive(Clone)]
pub(crate) struct WorkerPool {
    inner: Arc<PoolInner>,
}

/// What became of a leased worker.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Fate {
    /// It ended the request: it may serve another.
    Answered,
    /// The exchange broke off: it is stopped.
    Broken,
}

/// A worker leased for one request.
pub(crate) struct Lease {
    pool: Arc<PoolInner>,
    worker: Option<Worker>,
}

impl Lease {
    pub(crate) fn socket(&self) -> &Path {
        &self
            .worker
            .as_ref()
            .expect("a lease holds its worker")
            .socket
    }

    /// Gives the worker back.
    pub(crate) fn finish(mut self, fate: Fate) {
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

impl WorkerPool {
    /// Starts the pool's `min` workers and waits until they answer.
    pub(crate) async fn start(config: PoolConfig) -> Result<WorkerPool, FrontError> {
        let mut config = config;
        config.spec.env.retain(|(key, _)| key != FRONT_KEY_ENV);
        let pool = WorkerPool {
            inner: Arc::new(PoolInner {
                config,
                state: Mutex::new(PoolState {
                    idle: Vec::new(),
                    total: 0,
                }),
                wake: Notify::new(),
                next: AtomicU64::new(0),
            }),
        };
        for _ in 0..pool.inner.config.settings.min {
            let slot = pool.reserve().expect("min is at most max");
            let worker = start_worker(&pool.inner).await?;
            pool.keep_idle(slot, worker);
        }
        Ok(pool)
    }

    /// Reserves a slot for a new worker when fewer than `max` run.
    fn reserve(&self) -> Option<Slot<'_>> {
        let mut state = self.inner.state.lock().unwrap();
        (state.total < self.inner.config.settings.max).then(|| {
            state.total += 1;
            Slot {
                pool: &self.inner,
                kept: false,
            }
        })
    }

    fn keep_idle(&self, mut slot: Slot<'_>, worker: Worker) {
        slot.kept = true;
        self.inner.state.lock().unwrap().idle.push(worker);
        self.inner.wake.notify_one();
    }

    /// Leases an idle worker, starting one when none is idle and fewer than `max` run, or waits for one.
    pub(crate) async fn acquire(&self) -> Result<Lease, FrontError> {
        loop {
            let notified = self.inner.wake.notified();
            tokio::pin!(notified);
            notified.as_mut().enable();
            let dead = {
                let mut state = self.inner.state.lock().unwrap();
                let mut dead = Vec::new();
                while let Some(mut worker) = state.idle.pop() {
                    if worker.alive() {
                        drop(state);
                        drop(dead);
                        return Ok(self.lease(worker));
                    }
                    state.total -= 1;
                    dead.push(worker);
                }
                dead
            };
            drop(dead);
            if let Some(mut slot) = self.reserve() {
                let worker = start_worker(&self.inner).await?;
                slot.kept = true;
                return Ok(self.lease(worker));
            }
            notified.await;
        }
    }

    fn lease(&self, worker: Worker) -> Lease {
        Lease {
            pool: self.inner.clone(),
            worker: Some(worker),
        }
    }
}

/// Takes a worker back: kept idle after an answer, under `max_requests`, while it runs; stopped otherwise.
fn give_back(pool: &Arc<PoolInner>, mut worker: Worker, fate: Fate) {
    worker.requests += 1;
    let keep = fate == Fate::Answered
        && worker.requests < pool.config.settings.max_requests
        && worker.alive();
    let retired = {
        let mut state = pool.state.lock().unwrap();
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
    let json = spec_json(config, &socket)?;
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
    let written = child
        .stdin
        .take()
        .map_or(Ok(()), |mut stdin| stdin.write_all(json.as_bytes()));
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

/// The worker's spec as JSON: the pool's spec with the worker's socket and the front key. Zeroized when dropped.
fn spec_json(config: &PoolConfig, socket: &Path) -> Result<zeroize::Zeroizing<String>, FrontError> {
    let mut spec = config.spec.clone();
    spec.socket = socket.to_path_buf();
    let mut key = config.key.hex();
    spec.env
        .push((FRONT_KEY_ENV.to_string(), std::mem::take(&mut *key)));
    let json = serde_json::to_string(&spec).map(zeroize::Zeroizing::new);
    if let Some((_, key)) = spec.env.last_mut() {
        key.zeroize();
    }
    json.map_err(|_| failed(config, "the worker spec does not serialize".into()))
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

/// Why the front answered a request itself.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Gateway {
    /// No worker could be started, or the worker broke off: 502.
    Unavailable,
    /// The request ran out of time, waiting for a worker or for its answer: 504.
    Timeout,
}

impl Gateway {
    /// The CGI response the client gets.
    pub(crate) fn cgi(self) -> Vec<u8> {
        let (status, reason) = match self {
            Gateway::Unavailable => (502, "Bad Gateway"),
            Gateway::Timeout => (504, "Gateway Timeout"),
        };
        let body = serde_json::json!({
            "code": "ss_admin_unavailable",
            "message": "The admin is unavailable right now.",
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

/// Proxies requests to the hub pool, each within the request timeout.
pub(crate) struct Proxy {
    hub: WorkerPool,
    timeout: Duration,
}

impl Proxy {
    pub(crate) fn new(hub: WorkerPool, timeout: Duration) -> Proxy {
        Proxy { hub, timeout }
    }

    /// Leases a hub worker and sends it the request: `params` at once, `body` as it arrives.
    pub(crate) async fn open<B>(
        &self,
        params: Vec<(String, String)>,
        body: B,
    ) -> Result<Exchange, Gateway>
    where
        B: Stream<Item = io::Result<Bytes>> + Send + 'static,
    {
        let deadline = Instant::now() + self.timeout;
        let lease = timeout_at(deadline, self.hub.acquire())
            .await
            .map_err(|_| Gateway::Timeout)?
            .map_err(|_| Gateway::Unavailable)?;
        let params = params
            .into_iter()
            .map(|(name, value)| (name.into_bytes(), value.into_bytes()))
            .collect();
        let response = timeout_at(deadline, Client::request(lease.socket(), params, body))
            .await
            .map_err(|_| Gateway::Timeout)?
            .map_err(|_| Gateway::Unavailable)?;
        Ok(Exchange {
            lease: Some(lease),
            response,
            deadline,
        })
    }
}

/// One request's answer, read from its worker as it comes.
pub(crate) struct Exchange {
    lease: Option<Lease>,
    response: Response,
    deadline: Instant,
}

impl Exchange {
    /// The next part of the answer; after `End`, the worker is back in its pool.
    pub(crate) async fn next(&mut self) -> Result<Event, Gateway> {
        let event = match timeout_at(self.deadline, self.response.next()).await {
            Err(_) => Err(Gateway::Timeout),
            Ok(Some(Ok(event))) => Ok(event),
            Ok(Some(Err(_)) | None) => Err(Gateway::Unavailable),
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
