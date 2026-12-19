//! WordPress's own translation tests (`tests/php/wordpress/l10n`: 7.1.5's, copied from wordpress-develop at tag
//! 7.1.5, and 7.2-RC2's text domain loading tests, with RC2's `tests/phpunit/tests/l10n.php` as
//! `tests/php/wordpress/Tests_L10n.php`) pass against the native translation functions, run by the pinned PHPUnit
//! inside the embedded PHP; the bootstrap refuses to run unless the loading functions and `WP_Textdomain_Registry` are
//! the native ones. Tests marked `@group documented-break` are excluded, and each must be listed in
//! compat/i18n/breaks.json or compat/i18n-loading/breaks.json.

use std::path::{Path, PathBuf};
use std::rc::Rc;

use sha2::{Digest, Sha256};
use speedyspec_container::Container;
use speedyspec_hooks_memory::MemoryHooks;
use speedyspec_php::{BootOptions, NativeArea, Php};
use speedyspec_php_ext::twins_area;
use speedyspec_wp_hooks_memory::MemoryHookStore;
use speedyspec_wp_hooks_php::WpHooksArea;
use speedyspec_wp_i18n_php::{I18nArea, prepare_release};
use speedyspec_wp_utf8_php::Utf8Area;

fn check(name: &str, ok: bool, detail: impl std::fmt::Debug) {
    if ok {
        println!("ok: {name}");
    } else {
        eprintln!("FAIL: {name}: {detail:?}");
        std::process::exit(1);
    }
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

/// Tests left out because they need code no area loads here; they are untested, not different, so none is a
/// documented break. One reason each:
///
/// - `Tests_L10n::test_length_of_*` (the excerpt, RSS excerpt, dashboard draft and comment excerpt tests): posts,
///   comments and their template functions (`the_excerpt()`, `wp_dashboard_recent_drafts()`, `get_comment_excerpt()`)
///   and the database they read; none is loaded by this suite.
///
/// The eleven are named exactly and the pattern is anchored, so a new test with the same prefix still runs.
const EXCLUDED: [&str; 11] = [
    "test_length_of_excerpt_should_be_counted_by_words",
    "test_length_of_excerpt_should_be_counted_by_chars",
    "test_length_of_excerpt_should_be_counted_by_chars_in_japanese",
    "test_length_of_excerpt_rss_should_be_counted_by_words",
    "test_length_of_excerpt_rss_should_be_counted_by_chars",
    "test_length_of_draft_should_be_counted_by_words",
    "test_length_of_draft_should_be_counted_by_chars",
    "test_length_of_draft_should_be_counted_by_chars_in_japanese",
    "test_length_of_comment_excerpt_should_be_counted_by_words",
    "test_length_of_comment_excerpt_should_be_counted_by_chars",
    "test_length_of_comment_excerpt_should_be_counted_by_chars_in_Japanese",
];

/// PHPUnit's `--exclude-filter` for [`EXCLUDED`]: `Tests_L10n::` and one of the names, the whole test name.
fn exclude_filter() -> String {
    format!("/^Tests_L10n::(?:{})$/", EXCLUDED.join("|"))
}

/// The copied test files.
fn copied_tests() -> Vec<PathBuf> {
    let mut files: Vec<PathBuf> = std::fs::read_dir(root().join("tests/php/wordpress/l10n"))
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .collect();
    files.push(root().join("tests/php/wordpress/Tests_L10n.php"));
    files
}

/// `Class::method` of every test marked `@group documented-break` in the copied tests.
fn marked_breaks() -> Vec<String> {
    let mut found = Vec::new();
    for path in copied_tests() {
        let text = std::fs::read_to_string(path).unwrap();
        let class = text
            .lines()
            .find_map(|l| {
                l.strip_prefix("class ")
                    .map(|r| r.split_whitespace().next().unwrap().to_string())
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

fn main() {
    let mut listed: Vec<String> = Vec::new();
    for area in ["i18n", "i18n-loading"] {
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
    let unlisted: Vec<String> = marked_breaks()
        .into_iter()
        .filter(|t| !listed.contains(t))
        .collect();
    check(
        "documented_breaks_are_listed",
        unlisted.is_empty(),
        &unlisted,
    );

    let release = speedyspec_compat::wordpress_release(&speedyspec_compat::pinned_wordpress())
        .expect("the pinned release");
    let prepared = prepare_release(&release, &release.with_file_name("wordpress-i18n-port"))
        .expect("release prepared");
    // SAFETY: set before PHP boots, while this process has one thread.
    unsafe { std::env::set_var("SPEEDYSPEC_I18N_WP_ROOT", &prepared) };

    let phar = phpunit();
    let container = Rc::new(Container::new());
    let hooks = WpHooksArea::new(container.clone(), Rc::new(MemoryHookStore::new())).with_testing();
    let i18n = I18nArea::new(container, hooks.api());
    let areas: Vec<Rc<dyn NativeArea>> = vec![
        twins_area(),
        Rc::new(hooks),
        Rc::new(Utf8Area),
        Rc::new(i18n),
    ];
    let php = Php::boot(BootOptions {
        hooks: Rc::new(MemoryHooks::new()),
        preload: &[],
        areas,
        strip_native_under: Vec::new(),
    })
    .expect("PHP boots");
    let config = root().join("tests/php/phpunit-i18n.xml");
    let junit = Path::new(env!("CARGO_TARGET_TMPDIR")).join("wordpress-i18n.junit.xml");
    std::fs::remove_file(&junit).ok();
    let argv = vec![
        "--configuration".to_string(),
        config.display().to_string(),
        "--log-junit".to_string(),
        junit.display().to_string(),
        "--exclude-filter".to_string(),
        exclude_filter(),
    ];
    let status = php.run_file(&phar, &argv);
    // The suite's own totals: an exit status of 0 alone does not show that any test ran.
    let log = std::fs::read_to_string(&junit).unwrap_or_default();
    let total = |name: &str| -> i64 {
        let marker = format!("{name}=\"");
        log.find("<testsuite ")
            .and_then(|at| log[at..].find(&marker).map(|i| at + i + marker.len()))
            .and_then(|start| log[start..].split('"').next())
            .and_then(|n| n.parse().ok())
            .unwrap_or(-1)
    };
    let (tests, failures, errors) = (total("tests"), total("failures"), total("errors"));
    check(
        "wordpress_i18n_tests_pass",
        matches!(status, Ok(0)) && tests >= 250 && failures == 0 && errors == 0,
        (&status, tests, failures, errors),
    );
}
