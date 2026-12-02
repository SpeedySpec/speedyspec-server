<?php

declare(strict_types=1);

/**
 * Loads what WordPress's roles and capability tests need around the native `WP_Roles`, `WP_Role`, `map_meta_cap()`
 *  and super-admin functions: the taxonomy tests' bootstrap (the stub test case, WordPress's own files over the native
 *  post, meta, options and taxonomy functions, the seeded tables, WordPress's default roles from `populate_roles()`,
 *  and the built-in taxonomies), then wp-admin's user functions (`wp_delete_user()`), which the tests call.
 *
 *  WordPress's user functions (`wp_insert_user()`, `get_userdata()`, `WP_User`, `user_can()`) stay WordPress's own in
 *  the prepared release until the users port's later phases; they reach the natives through `WP_User::has_cap()`.
 *
 *  `SPEEDYSPEC_USERS_WP_ROOT` is the prepared release. `WP_TESTS_MULTISITE=1` makes the install a multisite one, as
 *  WordPress's own bootstrap does.
 */

if (!class_exists('WP_Roles', false) || !function_exists('map_meta_cap'))
{
    throw new RuntimeException('The native roles are not loaded: run these tests in the embedded PHP.');
}

$speedyspec_root = getenv('SPEEDYSPEC_USERS_WP_ROOT');
if (!$speedyspec_root)
{
    throw new RuntimeException('Set SPEEDYSPEC_USERS_WP_ROOT to the prepared WordPress release.');
}
putenv('SPEEDYSPEC_TAXONOMY_WP_ROOT=' . $speedyspec_root);
// New sites get their tables and roles, as wp_initialize_site() makes them (includes/factory.php).
define('SPEEDYSPEC_FACTORY_SITE_TABLES', true);
require __DIR__ . '/taxonomy-bootstrap.php';

// wp_delete_user() and the rest of wp-admin's user functions, WordPress's own.
require_once ABSPATH . 'wp-admin/includes/user.php';

// wp_initial_constants() (default-constants.php L75): the blog id is 1 on a single site.
$GLOBALS['blog_id'] = $GLOBALS['blog_id'] ?? 1;

// The install's options the tests read (populate_options()): the link manager is off.
update_option('link_manager_enabled', '0');

// The classes the tests make: comments (the factory's comments) and the block editor context (edit_block_binding).
require_once ABSPATH . WPINC . '/class-wp-comment.php';
require_once ABSPATH . WPINC . '/class-wp-block-editor-context.php';

// On multisite, the network tables (the super admins are the site_admins network option), as the install makes them.
if (is_multisite())
{
    require_once ABSPATH . 'wp-admin/includes/schema.php';
    foreach (preg_split('/;\s*\n/', wp_get_db_schema('ms_global')) as $speedyspec_statement)
    {
        $speedyspec_statement = trim($speedyspec_statement);
        if ('' !== $speedyspec_statement)
        {
            $GLOBALS['wpdb']->query(preg_replace('/^CREATE TABLE /', 'CREATE TABLE IF NOT EXISTS ', $speedyspec_statement));
        }
    }
    if (!$GLOBALS['wpdb']->get_var("SELECT id FROM {$GLOBALS['wpdb']->site} WHERE id = 1"))
    {
        $GLOBALS['wpdb']->insert($GLOBALS['wpdb']->site, array('id' => 1, 'domain' => 'example.org', 'path' => '/'));
    }
    update_site_option('siteurl', get_option('siteurl'));
    // add_user_to_blog() and the rest of ms-functions.php, and ms-default-filters.php's switch of the roles and the
    // current user's capabilities when the blog switches, WordPress's own.
    require_once ABSPATH . WPINC . '/ms-functions.php';
    add_action('switch_blog', 'wp_switch_roles_and_user', 1, 2);
}

// The cookie constants wp_logout() and wp_clear_auth_cookie() read, as wp-settings.php defines them.
require_once ABSPATH . WPINC . '/default-constants.php';
wp_plugin_directory_constants();
wp_cookie_constants();
