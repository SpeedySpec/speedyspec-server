//! WordPress's own query tests (tests/php/wordpress/query, copied from wordpress-develop at 7.2-RC2) pass on MySQL,
//! run by the pinned PHPUnit inside the embedded PHP: the meta query and date query tests against the native
//! `WP_Meta_Query` and `WP_Date_Query`, and the query parsing and conditionals tests (parseQuery, conditionals,
//! verboseRewriteRules, isTerm, invalidQueries and vars) against the native `WP_Query` and query.php functions the
//! worker declares, visiting URLs (`go_to()`) through the native rewrite API and `class-wp.php` with
//! compat/rewrite/class-wp.patch applied; and the query running tests (results, search, searchColumns, postStatus,
//! stickies, fieldsClause, noFoundRows, cacheResults, commentFeed, commentCount, taxQuery, lazyLoadTermMeta and
//! lazyLoadCommentMeta) against the same natives, with WordPress's own `WP_Tax_Query` behind the query's tax query
//! adapter, over posts and comments WordPress's own writers make; and the loop, postdata, random-content and post
//! query tests (thePost, setupPostdata, generatePostdata, isSitemap, randomContentRedirect,
//! randomContentRedirectHeaders, and post/query, post/getPosts and post/getPages) against the same natives. Tests
//! marked `@group documented-break` are excluded, and each must be listed in compat/meta-query/breaks.json's,
//! compat/date-query/breaks.json's, compat/query-parse/breaks.json's, compat/query-run/breaks.json's,
//! compat/query-loop/breaks.json's or compat/query-functions/breaks.json's `wordpress_tests`.
//!
//! Two runs, each in its own process (PHP boots once per process): single site, and multisite
//! (`WP_TESTS_MULTISITE=1`, `ms-required` included and `ms-excluded` left out).
//!
//! Needs MySQL (`SPEEDYSPEC_TEST_MYSQL_URL`); without it the test reports that it was skipped. The runs use a
//! database of their own (`<database>_query_wordpress`), because compat/metadata/setup.php empties its tables.

mod support;

use std::path::{Path, PathBuf};

use sha2::{Digest, Sha256};
use support::boot_with_meta_and_rewrite;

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

