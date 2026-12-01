//! posts-php with query-php's native `PostQuery` bound at [`POST_QUERY`] (decision 1's Composition Root): posts'
//! areas and `QueryArea` booted together over a release prepared by posts-php and then query-php, and
//! `QueryArea::post_query()` bound where posts asks for a `PostQuery`.
//!
//! - `compat/posts-write` and `compat/posts-read` replay in full, single site and multisite, equal to their
//!   recordings: the posts suites stay green with the native binding. PHP boots once per process and the two replays
//!   boot differently (the writers with the native options area, the readers with option.php's own), so the read
//!   replay runs in a child process of this same binary (`SPEEDYSPEC_POSTS_NATIVE_QUERY_PASS=read`).
//! - `binding_is_one_instance`: `POST_QUERY` and query-php's `STICKY_POSTS` resolve to the very instance
//!   `post_query()` handed out.
//! - `trashed_suffix_through_native_query`: `wp_insert_post()` of a slug a trashed post holds looks the trashed post
//!   up through the native `WP_Query` (the declared class), counted: one query, made by the binding in Rust (no PHP
//!   `get_posts()` frame), and the trashed post takes the `__trashed` suffix.
//! - `throwing_pre_get_posts_in_trashed_suffix_lookup`: a `pre_get_posts` callback that throws inside that lookup
//!   surfaces from `wp_insert_post()` as the same object, and nothing stays kept: the next native query,
//!   `get_posts()` and `wp_insert_post()` answer normally.
//!
//! Needs MySQL (`SPEEDYSPEC_TEST_MYSQL_URL`); without it the test reports that it was skipped. Each pass has a
//! database of its own (`<database>_posts_native_write`, `<database>_posts_native_read`), because the setups empty
//! every table they seed.

mod support;

use std::cell::Cell;
use std::rc::Rc;

use speedyspec_compat::{PhpRunner, replay_with};
use speedyspec_wp_posts_contracts::PostQuery;
use speedyspec_wp_posts_php::{
    POST_QUERY, posts_read_scenario_runner, posts_write_scenario_runner,
};
use support::{check, yes};

/// The variable that makes a test process the read pass.
const PASS: &str = "SPEEDYSPEC_POSTS_NATIVE_QUERY_PASS";

fn main() {
    // The child derives its own database from the URL as given, not from this process's.
    let given = std::env::var_os("SPEEDYSPEC_TEST_MYSQL_URL");
    if std::env::var(PASS).as_deref() == Ok("read") {
        if !read_pass() {
            std::process::exit(1);
        }
        return;
    }
    let Some(ok) = write_pass() else {
        return;
    };
    let mut read = std::process::Command::new(std::env::current_exe().expect("the test binary"));
    read.env(PASS, "read");
    if let Some(given) = given {
        read.env("SPEEDYSPEC_TEST_MYSQL_URL", given);
    }
    let read = read.status().expect("the read pass runs");
    if !ok || !read.success() {
        std::process::exit(1);
    }
}

