//! The contract between a process that starts a runtime child (speedyspec-server starting a worker or a front, a
//! front starting its workers) and that child: how the child knows its starter is gone.
//!
//! This is the server↔runtime-process contract, whose home is `speedyspec-runtime-contract`, beside `WorkerSpec` and
//! `WorkerReport`. That crate is published from the platform repository; until its next release carries these, they
//! live here, in a module of their own and apart from the front's settings, so the move is a change of import.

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

#[cfg(test)]
mod tests {
    use super::*;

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
}
