//! `PhpFront`: one release's `speedyspec-php-runtime front` process, for an app that runs behind the runtime's front
//! (`app.<id>.php.front`, on by default for admin-api apps).
//!
//! The front stands where the server's own worker pool would: it starts the app's hub workers, routes each member
//! route to its connected installation's workers, and answers on its socket. The server keeps everything before the
//! FastCGI exchange (the request's script, static files, the gate's hook) and sends each request to the front on a
//! connection of its own.
//!
//! The front is started the way a worker is: the spec, credentials included, on standard input only (never in argv),
//! and an environment of the allowlisted variables alone. Its sockets live in the release's private (`0700`) socket
//! directory: the main one (`f.sock`) and the internal one (`i.sock`, `SPEEDYSPEC_FRONT_INTERNAL_LISTEN`), which only
//! the server knows and which serves the server's own calls on reserved hub workers, one per lane. Member code runs
//! as the same OS user and can open that socket too, so the server tags each of its calls there
//! ([`PhpFront::internal_signer`]) under a key of that front's own, which it generates here and passes in the spec on
//! standard input alone ([`wire::INTERNAL_KEY_ENV`]); the front takes it out of the spec and serves no untagged call.
//! The pool sizing
//! the server's config holds (`app.<id>.php`) is written into the front's environment ([`front_env`]), so operators
//! set it in one place. Retiring the release drains the front: after [`DRAIN_GRACE`] it gets SIGTERM, stops accepting,
//! finishes its open requests and stops its workers.

use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use speedyspec_front_wire::internal::InternalSigner;
use speedyspec_front_wire::server as wire;
use speedyspec_runtime_contract::WorkerSpec;

use super::pool::{DRAIN_GRACE, PoolSettings, WORKER_ENV_ALLOWLIST, ready};
use crate::config::MemberPools;

/// The front's main socket, in the release's socket directory.
pub const FRONT_SOCKET: &str = "f.sock";
/// The front's internal socket, beside the main one.
pub const INTERNAL_SOCKET: &str = "i.sock";
/// The longest socket path the front makes under the socket directory: a member worker's, in the directory it keeps
/// beside its main socket.
pub const LONGEST_FRONT_SOCKET: &str = "f.sock.workers/m0000-0000.sock";

/// How long a new front may take to answer `GET_VALUES`: it starts its hub and lane workers first, one after another.
const READY_TIMEOUT: Duration = Duration::from_secs(60);
/// How long a draining front may take past its request timeout before it is killed.
const DRAIN_SLACK: Duration = Duration::from_secs(5);

/// The keys of the front's environment the server owns: an app's own value for one is replaced.
const SERVER_OWNED: &[&str] = &[
    wire::LISTEN_ENV,
    wire::INTERNAL_LISTEN_ENV,
    wire::INTERNAL_KEY_ENV,
    wire::HUB_MIN_ENV,
    wire::HUB_MAX_ENV,
    wire::MAX_REQUESTS_ENV,
    wire::TIMEOUT_SECS_ENV,
    wire::INTERNAL_TIMEOUT_SECS_ENV,
    wire::MEMORY_LIMIT_ENV,
    wire::MEMBER_MIN_ENV,
    wire::MEMBER_MAX_ENV,
    wire::MAX_MEMBER_POOLS_ENV,
    wire::IDLE_SECS_ENV,
];

/// Whole seconds of `duration`, rounded up, at least 1.
fn whole_secs(duration: Duration) -> u64 {
    let secs = duration.as_secs() + u64::from(duration.subsec_nanos() > 0);
    secs.max(1)
}

