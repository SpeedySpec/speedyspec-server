<?php

declare(strict_types=1);

/**
 * Loads what WordPress's query tests need: the stub test case and mocks, then the metadata compatibility setup with
 *  the ports loaded (WordPress's post, comment, taxonomy, user and capability files, and the tables and objects its
 *  scenarios seed), as the meta tests have it, with the native `WP_Meta_Query`, `WP_Date_Query`, `WP_Query` and
 *  query.php functions (the release's files stubbed), the native rewrite API with the release's `class-wp.php`
 *  patched as compat/rewrite has it, and the taxonomy query class.
 *
 *  For the query parsing and conditionals tests, which visit URLs (`go_to()`), WordPress's link, template, feed and
 *  theme files, and what WordPress's install and test bootstrap set: the test domain, the default permalink
 *  structure, the front page, the default category and role, and default-filters.php's `init` callbacks that add
 *  public query vars.
 *
 *  The factory stores the posts, users and comments the tests make as rows (`SPEEDYSPEC_FACTORY_ROWS`, see
 *  includes/factory.php), with the default category, the given user fields and the default role as WordPress's
 *  insert functions give them; terms are made with WordPress's `wp_insert_term()` (`SPEEDYSPEC_FACTORY_TERMS`).
 *  `WP_TESTS_MULTISITE=1` makes the install a multisite one, as WordPress's own bootstrap does.
 */

require __DIR__ . '/WP_UnitTestCase.php';
require __DIR__ . '/includes/mock-action.php';
require __DIR__ . '/includes/mock-invokable.php';

if (!class_exists('WP_Meta_Query', false) || !class_exists('WP_Date_Query', false) || !class_exists('wpdb'))
{
    throw new RuntimeException('The native query classes are not loaded: run these tests in the embedded PHP.');
}

$speedyspec_root = getenv('SPEEDYSPEC_QUERY_WP_ROOT');
if (!$speedyspec_root)
{
    throw new RuntimeException('Set SPEEDYSPEC_QUERY_WP_ROOT to the prepared WordPress release.');
}
define('SPEEDYSPEC_COMPAT_WP_ROOT', rtrim($speedyspec_root, '/') . '/');
define('SPEEDYSPEC_COMPAT_PORT', true);
define('SPEEDYSPEC_COMPAT_MULTISITE', '1' === getenv('WP_TESTS_MULTISITE'));
define('SPEEDYSPEC_FACTORY_ROWS', true);
define('SPEEDYSPEC_FACTORY_TERMS', true);
define('SPEEDYSPEC_FACTORY_POST_CATEGORIES', true);
define('SPEEDYSPEC_FACTORY_USER_FIELDS', true);
define('DIR_TESTDATA', __DIR__ . '/data');
require dirname(__DIR__, 2) . '/compat/metadata/setup.php';
require_once ABSPATH . WPINC . '/revision.php';
require_once ABSPATH . WPINC . '/class-wp-post-type.php';
speedyspec_compat_meta_schema();

// What WP_Query calls beside the native functions: the salted cache functions and the UTF-8 validation.
require_once ABSPATH . WPINC . '/cache-compat.php';
require_once ABSPATH . WPINC . '/compat-utf8.php';
require_once ABSPATH . WPINC . '/utf8.php';

/**
 * The taxonomies registered for attachments, as media.php's own, which WP_Query reads for a taxonomy join (media.php
 *  itself is not loaded: it calls shortcode functions as it loads).
 *
 * @param string $output
 *   `names` or `objects`.
 * @return array<int|string, string|WP_Taxonomy>
 */
function get_taxonomies_for_attachments($output = 'names')
{
    $taxonomies = array();
    foreach (get_taxonomies(array(), 'objects') as $taxonomy)
    {
        foreach ($taxonomy->object_type as $object_type)
        {
            if ('attachment' === $object_type || str_starts_with($object_type, 'attachment:'))
            {
                if ('names' === $output)
                {
                    $taxonomies[] = $taxonomy->name;
                }
                else
                {
                    $taxonomies[$taxonomy->name] = $taxonomy;
                }
                break;
            }
        }
    }
    return $taxonomies;
}

if (!function_exists('_n_noop'))
{
    /**
     * Registers plural strings without translating them, as l10n.php's own does (the post statuses' `label_count`);
     *  l10n.php is not loaded.
     *
     * @return array<int|string, string|null>
     */
    function _n_noop($singular, $plural, $domain = null)
    {
        return array(
            0 => $singular,
            1 => $plural,
            'singular' => $singular,
            'plural' => $plural,
            'context' => null,
            'domain' => $domain,
        );
    }
}

