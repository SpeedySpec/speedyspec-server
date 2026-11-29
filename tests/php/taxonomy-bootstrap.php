<?php

declare(strict_types=1);

/**
 * Loads what WordPress's taxonomy registry tests need around the native `WP_Taxonomy` and registry functions: the
 *  post tests' bootstrap (the stub test case, WordPress's own files over the native post, meta and options
 *  functions, and the seeded tables, terms included), then the built-in taxonomies as WordPress's test bootstrap has
 *  them after `init` (create_initial_taxonomies(), with the rewrite rules of the default permalink structure).
 *
 *  `SPEEDYSPEC_TAXONOMY_WP_ROOT` is the prepared release. `WP_TESTS_MULTISITE=1` makes the install a multisite one,
 *  as WordPress's own bootstrap does.
 */

if (!class_exists('WP_Taxonomy', false) || !function_exists('register_taxonomy'))
{
    throw new RuntimeException('The native taxonomy registry is not loaded: run these tests in the embedded PHP.');
}

$speedyspec_root = getenv('SPEEDYSPEC_TAXONOMY_WP_ROOT');
if (!$speedyspec_root)
{
    throw new RuntimeException('Set SPEEDYSPEC_TAXONOMY_WP_ROOT to the prepared WordPress release.');
}
putenv('SPEEDYSPEC_POSTS_WP_ROOT=' . $speedyspec_root);
// WordPress's factory makes posts with wp_insert_post() (the default category and default terms included).
define('SPEEDYSPEC_FACTORY_POSTS_INSERT', true);
require __DIR__ . '/posts-bootstrap.php';

// default-filters.php's list format for wp_sprintf()'s %l, which get_the_taxonomies() formats with.
add_filter('wp_sprintf', 'wp_sprintf_l', 10, 2);

// The install's default category (populate_options()): the seed's term 1.
update_option('default_category', 1);

// WordPress's bootstrap fires `init`, so the built-in taxonomies have their rewrite rules; the post tests' seed
// registered category and post_tag without them.
$GLOBALS['wp_actions']['init'] = max(1, (int) ($GLOBALS['wp_actions']['init'] ?? 0));
create_initial_taxonomies();

// WordPress's factory makes terms with wp_insert_term() (includes/factory.php).
define('SPEEDYSPEC_FACTORY_TERMS', true);

// get_attachment_taxonomies() (media.php, which registers its shortcodes as it loads) and wp_insert_category()
// (wp-admin/includes/taxonomy.php), WordPress's own.
if (!function_exists('add_shortcode'))
{
    require_once ABSPATH . WPINC . '/shortcodes.php';
}
require_once ABSPATH . WPINC . '/media.php';
require_once ABSPATH . 'wp-admin/includes/taxonomy.php';

// WordPress's test utilities, where another bootstrap has not declared them.
if (!function_exists('rand_str'))
{
    /**
     * A random string.
     */
    function rand_str($length = 32)
    {
        return substr(md5(uniqid((string) rand())), 0, $length);
    }
}
if (!function_exists('get_echo'))
{
    /**
     * What `$callback` echoes.
     */
    function get_echo($callback, $args = array())
    {
        ob_start();
        try
        {
            call_user_func_array($callback, $args);
        }
        finally
        {
            $echoed = ob_get_clean();
        }
        return $echoed;
    }
}
if (!function_exists('_unregister_taxonomy'))
{
    /**
     * A taxonomy dropped from the registry without unregister_taxonomy()'s checks.
     */
    function _unregister_taxonomy($taxonomy_name)
    {
        unset($GLOBALS['wp_taxonomies'][$taxonomy_name]);
    }
}

// The taxonomies posts-bootstrap.php's set_up() restores before each test: the built-in ones, as registered above.
$GLOBALS['speedyspec_taxonomies'] = array_map(static fn ($taxonomy) => clone $taxonomy, $GLOBALS['wp_taxonomies']);
