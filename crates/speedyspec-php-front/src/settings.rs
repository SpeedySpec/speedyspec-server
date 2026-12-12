//! The front's settings, from its spec's environment.

use std::net::SocketAddr;
use std::path::PathBuf;
use std::time::Duration;

use speedyspec_front_wire::server as wire;

use crate::FrontError;

/// Where the front accepts the web server's connections.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Listen {
    /// The spec's socket (the default: the front stands where the worker would).
    SpecSocket,
    /// `unix:/path`.
    Unix(PathBuf),
    /// `tcp:127.0.0.1:9000`: loopback only (127.0.0.0/8 or `::1`).
    Tcp(SocketAddr),
}

/// One pool's size and worker lifetime.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PoolSettings {
    /// The workers kept running.
    pub min: usize,
    /// The most workers running at once.
    pub max: usize,
    /// The requests a worker serves before it is replaced.
    pub max_requests: u64,
    /// A worker whose after-request report names more peak memory than this, in bytes, is replaced
    /// (`u64::MAX`: never).
    pub memory_limit: u64,
}

/// The front's settings.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FrontSettings {
    /// `SPEEDYSPEC_FRONT_LISTEN`: `unix:/path` or `tcp:host:port`; the spec's socket by default.
    pub listen: Listen,
    /// `SPEEDYSPEC_FRONT_INTERNAL_LISTEN`: `unix:/path` of the second socket, for speedyspec-server's own calls
    /// alone, served by reserved hub workers per lane (probe, calls, cron). Unset (the default, and always under Nginx
    /// or Apache): no internal socket and no reserved workers.
    pub internal_listen: Option<PathBuf>,
    /// `SPEEDYSPEC_FRONT_HUB_MIN` (1) and `SPEEDYSPEC_FRONT_HUB_MAX` (4). Every pool's `max_requests` is
    /// `SPEEDYSPEC_FRONT_MAX_REQUESTS` (1000), and its `memory_limit` `SPEEDYSPEC_FRONT_MEMORY_LIMIT` (none).
    pub hub: PoolSettings,
    /// `SPEEDYSPEC_FRONT_MEMBER_MIN` (0) and `SPEEDYSPEC_FRONT_MEMBER_MAX` (2), for each member's pool.
    pub member: PoolSettings,
    /// `SPEEDYSPEC_FRONT_MAX_MEMBER_POOLS`, default 32: the most member pools running at once. A new one stops the
    /// least recently used idle pool first, and is refused (503 `ss_admin_member_unreachable`) when none is idle.
    /// `0` turns members off: every member route answers 503 `ss_admin_member_unreachable` without asking the hub,
    /// and the hub works as before.
    pub max_member_pools: usize,
    /// `SPEEDYSPEC_FRONT_IDLE_SECS`, default 300: how long an unused member pool runs.
    pub idle: Duration,
    /// `SPEEDYSPEC_FRONT_TIMEOUT_SECS`, default 60: the longest a request may take, waiting for a worker included.
    pub request_timeout: Duration,
    /// `SPEEDYSPEC_FRONT_INTERNAL_TIMEOUT_SECS`, default the request timeout: the longest one of speedyspec-server's
    /// own calls (on the internal socket) may take. The server writes the longest of its migration, cron, gate and
    /// probe timeouts, so a migration is not cut off at the visitors' limit. Never less than the request timeout.
    pub internal_timeout: Duration,
    /// `SPEEDYSPEC_FRONT_MAX_BUFFERED_BODY`, default 32 MiB: the largest body of one member request. The front holds
    /// a member request's body whole (admit sends it to the hub, then to the member), before anyone is signed in; a
    /// longer one answers 413 `ss_admin_request_too_large`. Keep the web server's own body limit (nginx
    /// `client_max_body_size`, Apache `LimitRequestBody`) at or below it.
    pub max_buffered_body: usize,
    /// `SPEEDYSPEC_FRONT_BUFFERED_BUDGET`, default 256 MiB: the most body bytes the front holds across all member
    /// requests at once. A request whose body would take the front past it answers 503 `ss_admin_unavailable` with
    /// `Retry-After: 1`, before more of its body is read. At least `SPEEDYSPEC_FRONT_MAX_BUFFERED_BODY`.
    pub buffered_budget: usize,
    /// `SPEEDYSPEC_INSTALLATIONS_ROOT`, default `/usr/speedyspec`.
    pub installations_root: PathBuf,
}

