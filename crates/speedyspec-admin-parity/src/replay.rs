//! Replaying: each enabled scenario sent to SpeedySpec's admin API (a worker with `SPEEDYSPEC_APP_ROLE=admin-api`)
//! and its answer compared with the recorded one, skipping the scenario's ignored pointers. A mismatch names the JSON
//! pointer that differs.

use std::path::Path;

use crate::exchange::{Side, build_request, observe, take_trace};
use crate::scenario::{Mismatch, Scenario, ScenarioFile, compare_masked};
use crate::transport::Target;

/// What replaying one scenario gave.
#[derive(Clone, Debug, PartialEq)]
pub enum Outcome {
    Passed,
    Failed(Vec<Mismatch>),
    /// Not enabled: the note says why.
    Skipped(String),
    /// The request could not be made.
    Error(String),
}

/// One scenario's outcome.
#[derive(Clone, Debug, PartialEq)]
pub struct ScenarioOutcome {
    pub name: String,
    pub outcome: Outcome,
}

/// Every outcome of one replay.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ReplayReport {
    pub outcomes: Vec<ScenarioOutcome>,
}

impl ReplayReport {
    /// True when no enabled scenario failed or errored.
    pub fn passed(&self) -> bool {
        self.outcomes
            .iter()
            .all(|o| matches!(o.outcome, Outcome::Passed | Outcome::Skipped(_)))
    }

    fn count(&self, pick: fn(&Outcome) -> bool) -> usize {
        self.outcomes.iter().filter(|o| pick(&o.outcome)).count()
    }
}

impl std::fmt::Display for ReplayReport {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        for o in &self.outcomes {
            match &o.outcome {
                Outcome::Passed => writeln!(f, "pass  {}", o.name)?,
                Outcome::Skipped(why) => writeln!(f, "skip  {} ({why})", o.name)?,
                Outcome::Error(why) => writeln!(f, "error {}: {why}", o.name)?,
                Outcome::Failed(mismatches) => {
                    writeln!(f, "FAIL  {}", o.name)?;
                    for m in mismatches {
                        writeln!(f, "      {m}")?;
                    }
                }
            }
        }
        write!(
            f,
            "{} passed, {} failed, {} skipped",
            self.count(|o| matches!(o, Outcome::Passed)),
            self.count(|o| matches!(o, Outcome::Failed(_) | Outcome::Error(_))),
            self.count(|o| matches!(o, Outcome::Skipped(_))),
        )
    }
}

/// The request header that names a scenario's signed-in user to the admin API app the replay is served by
/// (`fixtures/apps/admin-api`), which signs that seeded user in: Authentication's test double while the runtime binds
/// no Authentication.
///
/// Only `fixtures/apps/admin-api` honours it: neither the runtime nor WordPress reads it. Replayed against any other
/// target, a signed-in scenario is sent signed out, and fails on the answer (401 for the 403 or 200 it expects).
pub const USER_HEADER: &str = "X-Parity-User";

/// Replays one scenario against `target`: its mismatches, empty when the answers match. A scenario with a `user`
/// names it in [`USER_HEADER`].
pub fn replay_one(
    target: &dyn Target,
    scenario: &Scenario,
    id: &str,
    trace_dir: Option<&Path>,
) -> Result<Vec<Mismatch>, String> {
    let mut request = build_request(scenario, Side::Admin, id, None)?;
    if let Some(user) = &scenario.user {
        request.headers.push((USER_HEADER.into(), user.clone()));
    }
    let response = target.send(&request)?;
    let trace = take_trace(trace_dir, id);
    let actual = observe(scenario, Side::Admin, &response, &trace);
    compare_masked(
        &scenario.expect,
        &actual,
        &scenario.ignore,
        &scenario.mask,
        &scenario.extra_fields,
    )
}

/// Replays every scenario in `files` against `target`.
pub fn replay(
    target: &dyn Target,
    files: &[ScenarioFile],
    trace_dir: Option<&Path>,
) -> ReplayReport {
    let outcomes = files
        .iter()
        .enumerate()
        .map(|(n, file)| {
            let scenario = &file.scenario;
            let outcome = if !scenario.enabled {
                Outcome::Skipped(scenario.note.clone().unwrap_or_else(|| "disabled".into()))
            } else {
                let id = format!("replay-{n}-{}", std::process::id());
                match replay_one(target, scenario, &id, trace_dir) {
                    Ok(m) if m.is_empty() => Outcome::Passed,
                    Ok(m) => Outcome::Failed(m),
                    Err(e) => Outcome::Error(e),
                }
            };
            ScenarioOutcome {
                name: scenario.name.clone(),
                outcome,
            }
        })
        .collect();
    ReplayReport { outcomes }
}
