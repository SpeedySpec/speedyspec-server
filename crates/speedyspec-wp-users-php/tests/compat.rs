//! WordPress's roles and capabilities (`compat/users-capabilities`), its user reads (`compat/users-read`) and its
//! current user (`compat/users-current`, whose `xmlrpc` scenario, which defines `XMLRPC_REQUEST`, comes last), its
//! user queries and counts (`compat/users-query`, whose `plugins_loaded` and installing scenarios come last), and its
//! user writes (`compat/users-write`: inserting, updating, deleting, registering and the profile email), and its keys,
//! salts, nonces and referer checks (`compat/users-keys`), recorded from 7.2-RC2 single site and multisite, replayed
//! through the native `WP_Roles`, `WP_Role`, `WP_User`, user, current-user, key and nonce functions. Every recorded step must be equal: the answer, the objects' properties, the stored roles and user
//! meta, the statements `$wpdb` ran, the user cache entries, and every hook and notice in order with its arguments.
//!
//! The areas run on one database (`<database>_users_read`): each scenario's setup drops and makes its own tables, and
//! starts with an empty secrets storage, as WordPress starts with no key rows.
//!
//! A documented break names a whole step or one field of it (`breaks.json`'s `field`): the rest of the step is still
//! compared. A mismatch prints the normalised step only: setup.php reports a key, salt, nonce or HMAC as a
//! placeholder, never as itself.
//!
//! Needs MySQL (`SPEEDYSPEC_TEST_MYSQL_URL`); without it the test reports that it was skipped.

mod support;

use std::cell::Cell;
use std::collections::BTreeMap;
use std::rc::Rc;

use serde_json::Value as Json;
use speedyspec_compat::{ScenarioRunner, StepResult, without_fields};

/// The step with `php_errors` taken out of what it returned.
fn without_php_errors(step: &StepResult) -> StepResult {
    let mut step = step.clone();
    if let Some(Json::Array(entries)) = step.returned.get_mut("array") {
        entries.retain(|entry| entry.get(0).and_then(Json::as_str) != Some("php_errors"));
    }
    step
}

/// The step with the `random_password` filter's entries taken out of its hook `log` (and the rest renumbered): RC2's
/// `wp_generate_password()` fires it for each key it generates, the port draws from `getrandom` and fires none (a
/// documented break). Every other entry of the log is still compared, in order.
fn without_random_password(step: &StepResult) -> StepResult {
    let mut step = step.clone();
    let Some(Json::Array(fields)) = step.returned.get_mut("array") else {
        return step;
    };
    for field in fields.iter_mut() {
        if field.get(0).and_then(Json::as_str) != Some("log") {
            continue;
        }
        let Some(Json::Array(entries)) = field.get_mut(1).and_then(|log| log.get_mut("array"))
        else {
            continue;
        };
        entries.retain(|entry| !is_hook(entry, "random_password"));
        for (i, entry) in entries.iter_mut().enumerate() {
            if let Some(index) = entry.get_mut(0) {
                *index = Json::from(i);
            }
        }
    }
    step
}

/// Whether a `log` entry (`[index, {"array": [["hook", name], ...]}]`) is a call of the hook `name`.
fn is_hook(entry: &Json, name: &str) -> bool {
    entry
        .get(1)
        .and_then(|e| e.get("array"))
        .and_then(Json::as_array)
        .is_some_and(|pairs| {
            pairs.iter().any(|pair| {
                pair.get(0).and_then(Json::as_str) == Some("hook")
                    && pair.get(1).and_then(Json::as_str) == Some(name)
            })
        })
}

/// What the replay compares of a step: without `php_errors`, without the fields `breaks.json` names for it, and for
/// `users-keys`, without `random_password` in its log.
fn compared(area: &str, step: &StepResult, fields: &[&str]) -> StepResult {
    let step = without_php_errors(step);
    let step = if area == "users-keys" {
        without_random_password(&step)
    } else {
        step
    };
    without_fields(&step, fields)
}

/// Whether `wp_salt()` is the area's (keys.php), not pluggable.php's, in a request with users-keys' setup: without it,
/// the replay would pass against WordPress's own copies.
fn keys_are_native(
    runner: &speedyspec_compat::PhpRunner,
    root: &std::path::Path,
    multisite: bool,
) -> bool {
    let php = runner.php();
    php.restart_request().is_ok()
        && php
            .eval(
                "speedyspec://users/keys_setup",
                &support::area_fixture_code("users-keys", root, multisite),
            )
            .is_ok()
        && matches!(
            php.eval(
                "speedyspec://users/keys_native",
                "return (new ReflectionFunction('wp_salt'))->getFileName() === 'speedyspec://wp-users-keys';",
            ),
            Ok(speedyspec_php_ext::Value::Bool(true))
        )
}

fn main() {
    let Some(url) = support::mysql("users_read") else {
        return;
    };
    let booted = support::boot(&url);
    let booted_container = booted.container.clone();
    let multisite = Rc::new(Cell::new(false));
    let area = Rc::new(Cell::new("users-capabilities"));
    let root = support::prepared();
    let mut runner = support::runner(booted.php, root.clone(), multisite.clone(), area.clone());
    let only = std::env::var("SPEEDYSPEC_COMPAT_ONLY").ok();
    let only_area = std::env::var("SPEEDYSPEC_COMPAT_AREA").ok();
    let mut failed = 0;
    for (name, network) in [
        ("users-capabilities", false),
        ("users-capabilities", true),
        ("users-read", false),
        ("users-read", true),
        ("users-current", false),
        ("users-current", true),
        ("users-query", false),
        ("users-query", true),
        ("users-write", false),
        ("users-write", true),
        ("users-keys", false),
        ("users-keys", true),
    ] {
        if only_area.as_ref().is_some_and(|a| a != name) {
            continue;
        }
        area.set(name);
        multisite.set(network);
        let (catalogue, fixture, breaks) =
            speedyspec_compat::load_for(name, network).expect("the compat files load");
        if name == "users-keys" && !keys_are_native(&runner, &root, network) {
            eprintln!(
                "FAIL: {name}: wp_salt() is not the area's: the replay would run pluggable.php's"
            );
            failed += 1;
            continue;
        }
        let (mut steps, mut equal, mut field_breaks) = (0, 0, BTreeMap::<String, usize>::new());
        for scenario in catalogue
            .scenarios
            .iter()
            .filter(|s| only.as_ref().is_none_or(|o| *o == s.name))
        {
            let expected = fixture
                .results
                .get(&scenario.name)
                .unwrap_or_else(|| panic!("{name}: no recording of {}", scenario.name));
            support::fresh_secrets(&booted_container);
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
                if breaks.allows_step(&scenario.name, i) {
                    equal += 1;
                    println!(
                        "break {name} {} step {i}: documented in breaks.json",
                        scenario.name
                    );
                    continue;
                }
                let fields = breaks.fields(&scenario.name, i);
                for field in &fields {
                    *field_breaks.entry((*field).to_owned()).or_default() += 1;
                }
                let want = compared(name, want, &fields);
                let got = actual.get(i).map(|step| compared(name, step, &fields));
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
            "{name} ({}): {equal}/{steps} steps equal, field breaks used: {field_breaks:?}",
            if network { "multisite" } else { "single site" }
        );
    }
    if failed > 0 {
        eprintln!("FAIL: users_replay_matches: {failed} steps differ");
        std::process::exit(1);
    }
    println!("ok: users_replay_matches");
}
