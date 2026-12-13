//! WordPress's roles and capabilities (`compat/users-capabilities`), its user reads (`compat/users-read`) and its
//! current user (`compat/users-current`, whose `xmlrpc` scenario, which defines `XMLRPC_REQUEST`, comes last), its
//! user queries and counts (`compat/users-query`, whose `plugins_loaded` and installing scenarios come last), and its
//! user writes (`compat/users-write`: inserting, updating, deleting, registering and the profile email), its keys,
//! salts, nonces and referer checks (`compat/users-keys`), and its sessions and sign-in (`compat/users-auth`: the auth
//! cookies, `wp_signon()`, `wp_logout()`, `auth_redirect()`, the session tokens and the cookie constants), recorded
//! from 7.2-RC2 single site and multisite, replayed through the native `WP_Roles`, `WP_Role`, `WP_User`, user,
//! current-user, key, nonce, session and sign-in functions. Every recorded step must be equal: the answer, the objects' properties, the stored roles and user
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

/// The step with the `random_password` filter's entries taken out of its hook `log` (and the rest renumbered). In
/// `users-keys`, RC2's `wp_generate_password()` fires it for each key it generates, and the port draws from
/// `getrandom` and fires none (a documented break). In `users-auth` it fires only inside `WP_Session_Tokens::create()`
/// (`wp_generate_password( 43, false, false )`), whose answer is the session token: the recording reports it as a
/// placeholder, the port's password area as its own draw, so the entry is left out of both. Every other entry of the
/// log is still compared, in order.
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

/// The step with the password area's default algorithm read as RC2's in its hook `log`: the first argument of
/// `wp_hash_password_algorithm` and the second of `wp_hash_password_options`. SpeedySpec's password area defaults to
/// `argon2id` on purpose (speedyspec-wp-password-php); RC2 passes `'2y'` (`PASSWORD_BCRYPT`). Each filter still has to
/// fire, at the same place in the log, with the rest of its arguments as RC2's.
fn with_rc2_algorithm(step: &StepResult) -> StepResult {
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
        for entry in entries.iter_mut() {
            let position = if is_hook(entry, "wp_hash_password_algorithm") {
                0
            } else if is_hook(entry, "wp_hash_password_options") {
                1
            } else {
                continue;
            };
            let Some(Json::Array(pairs)) = entry.get_mut(1).and_then(|e| e.get_mut("array")) else {
                continue;
            };
            for pair in pairs.iter_mut() {
                if pair.get(0).and_then(Json::as_str) != Some("args") {
                    continue;
                }
                let Some(Json::Array(args)) = pair.get_mut(1).and_then(|a| a.get_mut("array"))
                else {
                    continue;
                };
                if let Some(value) = args.get_mut(position).and_then(|arg| arg.get_mut(1))
                    && value.as_str() == Some("argon2id")
                {
                    *value = Json::from("2y");
                }
            }
        }
    }
    step
}

/// `text` with the tail of each argon2id hash the recording's redaction left folded into its `{hash}`. users-write's
/// setup.php redacts a hash up to the first comma, which suits RC2's `$wp$2y$` hashes; the password area stores argon2id
/// by default (on purpose), whose PHC string (`$argon2id$v=19$m=65536,t=4,p=1$<salt>$<digest>`) has commas in its
/// parameters, so `,t=4,p=1$<salt>$<digest>` would be left after the placeholder. Nothing of a hash is compared.
fn argon2_tail_folded(text: &str) -> String {
    const PLACEHOLDER: &str = "{hash}";
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(at) = rest.find(PLACEHOLDER) {
        out.push_str(&rest[..at + PLACEHOLDER.len()]);
        rest = &rest[at + PLACEHOLDER.len()..];
        if let Some(tail) = argon2_tail(rest) {
            rest = &rest[tail..];
        }
    }
    out.push_str(rest);
    out
}

/// The length of `,t=<n>,p=<n>$<salt>$<digest>` at the start of `text`, if it starts with one.
fn argon2_tail(text: &str) -> Option<usize> {
    let bytes = text.as_bytes();
    let mut i = 0;
    for (prefix, then) in [(&b",t="[..], b','), (&b"p="[..], b'$')] {
        if !bytes[i..].starts_with(prefix) {
            return None;
        }
        i += prefix.len();
        let digits = bytes[i..].iter().take_while(|b| b.is_ascii_digit()).count();
        if digits == 0 || bytes.get(i + digits) != Some(&then) {
            return None;
        }
        i += digits + 1;
    }
    for last in [false, true] {
        let run = bytes[i..]
            .iter()
            .take_while(|b| b.is_ascii_alphanumeric() || **b == b'+' || **b == b'/')
            .count();
        if run == 0 {
            return None;
        }
        i += run;
        if !last {
            if bytes.get(i) != Some(&b'$') {
                return None;
            }
            i += 1;
        }
    }
    Some(i)
}

/// Every string of `value` with [`argon2_tail_folded`] applied.
fn fold_argon2_tails(value: &mut Json) {
    match value {
        Json::String(text) if text.contains("{hash},t=") => *text = argon2_tail_folded(text),
        Json::Array(items) => items.iter_mut().for_each(fold_argon2_tails),
        Json::Object(map) => map.values_mut().for_each(fold_argon2_tails),
        _ => {}
    }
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
/// `users-keys` and `users-auth`, without `random_password` in its log; for `users-auth`, with the password area's
/// default algorithm read as RC2's ([`with_rc2_algorithm`]); for `users-write`, with each argon2id hash wholly redacted
/// ([`argon2_tail_folded`]).
fn compared(area: &str, step: &StepResult, fields: &[&str]) -> StepResult {
    let step = without_php_errors(step);
    let step = if area == "users-keys" || area == "users-auth" {
        without_random_password(&step)
    } else {
        step
    };
    let mut step = if area == "users-auth" {
        with_rc2_algorithm(&step)
    } else {
        step
    };
    if area == "users-write" {
        fold_argon2_tails(&mut step.returned);
    }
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

/// Whether `wp_signon()`, `wp_validate_auth_cookie()` and `WP_Session_Tokens` are the area's (auth.php and
/// sessions.php), not user.php's, pluggable.php's and class-wp-session-tokens.php's, in a request with users-auth's
/// setup: without them, the replay would pass against WordPress's own code.
fn auth_is_native(
    runner: &speedyspec_compat::PhpRunner,
    root: &std::path::Path,
    multisite: bool,
) -> bool {
    let php = runner.php();
    php.restart_request().is_ok()
        && php
            .eval(
                "speedyspec://users/auth_setup",
                &support::area_fixture_code("users-auth", root, multisite),
            )
            .is_ok()
        && matches!(
            php.eval(
                "speedyspec://users/auth_native",
                "return (new ReflectionFunction('wp_signon'))->getFileName() === 'speedyspec://wp-users-auth' \
                 && (new ReflectionFunction('wp_validate_auth_cookie'))->getFileName() === 'speedyspec://wp-users-auth' \
                 && (new ReflectionClass('WP_Session_Tokens'))->getFileName() === 'speedyspec://wp-users-sessions';",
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
        ("users-auth", false),
        ("users-auth", true),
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
        if name == "users-auth" && !auth_is_native(&runner, &root, network) {
            eprintln!(
                "FAIL: {name}: wp_signon() is not the area's: the replay would run WordPress's own sign-in"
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
