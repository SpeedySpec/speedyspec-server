<?php

declare(strict_types=1);

/**
 * Loads what WordPress's tests of the admin's plugin functions need around the native plugin reads: the stub test
 *  case and mocks, then the plugins compatibility setup with the port loaded (WordPress's load, formatting,
 *  functions, kses and HTML API files, the admin's `plugin.php` and `file.php`, over the native Hook API, object
 *  cache and options API, `wp_options`, and `WP_CONTENT_DIR`, `WP_PLUGIN_DIR` and `WPMU_PLUGIN_DIR` in a fixture
 *  directory of these tests' own, which they write into).
 *
 *  `SPEEDYSPEC_PLUGINS_WP_ROOT` is the prepared release. `WP_TESTS_MULTISITE=1` makes the install a multisite one,
 *  as WordPress's own bootstrap does.
 */

require __DIR__ . '/WP_UnitTestCase.php';
require __DIR__ . '/includes/mock-action.php';

if (!function_exists('get_plugins') || !function_exists('plugin_basename') || !function_exists('get_option'))
{
    throw new RuntimeException('The native plugin functions are not loaded: run these tests in the embedded PHP.');
}

$speedyspec_root = getenv('SPEEDYSPEC_PLUGINS_WP_ROOT');
if (!$speedyspec_root)
{
    throw new RuntimeException('Set SPEEDYSPEC_PLUGINS_WP_ROOT to the prepared WordPress release.');
}
define('SPEEDYSPEC_COMPAT_WP_ROOT', rtrim($speedyspec_root, '/') . '/');
define('SPEEDYSPEC_COMPAT_PORT', true);
define('SPEEDYSPEC_PLUGINS_FIXTURE', 'speedyspec-wordpress-admin-plugins');
// WordPress's test data the copied tests read (tests/phpunit/data in wordpress-develop).
define('DIR_TESTDATA', __DIR__ . '/data');
define('SPEEDYSPEC_COMPAT_MULTISITE', '1' === getenv('WP_TESTS_MULTISITE'));

if (!function_exists('wp_insert_user'))
{
    /**
     * Users are not ported or loaded: the class's administrator is an id, used only by the menu tests, which do not
     *  run here.
     */
    function wp_insert_user($userdata)
    {
        return 1;
    }
}

// wp_plugin_directory_constants(): the tests' wp_unique_filename() reads wp_upload_dir(), which reads it.
define('WP_CONTENT_URL', 'http://example.org/wp-content');

require dirname(__DIR__, 2) . '/compat/plugins/setup.php';
// WordPress runs these tests over tests/phpunit/data/plugins, which has no `Site Wide Only` plugin; the compat
// fixture's would make every test's first get_plugins() emit the get_plugin_data() deprecation that the activation
// tests (test_is_plugin_active_true and the rest) fail on as unexpected.
@unlink(speedyspec_compat_reads_base() . '/content/plugins/sitewide/sitewide.php');
@rmdir(speedyspec_compat_reads_base() . '/content/plugins/sitewide');
speedyspec_compat_reads_options_table();
// wp-settings.php L520.
$GLOBALS['wp_plugin_paths'] = array();
wp_cache_flush();
