//! WordPress's meta and date query classes, recorded from 7.2-RC2 (`compat/meta-query` and `compat/date-query`,
//! single site and multisite), replayed through the native classes. Every recorded step must be equal in every
//! field but `php_errors` (the engine's own warnings): the SQL, the properties, the clauses, the notices, and a
//! `TypeError` or other throwable as the same class with the same message.
//!
//! The date steps run PHP's own parser (`date_create()`) through the date parser port, on the recorder's frozen
//! clock, so the date-anchored relative strings (`2026-03-15 yesterday`, `monday next week 2026-03-15`) are checked
//! against PHP itself.
//!
//! Needs MySQL (`SPEEDYSPEC_TEST_MYSQL_URL`); without it the test reports that it was skipped.

mod support;

use std::cell::Cell;
use std::rc::Rc;

use serde_json::Value as Json;
use speedyspec_compat::{ScenarioRunner, StepResult};

/// The step with `php_errors` taken out of what it returned.
fn without_php_errors(step: &StepResult) -> StepResult {
    let mut step = step.clone();
    if let Some(Json::Array(entries)) = step.returned.get_mut("array") {
        entries.retain(|entry| entry.get(0).and_then(Json::as_str) != Some("php_errors"));
    }
    step
}

fn main() {
    let Some(url) = support::mysql("query") else {
        return;
    };
    let booted = support::boot(&url);
    let root = support::prepared();
    let area = Rc::new(Cell::new("meta-query"));
    let multisite = Rc::new(Cell::new(false));
    let mut runner = support::runner(booted.php, root, area.clone(), multisite.clone());
    let only = std::env::var("SPEEDYSPEC_COMPAT_ONLY").ok();
    let mut failed = 0;
    for name in ["meta-query", "date-query"] {
        area.set(name);
        for network in [false, true] {
            multisite.set(network);
            let (catalogue, fixture, _breaks) =
                speedyspec_compat::load_for(name, network).expect("the compat files load");
            let (mut steps, mut equal) = (0, 0);
            for scenario in catalogue
                .scenarios
                .iter()
                .filter(|s| only.as_ref().is_none_or(|o| *o == s.name))
            {
                let expected = fixture
                    .results
                    .get(&scenario.name)
                    .unwrap_or_else(|| panic!("{name}: no recording of {}", scenario.name));
                let actual = match runner.run(scenario) {
                    Ok(actual) => actual,
                    Err(why) => {
                        eprintln!(
                            "MISMATCH {name} {}: the runner failed: {why}",
                            scenario.name
                        );
                        steps += expected.len();
                        failed += 1;
                        continue;
                    }
                };
                for (i, want) in expected.iter().enumerate() {
                    steps += 1;
                    let want = without_php_errors(want);
                    let got = actual.get(i).map(without_php_errors);
                    if got.as_ref() == Some(&want) {
                        equal += 1;
                        continue;
                    }
                    failed += 1;
                    let json = |v: &StepResult| serde_json::to_string(v).unwrap_or_default();
                    eprintln!("MISMATCH {name} {} step {i}", scenario.name);
                    eprintln!("  expected: {}", json(&want));
                    eprintln!(
                        "  actual:   {}",
                        got.as_ref().map(json).unwrap_or_else(|| "nothing".into())
                    );
                }
                if actual.len() > expected.len() {
                    eprintln!(
                        "MISMATCH {name} {}: the port ran {} steps WordPress did not",
                        scenario.name,
                        actual.len() - expected.len()
                    );
                    failed += 1;
                }
            }
            println!(
                "{name} ({}): {equal}/{steps} steps equal",
                if network { "multisite" } else { "single site" }
            );
        }
    }
    if failed > 0 {
        eprintln!("FAIL: query_replay_matches: {failed} steps differ");
        std::process::exit(1);
    }
    println!("ok: query_replay_matches");
}
