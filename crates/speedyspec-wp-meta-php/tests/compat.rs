//! WordPress's meta functions, recorded on MySQL (`compat/metadata`, single site and multisite), replayed exactly
//! through the native ones.
//!
//! Needs MySQL (`SPEEDYSPEC_TEST_MYSQL_URL`); without it the test reports that it was skipped. The replay runs on a
//! database of its own (`<database>_metadata`), because compat/metadata/setup.php empties `wp_options` and the other
//! tables compat/options replays on.
//!
//! A second run, in a child process (PHP boots once per process), replays the scenarios of `compat/meta-query` that
//! call `get_meta_sql()` with the query area booted beside the meta area, over a release prepared by the options,
//! meta and query ports: the function's native shim builds the native `WP_Meta_Query`. Every step must equal the
//! recording in all but `php_errors` (the engine's own warnings).

mod support;

use std::cell::Cell;
use std::rc::Rc;

use serde_json::Value as Json;
use speedyspec_compat::{ScenarioRunner, StepResult, replay_for, wordpress_release};
use speedyspec_wp_meta_php::metadata_scenario_runner;

/// Set in the child process that runs the `get_meta_sql()` replay.
const QUERY_RUN: &str = "SPEEDYSPEC_META_COMPAT_QUERY";

fn main() {
    if std::env::var_os(QUERY_RUN).is_some() {
        let url = std::env::var("SPEEDYSPEC_TEST_MYSQL_URL").expect("the run's database");
        query_replay(&url);
        return;
    }
    let Some(url) = support::mysql("metadata") else {
        return;
    };
    let booted = support::boot(&url);
    let release = wordpress_release(&speedyspec_compat::area_wordpress("metadata"))
        .expect("the pinned release");
    let multisite = Rc::new(Cell::new(false));
    let mut runner = metadata_scenario_runner(booted.php, &release, multisite.clone())
        .expect("the release prepares");
    let mut mismatches = Vec::new();
    for network in [false, true] {
        multisite.set(network);
        let (catalogue, fixture, breaks) =
            speedyspec_compat::load_for("metadata", network).expect("the metadata files load");
        let only = std::env::var("SPEEDYSPEC_COMPAT_ONLY").ok();
        if only.is_some() || std::env::var_os("SPEEDYSPEC_COMPAT_TRACE").is_some() {
            for scenario in catalogue
                .scenarios
                .iter()
                .filter(|s| only.as_ref().is_none_or(|o| *o == s.name))
            {
                let one = speedyspec_compat::Catalogue {
                    area: catalogue.area.clone(),
                    scenarios: vec![scenario.clone()],
                };
                eprintln!("trace: {}", scenario.name);
                mismatches.extend(speedyspec_compat::replay_with(
                    &one,
                    &fixture,
                    &breaks,
                    &mut runner,
                ));
            }
        } else {
            let found = replay_for("metadata", network, &mut runner);
            let recorded = fixture.results.len();
            println!(
                "{}: {} of {recorded} scenarios match",
                if network { "multisite" } else { "single site" },
                recorded.saturating_sub(found.len())
            );
            mismatches.extend(found);
        }
    }
    for m in &mismatches {
        eprintln!("MISMATCH {m}");
        let json = |v: &Option<speedyspec_compat::StepResult>| {
            v.as_ref()
                .map(|e| serde_json::to_string(e).unwrap_or_default())
                .unwrap_or_default()
        };
        eprintln!("  expected: {}", json(&m.expected));
        eprintln!("  actual:   {}", json(&m.actual));
    }
    if !mismatches.is_empty() {
        eprintln!(
            "FAIL: metadata_replay_matches: {} scenarios differ",
            mismatches.len()
        );
        std::process::exit(1);
    }
    println!("ok: metadata_replay_matches");
    let status = std::process::Command::new(std::env::current_exe().expect("the test's own path"))
        .env(QUERY_RUN, "1")
        .status()
        .expect("the get_meta_sql run starts");
    if !status.success() {
        eprintln!("FAIL: get_meta_sql_replay_matches");
        std::process::exit(1);
    }
}

/// The step with `php_errors` taken out of what it returned.
fn without_php_errors(step: &StepResult) -> StepResult {
    let mut step = step.clone();
    if let Some(Json::Array(entries)) = step.returned.get_mut("array") {
        entries.retain(|entry| entry.get(0).and_then(Json::as_str) != Some("php_errors"));
    }
    step
}

/// Replays the `compat/meta-query` scenarios that call `get_meta_sql()` through the native function and class.
fn query_replay(url: &str) {
    let release = wordpress_release(&speedyspec_compat::area_wordpress("meta-query"))
        .expect("the pinned release");
    let out = release.with_file_name("wordpress-meta-query-port");
    speedyspec_wp_options_php::prepare_release(&release, &out).expect("option.php prepares");
    speedyspec_wp_meta_php::prepare_release(&release, &out).expect("meta.php prepares");
    let root =
        speedyspec_wp_query_php::prepare_release(&release, &out).expect("the query classes prepare");
    let booted = support::boot_with_query(url);
    let multisite = Rc::new(Cell::new(false));
    let setup_multisite = multisite.clone();
    let mut runner = speedyspec_compat::PhpRunner::new(booted.php, move |php| {
        let code = format!(
            "define('SPEEDYSPEC_COMPAT_WP_ROOT', {:?}); define('SPEEDYSPEC_COMPAT_PORT', true); \
             define('SPEEDYSPEC_COMPAT_MULTISITE', {}); require {:?};",
            format!("{}/", root.display()),
            setup_multisite.get(),
            speedyspec_compat::compat_dir()
                .join("meta-query/setup.php")
                .display()
                .to_string()
        );
        php.eval("speedyspec://compat/meta-query-setup", &code)
            .map(|_| ())
            .map_err(|e| e.to_string())
    });
    let (mut steps, mut equal, mut failed) = (0, 0, 0);
    for network in [false, true] {
        multisite.set(network);
        let (catalogue, fixture, _breaks) =
            speedyspec_compat::load_for("meta-query", network).expect("the compat files load");
        for scenario in catalogue
            .scenarios
            .iter()
            .filter(|s| serde_json::to_string(s).is_ok_and(|j| j.contains("compat_get_meta_sql")))
        {
            let expected = fixture
                .results
                .get(&scenario.name)
                .unwrap_or_else(|| panic!("no recording of {}", scenario.name));
            let actual = match runner.run(scenario) {
                Ok(actual) => actual,
                Err(why) => {
                    eprintln!("MISMATCH {}: the runner failed: {why}", scenario.name);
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
                eprintln!("MISMATCH {} step {i} (multisite: {network})", scenario.name);
                eprintln!("  expected: {}", json(&want));
                eprintln!(
                    "  actual:   {}",
                    got.as_ref().map(json).unwrap_or_else(|| "nothing".into())
                );
            }
        }
    }
    println!("get_meta_sql: {equal}/{steps} steps equal");
    if failed > 0 || steps == 0 {
        eprintln!("FAIL: get_meta_sql_replay_matches: {failed} steps differ, {steps} replayed");
        std::process::exit(1);
    }
    println!("ok: get_meta_sql_replay_matches");
}
