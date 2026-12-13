//! The wire between speedyspec-server and the front it runs for an app (`speedyspec-php-runtime front`): the
//! settings the server writes into the front's spec environment, and the lane param of its own calls.
//!
//! The server's own calls (health probes, the gate's questions and revocation feed, migrations, scheduled cron) go to
//! the front's second socket, [`INTERNAL_LISTEN_ENV`], never to its main one. Only the server knows that socket: it
//! lives in the server's private (`0700`) socket directory, and a web server (Nginx, Apache) running the front leaves
//! it unset. Each call names its lane in [`LANE_PARAM`]; the front reads that param on the internal socket alone, and
//! strips it, as every other `SPEEDYSPEC_*` param, from a request on the main socket.

/// `unix:/path` of the front's internal socket, served by reserved hub workers, one per [`Lane`].
pub const INTERNAL_LISTEN_ENV: &str = "SPEEDYSPEC_FRONT_INTERNAL_LISTEN";
/// Where the front listens for the web server's connections (`unix:/path` or `tcp:host:port`).
pub const LISTEN_ENV: &str = "SPEEDYSPEC_FRONT_LISTEN";
/// The hub pool's fewest and most workers.
pub const HUB_MIN_ENV: &str = "SPEEDYSPEC_FRONT_HUB_MIN";
pub const HUB_MAX_ENV: &str = "SPEEDYSPEC_FRONT_HUB_MAX";
/// Each member pool's fewest and most workers.
pub const MEMBER_MIN_ENV: &str = "SPEEDYSPEC_FRONT_MEMBER_MIN";
pub const MEMBER_MAX_ENV: &str = "SPEEDYSPEC_FRONT_MEMBER_MAX";
/// The most member pools running at once (`0` turns members off).
pub const MAX_MEMBER_POOLS_ENV: &str = "SPEEDYSPEC_FRONT_MAX_MEMBER_POOLS";
/// How long an unused member pool runs, in seconds.
pub const IDLE_SECS_ENV: &str = "SPEEDYSPEC_FRONT_IDLE_SECS";
/// The longest a request may take, in seconds.
pub const TIMEOUT_SECS_ENV: &str = "SPEEDYSPEC_FRONT_TIMEOUT_SECS";
/// The longest one of the server's own calls (on the internal socket) may take, in seconds: the server writes the
/// longest of its migration, cron, gate and health-probe timeouts, which may well exceed [`TIMEOUT_SECS_ENV`]. Unset:
/// the request timeout. A draining front waits this long for its open internal calls.
pub const INTERNAL_TIMEOUT_SECS_ENV: &str = "SPEEDYSPEC_FRONT_INTERNAL_TIMEOUT_SECS";
/// The requests a worker serves before it is replaced.
pub const MAX_REQUESTS_ENV: &str = "SPEEDYSPEC_FRONT_MAX_REQUESTS";
/// A worker whose report names more peak memory than this, in bytes, is replaced after its request.
pub const MEMORY_LIMIT_ENV: &str = "SPEEDYSPEC_FRONT_MEMORY_LIMIT";
/// The largest body of one member request, in bytes (the front's own setting; the server does not write it).
pub const MAX_BUFFERED_BODY_ENV: &str = "SPEEDYSPEC_FRONT_MAX_BUFFERED_BODY";
/// The most body bytes the front holds across all member requests at once (the front's own setting).
pub const BUFFERED_BUDGET_ENV: &str = "SPEEDYSPEC_FRONT_BUFFERED_BUDGET";

/// Every front setting starts with this. A worker keeps them all out of its process environment (PHP's `getenv()`):
/// the front reads them from the spec, and hub code has no business opening the internal socket's lanes.
pub const SETTINGS_PREFIX: &str = "SPEEDYSPEC_FRONT_";

/// Every setting above, for the tests on both sides that a rename breaks. (The front's key, [`crate::FRONT_KEY_ENV`],
/// shares the prefix but is a secret, not a setting.)
pub const SETTINGS: [&str; 14] = [
    INTERNAL_LISTEN_ENV,
    LISTEN_ENV,
    HUB_MIN_ENV,
    HUB_MAX_ENV,
    MEMBER_MIN_ENV,
    MEMBER_MAX_ENV,
    MAX_MEMBER_POOLS_ENV,
    IDLE_SECS_ENV,
    TIMEOUT_SECS_ENV,
    INTERNAL_TIMEOUT_SECS_ENV,
    MAX_REQUESTS_ENV,
    MEMORY_LIMIT_ENV,
    MAX_BUFFERED_BODY_ENV,
    BUFFERED_BUDGET_ENV,
];

/// The per-front key speedyspec-server gives a front, in its spec's environment on standard input only (never in the
/// process environment or argv), 64 hex characters: the internal socket serves only calls tagged under it
/// ([`crate::hop::INTERNAL_TAG_PARAM`]). The front takes it out of the spec before it starts any worker. A front
/// started without it serves no internal socket. A secret, not a setting: not in [`SETTINGS`].
pub const INTERNAL_KEY_ENV: &str = "SPEEDYSPEC_FRONT_INTERNAL_KEY";

/// The param naming a server call's [`Lane`], read on the internal socket only.
pub const LANE_PARAM: &str = "SPEEDYSPEC_FRONT_LANE";

/// Which reserved hub worker serves one of the server's own calls, so a busy hub never starves a probe and a long
/// cron run never holds up the gate.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Lane {
    /// Health probes.
    Probe,
    /// The gate's questions, its revocation feed, and migrations.
    Calls,
    /// Scheduled cron calls, which may run long.
    Cron,
}

impl Lane {
    /// Every lane, in a fixed order.
    pub const ALL: [Lane; 3] = [Lane::Probe, Lane::Calls, Lane::Cron];

    /// The lane's name in [`LANE_PARAM`].
    pub fn as_str(self) -> &'static str {
        match self {
            Lane::Probe => "probe",
            Lane::Calls => "calls",
            Lane::Cron => "cron",
        }
    }

    /// The lane `name` names, if any.
    pub fn parse(name: &str) -> Option<Lane> {
        Lane::ALL.into_iter().find(|lane| lane.as_str() == name)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lanes_round_trip_by_name() {
        for lane in Lane::ALL {
            assert_eq!(Lane::parse(lane.as_str()), Some(lane));
        }
        assert_eq!(Lane::parse("PROBE"), None);
        assert_eq!(Lane::parse(""), None);
    }

    #[test]
    fn every_setting_has_the_prefix_a_worker_hides() {
        for name in SETTINGS {
            assert!(name.starts_with(SETTINGS_PREFIX), "{name}");
        }
    }

    #[test]
    fn the_lane_param_is_one_the_front_strips_from_clients() {
        assert!(LANE_PARAM.starts_with("SPEEDYSPEC_"));
    }
}
