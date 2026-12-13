//! The main query, native against stock WordPress 7.2-RC2, in the embedded PHP over one MySQL database.
//!
//! - native: the worker's own areas, `WP_Query`, query.php and the `get_posts()` family declared over the natives
//!   (the test support's `boot`), with the native Hook API, `wpdb`, object cache and options API beside them, over
//!   the prepared release;
//! - stock: RC2's own `class-wp-query.php`, `query.php`, `post.php`, hooks, `wpdb` and object cache from the
//!   unprepared release, in the same embedded PHP booted with no native areas.
//!
//! Both load compat/query-run/setup.php (WordPress's files, the taxonomies and post types), then this bench's own
//! seed replaces the posts and terms: 200 published posts, `post-1` … `post-200`, one minute apart, in 4 categories
//! (`news`, `sports`, `tech`, `life`, by `(ID - 1) % 4`), no sticky posts, `posts_per_page` 10.
//!
//! PHP boots once per process, so each side runs in its own process: with `SPEEDYSPEC_BENCH_SIDE` unset this binary
//! starts itself once for `native` and once for `stock`; with it set it benchmarks that side. Both write to
//! criterion's usual directory, under `<case>/<side>`.
//!
//! Each case is the main query as `WP::query_posts()` runs it, `$wp_the_query->query( $vars )` on a new `WP_Query`
//! that is also the global `$wp_query`, with the vars `WP::parse_request()` gives (`new WP_Query( $vars )` would run
//! nothing for `home`: the constructor queries only non-empty vars), then the full loop
//! (`while ( have_posts() ) { the_post(); }`): `home` (`array()`), `category`
//! (`array( 'category_name' => 'news' )`) and `single` (`array( 'name' => 'post-17' )`). Each runs cold
//! (`wp_cache_flush()` before each run, the flush not timed) and warm (the query cache and the post caches primed).
//! The loops run inside PHP and PHP times them (`hrtime`), so nothing of the Rust-to-PHP call is measured.
//!
//! With the `test-hooks` feature the native side also prints, per case, how often one run reads and writes the
//! `WP_Query` object's state (`property_reads_are_counted`'s counter, `sync_counts()`), and it turns the feature's
//! name logs off before anything is timed (`log_names( false )`), so they do not grow inside a timed run. Both sides
//! print the statements one run issues (`$wpdb->num_queries`), and each must issue the count [`CASES`] pins, so the
//! two sides run the same SQL.
//!
//! Needs MySQL: `SPEEDYSPEC_TEST_MYSQL_URL=mysql://user@host:port/` plus a database name; the bench uses
//! `<database>_query_bench`, made when missing, whose tables the seed empties.

#[path = "../tests/support/mod.rs"]
mod support;

use std::path::Path;
use std::process::Command;
use std::rc::Rc;
use std::time::Duration;

use criterion::Criterion;
use speedyspec_hooks_memory::MemoryHooks;
use speedyspec_php::{BootOptions, Php};
use speedyspec_php_ext::Value;

