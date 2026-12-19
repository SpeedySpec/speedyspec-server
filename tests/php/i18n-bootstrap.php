<?php

declare(strict_types=1);

/**
 * Loads what WordPress's translation tests need around the native translation functions: the stub test case, then
 *  the prepared release's l10n files (compat/i18n/load.php), the locale classes, and the few theme functions
 *  just-in-time loading reaches.
 *
 *  The copied tests are WordPress 7.1.5's `tests/phpunit/tests/l10n/wpTranslationController.php` and
 *  `wpTranslations.php`, from wordpress-develop at tag 7.1.5, named after their classes and with static data
 *  providers for the pinned PHPUnit 11; phase 3 added the script translation, schema, list separator, word count,
 *  WP_Locale and locale switcher tests. The text domain loading tests are WordPress 7.2-RC2's (`loadTextdomain.php`,
 *  `loadTextdomainJustInTime.php`, `wpTextdomainRegistry.php`, `wpTranslationController.php` and `l10n.php`), and the
 *  bootstrap refuses to run unless the loading functions and `WP_Textdomain_Registry` are the native ones. Users, the
 *  admin screen, themes and option writes are in-memory stand-ins (includes/i18n-doubles.php).
 */

require __DIR__ . '/bootstrap.php';

$speedyspec_root = getenv('SPEEDYSPEC_I18N_WP_ROOT');
if (!$speedyspec_root)
{
    throw new RuntimeException('Set SPEEDYSPEC_I18N_WP_ROOT to the prepared WordPress release.');
}

define('DIR_TESTDATA', __DIR__ . '/data');
define('WP_LANG_DIR', DIR_TESTDATA . '/languages');
define('WP_PLUGIN_DIR', DIR_TESTDATA . '/plugins');
define('SPEEDYSPEC_I18N_ROOT', $speedyspec_root);
define('SPEEDYSPEC_I18N_DATA', DIR_TESTDATA);

function _doing_it_wrong($function_name, $message, $version): void
{
    do_action('doing_it_wrong_run', $function_name, $message, $version);
}

require __DIR__ . '/includes/i18n-doubles.php';

require dirname(__DIR__, 2) . '/compat/i18n/load.php';

// The point of the loading tests: the text domain loading functions and WP_Textdomain_Registry under test are the
// native ones (the functions are internal, the class is the area's shell over natives, declared by the area and not
// by a file of the release), not a PHP copy left in the release.
foreach (array('load_textdomain', 'unload_textdomain', 'load_default_textdomain', 'load_plugin_textdomain',
    'load_muplugin_textdomain', 'load_theme_textdomain', 'load_child_theme_textdomain', '_load_textdomain_just_in_time',
    'get_translations_for_domain', 'is_textdomain_loaded', 'has_translation', 'get_available_languages',
    'wp_get_installed_translations', 'wp_get_pomo_file_data', 'wp_get_l10n_php_file_data') as $speedyspec_function)
{
    if (!(new ReflectionFunction($speedyspec_function))->isInternal())
    {
        throw new RuntimeException("$speedyspec_function() is not the native one.");
    }
}
if (!str_starts_with((string) (new ReflectionClass('WP_Textdomain_Registry'))->getFileName(), 'speedyspec://'))
{
    throw new RuntimeException('WP_Textdomain_Registry is not the native one.');
}

/**
 * WordPress 7.2-RC2's `_cleanup_header_comment()` (functions.php, which is not loaded).
 */
function _cleanup_header_comment($str)
{
    return trim(preg_replace('/\s*(?:\*\/|\?>).*/', '', $str));
}

/**
 * WordPress 7.2-RC2's `get_file_data()` (functions.php), which `wp_get_pomo_file_data()` reads `.po` headers with.
 */
function get_file_data($file, $default_headers, $context = '')
{
    $file_data = file_get_contents($file, false, null, 0, 8 * 1024);
    if (false === $file_data)
    {
        $file_data = '';
    }
    $file_data = str_replace("\r", "\n", $file_data);
    $extra_headers = $context ? apply_filters("extra_{$context}_headers", array()) : array();
    if ($extra_headers)
    {
        $extra_headers = array_combine($extra_headers, $extra_headers);
        $all_headers = array_merge($extra_headers, (array) $default_headers);
    }
    else
    {
        $all_headers = $default_headers;
    }
    foreach ($all_headers as $field => $regex)
    {
        if (preg_match('/^(?:[ \t]*<\?(?:php)?)?[ \t\/*#@]*' . preg_quote($regex, '/') . ':(.*)$/mi', $file_data, $match) && $match[1])
        {
            $all_headers[$field] = _cleanup_header_comment($match[1]);
        }
        else
        {
            $all_headers[$field] = '';
        }
    }
    return $all_headers;
}

require_once SPEEDYSPEC_I18N_ROOT . '/wp-includes/formatting.php';
require_once SPEEDYSPEC_I18N_ROOT . '/wp-includes/pomo/po.php';
// GlotPress's locales, which WordPress's pluralForms test would otherwise download.
require_once __DIR__ . '/includes/glotpress-locales.php';
do_action('after_setup_theme');
// WordPress's tests run after `init`, so enqueueing scripts raises no incorrect-usage notice.
do_action('init');
