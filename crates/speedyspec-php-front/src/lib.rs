//! The PHP runtime's FastCGI front: `speedyspec-php-runtime front` stands where an app's worker would, accepts the
//! web server's FastCGI connections, and proxies each request to a worker of its own pools.
//!
//! - `settings`: the front's settings ([`FrontSettings`]), from its spec's environment.
//! - `listen`: the listening sockets (the main one, and speedyspec-server's internal one), and the FastCGI server
//!   side of each client connection.
//! - `params`: the params a client may not set ([`strip_reserved`]), and those a member may not see
//!   ([`strip_client_credentials`]).
//! - `proxy`: each request's hop: its route, its pool, and the FastCGI client side of the exchange.
//! - `budget`: the front-wide budget of held member bodies.
//! - `admit`: the hub's decision on a member request ([`MemberDirectory`]), asked of a hub worker (`HubAdmit`).
//! - `proof`: the front proof a hub worker checks before it admits, launches or links anything.
//! - `hop`: the tag on every request the front sends a hub worker, and the worker's check of it ([`HopGuard`]).
//! - `cgi`: an answer's head, and the front's header policy.
//! - `route`: which pool a request goes to, the hub's or one member's ([`route`]), and the member's rewrite.
//! - `supervisor`: the pools, the hub's and one per member installation ([`PoolSupervisor`]).
//! - `pool`: one pool of worker processes ([`Lease`], [`Fate`]).
//! - `member_spec`: a member's worker spec, from its connection ([`member_spec`]).
//!
//! The front generates the **front key** (32 bytes from the OS RNG) at start and gives it to the hub's workers alone
//! as `SPEEDYSPEC_FRONT_KEY` (hex), in the spec it writes on the worker's standard input: never in argv, a log, an
//! error or `Debug` output. The hub's workers verify the front proof with it, sign each member's assertions under
//! that member's own secret derived from it, seal the launch password to it, and check the hop tag the front puts on
//! every request it sends them (`hop`), so that member code, which runs as the same OS user and can open their
//! sockets, cannot send them anything. A member's worker gets only its own
//! secret (`SPEEDYSPEC_MEMBER_ASSERTION_KEY`, P34) and its database password, the same way.

mod admit;
mod budget;
mod cgi;
mod hop;
mod listen;
mod member_spec;
mod params;
mod php_query;
mod pool;
mod proof;
mod proxy;
mod route;
mod settings;
mod supervisor;

use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use speedyspec_runtime_contract::WorkerSpec;
use zeroize::Zeroizing;

pub use admit::{
    Admission, AdmitRequest, HubAnswer, MemberAdmission, MemberDirectory, read_admit_answer,
    read_launch_answer,
};
pub use hop::HopGuard;
pub use member_spec::{MemberLaunch, SealedSpec, SpecJson, member_spec};
pub use params::{
    PLACEHOLDER_REMOTE_ADDR, public_remote_addr, strip_client_credentials, strip_reserved,
};
pub use pool::{Fate, Lease};
pub use proof::{Minted, mint_proof};
pub use route::{DEFAULT_REST_PREFIX, FrontRoute, RewrittenRequest, route};
pub use settings::{FrontSettings, Listen, PoolSettings};
pub use speedyspec_front_wire::internal::InternalSigner;
pub use supervisor::{PoolKey, PoolSupervisor};

use crate::admit::HubAdmit;
use crate::budget::BodyBudget;
use crate::listen::{Door, Listener};
use crate::pool::WorkerDir;
use crate::proxy::{HeldBodies, Proxy};