/// The seed and the functions the cases call; the loops are in PHP, and each timing function returns the
/// nanoseconds the timed work took.
const FUNCTIONS: &str = r#"
function bench_seed() {
    global $wpdb;
    foreach (array('wp_posts', 'wp_postmeta', 'wp_terms', 'wp_term_taxonomy', 'wp_term_relationships',
        'wp_termmeta', 'wp_comments', 'wp_commentmeta') as $table) {
        $wpdb->query("TRUNCATE TABLE $table");
    }
    $categories = array(1 => 'news', 2 => 'sports', 3 => 'tech', 4 => 'life');
    foreach ($categories as $id => $slug) {
        $wpdb->insert('wp_terms', array('term_id' => $id, 'name' => ucfirst($slug), 'slug' => $slug));
        $wpdb->insert('wp_term_taxonomy', array(
            'term_taxonomy_id' => $id, 'term_id' => $id, 'taxonomy' => 'category', 'description' => '',
            'parent' => 0, 'count' => 50,
        ));
    }
    for ($id = 1; $id <= 200; $id++) {
        $date = compat_run_date(10 + $id);
        $wpdb->insert('wp_posts', compat_run_post_row($id, 'post', 'publish', 1, 0, array(
            'post_date' => $date, 'post_date_gmt' => $date, 'post_modified' => $date, 'post_modified_gmt' => $date,
            'post_content' => str_repeat("Paragraph of post $id. ", 40),
        )));
        $wpdb->insert('wp_term_relationships', array('object_id' => $id, 'term_taxonomy_id' => ($id - 1) % 4 + 1));
    }
    update_option('sticky_posts', array());
    update_option('posts_per_page', '10');
    wp_cache_flush();
    return true;
}
function bench_vars($case) {
    switch ($case) {
        case 'home': return array();
        case 'category': return array('category_name' => 'news');
        case 'single': return array('name' => 'post-17');
    }
    throw new InvalidArgumentException($case);
}
function bench_main_query($vars) {
    $GLOBALS['wp_the_query'] = $GLOBALS['wp_query'] = new WP_Query();
    $GLOBALS['wp_query']->query($vars);
}
function bench_run($vars) {
    bench_main_query($vars);
    while (have_posts()) { the_post(); }
}
function bench_warm($case, $n) {
    $vars = bench_vars($case);
    bench_run($vars);
    $start = hrtime(true);
    for ($i = 0; $i < $n; $i++) { bench_run($vars); }
    return hrtime(true) - $start;
}
function bench_cold($case, $n) {
    $vars = bench_vars($case);
    $total = 0;
    for ($i = 0; $i < $n; $i++) {
        wp_cache_flush();
        $start = hrtime(true);
        bench_run($vars);
        $total += hrtime(true) - $start;
    }
    return $total;
}
/** Readies one untimed run: the cache flushed (cold) or primed by a run before (warm). */
function bench_ready($case, $cold) {
    if ($cold) { wp_cache_flush(); } else { bench_run(bench_vars($case)); }
    $GLOBALS['bench_queries'] = $GLOBALS['wpdb']->num_queries;
    return true;
}
/** One run after bench_ready(): `<IDs the loop set up, in order>;<statements issued>;<notices and PHP errors>`. */
function bench_once($case) {
    bench_main_query(bench_vars($case));
    $ids = array();
    while (have_posts()) { the_post(); $ids[] = $GLOBALS['post']->ID; }
    return implode(',', $ids) . ';' . ($GLOBALS['wpdb']->num_queries - $GLOBALS['bench_queries']) . ';'
        . (count($GLOBALS['compat_notices']) + count($GLOBALS['compat_php_errors']));
}
return true;
"#;

/// The statements one run of each case issues on either side (Task 14's table): a cold run reads the options, the
/// request and the posts; a warm one is answered from the caches.
const COLD_HOME: u32 = 9;
const WARM_HOME: u32 = 0;
const COLD_CATEGORY: u32 = 16;
const WARM_CATEGORY: u32 = 0;
const COLD_SINGLE: u32 = 7;
const WARM_SINGLE: u32 = 0;

/// The cases: the IDs each one's loop must set up, and the statements one cold and one warm run issue, on both
/// sides.
const CASES: [(&str, &str, u32, u32); 3] = [
    (
        "home",
        "200,199,198,197,196,195,194,193,192,191",
        COLD_HOME,
        WARM_HOME,
    ),
    (
        "category",
        "197,193,189,185,181,177,173,169,165,161",
        COLD_CATEGORY,
        WARM_CATEGORY,
    ),
    ("single", "17", COLD_SINGLE, WARM_SINGLE),
];