/// `Class::method` of every test in `tests/php/wordpress/query` marked `@group documented-break`.
fn marked_breaks() -> Vec<String> {
    let mut found = Vec::new();
    for entry in std::fs::read_dir(root().join("tests/php/wordpress/query")).unwrap() {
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

/// One PHPUnit run: the groups and tests it leaves out, and how many tests it must at least run (an exit status of 0
/// alone does not show that any test ran).
struct Run {
    name: &'static str,
    multisite: bool,
    exclude_groups: &'static [&'static str],
    min_tests: i64,
}

const RUNS: &[Run] = &[
    Run {
        name: "single_site",
        multisite: false,
        exclude_groups: &["documented-break", "ms-required"],
        min_tests: 1263,
    },
    Run {
        name: "multisite",
        multisite: true,
        exclude_groups: &["documented-break", "ms-excluded"],
        min_tests: 1263,
    },
];

/// How many distinct PHP warnings (location and message) each run raises, all of them the by-reference warning of
/// compat/query-parse/breaks.json's `query-parse:by-reference-hook-callbacks`: a `pre_get_posts` callback declared
/// `function( &$query )` reached through the platform Hook API's `do_action_ref_array()`, whose values carry no PHP
/// reference. Exactly this many, so a Hook API that passes references (none) or a new warning (more) fails the run
/// and the break is revisited.
const BY_REFERENCE_WARNINGS: usize = 4;

/// The tests each run skips, as `Class::method`, exactly: randomContentRedirectHeaders.php's one test, which is
/// `@requires function xdebug_get_headers` (the embedded PHP has no Xdebug; SOURCE records it as a harness limit).
/// `tests` counts skipped tests too, so without this a passing test that turned into a skip (a `markTestSkipped()`
/// path over a function the port fails to declare) would still meet `min_tests`.
const SKIPPED: &[&str] = &[
    "Tests_Query_RandomContentRedirectHeaders::test_random_content_response_is_not_cached_or_indexed",
];

/// The junit log's skipped test cases, as `Class::method`, in log order.
fn skipped_tests(log: &str) -> Vec<String> {
    let attribute = |tag: &str, name: &str| -> Option<String> {
        let marker = format!(" {name}=\"");
        let start = tag.find(&marker)? + marker.len();
        tag[start..].split('"').next().map(str::to_string)
    };
    let mut found = Vec::new();
    let mut rest = log;
    while let Some(at) = rest.find("<testcase ") {
        rest = &rest[at..];
        let tag_end = rest.find('>').map_or(rest.len(), |i| i + 1);
        let tag = &rest[..tag_end];
        // A test that passed is a self-closed `<testcase … />`; one with a body ends at its own `</testcase>`.
        let body_end = if tag.ends_with("/>") {
            tag_end
        } else {
            rest.find("</testcase>")
                .map_or(rest.len(), |i| i + "</testcase>".len())
        };
        if rest[tag_end..body_end].contains("<skipped") {
            found.push(format!(
                "{}::{}",
                attribute(tag, "class").unwrap_or_default(),
                attribute(tag, "name").unwrap_or_default()
            ));
        }
        rest = &rest[body_end..];
    }
    found
}

/// The distinct PHP warnings in a PHPUnit `--log-events-text` log, as `(location, message)`.
fn php_warnings(events: &str) -> std::collections::BTreeSet<(String, String)> {
    let mut found = std::collections::BTreeSet::new();
    let mut lines = events.lines();
    while let Some(line) = lines.next() {
        if let Some(rest) = line.strip_prefix("Test Triggered PHP Warning (") {
            let location = rest.rsplit_once(") in ").map_or("", |(_, at)| at);
            let message = lines.next().unwrap_or_default();
            found.insert((location.to_string(), message.to_string()));
        }
    }
    found
}

/// Which run a child process makes.
const RUN_VAR: &str = "SPEEDYSPEC_WORDPRESS_QUERY_RUN";

fn check(name: &str, ok: bool, detail: impl std::fmt::Debug) {
    if ok {
        println!("ok: {name}");
    } else {
        eprintln!("FAIL: {name}: {detail:?}");
        std::process::exit(1);
    }
}

fn main() {
    let mut listed: Vec<String> = Vec::new();
    for area in [
        "meta-query",
        "date-query",
        "query-parse",
        "query-run",
        "query-loop",
        "query-functions",
    ] {
        let breaks: serde_json::Value = serde_json::from_str(
            &std::fs::read_to_string(root().join(format!("compat/{area}/breaks.json"))).unwrap(),
        )
        .unwrap();
        listed.extend(
            breaks["wordpress_tests"]
                .as_array()
                .map(|tests| {
                    tests
                        .iter()
                        .filter_map(|t| t["test"].as_str().map(str::to_string))
                        .collect::<Vec<_>>()
                })
                .unwrap_or_default(),
        );
    }
    let unlisted: Vec<String> = marked_breaks()
        .into_iter()
        .filter(|t| !listed.contains(t))
        .collect();
    check(
        "documented_breaks_are_listed",
        unlisted.is_empty(),
        &unlisted,
    );

    if let Ok(name) = std::env::var(RUN_VAR) {
        let run = RUNS
            .iter()
            .find(|r| r.name == name)
            .unwrap_or_else(|| panic!("no run named {name}"));
        // The parent made the database and pointed the variable at it.
        let url = std::env::var("SPEEDYSPEC_TEST_MYSQL_URL").expect("the run's database");
        run_one(run, &url);
        return;
    }
    if support::mysql("query_wordpress").is_none() {
        return;
    }
    // SPEEDYSPEC_WORDPRESS_QUERY_ONLY=<name> makes one run.
    let only = std::env::var("SPEEDYSPEC_WORDPRESS_QUERY_ONLY").ok();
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
        let status = child.status().expect("the run starts");
        if !status.success() {
            failed.push(run.name);
        }
    }
    check("wordpress_query_runs_pass", failed.is_empty(), &failed);
}