/// Why the front could not start.
///
/// No variant carries a secret: settings errors name the variable, never its value.
#[derive(Debug)]
pub enum FrontError {
    /// A setting's value is not usable.
    Setting {
        name: &'static str,
        why: &'static str,
    },
    /// The spec is of a contract this build does not speak.
    Spec(String),
    /// The listening socket could not be bound.
    Listen(String),
    /// A worker, or the workers' socket directory, could not be started.
    Workers(String),
    /// The OS random number generator failed.
    Random,
    /// A member's workers cannot be started from its connection (its site directory, the hub's id, its password).
    Member(String),
    /// The pool's last worker exited while it booted, and its restart delay has not passed.
    BackingOff,
    /// `max_member_pools` member pools run and none is idle.
    PoolsFull,
    /// Member pools are off (`SPEEDYSPEC_FRONT_MAX_MEMBER_POOLS=0`).
    MembersOff,
    /// No pool runs for the member.
    UnknownMember,
    /// The pool was stopped (idle, or replaced by a new revision).
    Stopped,
    /// The member's launch is older than the revision the hub admitted.
    StaleLaunch,
    /// A hub worker gave no answer the front can act on, for one of its own requests (admit, launch, link).
    Hub(&'static str),
    /// Holding a token member's answer would take the front past its `buffered_budget`.
    BodiesFull,
}

impl FrontError {
    /// A fixed description of the error's kind, for logs that must not carry an adapter's message.
    pub fn fixed_description(&self) -> &'static str {
        match self {
            FrontError::Setting { .. } => "a setting is not usable",
            FrontError::Spec(_) => "the spec is of another contract",
            FrontError::Listen(_) => "the listening socket could not be bound",
            FrontError::Workers(_) => "a worker could not be started",
            FrontError::Random => "the OS random number generator failed",
            FrontError::Member(_) => "the member's workers cannot be started from its connection",
            FrontError::BackingOff => {
                "the pool's last worker failed to start; it waits before the next"
            }
            FrontError::PoolsFull => "every member pool is busy",
            FrontError::MembersOff => "member pools are off",
            FrontError::UnknownMember => "no pool runs for the member",
            FrontError::Stopped => "the pool was stopped",
            FrontError::StaleLaunch => "the member's launch is older than its admitted revision",
            FrontError::Hub(_) => "the hub gave no usable answer",
            FrontError::BodiesFull => "the front holds as many bytes as its budget allows",
        }
    }
}

impl std::fmt::Display for FrontError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            FrontError::Setting { name, why } => write!(f, "{name} {why}"),
            FrontError::Hub(why) => f.write_str(why),
            FrontError::Spec(why)
            | FrontError::Listen(why)
            | FrontError::Workers(why)
            | FrontError::Member(why) => f.write_str(why),
            other => f.write_str(other.fixed_description()),
        }
    }
}

impl std::error::Error for FrontError {}

/// The key the front shares with its workers alone: 32 random bytes, zeroized on drop, never shown.
pub(crate) struct FrontKey(Zeroizing<[u8; 32]>);

impl FrontKey {
    fn generate() -> Result<FrontKey, FrontError> {
        let mut key = Zeroizing::new([0u8; 32]);
        getrandom::fill(key.as_mut_slice()).map_err(|_| FrontError::Random)?;
        Ok(FrontKey(key))
    }

    /// The key as 64 lowercase hex characters.
    #[cfg(test)]
    fn hex(&self) -> Zeroizing<String> {
        hex(self.bytes())
    }

    pub(crate) fn bytes(&self) -> &[u8] {
        self.0.as_slice()
    }
}

/// `bytes` as lowercase hex, zeroized when dropped.
pub(crate) fn hex(bytes: &[u8]) -> Zeroizing<String> {
    const DIGITS: &[u8; 16] = b"0123456789abcdef";
    let mut hex = Zeroizing::new(String::with_capacity(bytes.len() * 2));
    for byte in bytes {
        hex.push(char::from(DIGITS[usize::from(byte >> 4)]));
        hex.push(char::from(DIGITS[usize::from(byte & 0x0f)]));
    }
    hex
}

impl std::fmt::Debug for FrontKey {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("FrontKey(<redacted>)")
    }
}

