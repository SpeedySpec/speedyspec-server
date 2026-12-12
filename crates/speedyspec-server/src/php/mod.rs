//! PHP apps: each release gets a pool of `php-worker` processes, each embedding PHP once and answering FastCGI on
//! its own socket, or (`app.<id>.php.front`, on by default for admin-api apps) the PHP runtime's front, which runs
//! the workers itself; the server's [`PhpRequestHandler`] maps each request to a script and streams it through its
//! [`Upstream`].

pub mod calls;
pub mod cron;
pub mod front;
pub mod handler;
pub mod live;
pub mod pool;
pub mod runtime;
pub mod runtime_kind;
pub mod upstream;

pub use front::PhpFront;
pub use handler::{InternalError, PhpRequestHandler, WakeSink};
pub use live::FastCgiLiveRelay;
pub use pool::{EmbeddedPhpPool, PoolSettings};
pub use runtime::PhpRuntime;
pub use speedyspec_runtime_contract::WorkerSpec;
pub use upstream::Upstream;

/// Every php app's pool settings.
pub fn php_configs(
    config: &crate::config::Config,
) -> std::collections::HashMap<speedyspec_server_domain::AppId, crate::config::PhpConfig> {
    config
        .apps
        .iter()
        .filter_map(|(id, app)| app.php.clone().map(|php| (id.clone(), php)))
        .collect()
}
