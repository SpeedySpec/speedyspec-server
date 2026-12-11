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
/// The requests a worker serves before it is replaced.
pub const MAX_REQUESTS_ENV: &str = "SPEEDYSPEC_FRONT_MAX_REQUESTS";
/// A worker whose report names more peak memory than this, in bytes, is replaced after its request.
pub const MEMORY_LIMIT_ENV: &str = "SPEEDYSPEC_FRONT_MEMORY_LIMIT";

/// The process environment variable (never the spec's) naming the pid of the process that started a front or a
/// worker. The child exits when its parent is no longer that process, including when the parent died before the
/// child got to look (it would otherwise take init as its parent and never notice, and run forever as an orphan).
pub const PARENT_PID_ENV: &str = "SPEEDYSPEC_PARENT_PID";

/// The pid a child of `started_by` expects as its parent: `started_by` (the value of [`PARENT_PID_ENV`]) when it is
/// a pid, otherwise `current` (its parent as it first looked).
pub fn expected_parent(started_by: Option<&str>, current: i32) -> i32 {
    started_by
        .and_then(|pid| pid.trim().parse::<i32>().ok())
        .filter(|pid| *pid > 0)
        .unwrap_or(current)
}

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
    fn the_expected_parent_is_the_named_one_or_the_current_one() {
        assert_eq!(
            expected_parent(Some("4242"), 1),
            4242,
            "a dead parent is caught"
        );
        assert_eq!(expected_parent(None, 77), 77);
        assert_eq!(expected_parent(Some("nope"), 77), 77);
        assert_eq!(expected_parent(Some("0"), 77), 77);
    }

    #[test]
    fn the_lane_param_is_one_the_front_strips_from_clients() {
        assert!(LANE_PARAM.starts_with("SPEEDYSPEC_"));
    }
}