/// Serves until the process exits: binds the listening socket, starts the hub pool from `spec` (each worker
/// `worker_exe worker --spec-stdin`), and proxies every accepted connection's requests to it. Every member route is
/// admitted by a hub worker first ([`MemberDirectory`] over the hub's pool).
pub async fn run_front(
    spec: WorkerSpec,
    settings: FrontSettings,
    worker_exe: PathBuf,
) -> Result<(), FrontError> {
    run_front_until(spec, settings, worker_exe, None, std::future::pending()).await
}

/// [`run_front`], with `directory` deciding member routes in place of the hub's workers when given (`None`: the hub
/// decides, as [`run_front`]).
pub async fn run_front_with(
    spec: WorkerSpec,
    settings: FrontSettings,
    worker_exe: PathBuf,
    directory: Option<Arc<dyn MemberDirectory>>,
) -> Result<(), FrontError> {
    run_front_until(
        spec,
        settings,
        worker_exe,
        directory,
        std::future::pending(),
    )
    .await
}

/// [`run_front_with`], until `shutdown` completes (the binary passes SIGTERM: speedyspec-server retiring a release).
/// Then the front drains: it stops accepting (its sockets are removed), lets the open connections finish their
/// requests (within the internal timeout, at least the request timeout, and a second), stops every pool, and returns
/// `Ok(())`.
///
/// With [`FrontSettings::internal_listen`] set, a second socket serves speedyspec-server's own calls, each on its
/// lane's reserved hub worker; nothing else reaches those workers.
pub async fn run_front_until(
    spec: WorkerSpec,
    settings: FrontSettings,
    worker_exe: PathBuf,
    directory: Option<Arc<dyn MemberDirectory>>,
    shutdown: impl std::future::Future<Output = ()>,
) -> Result<(), FrontError> {
    let mut spec = spec;
    spec.check().map_err(FrontError::Spec)?;
    // Out of the spec before anything else reads it: no worker's spec ever carries the internal key.
    let guard = hop::InternalGuard::take_from(&mut spec.env).map_err(FrontError::Spec)?;
    let guard = match (&settings.internal_listen, guard) {
        (Some(_), None) => {
            return Err(FrontError::Spec(format!(
                "{} needs {}: an internal socket without it would serve anyone who opens it",
                speedyspec_front_wire::server::INTERNAL_LISTEN_ENV,
                speedyspec_front_wire::server::INTERNAL_KEY_ENV,
            )));
        }
        (Some(_), Some(guard)) => Some(Arc::new(guard)),
        // A key without an internal socket guards nothing: dropped.
        (None, _) => None,
    };
    // First, so a front whose starter dies while it starts its workers does not outlive it.
    exit_with_parent();
    let key = Arc::new(FrontKey::generate()?);
    let listener = Listener::bind(&settings.listen, &spec.socket).await?;
    let internal = match &settings.internal_listen {
        Some(path) => Some(Listener::bind(&Listen::Unix(path.clone()), &spec.socket).await?),
        None => None,
    };
    let dir = WorkerDir::create(listener.socket_path().unwrap_or(&spec.socket))?;
    let rest_prefix = spec
        .env
        .iter()
        .rev()
        .find(|(key, _)| key == "SPEEDYSPEC_REST_PREFIX")
        .map_or(DEFAULT_REST_PREFIX, |(_, value)| value.as_str())
        .to_owned();
    let timeout = settings.request_timeout;
    let internal_timeout = settings.internal_timeout.max(timeout);
    // One budget for every byte the front holds: members' request bodies and token members' answers alike.
    let budget = BodyBudget::new(settings.buffered_budget);
    let bodies = HeldBodies {
        max_body: settings.max_buffered_body,
        budget: budget.clone(),
    };
    let supervisor = PoolSupervisor::start_with_key(
        spec,
        settings,
        worker_exe,
        dir.path().to_path_buf(),
        key.clone(),
    )
    .await?;
    let directory = directory.unwrap_or_else(|| {
        Arc::new(HubAdmit::new(
            supervisor.clone(),
            key.clone(),
            rest_prefix.clone(),
            budget,
        ))
    });
    let proxy = Arc::new(Proxy::new(
        supervisor.clone(),
        directory,
        timeout,
        internal_timeout,
        rest_prefix,
        bodies,
    ));
    let mut connections = tokio::task::JoinSet::new();
    let mut shutdown = std::pin::pin!(shutdown);
    loop {
        let (accepted, door) = tokio::select! {
            () = &mut shutdown => break,
            accepted = listener.accept() => (accepted, Door::Public),
            accepted = accept_on(internal.as_ref()) => (accepted, Door::Internal),
        };
        match accepted {
            Ok((reader, writer)) => {
                connections.spawn(listen::serve(
                    reader,
                    writer,
                    proxy.clone(),
                    door,
                    guard.clone(),
                ));
            }
            Err(err) => {
                // Out of descriptors, most likely: wait for connections to close.
                log(
                    "php_front_accept_failed",
                    serde_json::json!({ "error": err.to_string() }),
                );
                tokio::time::sleep(Duration::from_millis(100)).await;
            }
        }
        while connections.try_join_next().is_some() {}
    }
    // Draining: no new connection (the sockets go with their listeners), the open ones finish their requests.
    drop(listener);
    drop(internal);
    log(
        "php_front_draining",
        serde_json::json!({ "connections": connections.len() }),
    );
    // An internal call (a migration, a cron run) may run past a visitor's limit: the wait covers the longer one.
    let _ = tokio::time::timeout(internal_timeout + Duration::from_secs(1), async {
        while connections.join_next().await.is_some() {}
    })
    .await;
    connections.shutdown().await;
    supervisor.retire_all();
    log("php_front_drained", serde_json::json!({}));
    Ok(())
}

