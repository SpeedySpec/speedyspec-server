//! The query seam's native symbols, each native against stock WordPress 7.2-RC2, in the embedded PHP over one MySQL
//! database. Only symbols whose dependencies are all native are here: the guide's `bench-eligible` stage lists them
//! (a symbol is eligible when it and every WordPress function, method and class it reaches are in the runtime:
//! through calls, the literal callbacks it hands to `array_map()` and the like, and the default listeners of the hooks
//! it fires), and its `BenchmarkEligible` rule refuses a graph of any other. So `_prime_post_parent_id_caches()`
//! (`_validate_cache_id`), `wp_transition_post_status()` (its hooks' default listeners) and
//! `WP_Query::parse_orderby()` (`absint()`, the locale) wait for those to be native.
//!
//! The sides boot as `main_query.rs`'s do: `native` is the worker's areas over the prepared release, `wordpress` is
//! RC2's own files from the unprepared release with no native areas. Both load compat/query-run/setup.php and the
//! shared seed (`seed.inc`), so the posts table holds `post-1` … `post-200`.
//!
//! Each case is a symbol id (the guide's), a setup (untimed, run once) and a body. The body runs `n` times in a PHP
//! `for` loop that PHP times (`hrtime`), so the Rust-to-PHP call isn't measured. Protected and private methods, and
//! public ones for evenness, are called through `bench_invoker()`, a closure bound to the object's class; its cost is
//! the same on both sides. Magic methods are called from outside, where PHP dispatches to them.
//!
//! Before anything is timed, a check process per side runs every case twice and prints both runs' fingerprints: the
//! result (`bench_fingerprint()`, or the case's own check expression where the answer can't match across processes,
//! such as the placeholder escape's random hash or a timer) and the statements the run issues. The second run is the
//! warm path the timed loop sits in. The two sides must print the same, or the bench stops before timing anything.
//!
//! With `SPEEDYSPEC_BENCH_SIDE` unset this binary runs the checks, then itself once per side (`--check-only` stops
//! after the checks). Criterion writes `<group>/<side>/new/{benchmark,estimates}.json`, the group being
//! `<bench>/<symbol id>`; `scripts/bench-export.sh` collects them for the guide.
//!
//! Needs MySQL: `SPEEDYSPEC_TEST_MYSQL_URL=mysql://user@host:port/` plus a database name; the bench uses
//! `<database>_seam_bench`, made when missing, whose tables the seed empties.

#[path = "../tests/support/mod.rs"]
mod support;

use std::path::{Path, PathBuf};
use std::process::Command;
use std::rc::Rc;
use std::time::Duration;

use criterion::Criterion;
use speedyspec_hooks_memory::MemoryHooks;
use speedyspec_php::{BootOptions, Php};
use speedyspec_php_ext::Value;

const HELPERS: &str = r#"
function bench_invoker($object, $class) {
    return Closure::bind(function ($method, ...$args) { return $this->$method(...$args); }, $object, $class);
}
/**
 * A value both sides can compare: scalars and arrays as they are, objects as their class and public fields, strings
 * without the placeholder escape.
 */
function bench_fingerprint($value) {
    if (is_object($value)) {
        $fields = array();
        foreach (get_object_vars($value) as $k => $v) { $fields[$k] = bench_fingerprint($v); }
        ksort($fields);
        return array('class' => get_class($value), 'fields' => $fields);
    }
    if (is_array($value)) { return array_map('bench_fingerprint', $value); }
    if (is_float($value)) { return round($value, 6); }
    // The placeholder escape is a random hash per process; compare the text it stands for.
    if (is_string($value)) { return $GLOBALS['wpdb']->remove_placeholder_escape($value); }
    return $value;
}
function bench_pages() {
    $pages = array_map('get_post', range(1, 31));
    foreach ($pages as $i => $p) {
        $p->post_type = 'page';
        $p->post_parent = $i ? $pages[intdiv($i - 1, 2)]->ID : 0;
    }
    return $pages;
}
function bench_meta_box($post) {
}
// The setup boots no request and no REST server: the post type cases need `$wp` (the query var removal) and a
// controller class (WordPress's REST controllers want the REST server loaded).
require_once ABSPATH . WPINC . '/class-wp.php';
if (!isset($GLOBALS['wp'])) { $GLOBALS['wp'] = new WP(); }
require_once ABSPATH . WPINC . '/rest-api/endpoints/class-wp-rest-controller.php';
class Bench_Rest_Controller extends WP_REST_Controller {
    public function __construct($post_type) { $this->namespace = 'wp/v2'; $this->rest_base = $post_type; }
}
function bench_comments($query) {
    $query->comments = array((object) array('comment_ID' => 1), (object) array('comment_ID' => 2));
    $query->comment_count = 2;
    $query->current_comment = -1;
}
return true;
"#;

