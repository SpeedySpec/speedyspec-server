//! WordPress's `get_meta_sql()`, recorded on MySQL (the `compat_get_meta_sql` scenarios of `compat/meta-query`, single
//! site and multisite), replayed through the native function: the meta port's shim builds the native `WP_Meta_Query`
//! of this crate, so the meta and query areas are both booted, over a release prepared by the options, meta and query
//! ports. Every step must equal the recording in all but `php_errors` (the engine's own warnings).
//!
//! The replay lives here, not in `speedyspec-wp-meta-php`, so the meta crate does not dev-depend on this one: the
//! two together would make a dependency cycle, which stops release-please's cargo-workspace plugin.
//!
//! Needs MySQL (`SPEEDYSPEC_TEST_MYSQL_URL`); without it the test reports that it was skipped.

mod support;

use std::cell::Cell;
use std::rc::Rc;

use serde_json::Value as Json;
use speedyspec_compat::{ScenarioRunner, StepResult, wordpress_release};

/// The step with `php_errors` taken out of what it returned.
fn without_php_errors(step: &StepResult) -> StepResult {
    let mut step = step.clone();
    if let Some(Json::Array(entries)) = step.returned.get_mut("array") {
        entries.retain(|entry| entry.get(0).and_then(Json::as_str) != Some("php_errors"));
    }
    step
}

fn main() {
    let Some(url) = support::mysql("get_meta_sql") else {
        return;
    };
    let release = wordpress_release(&speedyspec_compat::area_wordpress("meta-query"))
        .expect("the pinned release");
    let out = release.with_file_name("wordpress-meta-query-port");
    speedyspec_wp_options_php::prepare_release(&release, &out).expect("option.php prepares");
    speedyspec_wp_meta_php::prepare_release(&release, &out).expect("meta.php prepares");
    let root = speedyspec_wp_query_php::prepare_release(&release, &out)
        .expect("the query classes prepare");
    let booted = support::boot_with_meta(&url);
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