// The rewrite API and WP that WP_Query reads, as the worker has them: the native rewrite API (`WP_Rewrite`,
// `WP_MatchesMapRegex` and rewrite.php's functions), and the release's `class-wp.php` with compat/rewrite's
// class-wp.patch applied, so `WP::parse_request` resolves through the Rust router, as compat/rewrite/setup.php loads
// it; rewrite.php's functions that stay PHP until posts are ported (`url_to_postid()` and
// `wp_resolve_numeric_slug_conflicts()`) are WordPress's own.
if (!function_exists('speedyspec_rewrite_match') || !class_exists('WP_Rewrite', false))
{
    throw new RuntimeException('The native rewrite API is not loaded: run these tests in the embedded PHP.');
}

/**
 * Applies a one-hunk unified diff to a file's source, as compat/rewrite/setup.php's `speedyspec_compat_patched()`.
 *
 * @return string
 *   The patched source.
 */
function speedyspec_query_patched(string $file, string $patch)
{
    $source = file_get_contents($file);
    $old = array();
    $new = array();
    foreach (explode("\n", file_get_contents($patch)) as $line)
    {
        if (str_starts_with($line, '---') || str_starts_with($line, '+++') || str_starts_with($line, '@@') || '' === $line)
        {
            continue;
        }
        $text = substr($line, 1);
        if ('-' === $line[0])
        {
            $old[] = $text;
        }
        elseif ('+' === $line[0])
        {
            $new[] = $text;
        }
        else
        {
            $old[] = $text;
            $new[] = $text;
        }
    }
    $old = implode("\n", $old);
    if (!str_contains($source, $old))
    {
        throw new RuntimeException("$patch does not apply to $file");
    }
    return str_replace($old, implode("\n", $new), $source);
}

/**
 * Extracts one top-level function's source from a WordPress file, as compat/rewrite/setup.php's
 *  `speedyspec_compat_function()`.
 *
 * @return string
 *   The function's declaration.
 */
function speedyspec_query_function(string $file, string $name)
{
    $source = file_get_contents($file);
    $start = strpos($source, "function $name(");
    if (false === $start)
    {
        throw new RuntimeException("$file declares no $name()");
    }
    $end = strpos($source, "\n}\n", $start);
    return substr($source, $start, $end - $start + 3);
}

eval('?>' . speedyspec_query_patched(ABSPATH . WPINC . '/class-wp.php', dirname(__DIR__, 2) . '/compat/rewrite/class-wp.patch'));
foreach (['url_to_postid', 'wp_resolve_numeric_slug_conflicts'] as $speedyspec_function)
{
    if (!function_exists($speedyspec_function))
    {
        eval(speedyspec_query_function(ABSPATH . WPINC . '/rewrite.php', $speedyspec_function));
    }
}
require_once ABSPATH . WPINC . '/class-wp-list-util.php';
require_once ABSPATH . WPINC . '/class-wp-tax-query.php';
require_once ABSPATH . WPINC . '/class-wp-term-query.php';
// The release's stubs: the worker declares `WP_Query` and query.php's functions natively.
require_once ABSPATH . WPINC . '/class-wp-query.php';
require_once ABSPATH . WPINC . '/query.php';
// The install's defaults WP_Query and WP_Date_Query read, as WordPress's install makes them: ten posts a page, and
// weeks starting on Monday (the `w` and `week` date queries).
update_option('posts_per_page', 10);
update_option('start_of_week', 1);
$GLOBALS['wp_rewrite'] = new WP_Rewrite();
$GLOBALS['wp'] = new WP();
// The core post types and statuses (`publish` and the rest), which a query's status clauses read.
create_initial_post_types();

/*
 * What WordPress's query parsing and conditionals tests visit URLs with (`go_to()`): the links they build
 * (link-template.php, author-template.php, category.php's term links and `_make_cat_compat()`), the templates they
 * ask about (post-template.php's `is_page_template()`), the feeds and the general template tags `WP::main()` reaches,
 * all WordPress's own; and the install WordPress's test bootstrap makes: the test domain, its home and site URLs,
 * and the default permalink structure (tests/phpunit/includes/functions.php).
 */
