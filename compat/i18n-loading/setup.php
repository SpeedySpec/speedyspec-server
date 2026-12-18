<?php

// Not strict: the scenarios call WordPress's functions as WordPress's own (non-strict) callers do.

/**
 * Sets up the text domain loading scenarios the same way on both sides: WordPress's l10n files, its object cache, the
 *  WordPress tests' language files, plugins and themes (`tests/php/data`), and a fresh `$wp_textdomain_registry`. No
 *  database: the few functions the loaders reach outside these files are WordPress's own copied below, or stand-ins
 *  that answer as a fresh single-site install does.
 *
 *  `SPEEDYSPEC_COMPAT_WP_ROOT` is the release to load from and `SPEEDYSPEC_COMPAT_PORT` whether the native port is
 *  loaded. The recorder loads WordPress's `plugin.php`, its l10n classes, `class-wp-textdomain-registry.php` and the
 *  whole of `l10n.php`; the port's side loads the release prepared by speedyspec-wp-i18n-php, whose class files are
 *  stubs and whose `l10n.php` lacks the native functions, and the Hook API is native.
 *
 *  Paths differ between checkouts and between the recorder's and the port's release, so every path in what a step
 *  reports is written `{data}` (`tests/php/data`) or `{wp}` (the release), and a step names files the same way.
 *
 *  Each step's state is `$l10n` (each domain's class), `$l10n_unloaded`, the registry's arrays, the controller's
 *  locale, and the notices (`_doing_it_wrong()`, `_deprecated_argument()`) and PHP warnings in order. Every hook the
 *  loaders fire is watched by a fixture that passes its first argument through, so each step reports every hook it
 *  fired, with its arguments.
 */

if (!defined('SPEEDYSPEC_COMPAT_MULTISITE'))
{
    define('SPEEDYSPEC_COMPAT_MULTISITE', false);
}

define('COMPAT_I18N_DATA', dirname(__DIR__, 2) . '/tests/php/data');

foreach ([
    'ABSPATH' => SPEEDYSPEC_COMPAT_WP_ROOT,
    'WPINC' => 'wp-includes',
    'WP_LANG_DIR' => COMPAT_I18N_DATA . '/languages',
    'WP_CONTENT_DIR' => COMPAT_I18N_DATA,
    'WP_PLUGIN_DIR' => COMPAT_I18N_DATA . '/plugins',
    'WPMU_PLUGIN_DIR' => COMPAT_I18N_DATA . '/mu-plugins',
    'KB_IN_BYTES' => 1024,
    'HOUR_IN_SECONDS' => 3600,
] as $compat_name => $compat_value)
{
    if (!defined($compat_name))
    {
        define($compat_name, $compat_value);
    }
}

$GLOBALS['compat_i18n_notices'] = [];
$GLOBALS['compat_i18n_theme'] = ['template' => 'default', 'stylesheet' => 'default'];

set_error_handler(static function (int $errno, string $message): bool {
    if (in_array($errno, [E_WARNING, E_NOTICE, E_DEPRECATED, E_USER_WARNING, E_USER_NOTICE, E_USER_DEPRECATED], true))
    {
        $GLOBALS['compat_i18n_notices'][] = 'php:' . $errno . ':' . $message;
        return true;
    }
    return false;
});

if (!SPEEDYSPEC_COMPAT_PORT)
{
    require ABSPATH . WPINC . '/plugin.php';
}
foreach (['load.php', 'compat.php', 'compat-utf8.php', 'utf8.php', 'class-wp-object-cache.php', 'cache.php',
    'class-wp-list-util.php', 'formatting.php', 'pomo/translations.php', 'pomo/mo.php', 'pomo/po.php',
    'l10n/class-wp-translation-controller.php', 'l10n/class-wp-translations.php', 'l10n/class-wp-translation-file.php',
    'l10n/class-wp-translation-file-mo.php', 'l10n/class-wp-translation-file-php.php', 'l10n.php',
    'class-wp-textdomain-registry.php'] as $compat_file)
{
    require_once ABSPATH . WPINC . '/' . $compat_file;
}

/**
 * Records a notice, as WordPress's `_doing_it_wrong()` reports one (functions.php is not loaded).
 */
function _doing_it_wrong($function_name, $message, $version): void
{
    $GLOBALS['compat_i18n_notices'][] = "doing_it_wrong:$function_name|$message|$version";
}

/**
 * Records a notice, as WordPress's `_deprecated_argument()` reports one.
 */
