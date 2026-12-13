//! WordPress's tests of the plugin functions run with PHPUnit inside the embedded PHP, over the native functions
//! beside the native Hook API, object cache and options API, single site and multisite, each run in a process of its
//! own: the header and path functions' (tests/php/wordpress/plugins, from 7.2-RC2) and the admin's plugin reads'
//! (tests/php/wordpress/admin-plugins: `admin/includesPlugin.php`). A test marked `@group documented-break` must be
//! listed in its area's breaks.json.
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

/// One suite of WordPress's tests: where they are, the PHPUnit configuration and test suite that runs them, the compat
/// area whose breaks.json lists its documented breaks, and the tests it leaves out by name.
struct Suite {
    dir: &'static str,
    config: &'static str,
    testsuite: &'static str,
    area: &'static str,
    exclude_filter: Option<&'static str>,
}

/// The header and path functions' tests.
const HEADERS: Suite = Suite {
    dir: "wordpress/plugins",
    config: "tests/php/phpunit-plugins.xml",
    testsuite: "wordpress-plugins",
    area: "plugin-headers",
    exclude_filter: None,
};

/// Tests of `admin/includesPlugin.php` left out of both runs; they are untested here, not different, so none is a
/// documented break. One reason each:
///
/// - The menu tests (`test_menu_page_url`, `test_wp_admin_page_exists_*`, `test_submenu_*`, `test_position_*`,
///   `test_passing_*`): speedyspec-admin-php's native menu functions and the users area, which this suite does not
///   load.
/// - `test_is_plugin_active_true`, `test_is_plugin_inactive_false`, `test_activate_plugins_single_no_array` and
///   `test_activate_plugins_single_array`: they activate a plugin; activation is ported next (the activation PR),
///   which runs them.
const ADMIN_EXCLUDE_FILTER: &str = "/::(test_menu_page_url|test_wp_admin_page_exists_[a-z_]+|test_submenu_position\
    |test_submenu_helpers_position|test_position_when_parent_slug_child_slug_are_the_same\
    |test_passing_string_as_position_fires_doing_it_wrong_submenu|test_passing_float_as_position_does_not_override_int\
    |test_is_plugin_active_true|test_is_plugin_inactive_false|test_activate_plugins_single_no_array\
    |test_activate_plugins_single_array)( |$)/";

/// The admin's plugin reads' tests.
const ADMIN: Suite = Suite {
    dir: "wordpress/admin-plugins",
    config: "tests/php/phpunit-admin-plugins.xml",
    testsuite: "wordpress-admin-plugins",
    area: "plugins",
    exclude_filter: Some(ADMIN_EXCLUDE_FILTER),
};

/// One run of a suite: single site or multisite, the groups it leaves out, and how many tests it must run at least.
struct Run {
    name: &'static str,
    suite: &'static Suite,
    multisite: bool,
    exclude_groups: &'static [&'static str],
    min_tests: i64,
}

const RUNS: &[Run] = &[
    Run {
        name: "single_site",
        suite: &HEADERS,
        multisite: false,
        exclude_groups: &["documented-break", "ms-required"],
        min_tests: 21,
    },
    Run {
        name: "multisite",
        suite: &HEADERS,
        multisite: true,
        exclude_groups: &["documented-break", "ms-excluded"],
        min_tests: 21,
    },
    Run {
        name: "admin_single_site",
        suite: &ADMIN,
        multisite: false,
        exclude_groups: &["documented-break", "ms-required"],
        min_tests: 17,
    },
    Run {
        name: "admin_multisite",
        suite: &ADMIN,
        multisite: true,
        exclude_groups: &["documented-break", "ms-excluded"],
        min_tests: 17,
    },
];

const RUN_VAR: &str = "SPEEDYSPEC_WORDPRESS_PLUGINS_RUN";

/// Tests of `suite` marked `@group documented-break` that its breaks.json does not list.
fn unlisted_breaks(suite: &Suite) -> Vec<String> {
    let breaks: serde_json::Value = serde_json::from_str(
        &std::fs::read_to_string(root().join(format!("compat/{}/breaks.json", suite.area)))
            .unwrap(),
    )
    .unwrap();
    let listed: Vec<String> = breaks["wordpress_tests"]
        .as_array()
        .map(|tests| {
            tests
                .iter()
                .filter_map(|t| t["test"].as_str().map(str::to_string))
                .collect()
        })
        .unwrap_or_default();
    marked_breaks(suite.dir)
        .into_iter()
        .filter(|t| !listed.contains(t))
        .collect()
}

fn main() {
    let unlisted: Vec<String> = [&HEADERS, &ADMIN]
        .into_iter()
        .flat_map(unlisted_breaks)
        .collect();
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
    if support::mysql("plugins_wordpress").is_none() {
        return;
    }
    let only = std::env::var("SPEEDYSPEC_WORDPRESS_PLUGINS_ONLY").ok();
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
    if !check("wordpress_plugins_runs_pass", failed.is_empty(), &failed) {
        std::process::exit(1);
    }
}

fn run_one(run: &Run, url: &str) {
    let prepared = support::prepared();
    // SAFETY: nothing else runs yet; PHP is not booted and this process has one thread.
    unsafe { std::env::set_var("SPEEDYSPEC_PLUGINS_WP_ROOT", &prepared) };
    let phar = phpunit();
    let php = support::boot(url, true);
    let config = root().join(run.suite.config);
    let junit = Path::new(env!("CARGO_TARGET_TMPDIR"))
        .join(format!("wordpress-plugins-{}.junit.xml", run.name));
    std::fs::remove_file(&junit).ok();
    let mut argv = vec![
        "--configuration".to_string(),
        config.display().to_string(),
        "--testsuite".to_string(),
        run.suite.testsuite.to_string(),
        "--log-junit".to_string(),
        junit.display().to_string(),
    ];
    for group in run.exclude_groups {
        argv.extend(["--exclude-group".to_string(), group.to_string()]);
    }
    if let Some(filter) = run.suite.exclude_filter {
        argv.extend(["--exclude-filter".to_string(), filter.to_string()]);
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
        &format!("wordpress_plugins_{}_tests_pass", run.name),
        matches!(status, Ok(0)) && tests >= run.min_tests && failures == 0 && errors == 0,
        (&status, tests, failures, errors),
    ) {
        std::process::exit(1);
    }
}