/// The next connection on `listener`; never, without one.
async fn accept_on(
    listener: Option<&Listener>,
) -> std::io::Result<(listen::Reader, listen::Writer)> {
    match listener {
        Some(listener) => listener.accept().await,
        None => std::future::pending().await,
    }
}

/// Exits when the process that started the front is gone (the front is then a child of init); its workers follow,
/// as they exit with theirs. Checked at once against the pid the starter named (`SPEEDYSPEC_PARENT_PID`), so a
/// starter that died before the front got here is caught too, then every second.
fn exit_with_parent() {
    use speedyspec_front_wire::process::{PARENT_PID_ENV, expected_parent};
    // SAFETY: getppid has no preconditions.
    let current = unsafe { libc::getppid() };
    let parent = expected_parent(std::env::var(PARENT_PID_ENV).ok().as_deref(), current);
    if current != parent {
        std::process::exit(0);
    }
    std::thread::spawn(move || {
        loop {
            std::thread::sleep(Duration::from_secs(1));
            // SAFETY: as above.
            if unsafe { libc::getppid() } != parent {
                std::process::exit(0);
            }
        }
    });
}

/// One JSON line on standard error, as the workers log.
pub(crate) fn log(event: &str, details: serde_json::Value) {
    let mut line = serde_json::json!({ "event": event });
    if let (Some(line), serde_json::Value::Object(details)) = (line.as_object_mut(), details) {
        line.extend(details);
    }
    eprintln!("{line}");
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_front_key_is_32_random_bytes_as_64_hex_characters() {
        let one = FrontKey::generate().unwrap();
        let two = FrontKey::generate().unwrap();
        assert_eq!(one.hex().len(), 64);
        assert!(one.hex().bytes().all(|b| b.is_ascii_hexdigit()));
        assert_ne!(*one.hex(), *two.hex());
    }

    #[test]
    fn the_front_key_never_shows_in_debug() {
        let key = FrontKey::generate().unwrap();
        let shown = format!("{key:?}");
        assert!(!shown.contains(key.hex().as_str()), "{shown}");
        assert_eq!(shown, "FrontKey(<redacted>)");
    }
}
