//! WordPress's users suites (tests/php/wordpress/users, from 7.2-RC2) run with PHPUnit inside the embedded PHP, over
//! the native roles, `map_meta_cap()`, `WP_User`, user read, query, write and current-user functions, and the native
//! salts, hashes, nonces and referer checks (auth.php, functions/wpHash.php, pluggable/signatures.php), and the native
//! sessions and sign-in (user/session.php, user/wpAuthenticateSpamCheck.php and auth.php's cookie and sign-in tests),
//! beside the native post, meta, options and taxonomy functions, single site and multisite, each run in a process of
//! its own. The Secrets area runs on memory storage with a fixed test master key (support's `boot_with`), so
//! `wp_salt()` seals the keys it generates. The harness defines no salt constants at all (WordPress's test
//! configuration's `put your unique phrase here` ones are never loaded); compat/users-keys' `keys_default_phrase`
//! scenario covers the default phrase.
//! A test marked `@group documented-break` must be listed in compat/users-capabilities/breaks.json,
//! compat/users-read/breaks.json, compat/users-current/breaks.json, compat/users-query/breaks.json,
//! compat/users-keys/breaks.json, compat/users-write/breaks.json or compat/users-auth/breaks.json. The password area is
//! bound as the worker binds it, so Tests_Auth's bcrypt, phpass and MD5 expectations are documented breaks there.
//!
//! Needs MySQL (`SPEEDYSPEC_TEST_MYSQL_URL`) and fetches the pinned PHPUnit phar once; without MySQL the test reports
//! that it was skipped.

mod support;

use std::path::{Path, PathBuf};

use sha2::{Digest, Sha256};

/// Prints a check's result; true when it passed.
fn check(name: &str, ok: bool, detail: impl std::fmt::Debug) -> bool {
    if ok {
        println!("ok: {name}");
    } else {
        eprintln!("FAIL: {name}: {detail:?}");
    }
    ok
}

fn root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

/// The pinned PHPUnit, fetched once into the cargo target directory and checked by SHA-256 every run.
fn phpunit() -> PathBuf {
    let pin: serde_json::Value = serde_json::from_str(
        &std::fs::read_to_string(root().join("tests/php/phpunit.json")).unwrap(),
    )
    .unwrap();
    let (url, sha256, version) = (
        pin["url"].as_str().unwrap(),
        pin["sha256"].as_str().unwrap(),
        pin["version"].as_str().unwrap(),
    );
    let path = Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("phpunit-{version}.phar"));
    if !path.exists() {
        eprintln!("fetching {url}");
        let bytes = ureq::get(url)
            .call()
            .expect("PHPUnit downloads")
            .into_body()
            .with_config()
            .limit(64 * 1024 * 1024)
            .read_to_vec()
            .expect("PHPUnit downloads");
        std::fs::write(&path, bytes).unwrap();
    }
    let digest = Sha256::digest(std::fs::read(&path).unwrap())
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect::<String>();
    if digest != sha256 {
        std::fs::remove_file(&path).ok();
        panic!("{}: SHA-256 {digest}, pinned {sha256}", path.display());
    }
    path
}

/// `Class::method` of every test directly in `dir` (under tests/php) marked `@group documented-break`.
fn marked_breaks(dir: &str) -> Vec<String> {
    let mut found = Vec::new();
    for entry in std::fs::read_dir(root().join("tests/php").join(dir)).unwrap() {
        let path = entry.unwrap().path();
        if path.extension().is_none_or(|e| e != "php") {
            continue;
        }
        let text = std::fs::read_to_string(path).unwrap();
        let class = text
            .lines()
            .find_map(|l| {
                l.strip_prefix("class ")
                    .map(|rest| rest.split_whitespace().next().unwrap().to_string())
            })
            .unwrap_or_default();
        let mut marked = false;
        for line in text.lines() {
            if line.contains("@group documented-break") {
                marked = true;
            } else if marked && line.trim_start().starts_with("public function ") {
                let name = line.trim_start()["public function ".len()..]
                    .split('(')
                    .next()
                    .unwrap()
                    .trim();
                found.push(format!("{class}::{name}"));
                marked = false;
            }
        }
    }
    found
}

/// One suite of WordPress's tests: where they are, the PHPUnit configuration and test suite that runs them, the area
/// whose breaks.json lists its documented breaks, and the tests it leaves out.
struct Run {
    name: &'static str,
    multisite: bool,
    exclude_groups: &'static [&'static str],
    min_tests: i64,
    /// The skips the run must have, pinned: Tests_User's
    /// `test_default_do_not_propagate_network_user_spam_to_blogs_on_multisite` skips itself on a single site ("This
    /// test is for multisite only.").
    skipped: i64,
}

/// The suite's directory, its config and testsuite, and the compat areas whose breaks.json files list its breaks.
const DIR: &str = "wordpress/users";
const CONFIG: &str = "tests/php/phpunit-users.xml";
const TESTSUITE: &str = "wordpress-users";
const AREAS: &[&str] = &[
    "users-capabilities",
    "users-read",
    "users-current",
    "users-query",
    "users-write",
    "users-keys",
    "users-auth",
];