/// Boots the embedded PHP with the native areas (the rewrite API's among them) and runs one PHPUnit configuration.
fn run_one(run: &Run, url: &str) {
    let release =
        speedyspec_compat::wordpress_release(&speedyspec_compat::area_wordpress("meta-query"))
            .expect("the pinned release");
    // As the runtime prepares it: the options, meta and query areas' preparations, in one copy.
    let out = release.with_file_name("wordpress-query-tests-port");
    speedyspec_wp_options_php::prepare_release(&release, &out).expect("option.php prepares");
    speedyspec_wp_meta_php::prepare_release(&release, &out).expect("meta.php prepares");
    let prepared = speedyspec_wp_query_php::prepare_release(&release, &out)
        .expect("the query classes prepare");
    speedyspec_wp_query_php::check_prepared_release(&prepared)
        .expect("the copy is prepared in order");
    // SAFETY: nothing else runs yet; PHP is not booted and this process has one thread.
    unsafe { std::env::set_var("SPEEDYSPEC_QUERY_WP_ROOT", &prepared) };
    let phar = phpunit();
    let booted = boot_with_meta_and_rewrite(url);
    let config = root().join("tests/php/phpunit-query.xml");
    let junit = Path::new(env!("CARGO_TARGET_TMPDIR"))
        .join(format!("wordpress-query-{}.junit.xml", run.name));
    std::fs::remove_file(&junit).ok();
    let events = Path::new(env!("CARGO_TARGET_TMPDIR"))
        .join(format!("wordpress-query-{}.events.txt", run.name));
    std::fs::remove_file(&events).ok();
    let mut argv = vec![
        "--configuration".to_string(),
        config.display().to_string(),
        "--testsuite".to_string(),
        "wordpress-query".to_string(),
        "--log-junit".to_string(),
        junit.display().to_string(),
        "--log-events-text".to_string(),
        events.display().to_string(),
    ];
    for group in run.exclude_groups {
        argv.extend(["--exclude-group".to_string(), group.to_string()]);
    }
    // SPEEDYSPEC_WORDPRESS_QUERY_FILTER=<pattern> runs only the matching tests (PHPUnit's `--filter`), for working on
    // one suite; the run then fails the test count and warning checks.
    if let Ok(filter) = std::env::var("SPEEDYSPEC_WORDPRESS_QUERY_FILTER") {
        argv.extend(["--filter".to_string(), filter]);
    }
    let status = booted.php.run_file(&phar, &argv);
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
    let warnings = php_warnings(&std::fs::read_to_string(&events).unwrap_or_default());
    let unexpected: Vec<_> = warnings
        .iter()
        .filter(|(location, message)| {
            !location.starts_with("speedyspec://wp-query-class:")
                || !message.ends_with("must be passed by reference, value given")
        })
        .collect();
    check(
        &format!(
            "wordpress_query_{}_warnings_are_the_by_reference_break",
            run.name
        ),
        unexpected.is_empty() && warnings.len() == BY_REFERENCE_WARNINGS,
        (&warnings, BY_REFERENCE_WARNINGS),
    );
    let skips = skipped_tests(&log);
    check(
        &format!("wordpress_query_{}_skips_are_the_harness_limit", run.name),
        skipped == SKIPPED.len() as i64 && skips == SKIPPED,
        (skipped, &skips, SKIPPED),
    );
    check(
        &format!("wordpress_query_{}_tests_pass", run.name),
        matches!(status, Ok(0)) && tests >= run.min_tests && failures == 0 && errors == 0,
        (&status, tests, failures, errors),
    );
}