function _deprecated_argument($function_name, $version, $message = ''): void
{
    $GLOBALS['compat_i18n_notices'][] = "deprecated_argument:$function_name|$version|$message";
}

/**
 * A fresh single-site install's options: none set, so `WPLANG` is unset and the locale is `en_US`.
 */
function get_option($option, $default_value = false)
{
    return $default_value;
}

function get_site_option($option, $default_value = false, $deprecated = true)
{
    return $default_value;
}

/**
 * The active theme's directories, under the WordPress tests' `themedir1` (theme.php is not loaded).
 */
function get_template_directory()
{
    return COMPAT_I18N_DATA . '/themedir1/' . $GLOBALS['compat_i18n_theme']['template'];
}

function get_stylesheet_directory()
{
    return COMPAT_I18N_DATA . '/themedir1/' . $GLOBALS['compat_i18n_theme']['stylesheet'];
}

/**
 * WordPress 7.2-RC2's `_cleanup_header_comment()` (functions.php).
 */
function _cleanup_header_comment($str)
{
    return trim(preg_replace('/\s*(?:\*\/|\?>).*/', '', $str));
}

/**
 * WordPress 7.2-RC2's `get_file_data()` (functions.php).
 */
function get_file_data($file, $default_headers, $context = '')
{
    $file_data = file_get_contents($file, false, null, 0, 8 * KB_IN_BYTES);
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

/**
 * WordPress 7.2-RC2's `wp_list_pluck()` (functions.php).
 */
function wp_list_pluck($input_list, $field, $index_key = null)
{
    if (!is_array($input_list))
    {
        return array();
    }
    $util = new WP_List_Util($input_list);
    return $util->pluck($field, $index_key);
}

/**
 * The admin screen, as far as `is_admin()` and `is_network_admin()` ask it.
 */
final class Compat_I18n_Screen
{
    public function __construct(public string $id)
    {
    }

    public function in_admin($admin = null)
    {
        if ('network' === $admin)
        {
            return str_ends_with($this->id, '-network');
        }
        return null === $admin && 'front' !== $this->id;
    }
}

/**
 * Called by the driver once it is loaded: the registry as wp-settings.php makes it, the watched hooks, and the state
 * each step reports.
 */
function speedyspec_compat_area_setup(): void
{
    wp_cache_init();
    $GLOBALS['wp_textdomain_registry'] = new WP_Textdomain_Registry();
    SpeedySpecCompat::label($GLOBALS['wp_textdomain_registry'], 'wp_textdomain_registry');
    $GLOBALS['wp_textdomain_registry']->init();

    $watched = ['pre_load_textdomain', 'override_load_textdomain', 'load_textdomain', 'load_textdomain_mofile',
        'translation_file_format', 'load_translation_file', 'override_unload_textdomain', 'unload_textdomain',
        'pre_determine_locale', 'locale', 'determine_locale', 'lang_dir_for_domain', 'pre_get_language_files_from_path',
        'get_available_languages'];
    foreach ($watched as $hook)
    {
        add_filter($hook, SpeedySpecCompat::callable(['callback' => 'return_arg', 'label' => "watch:$hook", 'kind' => 'function']), 10, 9);
    }

    SpeedySpecCompat::$arguments = static fn (array $args): array => compat_i18n_out($args);
    SpeedySpecCompat::$state = static fn (): array => compat_i18n_out([
        'l10n' => array_map(
            static fn ($t) => is_object($t) ? get_class($t) : get_debug_type($t),
            is_array($GLOBALS['l10n'] ?? null) ? $GLOBALS['l10n'] : []
        ),
        'l10n_unloaded' => $GLOBALS['l10n_unloaded'] ?? null,
        'registry' => compat_i18n_registry_arrays(),
        'controller_locale' => WP_Translation_Controller::get_instance()->get_locale(),
        'notices' => $GLOBALS['compat_i18n_notices'],
    ]);
}

/**
 * The registry's own arrays, read in its scope (they are protected).
 */
function compat_i18n_registry_arrays(): mixed
{
    $registry = $GLOBALS['wp_textdomain_registry'] ?? null;
    if (!$registry instanceof WP_Textdomain_Registry)
    {
        return get_debug_type($registry);
    }
    return Closure::bind(static fn (WP_Textdomain_Registry $r): array => [
        'all' => $r->all,
        'current' => $r->current,
        'custom_paths' => $r->custom_paths,
        'cached_mo_files' => $r->cached_mo_files,
        'domains_with_translations' => $r->domains_with_translations,
    ], null, WP_Textdomain_Registry::class)($registry);
}

/**
 * A value with `{data}` and `{wp}` written as the paths they stand for.
 */
function compat_i18n_in(mixed $value): mixed
{
    if (is_string($value))
    {
        return str_replace(['{data}', '{wp}'], [COMPAT_I18N_DATA, rtrim(SPEEDYSPEC_COMPAT_WP_ROOT, '/')], $value);
    }
    if (is_array($value))
    {
        return array_map('compat_i18n_in', $value);
    }
    return $value;
}

/**
 * A value with its paths written as `{data}` and `{wp}`, keys included.
 */
function compat_i18n_out(mixed $value): mixed
{
    if (is_string($value))
    {
        return str_replace([COMPAT_I18N_DATA, rtrim(SPEEDYSPEC_COMPAT_WP_ROOT, '/')], ['{data}', '{wp}'], $value);
    }
    if (is_array($value))
    {
        $out = [];
        foreach ($value as $key => $item)
        {
            $out[is_string($key) ? compat_i18n_out($key) : $key] = compat_i18n_out($item);
        }
        return $out;
    }
    return $value;
}

/**
 * Runs one call with `{data}` and `{wp}` in its arguments, and reports its answer with its paths written so: a
 * function, `registry->method` on `$wp_textdomain_registry`, or `controller->method` on the translation controller.
 *
 * @param list<mixed> $args
 */
function compat_i18n(string $call, array $args = []): mixed
{
    $args = compat_i18n_in($args);
    if (str_starts_with($call, 'registry->'))
    {
        $answer = $GLOBALS['wp_textdomain_registry']->{substr($call, 10)}(...$args);
    }
    elseif (str_starts_with($call, 'controller->'))
    {
        $answer = WP_Translation_Controller::get_instance()->{substr($call, 12)}(...$args);
    }
    else
    {
        $answer = $call(...$args);
    }
    return compat_i18n_out($answer);
}

/**
 * Defines a constant for the rest of the request (`MULTISITE`, `WP_INSTALLING_NETWORK`, `WP_REPAIRING`).
 */
function compat_i18n_define(string $name, mixed $value): bool
{
    return define($name, $value);
}

/**
 * Sets the current screen: `front`, an admin screen, or a network admin screen (an id ending in `-network`).
 */
function compat_i18n_screen(string $id): void
{
    $GLOBALS['current_screen'] = new Compat_I18n_Screen($id);
}

/**
 * Switches the active theme (directories under `tests/php/data/themedir1`).
 */
function compat_i18n_theme(string $template, ?string $stylesheet = null): void
{
    $GLOBALS['compat_i18n_theme'] = ['template' => $template, 'stylesheet' => $stylesheet ?? $template];
}

/**
 * Puts WordPress's own `MO` for a file in `$l10n`, as a plugin overriding the loading would.
 */
function compat_i18n_mo_entry(string $domain, string $file): bool
{
    $mo = new MO();
    $imported = $mo->import_from_file(compat_i18n_in($file));
    $GLOBALS['l10n'][$domain] = $mo;
    return $imported;
}

/**
 * Whether two domains' `$l10n` entries are the same object (the shared `NOOP_Translations`).
 */
function compat_i18n_same_entry(string $a, string $b): bool
{
    return isset($GLOBALS['l10n'][$a], $GLOBALS['l10n'][$b]) && $GLOBALS['l10n'][$a] === $GLOBALS['l10n'][$b];
}

// Filter callbacks the scenarios hook by name.
function compat_i18n_true() { return true; }
function compat_i18n_false() { return false; }
function compat_i18n_string() { return 'loaded'; }
function compat_i18n_mo() { return 'mo'; }
function compat_i18n_unknown_format() { return 'unknown-format'; }
function compat_i18n_empty_array() { return []; }
function compat_i18n_files() { return [COMPAT_I18N_DATA . '/languages/de_DE.mo']; }
function compat_i18n_de_DE() { return 'de_DE'; }
function compat_i18n_es_ES() { return 'es_ES'; }
function compat_i18n_ja_JP() { return 'ja_JP'; }
function compat_i18n_context_mo() { return COMPAT_I18N_DATA . '/pomo/context.mo'; }
function compat_i18n_missing_file() { return COMPAT_I18N_DATA . '/pomo/missing.l10n.php'; }
function compat_i18n_lang_dir() { return COMPAT_I18N_DATA . '/plugins/custom-internationalized-plugin/languages/'; }