require_once __DIR__ . '/includes/functions.php';
require_once ABSPATH . WPINC . '/category.php';
require_once ABSPATH . WPINC . '/category-template.php';
require_once ABSPATH . WPINC . '/link-template.php';
require_once ABSPATH . WPINC . '/author-template.php';
require_once ABSPATH . WPINC . '/post-template.php';
require_once ABSPATH . WPINC . '/feed.php';
require_once ABSPATH . WPINC . '/general-template.php';
require_once ABSPATH . WPINC . '/comment-template.php';
require_once ABSPATH . WPINC . '/deprecated.php';
require_once ABSPATH . WPINC . '/theme.php';
require_once ABSPATH . WPINC . '/sitemaps.php';
require_once ABSPATH . WPINC . '/sitemaps/class-wp-sitemaps.php';
require_once ABSPATH . WPINC . '/sitemaps/class-wp-sitemaps-registry.php';
require_once ABSPATH . WPINC . '/sitemaps/class-wp-sitemaps-renderer.php';
require_once ABSPATH . WPINC . '/sitemaps/class-wp-sitemaps-index.php';

if (!function_exists('switch_to_locale'))
{
    /**
     * Switches nothing, as l10n.php's does with no locale switcher (`WP_Rewrite::get_random_base()` calls it);
     *  l10n.php is not loaded.
     */
    function switch_to_locale($locale)
    {
        return false;
    }

    /**
     * Restores nothing, as l10n.php's does with no locale switcher.
     */
    function restore_previous_locale()
    {
        return false;
    }
}

if (!function_exists('get_locale'))
{
    /**
     * Answers the site's locale as l10n.php's does with no locale set; l10n.php is not loaded.
     */
    function get_locale()
    {
        return 'en_US';
    }
}

// default-filters.php's `init` callbacks that add public query vars, in its order: the core post types and
// taxonomies (`post_format`), the REST route and the sitemaps.
add_action('init', 'create_initial_post_types', 0);
add_action('init', 'create_initial_taxonomies', 0);
add_action('init', 'rest_api_init');
add_action('init', 'wp_sitemaps_get_server');

define('WP_TESTS_DOMAIN', 'example.org');
// default-constants.php's content URL, under the site URL.
define('WP_CONTENT_URL', 'http://' . WP_TESTS_DOMAIN . '/wp-content');
define('WP_TESTS_DEFAULT_PERMALINK_STRUCTURE', '/%year%/%monthnum%/%day%/%postname%/');
update_option('home', 'http://' . WP_TESTS_DOMAIN);
update_option('siteurl', 'http://' . WP_TESTS_DOMAIN);
update_option('permalink_structure', WP_TESTS_DEFAULT_PERMALINK_STRUCTURE);
// The install's front page (the latest posts) and default category.
update_option('show_on_front', 'posts');
update_option('default_category', 1);
update_option('default_role', 'subscriber');
$GLOBALS['wp_rewrite']->init();

/**
 * Resets the request's `$_SERVER` entries, as WordPress's tests/phpunit/includes/functions.php does.
 */
function tests_reset__SERVER()
{
    $_SERVER['HTTP_HOST'] = WP_TESTS_DOMAIN;
    $_SERVER['REMOTE_ADDR'] = '127.0.0.1';
    $_SERVER['REQUEST_METHOD'] = 'GET';
    $_SERVER['REQUEST_URI'] = '';
    $_SERVER['SERVER_NAME'] = WP_TESTS_DOMAIN;
    $_SERVER['SERVER_PORT'] = '80';
    $_SERVER['SERVER_PROTOCOL'] = 'HTTP/1.1';

    unset($_SERVER['HTTP_REFERER']);
    unset($_SERVER['HTTPS']);
}
tests_reset__SERVER();

$GLOBALS['wp_the_query'] = new WP_Query();
$GLOBALS['wp_query'] = $GLOBALS['wp_the_query'];

/**
 * Unregisters a post type, as WordPress's tests/phpunit/includes/utils.php does (the built-in types refuse).
 */
function _unregister_post_type($cpt_name)
{
    unregister_post_type($cpt_name);
}

/**
 * Unregisters a taxonomy, as WordPress's tests/phpunit/includes/utils.php does.
 */
function _unregister_taxonomy($taxonomy_name)
{
    unregister_taxonomy($taxonomy_name);
}

/**
 * Removes a post status from the registry, as WordPress's tests/phpunit/includes/utils.php does.
 */
function _unregister_post_status($status)
{
    unset($GLOBALS['wp_post_statuses'][$status]);
}