const MQ: &str = "$args = array('relation' => 'OR', array('key' => 'color', 'value' => 'blue'), \
    array('key' => 'size', 'compare' => 'EXISTS'), \
    array('key' => 'price', 'value' => array(10, 20), 'compare' => 'BETWEEN', 'type' => 'NUMERIC')); \
    $o = new WP_Meta_Query($args); $o->get_sql('post', $GLOBALS['wpdb']->posts, 'ID'); \
    $c = bench_invoker($o, 'WP_Meta_Query');";
const DQ: &str = "$args = array('relation' => 'AND', array('year' => 2026, 'month' => 12), \
    array('after' => '2026-01-01', 'before' => array('year' => 2026, 'month' => 11, 'day' => 30), 'inclusive' => true), \
    array('hour' => 9, 'compare' => '>=')); \
    $o = new WP_Date_Query($args); $c = bench_invoker($o, 'WP_Date_Query');";
const WQ: &str = "$o = new WP_Query(); $GLOBALS['wp_the_query'] = $o; \
    $o->parse_query(array('year' => 2026, 'monthnum' => 12, 'paged' => 2, 's' => 'post', 'orderby' => 'title', 'order' => 'ASC')); \
    $c = bench_invoker($o, 'WP_Query');";
const WQ_POSTS: &str = "$o = new WP_Query(); $GLOBALS['wp_the_query'] = $GLOBALS['wp_query'] = $o; \
    $o->query(array('posts_per_page' => 5)); $c = bench_invoker($o, 'WP_Query');";
const LOOP: &str = "$GLOBALS['wp_the_query'] = $GLOBALS['wp_query'] = new WP_Query(array('posts_per_page' => 5)); \
    $p = get_post(17);";
const DB: &str = "global $wpdb; $c = bench_invoker($wpdb, 'wpdb');";
/// A post type object built and never registered, so its methods' registrations touch only `bench_book`.
const PT: &str = "$o = new WP_Post_Type('bench_book', array('public' => true, 'show_in_rest' => true, \
    'supports' => array('title', 'editor', 'revisions', 'autosave'), 'register_meta_box_cb' => 'bench_meta_box', \
    'taxonomies' => array('category'), 'rewrite' => false));";
/// [`PT`] with its features added, as `register_post_type()` adds them before the REST controllers are asked for.
const PT_SUPPORTED: &str = "$o = new WP_Post_Type('bench_book', array('public' => true, 'show_in_rest' => true, \
    'supports' => array('title', 'editor', 'revisions', 'autosave'), 'rewrite' => false, \
    'rest_controller_class' => 'Bench_Rest_Controller', 'revisions_rest_controller_class' => 'Bench_Rest_Controller', \
    'autosave_rest_controller_class' => 'Bench_Rest_Controller')); $o->add_supports();";
const RAW_POST: &str = "$raw = (object) get_object_vars(get_post(1));";

/// `(bench, symbol id, setup, body, check)`: `check` is a PHP expression over `$r` (the body's answer), or empty for
/// `bench_fingerprint($r)`.
type Case = (
    &'static str,
    &'static str,
    &'static str,
    &'static str,
    &'static str,
);