/// The front's environment: the app's own `env`, with the settings the server owns written from its config (the hub
/// pool from `app.<id>.php`, the member pools from `app.<id>.php.members` when set), the internal socket at
/// `internal`, and `internal_timeout` (at least the request timeout) as the limit of the server's own calls on it. The main socket is the spec's: an app's `SPEEDYSPEC_FRONT_LISTEN` is dropped. An app's own value for
/// any key the server owns is replaced, so the server's config is the one place these are set.
pub fn front_env(
    env: Vec<(String, String)>,
    settings: &PoolSettings,
    members: &MemberPools,
    internal: &Path,
    internal_timeout: Duration,
) -> Vec<(String, String)> {
    let mut env: Vec<(String, String)> = env
        .into_iter()
        .filter(|(key, _)| !SERVER_OWNED.contains(&key.as_str()))
        .collect();
    let mut set = |key: &str, value: String| env.push((key.to_string(), value));
    set(
        wire::INTERNAL_LISTEN_ENV,
        format!("unix:{}", internal.display()),
    );
    // The server's own pools always keep one worker running.
    set(wire::HUB_MIN_ENV, settings.min.max(1).to_string());
    set(wire::HUB_MAX_ENV, settings.max.max(1).to_string());
    set(wire::MAX_REQUESTS_ENV, settings.max_requests.to_string());
    set(
        wire::TIMEOUT_SECS_ENV,
        whole_secs(settings.request_timeout).to_string(),
    );
    set(
        wire::INTERNAL_TIMEOUT_SECS_ENV,
        whole_secs(internal_timeout.max(settings.request_timeout)).to_string(),
    );
    set(wire::MEMORY_LIMIT_ENV, settings.memory_limit.to_string());
    if let Some(workers) = members.workers {
        set(wire::MEMBER_MIN_ENV, workers.min.to_string());
        set(wire::MEMBER_MAX_ENV, workers.max.to_string());
    }
    if let Some(pools) = members.max_pools {
        set(wire::MAX_MEMBER_POOLS_ENV, pools.to_string());
    }
    if let Some(idle) = members.idle_timeout {
        set(wire::IDLE_SECS_ENV, whole_secs(idle).to_string());
    }
    env
}

struct Inner {
    app: String,
    version: String,
    socket: PathBuf,
    internal: PathBuf,
    /// Tags the server's calls on `internal`.
    signer: Arc<InternalSigner>,
    dir: PathBuf,
    request_timeout: Duration,
    /// How long a draining front may take for its open requests: the longer of the request timeout and the internal
    /// one (a migration or a cron run may be under way on the internal socket).
    drain_patience: Duration,
    /// The front's process, until it is drained.
    child: Mutex<Option<Child>>,
    /// When draining began.
    drain_started: Mutex<Option<Instant>>,
}

/// See the module docs. Cloned handles share one process.
#[derive(Clone)]
pub struct PhpFront {
    inner: Arc<Inner>,
}

impl std::fmt::Debug for PhpFront {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "PhpFront({} {})", self.inner.app, self.inner.version)
    }
}