/// The default largest body of one member request: 32 MiB.
const MAX_BUFFERED_BODY: usize = 32 * 1024 * 1024;
/// The default most body bytes held across the front: 256 MiB.
const BUFFERED_BUDGET: usize = 256 * 1024 * 1024;

/// The requests a worker serves before it is replaced, as the server's own pools default to.
const MAX_REQUESTS: u64 = 1000;

impl FrontSettings {
    /// The settings in `env` (the spec's environment), each unset one at its default.
    ///
    /// An error names the variable, never its value.
    pub fn from_env(env: &[(String, String)]) -> Result<Self, FrontError> {
        let get = |name: &str| {
            env.iter()
                .rev()
                .find(|(key, _)| key == name)
                .map(|(_, value)| value.as_str())
        };
        let number = |name: &'static str, default: u64| -> Result<u64, FrontError> {
            match get(name) {
                None => Ok(default),
                Some(value) => value.trim().parse().map_err(|_| FrontError::Setting {
                    name,
                    why: "is not a whole number",
                }),
            }
        };
        let size = |name: &'static str, default: usize| -> Result<usize, FrontError> {
            usize::try_from(number(name, default as u64)?).map_err(|_| FrontError::Setting {
                name,
                why: "is too large",
            })
        };
        let positive = |name: &'static str, default: u64| -> Result<u64, FrontError> {
            match number(name, default)? {
                0 => Err(FrontError::Setting {
                    name,
                    why: "must be at least 1",
                }),
                n => Ok(n),
            }
        };
        let max_requests = positive(wire::MAX_REQUESTS_ENV, MAX_REQUESTS)?;
        let memory_limit = positive(wire::MEMORY_LIMIT_ENV, u64::MAX)?;
        let pool = |min_name: &'static str,
                    min: usize,
                    max_name: &'static str,
                    max: usize|
         -> Result<PoolSettings, FrontError> {
            let min = size(min_name, min)?;
            let max = size(max_name, max)?;
            if max == 0 {
                return Err(FrontError::Setting {
                    name: max_name,
                    why: "must be at least 1",
                });
            }
            if min > max {
                return Err(FrontError::Setting {
                    name: min_name,
                    why: "is more than the pool's max",
                });
            }
            Ok(PoolSettings {
                min,
                max,
                max_requests,
                memory_limit,
            })
        };

        let listen = match get(wire::LISTEN_ENV) {
            None => Listen::SpecSocket,
            Some(value) => parse_listen(value)?,
        };
        let internal_listen = match get(wire::INTERNAL_LISTEN_ENV) {
            None => None,
            Some(value) => Some(parse_internal_listen(value)?),
        };
        let installations_root =
            PathBuf::from(get("SPEEDYSPEC_INSTALLATIONS_ROOT").unwrap_or("/usr/speedyspec"));
        if !installations_root.is_absolute() {
            return Err(FrontError::Setting {
                name: "SPEEDYSPEC_INSTALLATIONS_ROOT",
                why: "is not an absolute path",
            });
        }
        let max_buffered_body = size(wire::MAX_BUFFERED_BODY_ENV, MAX_BUFFERED_BODY)?;
        if max_buffered_body == 0 {
            return Err(FrontError::Setting {
                name: wire::MAX_BUFFERED_BODY_ENV,
                why: "must be at least 1",
            });
        }
        let buffered_budget = size(wire::BUFFERED_BUDGET_ENV, BUFFERED_BUDGET)?;
        if buffered_budget < max_buffered_body {
            return Err(FrontError::Setting {
                name: wire::BUFFERED_BUDGET_ENV,
                why: "is less than SPEEDYSPEC_FRONT_MAX_BUFFERED_BODY",
            });
        }
        let request_timeout = Duration::from_secs(positive(wire::TIMEOUT_SECS_ENV, 60)?);
        let internal_timeout = match get(wire::INTERNAL_TIMEOUT_SECS_ENV) {
            None => request_timeout,
            Some(_) => Duration::from_secs(positive(wire::INTERNAL_TIMEOUT_SECS_ENV, 60)?)
                .max(request_timeout),
        };
        Ok(FrontSettings {
            listen,
            internal_listen,
            hub: pool(wire::HUB_MIN_ENV, 1, wire::HUB_MAX_ENV, 4)?,
            member: pool(wire::MEMBER_MIN_ENV, 0, wire::MEMBER_MAX_ENV, 2)?,
            max_member_pools: size(wire::MAX_MEMBER_POOLS_ENV, 32)?,
            idle: Duration::from_secs(positive(wire::IDLE_SECS_ENV, 300)?),
            request_timeout,
            internal_timeout,
            max_buffered_body,
            buffered_budget,
            installations_root,
        })
    }
}