const CASES: &[Case] = &[
    // ----- WP_Meta_Query
    (
        "meta_query",
        "method:WP_Meta_Query::__construct",
        MQ,
        "new WP_Meta_Query($args)",
        "",
    ),
    (
        "meta_query",
        "method:WP_Meta_Query::sanitize_query",
        MQ,
        "$c('sanitize_query', $args)",
        "",
    ),
    (
        "meta_query",
        "method:WP_Meta_Query::sanitize_relation",
        MQ,
        "$c('sanitize_relation', 'or')",
        "",
    ),
    (
        "meta_query",
        "method:WP_Meta_Query::is_first_order_clause",
        MQ,
        "$c('is_first_order_clause', array('key' => 'color'))",
        "",
    ),
    (
        "meta_query",
        "method:WP_Meta_Query::parse_query_vars",
        MQ,
        "$c('parse_query_vars', array('meta_key' => 'color', 'meta_value' => 'blue'))",
        "",
    ),
    (
        "meta_query",
        "method:WP_Meta_Query::get_cast_for_type",
        MQ,
        "$c('get_cast_for_type', 'DECIMAL(10,2)')",
        "",
    ),
    (
        "meta_query",
        "method:WP_Meta_Query::get_sql_clauses",
        MQ,
        "$c('get_sql_clauses')",
        "",
    ),
    (
        "meta_query",
        "method:WP_Meta_Query::get_sql_for_query",
        MQ,
        "$c('get_sql_clauses') && $c('get_sql_for_query', $o->queries)",
        "",
    ),
    (
        "meta_query",
        "method:WP_Meta_Query::get_sql_for_clause",
        MQ,
        "$c('get_sql_clauses') && $c('get_sql_for_clause', array('key' => 'color', 'value' => 'blue', 'compare' => '='), array('relation' => 'AND'))",
        "",
    ),
    (
        "meta_query",
        "method:WP_Meta_Query::find_compatible_table_alias",
        MQ,
        "$c('find_compatible_table_alias', array('key' => 'color', 'compare' => '='), $o->queries)",
        "",
    ),
    (
        "meta_query",
        "method:WP_Meta_Query::get_clauses",
        MQ,
        "$c('get_clauses')",
        "",
    ),
    (
        "meta_query",
        "method:WP_Meta_Query::has_or_relation",
        MQ,
        "$c('has_or_relation')",
        "",
    ),
    // ----- WP_Date_Query
    (
        "date_query",
        "method:WP_Date_Query::build_time_query",
        DQ,
        "$c('build_time_query', 'post_date', '>=', 9, 30, 0)",
        "",
    ),
    (
        "date_query",
        "method:WP_Date_Query::build_value",
        DQ,
        "$c('build_value', 'BETWEEN', array(2020, 2026))",
        "",
    ),
    (
        "date_query",
        "method:WP_Date_Query::get_compare",
        DQ,
        "$c('get_compare', array('compare' => 'NOT IN'))",
        "",
    ),
    (
        "date_query",
        "method:WP_Date_Query::is_first_order_clause",
        DQ,
        "$c('is_first_order_clause', array('year' => 2026))",
        "",
    ),
    (
        "date_query",
        "method:WP_Date_Query::sanitize_relation",
        DQ,
        "$c('sanitize_relation', 'or')",
        "",
    ),
    // ----- WP_Query: vars, flags and magic
    (
        "wp_query",
        "method:WP_Query::__call",
        WQ,
        "$o->init_query_flags()",
        "",
    ),
    (
        "wp_query",
        "method:WP_Query::__get",
        WQ,
        "$o->query_vars_changed",
        "",
    ),
    (
        "wp_query",
        "method:WP_Query::__isset",
        WQ,
        "isset($o->query_vars_hash)",
        "",
    ),
    (
        "wp_query",
        "method:WP_Query::fill_query_vars",
        WQ,
        "$c('fill_query_vars', array('p' => 1))",
        "",
    ),
    (
        "wp_query",
        "method:WP_Query::get",
        WQ,
        "$c('get', 'paged')",
        "",
    ),
    (
        "wp_query",
        "method:WP_Query::set",
        WQ,
        "$c('set', 'paged', 3)",
        "",
    ),
    ("wp_query", "method:WP_Query::init", WQ, "$c('init')", ""),
    (
        "wp_query",
        "method:WP_Query::init_query_flags",
        WQ,
        "$c('init_query_flags')",
        "",
    ),
    (
        "wp_query",
        "method:WP_Query::set_404",
        WQ,
        "$c('set_404')",
        "",
    ),
    (
        "wp_query",
        "method:WP_Query::parse_order",
        WQ,
        "$c('parse_order', 'asc')",
        "",
    ),
    (
        "wp_query",
        "method:WP_Query::parse_search_order",
        "$o = new WP_Query(); $c = bench_invoker($o, 'WP_Query'); \
        $qv = array('s' => 'hello world', 'search_terms' => array('hello', 'world'), 'search_terms_count' => 2, \
        'exact' => false, 'sentence' => false, 'search_orderby_title' => array());",
        "$c('parse_search_order', $qv)",
        "",
    ),
    (
        "wp_query",
        "method:WP_Query::set_found_posts",
        WQ,
        "$c('set_found_posts', array('no_found_rows' => false, 'posts_per_page' => 10), 'LIMIT 0, 10')",
        "",
    ),
    (
        "wp_query",
        "method:WP_Query::is_404",
        WQ,
        "$c('is_404')",
        "",
    ),
    (
        "wp_query",
        "method:WP_Query::is_archive",
        WQ,
        "$c('is_archive')",
        "",
    ),
    (
        "wp_query",
        "method:WP_Query::is_comment_feed",
        WQ,
        "$c('is_comment_feed')",
        "",
    ),
    (
        "wp_query",
        "method:WP_Query::is_date",
        WQ,
        "$c('is_date')",
        "",
    ),
    (
        "wp_query",
        "method:WP_Query::is_day",
        WQ,
        "$c('is_day')",
        "",
    ),
    (
        "wp_query",
        "method:WP_Query::is_embed",
        WQ,
        "$c('is_embed')",
        "",
    ),
    (
        "wp_query",
        "method:WP_Query::is_favicon",
        WQ,
        "$c('is_favicon')",
        "",
    ),
    (
        "wp_query",
        "method:WP_Query::is_home",
        WQ,
        "$c('is_home')",
        "",
    ),
    (
        "wp_query",
        "method:WP_Query::is_main_query",
        WQ,
        "$c('is_main_query')",
        "",
    ),
    (
        "wp_query",
        "method:WP_Query::is_month",
        WQ,
        "$c('is_month')",
        "",
    ),
    (
        "wp_query",
        "method:WP_Query::is_paged",
        WQ,
        "$c('is_paged')",
        "",
    ),
    (
        "wp_query",
        "method:WP_Query::is_post_type_archive",
        WQ,
        "$c('is_post_type_archive', 'post')",
        "",
    ),
    (
        "wp_query",
        "method:WP_Query::is_preview",
        WQ,
        "$c('is_preview')",
        "",
    ),
    (
        "wp_query",
        "method:WP_Query::is_random",
        WQ,
        "$c('is_random')",
        "",
    ),
    (
        "wp_query",
        "method:WP_Query::is_robots",
        WQ,
        "$c('is_robots')",
        "",
    ),
    (
        "wp_query",
        "method:WP_Query::is_search",
        WQ,
        "$c('is_search')",
        "",
    ),
    (
        "wp_query",
        "method:WP_Query::is_sitemap",
        WQ,
        "$c('is_sitemap')",
        "",
    ),
    (
        "wp_query",
        "method:WP_Query::is_time",
        WQ,
        "$c('is_time')",
        "",
    ),
    (
        "wp_query",
        "method:WP_Query::is_trackback",
        WQ,
        "$c('is_trackback')",
        "",
    ),
    (
        "wp_query",
        "method:WP_Query::is_year",
        WQ,
        "$c('is_year')",
        "",
    ),
    // ----- WP_Query: the loops
    (
        "wp_query",
        "method:WP_Query::have_posts",
        WQ_POSTS,
        "$c('have_posts')",
        "",
    ),
    (
        "wp_query",
        "method:WP_Query::next_post",
        WQ_POSTS,
        "($o->current_post = -1) && $c('next_post')",
        "",
    ),
    (
        "wp_query",
        "method:WP_Query::rewind_posts",
        WQ_POSTS,
        "$c('rewind_posts')",
        "",
    ),
    (
        "wp_query",
        "method:WP_Query::have_comments",
        "$o = new WP_Query(); bench_comments($o); $c = bench_invoker($o, 'WP_Query');",
        "$c('have_comments')",
        "",
    ),
    (
        "wp_query",
        "method:WP_Query::next_comment",
        "$o = new WP_Query(); bench_comments($o); $c = bench_invoker($o, 'WP_Query');",
        "($o->current_comment = -1) && $c('next_comment')",
        "",
    ),
    (
        "wp_query",
        "method:WP_Query::rewind_comments",
        "$o = new WP_Query(); bench_comments($o); $c = bench_invoker($o, 'WP_Query');",
        "$c('rewind_comments')",
        "",
    ),
    (
        "wp_query",
        "method:WP_Query::the_comment",
        "$o = new WP_Query(); bench_comments($o); $c = bench_invoker($o, 'WP_Query');",
        "($o->current_comment = -1) && $c('the_comment')",
        "",
    ),
    // ----- query.php
    (
        "query_functions",
        "function:_wp_random_content_sample_clause",
        LOOP,
        "_wp_random_content_sample_clause(array(1, 2, 3, 17))",
        "",
    ),
    (
        "query_functions",
        "function:wp_is_random_content_redirect_enabled",
        LOOP,
        "wp_is_random_content_redirect_enabled()",
        "",
    ),
    (
        "query_functions",
        "function:generate_postdata",
        LOOP,
        "generate_postdata($p)",
        "",
    ),
    (
        "query_functions",
        "function:setup_postdata",
        LOOP,
        "setup_postdata($p)",
        "",
    ),
    (
        "query_functions",
        "function:get_queried_object",
        "$GLOBALS['wp_the_query'] = $GLOBALS['wp_query'] = new WP_Query(array('p' => 17));",
        "get_queried_object()",
        "",
    ),
    (
        "query_functions",
        "function:get_queried_object_id",
        "$GLOBALS['wp_the_query'] = $GLOBALS['wp_query'] = new WP_Query(array('p' => 17));",
        "get_queried_object_id()",
        "",
    ),
    (
        "query_functions",
        "function:get_query_var",
        LOOP,
        "get_query_var('posts_per_page')",
        "",
    ),
    (
        "query_functions",
        "function:set_query_var",
        LOOP,
        "set_query_var('paged', 2)",
        "",
    ),
    (
        "query_functions",
        "function:have_posts",
        LOOP,
        "have_posts()",
        "",
    ),
    (
        "query_functions",
        "function:in_the_loop",
        LOOP,
        "in_the_loop()",
        "",
    ),
    (
        "query_functions",
        "function:rewind_posts",
        LOOP,
        "rewind_posts()",
        "",
    ),
    (
        "query_functions",
        "function:the_post",
        LOOP,
        "($GLOBALS['wp_query']->current_post = -1) && the_post()",
        "",
    ),
    (
        "query_functions",
        "function:have_comments",
        "$GLOBALS['wp_query'] = new WP_Query(); bench_comments($GLOBALS['wp_query']);",
        "have_comments()",
        "",
    ),
    (
        "query_functions",
        "function:the_comment",
        "$GLOBALS['wp_query'] = new WP_Query(); bench_comments($GLOBALS['wp_query']);",
        "($GLOBALS['wp_query']->current_comment = -1) && the_comment()",
        "",
    ),
    (
        "query_functions",
        "function:wp_reset_postdata",
        LOOP,
        "wp_reset_postdata()",
        "",
    ),
    (
        "query_functions",
        "function:wp_reset_query",
        LOOP,
        "wp_reset_query()",
        "",
    ),
    (
        "query_functions",
        "function:query_posts",
        LOOP,
        "query_posts('posts_per_page=5')",
        "wp_list_pluck($r, 'ID')",
    ),
    // ----- post.php: registries, pages and caches
    (
        "post_registry",
        "function:_get_custom_object_labels",
        "$obj = get_post_type_object('page'); \
        $defaults = array('name' => array('Posts', 'Pages'), 'singular_name' => array('Post', 'Page'));",
        "_get_custom_object_labels(clone $obj, $defaults)",
        "",
    ),
    (
        "post_registry",
        "function:_page_traverse_name",
        "$res = array(); $children = array(); foreach (bench_pages() as $p) { $children[(int) $p->post_parent][] = $p; }",
        "_page_traverse_name(0, $children, $res)",
        "$res",
    ),
    (
        "post_registry",
        "function:get_page_children",
        "$pages = bench_pages();",
        "get_page_children(1, $pages)",
        "wp_list_pluck($r, 'ID')",
    ),
    (
        "post_registry",
        "function:get_page_hierarchy",
        "$pages = bench_pages();",
        "get_page_hierarchy($pages)",
        "",
    ),
    (
        "post_registry",
        "function:update_postmeta_cache",
        "",
        "update_postmeta_cache(array(1, 2, 3, 4, 5))",
        "",
    ),
    (
        "post_registry",
        "function:get_all_page_ids",
        "",
        "get_all_page_ids()",
        "",
    ),
    (
        "post_registry",
        "function:get_available_post_mime_types",
        "",
        "get_available_post_mime_types('attachment')",
        "",
    ),
    (
        "post_registry",
        "function:add_post_type_support",
        "",
        "add_post_type_support('post', 'bench-feature')",
        "",
    ),
    (
        "post_registry",
        "function:remove_post_type_support",
        "",
        "remove_post_type_support('post', 'bench-feature')",
        "",
    ),
    (
        "post_registry",
        "function:get_all_post_type_supports",
        "",
        "get_all_post_type_supports('post')",
        "",
    ),
    (
        "post_registry",
        "function:post_type_supports",
        "",
        "post_type_supports('post', 'title')",
        "",
    ),
    (
        "post_registry",
        "function:post_type_exists",
        "",
        "post_type_exists('post')",
        "",
    ),
    (
        "post_registry",
        "function:get_post_type_object",
        "",
        "get_post_type_object('post')",
        "$r->name",
    ),
    (
        "post_registry",
        "function:get_post_status_object",
        "",
        "get_post_status_object('publish')",
        "$r->name",
    ),
    (
        "post_registry",
        "function:is_post_type_hierarchical",
        "",
        "is_post_type_hierarchical('page')",
        "",
    ),
    (
        "post_registry",
        "function:is_post_type_viewable",
        "",
        "is_post_type_viewable('post')",
        "",
    ),
    (
        "post_registry",
        "function:is_post_status_viewable",
        "",
        "is_post_status_viewable('publish')",
        "",
    ),
    // ----- phase 2: post meta, WP_Post and WP_Post_Type (unregister_post_meta times its register_post_meta too, as
    // unregistering needs a registered key on every run)
    (
        "post_registry",
        "function:get_post_type_capabilities",
        "",
        "get_post_type_capabilities((object) array('capability_type' => array('book', 'books'), 'map_meta_cap' => true, 'capabilities' => array()))",
        "",
    ),
    (
        "post_registry",
        "function:_post_type_meta_capabilities",
        "",
        "_post_type_meta_capabilities(array('read_post' => 'read_book', 'delete_post' => 'delete_book', 'edit_post' => 'edit_book'))",
        "$GLOBALS['post_type_meta_caps']",
    ),
    (
        "post_registry",
        "function:use_block_editor_for_post_type",
        "",
        "use_block_editor_for_post_type('post')",
        "",
    ),
    (
        "post_registry",
        "function:unregister_post_meta",
        "",
        "array(register_post_meta('post', 'bench_key', array('single' => true)), unregister_post_meta('post', 'bench_key'))",
        "",
    ),
    (
        "post_registry",
        "function:get_extended",
        "",
        "get_extended('Intro text.<!--more Read on-->The rest of the post.')",
        "",
    ),
    (
        "post_registry",
        "function:wp_match_mime_types",
        "",
        "wp_match_mime_types(array('image', 'video/mp4'), array('image/jpeg', 'image/png', 'video/mp4', 'text/plain'))",
        "",
    ),
    (
        "post_registry",
        "function:wp_post_mime_type_where",
        "",
        "wp_post_mime_type_where(array('image/*', 'video', 'application/pdf'), 'p')",
        "",
    ),
    (
        "post_registry",
        "function:wp_count_attachments",
        "",
        "wp_count_attachments()",
        "",
    ),
    (
        "post_registry",
        "function:wp_untrash_post_set_previous_status",
        "",
        "wp_untrash_post_set_previous_status('draft', 1, 'publish')",
        "",
    ),
    (
        "post_registry",
        "method:WP_Post::__construct",
        RAW_POST,
        "new WP_Post($raw)",
        "",
    ),
    (
        "post_registry",
        "method:WP_Post_Type::add_supports",
        PT,
        "array($o->supports = array('title', 'editor'), $o->add_supports())",
        "",
    ),
    (
        "post_registry",
        "method:WP_Post_Type::remove_supports",
        PT_SUPPORTED,
        "$o->remove_supports()",
        "",
    ),
    (
        "post_registry",
        "method:WP_Post_Type::add_hooks",
        PT,
        "$o->add_hooks()",
        "has_action('future_bench_book')",
    ),
    (
        "post_registry",
        "method:WP_Post_Type::remove_hooks",
        PT,
        "$o->remove_hooks()",
        "has_action('future_bench_book')",
    ),
    (
        "post_registry",
        "method:WP_Post_Type::register_meta_boxes",
        PT,
        "$o->register_meta_boxes()",
        "has_action('add_meta_boxes_bench_book')",
    ),
    (
        "post_registry",
        "method:WP_Post_Type::unregister_meta_boxes",
        PT,
        "$o->unregister_meta_boxes()",
        "has_action('add_meta_boxes_bench_book')",
    ),
    (
        "post_registry",
        "method:WP_Post_Type::register_taxonomies",
        PT,
        "$o->register_taxonomies()",
        "get_taxonomy('category')->object_type",
    ),
    (
        "post_registry",
        "method:WP_Post_Type::remove_rewrite_rules",
        PT,
        "$o->remove_rewrite_rules()",
        "",
    ),
    (
        "post_registry",
        "method:WP_Post_Type::reset_default_labels",
        "",
        "WP_Post_Type::reset_default_labels()",
        "",
    ),
    (
        "post_registry",
        "method:WP_Post_Type::get_rest_controller",
        PT_SUPPORTED,
        "$o->get_rest_controller()",
        "get_class($r)",
    ),
    (
        "post_registry",
        "method:WP_Post_Type::get_revisions_rest_controller",
        PT_SUPPORTED,
        "$o->get_revisions_rest_controller()",
        "get_class($r)",
    ),
    (
        "post_registry",
        "method:WP_Post_Type::get_autosave_rest_controller",
        PT_SUPPORTED,
        "$o->get_autosave_rest_controller()",
        "get_class($r)",
    ),
    // ----- wpdb (close() is left out: after its first call the loop would time the early return of a closed handle)
    // col_meta is wpdb's internal column cache: the native one keeps the columns it reads (Field, Type, Collation),
    // so the tables and columns cached are compared, not each column's every field.
    (
        "wpdb",
        "method:wpdb::__get",
        DB,
        "$wpdb->col_meta",
        "array_map('array_keys', $r)",
    ),
    (
        "wpdb",
        "method:wpdb::__isset",
        DB,
        "isset($wpdb->col_meta)",
        "",
    ),
    (
        "wpdb",
        "method:wpdb::__set",
        DB,
        "$wpdb->col_meta = array()",
        "",
    ),
    (
        "wpdb",
        "method:wpdb::__unset",
        DB,
        "$c('__unset', 'bench_absent')",
        "",
    ),
    (
        "wpdb",
        "method:wpdb::_escape_identifier_value",
        DB,
        "$c('_escape_identifier_value', 'wp_`posts')",
        "",
    ),
    (
        "wpdb",
        "method:wpdb::quote_identifier",
        DB,
        "$wpdb->quote_identifier('wp_`posts')",
        "",
    ),
    (
        "wpdb",
        "method:wpdb::esc_like",
        DB,
        "$wpdb->esc_like('50%_off\\\\')",
        "",
    ),
    (
        "wpdb",
        "method:wpdb::placeholder_escape",
        DB,
        "$wpdb->placeholder_escape()",
        "strlen($r)",
    ),
    (
        "wpdb",
        "method:wpdb::add_placeholder_escape",
        DB,
        "$wpdb->add_placeholder_escape('50% off %s')",
        "substr_count($r, '%')",
    ),
    (
        "wpdb",
        "method:wpdb::remove_placeholder_escape",
        "global $wpdb; $escaped = $wpdb->add_placeholder_escape('50% off %s');",
        "$wpdb->remove_placeholder_escape($escaped)",
        "",
    ),
    (
        "wpdb",
        "method:wpdb::check_ascii",
        DB,
        "$c('check_ascii', 'plain ascii text')",
        "",
    ),
    (
        "wpdb",
        "method:wpdb::determine_charset",
        DB,
        "$wpdb->determine_charset('utf8', 'utf8_general_ci')",
        "",
    ),
    (
        "wpdb",
        "method:wpdb::get_charset_collate",
        DB,
        "$wpdb->get_charset_collate()",
        "",
    ),
    (
        "wpdb",
        "method:wpdb::has_cap",
        DB,
        "$wpdb->has_cap('collation')",
        "",
    ),
    (
        "wpdb",
        "method:wpdb::db_version",
        DB,
        "$wpdb->db_version()",
        "",
    ),
    (
        "wpdb",
        "method:wpdb::db_server_info",
        DB,
        "$wpdb->db_server_info()",
        "is_string($r) && '' !== $r",
    ),
    (
        "wpdb",
        "method:wpdb::get_table_from_query",
        DB,
        "$c('get_table_from_query', 'SELECT * FROM wp_posts WHERE ID = 1')",
        "",
    ),
    (
        "wpdb",
        "method:wpdb::process_field_formats",
        DB,
        "$c('process_field_formats', array('a' => 1, 'b' => 'x'), array('%d', '%s'))",
        "",
    ),
    (
        "wpdb",
        "method:wpdb::get_col_info",
        "global $wpdb; $wpdb->query('SELECT ID, post_title FROM wp_posts LIMIT 1');",
        "$wpdb->get_col_info('name')",
        "",
    ),
    (
        "wpdb",
        "method:wpdb::load_col_info",
        "global $wpdb; $c = bench_invoker($wpdb, 'wpdb'); $wpdb->query('SELECT ID, post_title FROM wp_posts LIMIT 1');",
        "$c('load_col_info')",
        "",
    ),
    // The log is emptied each time (on both sides), or it grows until PHP runs out of memory.
    (
        "wpdb",
        "method:wpdb::log_query",
        DB,
        "($wpdb->queries = array()) || $wpdb->log_query('SELECT 1', 0.001, 'bench', 1.5, array())",
        "",
    ),
    ("wpdb", "method:wpdb::flush", DB, "$wpdb->flush()", ""),
    (
        "wpdb",
        "method:wpdb::set_sql_mode",
        DB,
        "$wpdb->set_sql_mode()",
        "",
    ),
    (
        "wpdb",
        "method:wpdb::show_errors",
        DB,
        "$wpdb->show_errors(false)",
        "",
    ),
    (
        "wpdb",
        "method:wpdb::hide_errors",
        DB,
        "$wpdb->hide_errors()",
        "",
    ),
    (
        "wpdb",
        "method:wpdb::suppress_errors",
        DB,
        "$wpdb->suppress_errors(true)",
        "",
    ),
    (
        "wpdb",
        "method:wpdb::timer_start",
        DB,
        "$wpdb->timer_start()",
        "",
    ),
    (
        "wpdb",
        "method:wpdb::timer_stop",
        DB,
        "$wpdb->timer_stop()",
        "is_float($r)",
    ),
];

