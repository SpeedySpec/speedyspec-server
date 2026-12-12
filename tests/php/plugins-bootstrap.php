<?php

declare(strict_types=1);

/**
 * Loads what WordPress's tests of the plugin header and path functions need around the native functions: the stub
 *  test case and mocks, then the plugin-headers compatibility setup with the port loaded (WordPress's load,
 *  formatting, functions and kses files over the native Hook API and options API, `wp_options`, and
 *  `WP_PLUGIN_DIR`/`WPMU_PLUGIN_DIR` in its fixture directory).
 *
 *  `SPEEDYSPEC_PLUGINS_WP_ROOT` is the prepared release. `WP_TESTS_MULTISITE=1` makes the install a multisite one,
 *  as WordPress's own bootstrap does.
 */

require __DIR__ . '/WP_UnitTestCase.php';
require __DIR__ . '/includes/mock-action.php';

if (!function_exists('get_file_data') || !function_exists('plugin_basename') || !function_exists('get_option'))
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
// WordPress's test data the copied tests read (tests/phpunit/data in wordpress-develop).
define('DIR_TESTDATA', __DIR__ . '/data');
define('SPEEDYSPEC_COMPAT_MULTISITE', '1' === getenv('WP_TESTS_MULTISITE'));
require dirname(__DIR__, 2) . '/compat/plugin-headers/setup.php';
speedyspec_compat_plugins_options_table();
// wp-settings.php L520.
$GLOBALS['wp_plugin_paths'] = array();
wp_cache_flush();