/// The posts-write replay and the binding's checks; `None` without MySQL.
fn write_pass() -> Option<bool> {
    let url = support::mysql("posts_native_write")?;
    let (_release, root) = support::prepared_with_query("posts-native-query-write", true);
    let (php, container, bound) = support::boot_with_native_query(&url, true);
    let mut ok = true;

    let same = |port: Result<Rc<dyn PostQuery>, _>| {
        port.is_ok_and(|p: Rc<dyn PostQuery>| std::ptr::addr_eq(Rc::as_ptr(&p), Rc::as_ptr(&bound)))
    };
    ok &= check(
        "binding_is_one_instance",
        same(container.make_port::<dyn PostQuery>(POST_QUERY))
            && same(container.make_port::<dyn PostQuery>(speedyspec_wp_query_php::STICKY_POSTS)),
        "POST_QUERY and STICKY_POSTS resolve to post_query()'s instance",
    );

    let setup = support::write_setup_code(&root);
    ok &= yes(
        &php,
        &setup,
        "trashed_suffix_through_native_query",
        r#"global $wpdb;
        $trashed = wp_insert_post(array('post_title' => 'Native slug', 'post_name' => 'native-slug', 'post_status' => 'trash'), true);
        if (!is_int($trashed) || $trashed <= 0) { return array('trashed insert', $trashed); }
        $counted = array();
        $count = function ($query) use (&$counted) {
            $frames = array_column(debug_backtrace(DEBUG_BACKTRACE_IGNORE_ARGS), 'function');
            $counted[] = array(
                get_class($query),
                (new ReflectionClass($query))->getFileName(),
                in_array('get_posts', $frames, true),
                in_array('wp_insert_post', $frames, true),
                $query->get('post_status'),
                $query->get('name'),
                $query->get('post_type'),
                $query->get('nopaging'),
                $query->get('post__not_in'),
            );
        };
        add_action('pre_get_posts', $count);
        $id = wp_insert_post(array('post_title' => 'Native slug again', 'post_name' => 'native-slug', 'post_status' => 'publish'), true);
        remove_action('pre_get_posts', $count);
        // An insert looks up before it has an ID: RC2 passes `$post_id`, still 0 there (post.php L5138).
        $expected = array(array('WP_Query', 'speedyspec://wp-query-class', false, true, 'trash', 'native-slug', 'any', true, array(0)));
        $renamed = $wpdb->get_var($wpdb->prepare("SELECT post_name FROM $wpdb->posts WHERE ID = %d", $trashed));
        $desired = get_post_meta($trashed, '_wp_desired_post_slug', true);
        $name = get_post($id)->post_name;
        return $counted === $expected && 'native-slug__trashed' === $renamed && 'native-slug' === $desired && 'native-slug' === $name
            ? true
            : array($counted, $renamed, $desired, $name);"#,
    );
    ok &= yes(
        &php,
        &setup,
        "throwing_pre_get_posts_in_trashed_suffix_lookup",
        r#"$trashed = wp_insert_post(array('post_title' => 'Thrown slug', 'post_name' => 'thrown-slug', 'post_status' => 'trash'), true);
        if (!is_int($trashed) || $trashed <= 0) { return array('trashed insert', $trashed); }
        $thrown = new RuntimeException('from pre_get_posts');
        $throws = function ($query) use ($thrown) {
            if ('trash' === $query->get('post_status') && 'thrown-slug' === $query->get('name')) {
                throw $thrown;
            }
        };
        add_action('pre_get_posts', $throws);
        try {
            $answer = wp_insert_post(array('post_title' => 'Thrown slug again', 'post_name' => 'thrown-slug', 'post_status' => 'publish'), true);
            $caught = array('no exception', $answer);
        } catch (Throwable $e) {
            $caught = $e;
        }
        remove_action('pre_get_posts', $throws);
        if ($caught !== $thrown) {
            return array('not the same object', $caught instanceof Throwable ? array(get_class($caught), $caught->getMessage()) : $caught);
        }
        // Nothing stays kept: the next native query, get_posts() and writer answer normally.
        $query = new WP_Query(array('post_type' => 'post', 'post_status' => 'trash', 'name' => 'thrown-slug', 'fields' => 'ids'));
        $found = get_posts(array('post_status' => 'trash', 'name' => 'thrown-slug', 'fields' => 'ids'));
        $next = wp_insert_post(array('post_title' => 'After', 'post_name' => 'after-the-throw', 'post_status' => 'draft'), true);
        return array($trashed) === $query->posts && array($trashed) === $found && is_int($next) && $next > 0
            ? true
            : array($query->posts, $found, $next);"#,
    );

    let multisite = Rc::new(Cell::new(false));
    let mut runner = posts_write_scenario_runner(php, &root, multisite.clone());
    ok &= replay("posts-write", &mut runner, &multisite);
    Some(ok)
}

/// The posts-read replay with the binding (the child process).
fn read_pass() -> bool {
    let Some(url) = support::mysql("posts_native_read") else {
        return true;
    };
    let (_release, root) = support::prepared_with_query("posts-native-query-read", false);
    let (php, _container, _bound) = support::boot_with_native_query(&url, false);
    let multisite = Rc::new(Cell::new(false));
    let mut runner = posts_read_scenario_runner(php, &root, multisite.clone());
    replay("posts-read", &mut runner, &multisite)
}

/// Replays `area` in full, single site and multisite; whether every scenario equals its recording.
fn replay(area: &str, runner: &mut PhpRunner, multisite: &Rc<Cell<bool>>) -> bool {
    let mut mismatches = Vec::new();
    for network in [false, true] {
        multisite.set(network);
        let (catalogue, fixture, breaks) =
            speedyspec_compat::load_for(area, network).expect("the area's files load");
        let scenarios: Vec<_> = catalogue
            .scenarios
            .iter()
            .filter(|s| fixture.results.contains_key(&s.name))
            .cloned()
            .collect();
        let total = scenarios.len();
        let found = replay_with(
            &speedyspec_compat::Catalogue {
                area: catalogue.area.clone(),
                scenarios,
            },
            &fixture,
            &breaks,
            runner,
        );
        println!(
            "{area} through the native PostQuery, {}: {} of {total} scenarios match",
            if network { "multisite" } else { "single site" },
            total.saturating_sub(found.len()),
        );
        mismatches.extend(found);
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
    check(
        &format!("{area}_replay_matches_through_native_post_query"),
        mismatches.is_empty(),
        format!("{} scenarios differ", mismatches.len()),
    )
}