fn boot(side: &str) -> Php {
    let Some(url) = support::mysql("query_bench") else {
        eprintln!("needs SPEEDYSPEC_TEST_MYSQL_URL");
        std::process::exit(2);
    };
    let (php, setup) = if side == "native" {
        let root = support::prepared();
        let booted = support::boot(&url);
        (booted.php, support::setup_code("query-run", &root, false))
    } else {
        let php = Php::boot(BootOptions {
            hooks: Rc::new(MemoryHooks::new()),
            preload: &[],
            areas: vec![],
            strip_native_under: Vec::new(),
        })
        .expect("PHP boots");
        let setup = format!(
            "define('SPEEDYSPEC_COMPAT_WP_ROOT', {}); define('SPEEDYSPEC_COMPAT_PORT', false); \
             define('SPEEDYSPEC_COMPAT_MULTISITE', false); require {};",
            support::literal(&format!("{}/", support::release().display())),
            support::literal(
                &speedyspec_compat::compat_dir()
                    .join("query-run/setup.php")
                    .display()
                    .to_string()
            )
        );
        (php, setup)
    };
    php.eval("speedyspec://bench/setup", &format!("{setup} return true;"))
        .expect("WordPress loads");
    php.eval("speedyspec://bench/functions", FUNCTIONS)
        .expect("the bench functions define");
    let seeded = php.eval("speedyspec://bench/seed", "return bench_seed();");
    assert!(
        matches!(seeded, Ok(Value::Bool(true))),
        "{side}: {seeded:?}"
    );
    // Both sides must answer the same before anything is timed; each case's counts are printed.
    for (case, ids, cold_statements, warm_statements) in CASES {
        for cold in [true, false] {
            let temperature = if cold { "cold" } else { "warm" };
            let ready = php.call(
                &Value::Str("bench_ready".into()),
                &[Value::Str(case.into()), Value::Bool(cold)],
            );
            assert!(matches!(ready, Ok(Value::Bool(true))), "{side}: {ready:?}");
            let before = counts();
            let once = php
                .call(&Value::Str("bench_once".into()), &[Value::Str(case.into())])
                .expect("the case runs");
            let after = counts();
            let once = match once {
                Value::Str(text) => text,
                other => panic!("{side} {case}: {other:?}"),
            };
            let parts: Vec<&str> = once.split(';').collect();
            assert_eq!(parts[0], ids, "{side} {case}_{temperature}: {once}");
            assert_eq!(parts[2], "0", "{side} {case}_{temperature}: notices");
            let queries = parts[1];
            // Stock runs no native, so it has no state to count.
            let state = match (before, after) {
                (Some(b), Some(a)) if side == "native" => {
                    format!("reads {} writes {}", a.0 - b.0, a.1 - b.1)
                }
                _ => "reads - writes -".to_owned(),
            };
            println!("main_query {side} {case}_{temperature}: {state}, {queries} statements");
            let expected = if cold {
                cold_statements
            } else {
                warm_statements
            };
            assert_eq!(
                queries,
                expected.to_string(),
                "{side} {case}_{temperature}: the statements one run issues"
            );
        }
    }
    quiet_logs();
    php
}

/// The state reads and writes of a `WP_Query` so far in this thread (`test-hooks` only).
fn counts() -> Option<(u64, u64)> {
    #[cfg(feature = "test-hooks")]
    return Some(speedyspec_wp_query_php::sync_counts());
    #[cfg(not(feature = "test-hooks"))]
    None
}

/// Turns the `test-hooks` feature's logs of names read, written and called off and empties them: they would grow
/// with every timed run.
fn quiet_logs() {
    #[cfg(feature = "test-hooks")]
    {
        speedyspec_wp_query_php::log_names(false);
        let _ = speedyspec_wp_query_php::field_names();
        let _ = speedyspec_wp_query_php::php_calls();
    }
}

fn timed(php: &Php, function: &str, case: &str, n: u64) -> Duration {
    let ran = php.call(
        &Value::Str(function.into()),
        &[Value::Str(case.into()), Value::Int(n as i64)],
    );
    match ran {
        Ok(Value::Int(ns)) => Duration::from_nanos(ns as u64),
        other => panic!("{function} {case}: {other:?}"),
    }
}

fn run(side: &str) {
    let php = boot(side);
    let mut c = Criterion::default()
        .measurement_time(Duration::from_secs(8))
        .configure_from_args();
    for (case, ..) in CASES {
        for (temperature, function) in [("cold", "bench_cold"), ("warm", "bench_warm")] {
            let mut group = c.benchmark_group(format!("{case}_{temperature}"));
            group.bench_function(side, |b| b.iter_custom(|n| timed(&php, function, case, n)));
            group.finish();
        }
    }
    c.final_summary();
}

fn main() {
    if let Ok(side) = std::env::var("SPEEDYSPEC_BENCH_SIDE") {
        return run(&side);
    }
    let exe = std::env::current_exe().expect("the bench binary's path");
    let args: Vec<String> = std::env::args().skip(1).collect();
    for side in ["native", "stock"] {
        let status = Command::new(Path::new(&exe))
            .args(&args)
            .env("SPEEDYSPEC_BENCH_SIDE", side)
            .status()
            .expect("the bench runs");
        assert!(status.success(), "{side} failed");
    }
}