/**
 * Deletes every post, comment, meta row, term relationship and user but the first, as WordPress's
 *  tests/phpunit/includes/functions.php does.
 *
 *  Unlike WordPress's, it deletes attachment rows without `wp_delete_attachment()`: the factory uploads no files.
 */
function _delete_all_data()
{
    global $wpdb;
    foreach ([$wpdb->posts, $wpdb->postmeta, $wpdb->comments, $wpdb->commentmeta, $wpdb->term_relationships,
        $wpdb->termmeta] as $table)
    {
        $wpdb->query("DELETE FROM {$table}");
    }
    foreach ([$wpdb->terms, $wpdb->term_taxonomy] as $table)
    {
        $wpdb->query("DELETE FROM {$table} WHERE term_id != 1");
    }
    $wpdb->query("UPDATE {$wpdb->term_taxonomy} SET count = 0");
    $wpdb->query("DELETE FROM {$wpdb->users} WHERE ID != 1");
    $wpdb->query("DELETE FROM {$wpdb->usermeta} WHERE user_id != 1");
}

/** @var array<string, WP_Taxonomy> The taxonomies as the bootstrap registered them, restored before each test. */
$GLOBALS['speedyspec_taxonomies'] = array_map(static fn ($taxonomy) => clone $taxonomy, $GLOBALS['wp_taxonomies']);

/**
 * WordPress's test case `set_up()` resets: the core post types (`reset_post_types()`), no custom post statuses
 *  (`reset_post_statuses()`), the taxonomies (`reset_taxonomies()`, here the bootstrap's own), `$_SERVER`
 *  (`reset__SERVER()`), and the default permalink structure, or, when it is already set, the rewrite rules and
 *  endpoints earlier tests added (`$wp_rewrite->init()`).
 */
function speedyspec_doubles_snapshot(): void
{
    foreach (get_post_types([], 'objects') as $post_type)
    {
        if (empty($post_type->tests_no_auto_unregister))
        {
            _unregister_post_type($post_type->name);
        }
    }
    create_initial_post_types();
    foreach (get_post_stati(['_builtin' => false]) as $post_status)
    {
        _unregister_post_status($post_status);
    }
    $GLOBALS['wp_taxonomies'] = array_map(static fn ($taxonomy) => clone $taxonomy, $GLOBALS['speedyspec_taxonomies']);
    tests_reset__SERVER();
    if (WP_TESTS_DEFAULT_PERMALINK_STRUCTURE !== $GLOBALS['wp_rewrite']->permalink_structure)
    {
        $GLOBALS['wp_rewrite']->init();
        $GLOBALS['wp_rewrite']->set_permalink_structure(WP_TESTS_DEFAULT_PERMALINK_STRUCTURE);
        $GLOBALS['wp_rewrite']->flush_rules();
    }
    else
    {
        $GLOBALS['wp_rewrite']->init();
    }
}

/**
 * WordPress's test case `tear_down()` makes a new main query and `WP`, and empties the post loop globals
 *  `setup_postdata()` writes.
 */
function speedyspec_doubles_restore(): void
{
    $GLOBALS['wp_the_query'] = new WP_Query();
    $GLOBALS['wp_query'] = $GLOBALS['wp_the_query'];
    $GLOBALS['wp'] = new WP();
    $globals = ['post', 'id', 'authordata', 'currentday', 'currentmonth', 'page', 'pages', 'multipage', 'more',
        'numpages'];
    foreach ($globals as $global)
    {
        $GLOBALS[$global] = null;
    }
}

// The term relationships table, which the taxonomy queries join (the metadata setup has no use for it).
$GLOBALS['wpdb']->query(
    "CREATE TABLE IF NOT EXISTS {$GLOBALS['wpdb']->term_relationships} (object_id bigint(20) unsigned NOT NULL default '0', "
    . "term_taxonomy_id bigint(20) unsigned NOT NULL default '0', term_order int(11) NOT NULL default '0', "
    . "PRIMARY KEY (object_id,term_taxonomy_id), KEY term_taxonomy_id (term_taxonomy_id)) "
    . "DEFAULT CHARSET=utf8mb4 COLLATE=utf8mb4_unicode_520_ci"
);
$GLOBALS['wpdb']->query("DELETE FROM {$GLOBALS['wpdb']->term_relationships}");

// WordPress's own bootstrap deletes the posts the install made; the run starts with none.
_delete_all_data();
wp_cache_flush();