/// The PHP functions for case `i`: `bench_case_<i>($n)` times `n` runs and returns the nanoseconds;
/// `bench_check_<i>()` runs twice and returns both runs' fingerprints. The timed loop runs after its first call
/// primed whatever caches it fills, so the second run's answer and statements are the path being timed.
fn case_functions(i: usize, case: &Case) -> String {
    let (_, _, setup, body, check) = *case;
    let check = if check.is_empty() {
        "bench_fingerprint($r)"
    } else {
        check
    };
    format!(
        "function bench_case_{i}($n) {{ {setup}\n $s = hrtime(true); for ($i = 0; $i < $n; $i++) {{ $r = {body}; }}\n \
         return hrtime(true) - $s; }}\n\
         function bench_check_{i}() {{ {setup}\n $runs = array(); for ($i = 0; $i < 2; $i++) {{ \
         $q = $GLOBALS['wpdb']->num_queries; $r = {body};\n \
         $runs[] = array({check}, $GLOBALS['wpdb']->num_queries - $q); }}\n \
         return json_encode($runs); }}\n"
    )
}

/// The Criterion group of a case: `<bench>/<symbol id>`. Criterion makes the directory name safe and keeps the
/// name itself in `benchmark.json`'s `group_id`, which the export reads.
fn group(case: &Case) -> String {
    format!("{}/{}", case.0, case.1)
}