/// The internal socket: a Unix socket only, so the file's mode and its directory's keep it to the server's user.
fn parse_internal_listen(value: &str) -> Result<PathBuf, FrontError> {
    const NAME: &str = wire::INTERNAL_LISTEN_ENV;
    match value.strip_prefix("unix:").map(PathBuf::from) {
        Some(path) if path.is_absolute() => Ok(path),
        _ => Err(FrontError::Setting {
            name: NAME,
            why: "needs unix: and an absolute socket path",
        }),
    }
}

fn parse_listen(value: &str) -> Result<Listen, FrontError> {
    const NAME: &str = wire::LISTEN_ENV;
    if let Some(path) = value.strip_prefix("unix:") {
        let path = PathBuf::from(path);
        if !path.is_absolute() {
            return Err(FrontError::Setting {
                name: NAME,
                why: "needs an absolute socket path after unix:",
            });
        }
        return Ok(Listen::Unix(path));
    }
    if let Some(addr) = value.strip_prefix("tcp:") {
        let addr: SocketAddr = addr.parse().map_err(|_| FrontError::Setting {
            name: NAME,
            why: "needs an address and port after tcp:",
        })?;
        // A request's params are trusted ($_SERVER): only this host may send them.
        if !addr.ip().is_loopback() {
            return Err(FrontError::Setting {
                name: NAME,
                why: "must be a loopback address (127.0.0.0/8 or ::1) after tcp:",
            });
        }
        return Ok(Listen::Tcp(addr));
    }
    Err(FrontError::Setting {
        name: NAME,
        why: "is neither unix:/path nor tcp:host:port",
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn env(pairs: &[(&str, &str)]) -> Vec<(String, String)> {
        pairs
            .iter()
            .map(|(k, v)| ((*k).to_string(), (*v).to_string()))
            .collect()
    }

    #[test]
    fn defaults() {
        let settings = FrontSettings::from_env(&[]).unwrap();
        assert_eq!(settings.listen, Listen::SpecSocket);
        assert_eq!(settings.internal_listen, None);
        assert_eq!(
            settings.hub,
            PoolSettings {
                min: 1,
                max: 4,
                max_requests: 1000,
                memory_limit: u64::MAX,
            }
        );
        assert_eq!(
            settings.member,
            PoolSettings {
                min: 0,
                max: 2,
                max_requests: 1000,
                memory_limit: u64::MAX,
            }
        );
        assert_eq!(settings.max_member_pools, 32);
        assert_eq!(settings.idle, Duration::from_secs(300));
        assert_eq!(settings.request_timeout, Duration::from_secs(60));
        assert_eq!(settings.internal_timeout, Duration::from_secs(60));
        assert_eq!(settings.max_buffered_body, 32 * 1024 * 1024);
        assert_eq!(settings.buffered_budget, 256 * 1024 * 1024);
        assert_eq!(
            settings.installations_root,
            PathBuf::from("/usr/speedyspec")
        );
    }

    #[test]
    fn every_setting_is_read() {
        let settings = FrontSettings::from_env(&env(&[
            ("SPEEDYSPEC_FRONT_LISTEN", "tcp:127.0.0.1:9000"),
            ("SPEEDYSPEC_FRONT_HUB_MIN", "2"),
            ("SPEEDYSPEC_FRONT_HUB_MAX", "8"),
            ("SPEEDYSPEC_FRONT_MEMBER_MIN", "1"),
            ("SPEEDYSPEC_FRONT_MEMBER_MAX", "3"),
            ("SPEEDYSPEC_FRONT_MAX_MEMBER_POOLS", "5"),
            ("SPEEDYSPEC_FRONT_IDLE_SECS", "10"),
            ("SPEEDYSPEC_FRONT_TIMEOUT_SECS", "7"),
            ("SPEEDYSPEC_FRONT_MAX_BUFFERED_BODY", "1024"),
            ("SPEEDYSPEC_FRONT_BUFFERED_BUDGET", "4096"),
            ("SPEEDYSPEC_INSTALLATIONS_ROOT", "/srv/installations"),
            ("SPEEDYSPEC_FRONT_INTERNAL_LISTEN", "unix:/run/ss/i.sock"),
            ("SPEEDYSPEC_FRONT_MAX_REQUESTS", "50"),
            ("SPEEDYSPEC_FRONT_MEMORY_LIMIT", "16777216"),
            ("SPEEDYSPEC_FRONT_INTERNAL_TIMEOUT_SECS", "1800"),
        ]))
        .unwrap();
        assert_eq!(
            settings.internal_listen,
            Some(PathBuf::from("/run/ss/i.sock"))
        );
        for pool in [settings.hub, settings.member] {
            assert_eq!((pool.max_requests, pool.memory_limit), (50, 16_777_216));
        }
        assert_eq!(
            settings.listen,
            Listen::Tcp("127.0.0.1:9000".parse().unwrap())
        );
        assert_eq!((settings.hub.min, settings.hub.max), (2, 8));
        assert_eq!((settings.member.min, settings.member.max), (1, 3));
        assert_eq!(settings.max_member_pools, 5);
        assert_eq!(settings.idle, Duration::from_secs(10));
        assert_eq!(settings.request_timeout, Duration::from_secs(7));
        assert_eq!(settings.internal_timeout, Duration::from_secs(1800));
        assert_eq!(settings.max_buffered_body, 1024);
        assert_eq!(settings.buffered_budget, 4096);
        assert_eq!(
            settings.installations_root,
            PathBuf::from("/srv/installations")
        );
    }

    #[test]
    fn a_unix_listen_path_is_read() {
        let settings =
            FrontSettings::from_env(&env(&[("SPEEDYSPEC_FRONT_LISTEN", "unix:/run/front.sock")]))
                .unwrap();
        assert_eq!(
            settings.listen,
            Listen::Unix(PathBuf::from("/run/front.sock"))
        );
    }

    #[test]
    fn bad_values_are_refused_naming_the_variable_not_the_value() {
        for (name, value) in [
            ("SPEEDYSPEC_FRONT_LISTEN", "unix:relative.sock"),
            ("SPEEDYSPEC_FRONT_LISTEN", "tcp:nowhere"),
            ("SPEEDYSPEC_FRONT_LISTEN", "udp:secret-value"),
            ("SPEEDYSPEC_FRONT_LISTEN", "tcp:0.0.0.0:9000"),
            ("SPEEDYSPEC_FRONT_LISTEN", "tcp:192.168.1.20:9000"),
            ("SPEEDYSPEC_FRONT_LISTEN", "tcp:[::]:9000"),
            ("SPEEDYSPEC_FRONT_HUB_MAX", "0"),
            ("SPEEDYSPEC_FRONT_HUB_MIN", "5"),
            ("SPEEDYSPEC_FRONT_MEMBER_MAX", "-1"),
            ("SPEEDYSPEC_FRONT_TIMEOUT_SECS", "0"),
            ("SPEEDYSPEC_FRONT_IDLE_SECS", "soon"),
            ("SPEEDYSPEC_FRONT_MAX_BUFFERED_BODY", "0"),
            ("SPEEDYSPEC_FRONT_BUFFERED_BUDGET", "1000"),
            ("SPEEDYSPEC_FRONT_BUFFERED_BUDGET", "lots"),
            ("SPEEDYSPEC_INSTALLATIONS_ROOT", "relative"),
            ("SPEEDYSPEC_FRONT_INTERNAL_LISTEN", "tcp:127.0.0.1:9001"),
            ("SPEEDYSPEC_FRONT_INTERNAL_LISTEN", "unix:relative.sock"),
            ("SPEEDYSPEC_FRONT_MAX_REQUESTS", "0"),
            ("SPEEDYSPEC_FRONT_MEMORY_LIMIT", "lots"),
            ("SPEEDYSPEC_FRONT_INTERNAL_TIMEOUT_SECS", "0"),
            ("SPEEDYSPEC_FRONT_INTERNAL_TIMEOUT_SECS", "later"),
        ] {
            let err = FrontSettings::from_env(&env(&[(name, value)])).unwrap_err();
            let shown = err.to_string();
            assert!(shown.contains(name), "{shown}");
            assert!(!shown.contains(value), "{shown} shows the value");
        }
    }

    #[test]
    fn tcp_listens_on_loopback_only() {
        for accepted in ["127.0.0.1:9000", "127.10.0.2:9000", "[::1]:9000"] {
            let value = format!("tcp:{accepted}");
            let settings =
                FrontSettings::from_env(&env(&[("SPEEDYSPEC_FRONT_LISTEN", &value)])).unwrap();
            assert_eq!(settings.listen, Listen::Tcp(accepted.parse().unwrap()));
        }
        let err =
            FrontSettings::from_env(&env(&[("SPEEDYSPEC_FRONT_LISTEN", "tcp:10.0.0.1:9000")]))
                .unwrap_err();
        assert!(err.to_string().contains("loopback"), "{err}");
        assert!(err.to_string().contains("SPEEDYSPEC_FRONT_LISTEN"), "{err}");
    }

    #[test]
    fn an_internal_timeout_is_never_below_the_request_timeout() {
        let settings = FrontSettings::from_env(&env(&[
            ("SPEEDYSPEC_FRONT_TIMEOUT_SECS", "60"),
            ("SPEEDYSPEC_FRONT_INTERNAL_TIMEOUT_SECS", "5"),
        ]))
        .unwrap();
        assert_eq!(settings.internal_timeout, Duration::from_secs(60));
    }

    #[test]
    fn every_name_is_the_wires() {
        // The tests above spell each name out; this ties them to the wire, so a rename on either side fails.
        for name in speedyspec_front_wire::server::SETTINGS {
            let value = match name {
                n if n.ends_with("LISTEN") => "udp:secret",
                _ => "not-a-number",
            };
            let err = FrontSettings::from_env(&env(&[(name, value)]))
                .expect_err(&format!("{name} is read"));
            assert!(err.to_string().contains(name), "{err}");
        }
    }

    #[test]
    fn the_last_of_a_repeated_variable_wins() {
        let settings = FrontSettings::from_env(&env(&[
            ("SPEEDYSPEC_FRONT_HUB_MAX", "2"),
            ("SPEEDYSPEC_FRONT_HUB_MAX", "6"),
        ]))
        .unwrap();
        assert_eq!(settings.hub.max, 6);
    }
}
