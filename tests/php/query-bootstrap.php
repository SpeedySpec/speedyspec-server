<?php

declare(strict_types=1);

/**
 * Loads what WordPress's meta query and date query tests need around the native `WP_Meta_Query` and `WP_Date_Query`:
 *  the stub test case and mocks, then the metadata compatibility setup with the ports loaded (WordPress's post,
 *  comment, taxonomy, user and capability files, and the tables and objects its scenarios seed), as the meta tests
 *  have it, plus WordPress's own `WP_Query` (the tests that run a query build one; it is WordPress's PHP until the
 *  `WP_Query` port), its rewrite API and `WP`, and the taxonomy query class.
 *
 *  The factory stores the posts the tests make as rows (`SPEEDYSPEC_FACTORY_ROWS`, see includes/factory.php).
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

// WordPress's own WP_Query, with the rewrite API and WP it reads, as wp-settings.php loads them.
require_once ABSPATH . WPINC . '/class-wp-rewrite.php';
require_once ABSPATH . WPINC . '/rewrite.php';
require_once ABSPATH . WPINC . '/class-wp.php';
require_once ABSPATH . WPINC . '/class-wp-list-util.php';
require_once ABSPATH . WPINC . '/class-wp-tax-query.php';
require_once ABSPATH . WPINC . '/class-wp-term-query.php';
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
 *  (`reset_post_statuses()`), the taxonomies (`reset_taxonomies()`, here the bootstrap's own), and the rewrite
 *  rules and endpoints earlier tests added (`$wp_rewrite->init()`).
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
    $GLOBALS['wp_rewrite']->init();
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