fn boot(side: &str) -> Php {
    let Some(url) = support::mysql("seam_bench") else {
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
            // Stock's side: nothing is native, so nothing is stripped.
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
    php.eval(
        "speedyspec://bench/seed",
        concat!(include_str!("seed.inc"), "return true;"),
    )
    .expect("the seed defines");
    php.eval("speedyspec://bench/helpers", HELPERS)
        .expect("the helpers define");
    let functions: String = CASES
        .iter()
        .enumerate()
        .map(|(i, c)| case_functions(i, c))
        .collect();
    php.eval(
        "speedyspec://bench/cases",
        &format!("{functions} return true;"),
    )
    .expect("the cases define");
    let seeded = php.eval("speedyspec://bench/seed-run", "return bench_seed();");
    assert!(
        matches!(seeded, Ok(Value::Bool(true))),
        "{side}: {seeded:?}"
    );
    php
}

/// Runs every case once, in order, and prints `<symbol id>\t<fingerprint>` per case.
fn check(side: &str) {
    let php = boot(side);
    for (i, case) in CASES.iter().enumerate() {
        let out = php.call(&Value::Str(format!("bench_check_{i}")), &[]);
        // A case that fails prints why, so one run shows every case to fix.
        match out {
            Ok(Value::Str(text)) => println!("{}\t{text}", case.1),
            other => println!("{}\tERROR {:?}", case.1, other),
        }
    }
}

fn timed(php: &Php, i: usize, n: u64) -> Duration {
    match php.call(
        &Value::Str(format!("bench_case_{i}")),
        &[Value::Int(n as i64)],
    ) {
        Ok(Value::Int(ns)) => Duration::from_nanos(ns as u64),
        other => panic!("{}: {other:?}", CASES[i].1),
    }
}

fn run(side: &str) {
    let php = boot(side);
    let mut c = Criterion::default()
        .warm_up_time(Duration::from_millis(500))
        .measurement_time(Duration::from_secs(2))
        .sample_size(30)
        .configure_from_args();
    for (i, case) in CASES.iter().enumerate() {
        let mut group = c.benchmark_group(group(case));
        group.bench_function(side, |b| b.iter_custom(|n| timed(&php, i, n)));
        group.finish();
    }
    c.final_summary();
}

/// The two sides' fingerprints, which must match before anything is timed.
fn fingerprints(exe: &Path, side: &str) -> Vec<String> {
    let out = Command::new(exe)
        .env("SPEEDYSPEC_BENCH_SIDE", side)
        .env("SPEEDYSPEC_BENCH_CHECK", "1")
        .output()
        .expect("the check runs");
    assert!(
        out.status.success(),
        "{side} check failed:\n{}",
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8_lossy(&out.stdout)
        .lines()
        .filter(|l| l.contains('\t'))
        .map(str::to_owned)
        .collect()
}

/// Criterion's output folder: `CRITERION_HOME`, else `criterion` in the target folder holding this binary
/// (`<target>/release/deps/seam_symbols-…`).
fn criterion_home(exe: &Path) -> PathBuf {
    if let Some(home) = std::env::var_os("CRITERION_HOME") {
        return PathBuf::from(home);
    }
    // Where Criterion itself writes: `$CARGO_TARGET_DIR/criterion`, else beside the target the binary was built in.
    // The binary may sit in `<target>/<profile>/deps` or in `<target>/<profile>/build/<crate>/<hash>/out`.
    if let Some(target) = std::env::var_os("CARGO_TARGET_DIR") {
        return PathBuf::from(target).join("criterion");
    }
    exe.ancestors()
        .find(|dir| {
            matches!(
                dir.file_name().and_then(|n| n.to_str()),
                Some("release" | "debug")
            )
        })
        .and_then(Path::parent)
        .expect("the bench binary sits under <target>/<profile>")
        .join("criterion")
}

/// Writes `seam_symbols.json` into Criterion's folder before timing: when this run started and every case's group.
/// `scripts/bench-export.sh` exports only results written since then, and refuses a bench missing any of its cases,
/// so numbers from an earlier, filtered or half-finished run are never published.
fn write_manifest(exe: &Path) {
    let home = criterion_home(exe);
    std::fs::create_dir_all(&home).expect("Criterion's folder is made");
    let started = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .expect("the clock is after 1970")
        .as_secs_f64();
    let groups: Vec<String> = CASES
        .iter()
        .map(|c| {
            format!(
                "\"{}\"",
                group(c).replace('\\', "\\\\").replace('"', "\\\"")
            )
        })
        .collect();
    std::fs::write(
        home.join("seam_symbols.json"),
        format!(
            "{{\"started\": {started}, \"groups\": [{}]}}\n",
            groups.join(", ")
        ),
    )
    .expect("the run manifest is written");
}

fn main() {
    if let Ok(side) = std::env::var("SPEEDYSPEC_BENCH_SIDE") {
        if std::env::var_os("SPEEDYSPEC_BENCH_CHECK").is_some() {
            return check(&side);
        }
        return run(&side);
    }
    let exe = std::env::current_exe().expect("the bench binary's path");
    let native = fingerprints(&exe, "native");
    let wordpress = fingerprints(&exe, "wordpress");
    let differ: Vec<String> = native
        .iter()
        .zip(&wordpress)
        .filter(|(n, w)| n != w)
        .map(|(n, w)| format!("native    {n}\nwordpress {w}"))
        .collect();
    let failed: Vec<&String> = native
        .iter()
        .chain(&wordpress)
        .filter(|l| l.contains("\tERROR "))
        .collect();
    assert!(
        failed.is_empty(),
        "cases failed; nothing is timed:\n{}",
        failed
            .iter()
            .map(|l| l.as_str())
            .collect::<Vec<_>>()
            .join("\n")
    );
    assert_eq!(native.len(), CASES.len(), "native ran every case");
    assert_eq!(wordpress.len(), CASES.len(), "wordpress ran every case");
    assert!(
        differ.is_empty(),
        "the sides differ; nothing is timed:\n{}",
        differ.join("\n")
    );
    println!(
        "seam_symbols: {} cases answer the same on both sides",
        CASES.len()
    );
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.iter().any(|a| a == "--check-only") {
        return;
    }
    write_manifest(&exe);
    for side in ["native", "wordpress"] {
        let status = Command::new(&exe)
            .args(&args)
            .env("SPEEDYSPEC_BENCH_SIDE", side)
            .status()
            .expect("the bench runs");
        assert!(status.success(), "{side} failed");
    }
}