/// Tests the stub test case cannot run (none so far): a PHPUnit `--exclude-filter` pattern, or empty for none.
const EXCLUDE_FILTER: &str = "";

const RUNS: &[Run] = &[
    Run {
        name: "single_site",
        multisite: false,
        exclude_groups: &["documented-break", "ms-required"],
        min_tests: 1331,
        skipped: 1,
    },
    Run {
        name: "multisite",
        multisite: true,
        exclude_groups: &["documented-break", "ms-excluded"],
        min_tests: 1388,
        skipped: 0,
    },
];

const RUN_VAR: &str = "SPEEDYSPEC_WORDPRESS_USERS_RUN";

fn unlisted_breaks() -> Vec<String> {
    let mut listed: Vec<String> = Vec::new();
    for area in AREAS {
        let breaks: serde_json::Value = serde_json::from_str(
            &std::fs::read_to_string(root().join(format!("compat/{area}/breaks.json"))).unwrap(),
        )
        .unwrap();
        if let Some(tests) = breaks["wordpress_tests"].as_array() {
            listed.extend(
                tests
                    .iter()
                    .filter_map(|t| t["test"].as_str().map(str::to_string)),
            );
        }
    }
    marked_breaks(DIR)
        .into_iter()
        .filter(|t| !listed.contains(t))
        .collect()
}

fn main() {
    let unlisted = unlisted_breaks();
    if !check(
        "documented_breaks_are_listed",
        unlisted.is_empty(),
        &unlisted,
    ) {
        std::process::exit(1);
    }
    if let Ok(name) = std::env::var(RUN_VAR) {
        let run = RUNS
            .iter()
            .find(|r| r.name == name)
            .unwrap_or_else(|| panic!("no run named {name}"));
        let url = std::env::var("SPEEDYSPEC_TEST_MYSQL_URL").expect("the run's database");
        run_one(run, &url);
        return;
    }
    if support::mysql("users_wordpress").is_none() {
        return;
    }
    let only = std::env::var("SPEEDYSPEC_WORDPRESS_USERS_ONLY").ok();
    let exe = std::env::current_exe().expect("the test's own path");
    let mut failed = Vec::new();
    for run in RUNS
        .iter()
        .filter(|r| only.as_ref().is_none_or(|o| o == r.name))
    {
        let mut child = std::process::Command::new(&exe);
        child.env(RUN_VAR, run.name);
        if run.multisite {
            child.env("WP_TESTS_MULTISITE", "1");
        } else {
            child.env_remove("WP_TESTS_MULTISITE");
        }
        if !child.status().expect("the run starts").success() {
            failed.push(run.name);
        }
    }
    if !check("wordpress_users_runs_pass", failed.is_empty(), &failed) {
        std::process::exit(1);
    }
}

fn run_one(run: &Run, url: &str) {
    let prepared = support::prepared();
    // SAFETY: nothing else runs yet; PHP is not booted and this process has one thread.
    unsafe { std::env::set_var("SPEEDYSPEC_USERS_WP_ROOT", &prepared) };
    let phar = phpunit();
    let php = support::boot_with(url, true).php;
    let config = root().join(CONFIG);
    let junit = Path::new(env!("CARGO_TARGET_TMPDIR"))
        .join(format!("wordpress-users-{}.junit.xml", run.name));
    std::fs::remove_file(&junit).ok();
    let mut argv = vec![
        "--configuration".to_string(),
        config.display().to_string(),
        "--testsuite".to_string(),
        TESTSUITE.to_string(),
        "--log-junit".to_string(),
        junit.display().to_string(),
    ];
    if !EXCLUDE_FILTER.is_empty() {
        argv.extend(["--exclude-filter".to_string(), EXCLUDE_FILTER.to_string()]);
    }
    // `SPEEDYSPEC_WORDPRESS_USERS_FILTER` runs only the tests PHPUnit's `--filter` matches, for a closer look.
    if let Ok(filter) = std::env::var("SPEEDYSPEC_WORDPRESS_USERS_FILTER") {
        argv.extend(["--filter".to_string(), filter]);
    }
    for group in run.exclude_groups {
        argv.extend(["--exclude-group".to_string(), group.to_string()]);
    }
    let status = php.run_file(&phar, &argv);
    let log = std::fs::read_to_string(&junit).unwrap_or_default();
    let total = |name: &str| -> i64 {
        let marker = format!("{name}=\"");
        log.find("<testsuite ")
            .and_then(|at| log[at..].find(&marker).map(|i| at + i + marker.len()))
            .and_then(|start| log[start..].split('"').next())
            .and_then(|n| n.parse().ok())
            .unwrap_or(-1)
    };
    let (tests, failures, errors, skipped) = (
        total("tests"),
        total("failures"),
        total("errors"),
        total("skipped"),
    );
    println!(
        "{}: {tests} tests, {failures} failures, {errors} errors, {skipped} skipped",
        run.name
    );
    if !check(
        &format!("wordpress_users_{}_tests_pass", run.name),
        matches!(status, Ok(0))
            && tests >= run.min_tests
            && failures == 0
            && errors == 0
            && skipped == run.skipped,
        (&status, tests, failures, errors, skipped),
    ) {
        std::process::exit(1);
    }
}
