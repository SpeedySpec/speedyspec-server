//! WordPress's plugin header and path functions, recorded from 7.2-RC2 (`compat/plugin-headers`, single site and
//! multisite), replayed through the native `get_file_data()`, `_cleanup_header_comment()`, `plugin_basename()`,
//! `wp_register_plugin_realpath()`, `plugin_dir_path()` and `register_*_hook()`. Every recorded step must be equal:
//! the answer, `$wp_plugin_paths` after it, the `_doing_it_wrong()` notices and `uninstall_plugins` updates it
//! caused, and the callbacks the plugin hooks ran.
//!
//! Needs MySQL (`SPEEDYSPEC_TEST_MYSQL_URL`); without it the test reports that it was skipped.

mod support;

use std::cell::Cell;
use std::rc::Rc;

use speedyspec_compat::{ScenarioRunner, StepResult};

fn main() {
    let Some(url) = support::mysql("plugin_headers") else {
        return;
    };
    let php = support::boot(&url, false);
    let root = support::prepared();
    let area = Rc::new(Cell::new("plugin-headers"));
    let multisite = Rc::new(Cell::new(false));
    let mut runner = support::runner(php, root, area.clone(), multisite.clone());
    let only = std::env::var("SPEEDYSPEC_COMPAT_ONLY").ok();
    let mut failed = 0;
    for name in ["plugin-headers"] {
        area.set(name);
        for network in [false, true] {
            multisite.set(network);
            let (catalogue, fixture, breaks) =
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
                    // A documented break (breaks.json): allowed to differ, and reported as such.
                    let allowed = breaks
                        .breaks
                        .iter()
                        .any(|b| b.scenario == scenario.name && b.step.is_none_or(|s| s == i));
                    if allowed {
                        equal += 1;
                        println!(
                            "break {name} {} step {i}: documented in breaks.json",
                            scenario.name
                        );
                        continue;
                    }
                    let want = want.clone();
                    let got = actual.get(i).cloned();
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
        eprintln!("FAIL: plugin_headers_replay_matches: {failed} steps differ");
        std::process::exit(1);
    }
    println!("ok: plugin_headers_replay_matches");
}
