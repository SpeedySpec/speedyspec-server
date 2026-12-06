//! The PHP runtime's FastCGI front: `speedyspec-php-runtime front` stands where an app's worker would, accepts the
//! web server's FastCGI connections, and proxies each request to a worker of its own pools.
//!
//! - `settings`: the front's settings ([`FrontSettings`]), from its spec's environment.
//! - `listen`: the listening socket, and the FastCGI server side of each client connection.
//! - `params`: the params a client may not set ([`strip_reserved`]).
//! - `proxy`: the worker pool, and the FastCGI client side of each request.
//! - `route`: which pool a request goes to, the hub's or one member's ([`route`]), and the member's rewrite.
//!
//! The front generates the **front key** (32 bytes from the OS RNG) at start and gives it to every worker it starts
//! as `SPEEDYSPEC_FRONT_KEY` (hex), in the spec it writes on the worker's standard input: never in argv, a log, an
//! error or `Debug` output.

mod listen;
mod params;
mod php_query;
mod proxy;
mod route;
mod settings;

use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use speedyspec_runtime_contract::WorkerSpec;
use zeroize::Zeroizing;

pub use params::strip_reserved;
pub use route::{DEFAULT_REST_PREFIX, FrontRoute, RewrittenRequest, route};
pub use settings::{FrontSettings, Listen, PoolSettings};

use crate::listen::Listener;
use crate::proxy::{PoolConfig, Proxy, WorkerDir, WorkerPool};

/// The worker environment variable that carries the front key, hex.
const FRONT_KEY_ENV: &str = "SPEEDYSPEC_FRONT_KEY";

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
}

impl std::fmt::Display for FrontError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            FrontError::Setting { name, why } => write!(f, "{name} {why}"),
            FrontError::Spec(why) | FrontError::Listen(why) | FrontError::Workers(why) => {
                f.write_str(why)
            }
            FrontError::Random => f.write_str("the OS random number generator failed"),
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
    pub(crate) fn hex(&self) -> Zeroizing<String> {
        const DIGITS: &[u8; 16] = b"0123456789abcdef";
        let mut hex = Zeroizing::new(String::with_capacity(64));
        for byte in self.0.iter() {
            hex.push(char::from(DIGITS[usize::from(byte >> 4)]));
            hex.push(char::from(DIGITS[usize::from(byte & 0x0f)]));
        }
        hex
    }
}

impl std::fmt::Debug for FrontKey {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("FrontKey(<redacted>)")
    }
}

/// Serves until the process exits: binds the listening socket, starts the hub pool from `spec` (each worker
/// `worker_exe worker --spec-stdin`), and proxies every accepted connection's requests to it.
pub async fn run_front(
    spec: WorkerSpec,
    settings: FrontSettings,
    worker_exe: PathBuf,
) -> Result<(), FrontError> {
    spec.check().map_err(FrontError::Spec)?;
    let key = Arc::new(FrontKey::generate()?);
    let listener = Listener::bind(&settings.listen, &spec.socket).await?;
    let dir = WorkerDir::create(listener.socket_path().unwrap_or(&spec.socket))?;
    let hub = WorkerPool::start(PoolConfig {
        name: "hub",
        exe: worker_exe,
        spec,
        key,
        dir: dir.path().to_path_buf(),
        settings: settings.hub,
    })
    .await?;
    let proxy = Arc::new(Proxy::new(hub, settings.request_timeout));
    exit_with_parent();
    loop {
        match listener.accept().await {
            Ok((reader, writer)) => {
                tokio::spawn(listen::serve(reader, writer, proxy.clone()));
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
    }
}

/// Exits when the process that started the front is gone (the front is then a child of init); its workers follow,
/// as they exit with theirs.
fn exit_with_parent() {
    // SAFETY: getppid has no preconditions.
    let parent = unsafe { libc::getppid() };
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