impl PhpFront {
    /// Starts `exe front --spec-stdin` for `spec` with its sockets in `dir` (private to the server's user), and waits
    /// until it answers. `spec`'s environment gets the front's settings ([`front_env`]); `internal_timeout` bounds the
    /// server's own calls on the internal socket (the longest of its migration, cron, gate and probe timeouts).
    pub fn start(
        exe: PathBuf,
        mut spec: WorkerSpec,
        dir: PathBuf,
        settings: &PoolSettings,
        members: &MemberPools,
        internal_timeout: Duration,
        version: String,
    ) -> Result<PhpFront, String> {
        std::fs::create_dir_all(&dir).map_err(|err| format!("{}: {err}", dir.display()))?;
        let socket = dir.join(FRONT_SOCKET);
        let internal = dir.join(INTERNAL_SOCKET);
        spec.socket = socket.clone();
        spec.env = front_env(
            std::mem::take(&mut spec.env),
            settings,
            members,
            &internal,
            internal_timeout,
        );
        // The internal socket's key: this front's alone, on its standard input alone.
        let (signer, key) = InternalSigner::generate().map_err(|err| err.to_string())?;
        spec.env
            .push((wire::INTERNAL_KEY_ENV.to_string(), key.as_str().to_owned()));
        drop(key);
        let json = serde_json::to_string(&spec).map(zeroize::Zeroizing::new);
        if let Some((_, key)) = spec.env.pop() {
            drop(zeroize::Zeroizing::new(key));
        }
        let json = json.map_err(|err| err.to_string())?;
        // The spec (the app's credentials) goes on stdin, never in argv; the front gets only the allowlisted parts
        // of the server's environment, and its app's own (in the spec), as a worker does.
        let mut child = Command::new(&exe)
            .arg("front")
            .arg("--spec-stdin")
            .env_clear()
            .envs(
                WORKER_ENV_ALLOWLIST
                    .iter()
                    .filter_map(|key| std::env::var_os(key).map(|value| (key, value))),
            )
            // Not a secret: the front exits if the server is gone, even before it first looks.
            .env(
                speedyspec_front_wire::process::PARENT_PID_ENV,
                std::process::id().to_string(),
            )
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::inherit())
            .spawn()
            .map_err(|err| format!("starting {} front: {err}", exe.display()))?;
        if let Some(mut stdin) = child.stdin.take() {
            let written = stdin.write_all(json.as_bytes());
            drop(stdin);
            drop(json);
            if let Err(err) = written {
                let _ = child.kill();
                let _ = child.wait();
                return Err(format!("passing the front its spec: {err}"));
            }
        }
        let deadline = Instant::now() + READY_TIMEOUT;
        loop {
            if let Ok(Some(status)) = child.try_wait() {
                return Err(format!("the PHP front exited while starting ({status})"));
            }
            if ready(&socket) && ready(&internal) {
                break;
            }
            if Instant::now() > deadline {
                let _ = child.kill();
                let _ = child.wait();
                return Err(format!(
                    "the PHP front did not answer on {} within {READY_TIMEOUT:?}",
                    socket.display()
                ));
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        tracing::info!(
            event = "php_front_started",
            app = %spec.app,
            version = %version,
            pid = child.id(),
        );
        Ok(PhpFront {
            inner: Arc::new(Inner {
                app: spec.app,
                version,
                socket,
                internal,
                signer: Arc::new(signer),
                dir,
                request_timeout: settings.request_timeout,
                drain_patience: settings.request_timeout.max(internal_timeout),
                child: Mutex::new(Some(child)),
                drain_started: Mutex::new(None),
            }),
        })
    }

    /// The socket a visitor's request goes to.
    pub fn socket(&self) -> &Path {
        &self.inner.socket
    }

    /// The socket the server's own calls go to, each naming its lane.
    pub fn internal_socket(&self) -> &Path {
        &self.inner.internal
    }

    /// What tags each of the server's calls on [`PhpFront::internal_socket`]: the front serves no other.
    pub fn internal_signer(&self) -> &Arc<InternalSigner> {
        &self.inner.signer
    }

    pub fn request_timeout(&self) -> Duration {
        self.inner.request_timeout
    }

    /// Whether a request may still be sent: always before a drain, and for [`DRAIN_GRACE`] after it began (a request
    /// may already hold the old handler when a switch swaps it).
    pub fn accepting(&self) -> bool {
        self.inner
            .drain_started
            .lock()
            .unwrap()
            .is_none_or(|at| at.elapsed() < DRAIN_GRACE)
    }

    /// Drains the front, on a thread of its own: after [`DRAIN_GRACE`], SIGTERM (it stops accepting, finishes its open
    /// requests and stops its workers); killed if it is still running the longer of the request and internal timeouts
    /// later, so a migration or a cron run under way is not cut off. Then its socket
    /// directory is removed.
    pub fn drain(&self) {
        self.inner
            .drain_started
            .lock()
            .unwrap()
            .get_or_insert_with(Instant::now);
        let Some(child) = self.inner.child.lock().unwrap().take() else {
            return;
        };
        let inner = self.inner.clone();
        std::thread::spawn(move || {
            std::thread::sleep(DRAIN_GRACE);
            let drained = stop(child, inner.drain_patience + DRAIN_SLACK);
            tracing::info!(
                event = "php_front_drained",
                app = %inner.app,
                version = %inner.version,
                clean = drained,
            );
            let _ = std::fs::remove_dir_all(&inner.dir);
        });
    }
}

/// SIGTERM, then a wait of up to `patience` before SIGKILL; whether the front exited by itself.
fn stop(mut child: Child, patience: Duration) -> bool {
    if matches!(child.try_wait(), Ok(None))
        && let Ok(pid) = libc::pid_t::try_from(child.id())
    {
        // SAFETY: signalling our own child process, not yet reaped, by its pid.
        unsafe { libc::kill(pid, libc::SIGTERM) };
    }
    let deadline = Instant::now() + patience;
    while Instant::now() < deadline {
        if !matches!(child.try_wait(), Ok(None)) {
            return true;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    let _ = child.kill();
    let _ = child.wait();
    false
}

impl Drop for Inner {
    /// A front no handle holds any more, never drained (a prepared release that never went live), is stopped too.
    fn drop(&mut self) {
        if let Some(child) = self.child.get_mut().unwrap().take() {
            let dir = self.dir.clone();
            std::thread::spawn(move || {
                stop(child, DRAIN_SLACK);
                let _ = std::fs::remove_dir_all(dir);
            });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::WorkerRange;

    fn settings() -> PoolSettings {
        PoolSettings {
            min: 2,
            max: 6,
            max_requests: 300,
            request_timeout: Duration::from_millis(1500),
            memory_limit: 64 * 1024 * 1024,
            idle_timeout: Duration::from_secs(10),
        }
    }

    fn value<'a>(env: &'a [(String, String)], key: &str) -> Vec<&'a str> {
        env.iter()
            .filter(|(k, _)| k == key)
            .map(|(_, v)| v.as_str())
            .collect()
    }

    #[test]
    fn the_front_env_is_written_from_the_servers_config() {
        let env = front_env(
            vec![("WP_ENVIRONMENT".into(), "production".into())],
            &settings(),
            &MemberPools::default(),
            Path::new("/run/ss/i.sock"),
            Duration::from_secs(1800),
        );
        assert_eq!(value(&env, "WP_ENVIRONMENT"), ["production"]);
        assert_eq!(
            value(&env, wire::INTERNAL_LISTEN_ENV),
            ["unix:/run/ss/i.sock"]
        );
        assert_eq!(value(&env, wire::HUB_MIN_ENV), ["2"]);
        assert_eq!(value(&env, wire::HUB_MAX_ENV), ["6"]);
        assert_eq!(value(&env, wire::MAX_REQUESTS_ENV), ["300"]);
        assert_eq!(value(&env, wire::TIMEOUT_SECS_ENV), ["2"], "rounded up");
        assert_eq!(value(&env, wire::MEMORY_LIMIT_ENV), ["67108864"]);
        assert_eq!(value(&env, wire::INTERNAL_TIMEOUT_SECS_ENV), ["1800"]);
        // Unset member settings keep the front's defaults.
        for key in [
            wire::MEMBER_MIN_ENV,
            wire::MEMBER_MAX_ENV,
            wire::MAX_MEMBER_POOLS_ENV,
            wire::IDLE_SECS_ENV,
            wire::LISTEN_ENV,
        ] {
            assert!(value(&env, key).is_empty(), "{key}");
        }
    }

    #[test]
    fn member_pools_are_written_when_set() {
        let members = MemberPools {
            workers: Some(WorkerRange { min: 1, max: 3 }),
            max_pools: Some(0),
            idle_timeout: Some(Duration::from_secs(90)),
        };
        let env = front_env(
            Vec::new(),
            &settings(),
            &members,
            Path::new("/i.sock"),
            Duration::ZERO,
        );
        assert_eq!(value(&env, wire::MEMBER_MIN_ENV), ["1"]);
        assert_eq!(value(&env, wire::MEMBER_MAX_ENV), ["3"]);
        assert_eq!(value(&env, wire::MAX_MEMBER_POOLS_ENV), ["0"]);
        assert_eq!(value(&env, wire::IDLE_SECS_ENV), ["90"]);
    }

    #[test]
    fn the_server_owns_its_keys_over_the_apps_env() {
        let env = front_env(
            vec![
                (wire::LISTEN_ENV.into(), "tcp:127.0.0.1:9000".into()),
                (
                    wire::INTERNAL_LISTEN_ENV.into(),
                    "unix:/tmp/elsewhere".into(),
                ),
                (wire::HUB_MAX_ENV.into(), "99".into()),
                (wire::INTERNAL_KEY_ENV.into(), "00".repeat(32)),
                ("SPEEDYSPEC_APP_ROLE".into(), "admin-api".into()),
            ],
            &settings(),
            &MemberPools::default(),
            Path::new("/run/ss/i.sock"),
            Duration::from_secs(1800),
        );
        assert!(
            value(&env, wire::LISTEN_ENV).is_empty(),
            "the spec's socket"
        );
        assert_eq!(
            value(&env, wire::INTERNAL_LISTEN_ENV),
            ["unix:/run/ss/i.sock"]
        );
        assert_eq!(value(&env, wire::HUB_MAX_ENV), ["6"]);
        assert!(
            value(&env, wire::INTERNAL_KEY_ENV).is_empty(),
            "an app never sets the internal key: the server makes one per front"
        );
        assert_eq!(value(&env, "SPEEDYSPEC_APP_ROLE"), ["admin-api"]);
    }

    #[test]
    fn a_zero_min_still_keeps_one_hub_worker() {
        let mut settings = settings();
        settings.min = 0;
        let env = front_env(
            Vec::new(),
            &settings,
            &MemberPools::default(),
            Path::new("/i.sock"),
            Duration::ZERO,
        );
        assert_eq!(value(&env, wire::HUB_MIN_ENV), ["1"]);
    }

    #[test]
    fn the_front_reads_what_the_server_writes() {
        // Parsed by the front's own settings: a rename of a key on either side, or a value the front refuses, fails.
        let members = MemberPools {
            workers: Some(WorkerRange { min: 1, max: 3 }),
            max_pools: Some(7),
            idle_timeout: Some(Duration::from_secs(90)),
        };
        let env = front_env(
            Vec::new(),
            &settings(),
            &members,
            Path::new("/run/ss/i.sock"),
            Duration::from_secs(1800),
        );
        for (key, _) in &env {
            assert!(wire::SETTINGS.contains(&key.as_str()), "{key}");
        }
        let front =
            speedyspec_php_front::FrontSettings::from_env(&env).expect("the front reads it");
        assert_eq!(
            front.internal_listen.as_deref(),
            Some(Path::new("/run/ss/i.sock"))
        );
        assert_eq!((front.hub.min, front.hub.max), (2, 6));
        assert_eq!((front.member.min, front.member.max), (1, 3));
        assert_eq!(front.hub.max_requests, 300);
        assert_eq!(front.hub.memory_limit, 64 * 1024 * 1024);
        assert_eq!(front.request_timeout, Duration::from_secs(2));
        assert_eq!(front.internal_timeout, Duration::from_secs(1800));
        assert_eq!(front.max_member_pools, 7);
        assert_eq!(front.idle, Duration::from_secs(90));
    }

    #[test]
    fn the_internal_timeout_is_never_below_the_request_timeout() {
        let env = front_env(
            Vec::new(),
            &settings(),
            &MemberPools::default(),
            Path::new("/i.sock"),
            Duration::ZERO,
        );
        assert_eq!(value(&env, wire::INTERNAL_TIMEOUT_SECS_ENV), ["2"]);
    }
}
