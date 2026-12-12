<?php

declare(strict_types=1);

/**
 * Sets up the plugin header and path scenarios the same way on both sides: WordPress's own files, `wp_options`, a
 *  fixture plugins directory, and the helpers the scenarios call.
 *
 *  `SPEEDYSPEC_COMPAT_WP_ROOT` is the release to load from and `SPEEDYSPEC_COMPAT_PORT` whether the native port is
 *  loaded. The recorder loads WordPress's hooks (`plugin.php`, which also declares the plugin path functions), object
 *  cache and `wpdb`; the port's side loads none of them (they are native), and its release copies of `functions.php`
 *  and `option.php` have the ported functions removed. Both need MySQL, through `SPEEDYSPEC_TEST_MYSQL_URL`, for
 *  `uninstall_plugins`.
 *
 *  The fixture directory is made here, under the system's temporary directory (`{base}`): `plugins/` is
 *  `WP_PLUGIN_DIR`, `mu-plugins/` is `WPMU_PLUGIN_DIR`, `real/` holds the target of a symlinked plugin, and `files/`
 *  the header files. Helpers take paths with `{base}`, `{plugins}` and `{mu}` in them, and report paths with the
 *  base directory as `{base}`, so a recording replays on any machine.
 *
 *  `SPEEDYSPEC_COMPAT_MULTISITE` (false when undefined) makes the install a multisite one.
 */

if (!defined('SPEEDYSPEC_COMPAT_MULTISITE'))
{
    define('SPEEDYSPEC_COMPAT_MULTISITE', false);
}
if (SPEEDYSPEC_COMPAT_MULTISITE)
{
    foreach ([
        'MULTISITE' => true,
        'SUBDOMAIN_INSTALL' => false,
        'DOMAIN_CURRENT_SITE' => 'example.org',
        'PATH_CURRENT_SITE' => '/',
        'SITE_ID_CURRENT_SITE' => 1,
        'BLOG_ID_CURRENT_SITE' => 1,
    ] as $speedyspec_name => $speedyspec_value)
    {
        if (!defined($speedyspec_name))
        {
            define($speedyspec_name, $speedyspec_value);
        }
    }
}

$speedyspec_url = getenv('SPEEDYSPEC_TEST_MYSQL_URL');
if (!$speedyspec_url)
{
    throw new RuntimeException('the plugin header scenarios need MySQL: set SPEEDYSPEC_TEST_MYSQL_URL');
}
$speedyspec_db = parse_url($speedyspec_url);

/**
 * The fixture directory, made once: the same files on both sides, written only when they differ.
 */
function speedyspec_compat_plugins_base(): string
{
    static $base = null;
    if (null !== $base)
    {
        return $base;
    }
    $root = rtrim((string) realpath(sys_get_temp_dir()), '/') . '/speedyspec-compat-plugin-headers';
    $files = [
        'plugins/hello/hello.php' => "<?php\n/**\n * Plugin Name: Hello Compat\n * Plugin URI: https://example.org/hello\n"
            . " * Description: A plugin header. */\n * Version: 1.2.3\n * Requires at least: 6.0\n"
            . " * Requires PHP: 8.1\n * Author: Compat ?> Author\n * License: GPLv2\n * Text Domain: hello\n"
            . " * Network: true\n */\n",
        'plugins/single.php' => "<?php\n/*\nPlugin Name: Single File\nVersion:0\nAuthor: 0\nDescription:   \n*/\n",
        'real/linked/linked.php' => "<?php\n/* Plugin Name: Linked */\n",
        'mu-plugins/mu.php' => "<?php\n// Plugin Name: Must Use\n",
        'files/style.css' => "/*\nTheme Name: Compat Theme\nTheme URI: http://example.org/\n"
            . "Description: The <a href=\"http://example.org/\">theme</a>.\nVersion: 1.6\nAuthor: Compat\n"
            . "Template: parent\n*/\n",
        'files/crlf.php' => "<?php\r\n/**\r\n * Plugin Name: Windows Lines\r\n * Version: 2.0\r\n */\r\n",
        'files/cr.php' => "<?php\r/**\r * Plugin Name: Old Mac\r * Description: CR only\r */\r",
        'files/late.php' => "<?php\n/*" . str_repeat('x', 8200) . "*/\n/* Plugin Name: Too Late */\n",
        'files/edge.php' => "<?php\n/*" . str_repeat('y', 8192 - 23) . "\n * Version: 9.8.7654321\n",
        'files/bytes.php' => "<?php\n/**\n * Plugin Name: Caf\xe9 \xff\xfe\n * Author: \xc3\xa9t\xc3\xa9\n * N\xe9me: latin1\n */\n",
        'files/prefixes.php' => "<?php Template Name: Inline\n\t# Author:   Hash   \n@ Version: at\n"
            . " Description: spaced\nplugin name: lower case\n PLUGIN NAME: upper case\n",
        'files/extras.php' => "<?php\n/*\nPlugin Name: Extras\nLicense: MIT\n7: seven\nText Domain: extras\n"
            . "Update URI: false\n*/\n",
        'files/empty.php' => '',
    ];
    foreach ($files as $path => $content)
    {
        $file = "$root/$path";
        if (!is_dir(dirname($file)))
        {
            @mkdir(dirname($file), 0777, true);
        }
        if (!is_file($file) || file_get_contents($file) !== $content)
        {
            $temp = $file . '.' . getmypid() . '.tmp';
            file_put_contents($temp, $content);
            rename($temp, $file);
        }
    }
    $link = "$root/plugins/linked-plugin";
    if (!is_link($link))
    {
        @symlink("$root/real/linked", $link);
    }
    return $base = $root;
}

foreach ([
    'ABSPATH' => SPEEDYSPEC_COMPAT_WP_ROOT,
    'WPINC' => 'wp-includes',
    'WP_CONTENT_DIR' => SPEEDYSPEC_COMPAT_WP_ROOT . 'wp-content',
    'WP_PLUGIN_DIR' => speedyspec_compat_plugins_base() . '/plugins',
    'WPMU_PLUGIN_DIR' => speedyspec_compat_plugins_base() . '/mu-plugins',
    'WP_DEBUG' => false,
    'WP_DEBUG_DISPLAY' => false,
    'KB_IN_BYTES' => 1024,
    'DB_NAME' => ltrim($speedyspec_db['path'] ?? '', '/'),
    'DB_USER' => urldecode($speedyspec_db['user'] ?? ''),
    'DB_PASSWORD' => urldecode($speedyspec_db['pass'] ?? ''),
    'DB_HOST' => ($speedyspec_db['host'] ?? 'localhost') . (isset($speedyspec_db['port']) ? ':' . $speedyspec_db['port'] : ''),
    'DB_CHARSET' => 'utf8mb4',
    'DB_COLLATE' => '',
] as $speedyspec_name => $speedyspec_value)
{
    if (!defined($speedyspec_name))
    {
        define($speedyspec_name, $speedyspec_value);
    }
}

if (!function_exists('__'))
{
    /**
     * Translates nothing: l10n.php is not loaded.
     */
    function __($text, $domain = 'default')
    {
        return $text;
    }
}

if (!function_exists('_x'))
{
    /**
     * Translates nothing, with a context: l10n.php is not loaded.
     */
    function _x($text, $context, $domain = 'default')
    {
        return $text;
    }
}

/**
 * A path with `{base}`, `{plugins}` and `{mu}` replaced by the fixture directories.
 */
function speedyspec_compat_plugins_path($path)
{
    if (!is_string($path))
    {
        return $path;
    }
    return strtr($path, [
        '{plugins}' => WP_PLUGIN_DIR,
        '{mu}' => WPMU_PLUGIN_DIR,
        '{base}' => speedyspec_compat_plugins_base(),
    ]);
}

/**
 * A reported value with the fixture directory written as `{base}`.
 *
 * @return mixed
 */
function speedyspec_compat_plugins_report($value)
{
    if (is_string($value))
    {
        return str_replace(speedyspec_compat_plugins_base(), '{base}', $value);
    }
    if (is_array($value))
    {
        $out = [];
        foreach ($value as $key => $item)
        {
            $out[speedyspec_compat_plugins_report($key)] = speedyspec_compat_plugins_report($item);
        }
        return $out;
    }
    return $value;
}

/** @var list<array<string, mixed>> The `_doing_it_wrong()` notices and `uninstall_plugins` updates since the last report. */
$GLOBALS['speedyspec_compat_plugins_log'] = [];

/**
 * Records a `_doing_it_wrong()` notice.
 */
function speedyspec_compat_plugins_notice($function, $message, $version): void
{
    $GLOBALS['speedyspec_compat_plugins_log'][] = ['notice' => [$function, $message, $version]];
}

/**
 * Records an `uninstall_plugins` update, and hands the value on.
 */
function speedyspec_compat_plugins_update($value, $old_value)
{
    $GLOBALS['speedyspec_compat_plugins_log'][] = ['update' => speedyspec_compat_plain($value)];
    return $value;
}

/**
 * A value as plain data the driver can report: a callback a fixture made stays its label, any other object its
 *  class.
 *
 * @return mixed
 */
function speedyspec_compat_plain($value)
{
    if (is_array($value))
    {
        return array_map('speedyspec_compat_plain', $value);
    }
    if (is_object($value))
    {
        $label = SpeedySpecCompat::$labels[spl_object_id($value)] ?? null;
        return null !== $label ? ['callback' => $label] : ['class' => get_class($value)];
    }
    return $value;
}

/**
 * `$wp_plugin_paths`' entries as an array (WordPress keeps an array, the port an object over the Rust map).
 *
 * @return array<string, string>|string
 */
function speedyspec_compat_plugins_paths()
{
    $paths = $GLOBALS['wp_plugin_paths'] ?? null;
    if (!is_iterable($paths))
    {
        return get_debug_type($paths);
    }
    $out = [];
    foreach ($paths as $dir => $real)
    {
        $out[$dir] = $real;
    }
    return speedyspec_compat_plugins_report($out);
}

/**
 * The log since the last report, emptied.
 *
 * @return list<array<string, mixed>>
 */
function speedyspec_compat_plugins_drain(): array
{
    $log = $GLOBALS['speedyspec_compat_plugins_log'];
    $GLOBALS['speedyspec_compat_plugins_log'] = [];
    return $log;
}

/**
 * Runs `$work` and reports what it answered (or threw) with `$wp_plugin_paths` and the log after it.
 *
 * @return array<string, mixed>
 */
function speedyspec_compat_plugins_after(callable $work): array
{
    try
    {
        $answer = speedyspec_compat_plugins_report($work());
    }
    catch (Throwable $e)
    {
        $answer = ['threw' => get_class($e), 'message' => speedyspec_compat_plugins_report($e->getMessage())];
    }
    return [
        'answer' => $answer,
        'paths' => speedyspec_compat_plugins_paths(),
        'log' => speedyspec_compat_plugins_drain(),
    ];
}

/**
 * `get_file_data()` of a fixture file.
 *
 * @return array<string, mixed>
 */
function compat_plugins_file_data($file, $headers, $context = ''): array
{
    return speedyspec_compat_plugins_after(
        static fn () => get_file_data(speedyspec_compat_plugins_path($file), $headers, $context)
    );
}

/**
 * `plugin_basename()` of a path.
 *
 * @return array<string, mixed>
 */
function compat_plugins_basename($file): array
{
    return speedyspec_compat_plugins_after(static fn () => plugin_basename(speedyspec_compat_plugins_path($file)));
}

/**
 * `wp_register_plugin_realpath()` of a path.
 *
 * @return array<string, mixed>
 */
function compat_plugins_register_realpath($file): array
{
    return speedyspec_compat_plugins_after(
        static fn () => wp_register_plugin_realpath(speedyspec_compat_plugins_path($file))
    );
}

/**
 * `plugin_dir_path()` of a path.
 *
 * @return array<string, mixed>
 */
function compat_plugins_dir_path($file): array
{
    return speedyspec_compat_plugins_after(static fn () => plugin_dir_path(speedyspec_compat_plugins_path($file)));
}

/**
 * `$wp_plugin_paths = $paths` (directories and real paths with placeholders), as wp-settings.php or a plugin
 *  assigns it.
 *
 * @return array<string, mixed>
 */
function compat_plugins_set_paths($paths): array
{
    if (is_array($paths))
    {
        $expanded = [];
        foreach ($paths as $dir => $real)
        {
            $expanded[speedyspec_compat_plugins_path($dir)] = speedyspec_compat_plugins_path($real);
        }
        $paths = $expanded;
    }
    return speedyspec_compat_plugins_after(static function () use ($paths)
    {
        $GLOBALS['wp_plugin_paths'] = $paths;
        return null;
    });
}

/**
 * Writes, reads, checks and unsets one `$wp_plugin_paths` entry through the global, as a plugin would.
 *
 * @return array<string, mixed>
 */
function compat_plugins_touch_paths($dir, $real): array
{
    return speedyspec_compat_plugins_after(static function () use ($dir, $real)
    {
        global $wp_plugin_paths;
        $dir = speedyspec_compat_plugins_path($dir);
        $wp_plugin_paths[$dir] = speedyspec_compat_plugins_path($real);
        $seen = [isset($wp_plugin_paths[$dir]), $wp_plugin_paths[$dir], count($wp_plugin_paths)];
        $seen[] = plugin_basename(speedyspec_compat_plugins_path($real) . '/x.php');
        unset($wp_plugin_paths[$dir]);
        $seen[] = isset($wp_plugin_paths[$dir]);
        return $seen;
    });
}

/**
 * `register_{activation,deactivation}_hook()`, then whether the action has the callback and what firing it runs.
 *
 * @return array<string, mixed>
 */
function compat_plugins_hook(string $which, $file, $callback): array
{
    return speedyspec_compat_plugins_after(static function () use ($which, $file, $callback)
    {
        $register = "register_{$which}_hook";
        $prefix = 'activation' === $which ? 'activate_' : 'deactivate_';
        $register(speedyspec_compat_plugins_path($file), $callback);
        $hook = $prefix . plugin_basename(speedyspec_compat_plugins_path($file));
        $has = has_action($hook, $callback);
        do_action($hook, true);
        return [$hook, $has];
    });
}

/**
 * `register_uninstall_hook()`, then `uninstall_plugins` (with the updates and notices it caused in the log).
 *
 * @return array<string, mixed>
 */
function compat_plugins_uninstall($file, $callback): array
{
    return speedyspec_compat_plugins_after(static function () use ($file, $callback)
    {
        $returned = register_uninstall_hook(speedyspec_compat_plugins_path($file), $callback);
        return [$returned, speedyspec_compat_plain(get_option('uninstall_plugins'))];
    });
}

/**
 * Stores `uninstall_plugins` as a scenario's starting point.
 */
function compat_plugins_seed_uninstall($value): bool
{
    $done = update_option('uninstall_plugins', $value);
    speedyspec_compat_plugins_drain();
    return $done;
}

/**
 * `extra_plugin_headers` adding three headers, one of them numeric and one a default header's name.
 *
 * @return list<int|string>
 */
function speedyspec_compat_plugins_extra_headers($headers)
{
    return array_merge((array) $headers, ['License', 'Plugin Name', '7', 7]);
}

/**
 * `extra_theme_headers` answering a string, which `array_combine()` refuses.
 */
function speedyspec_compat_plugins_extra_string($headers)
{
    return 'License';
}

/**
 * `extra_plugin_headers` answering an empty array: no extras.
 *
 * @return array<never>
 */
function speedyspec_compat_plugins_extra_none($headers)
{
    return [];
}

/**
 * A static uninstall callback.
 */
final class SpeedySpecCompatUninstall
{
    public static function run(): void
    {
    }

    public function method(): void
    {
    }
}

/**
 * An uninstall callback function.
 */
function speedyspec_compat_plugins_uninstall(): void
{
}

/**
 * An object whose method a scenario passes as an uninstall callback.
 */
function compat_plugins_object_method($file): array
{
    return compat_plugins_uninstall($file, [new SpeedySpecCompatUninstall(), 'method']);
}

/**
 * A closure as an uninstall callback: RC2 lets it through to `update_option()`, which cannot serialize it.
 */
function compat_plugins_closure($file): array
{
    return compat_plugins_uninstall($file, static function (): void
    {
    });
}

if (!SPEEDYSPEC_COMPAT_PORT)
{
    require ABSPATH . WPINC . '/plugin.php';
}
require ABSPATH . WPINC . '/load.php';
require ABSPATH . WPINC . '/compat.php';
require ABSPATH . WPINC . '/formatting.php';
require ABSPATH . WPINC . '/functions.php';
require ABSPATH . WPINC . '/kses.php';
if (SPEEDYSPEC_COMPAT_MULTISITE)
{
    require ABSPATH . WPINC . '/class-wp-network.php';
    require ABSPATH . WPINC . '/ms-network.php';
    // ms-settings.php: the current network and site, before the object cache reads the blog id.
    $GLOBALS['blog_id'] = 1;
    $GLOBALS['site_id'] = 1;
    $GLOBALS['current_site'] = new WP_Network((object) [
        'id' => 1,
        'domain' => 'example.org',
        'path' => '/',
        'blog_id' => 1,
        'site_name' => 'Compat Network',
        'cookie_domain' => 'example.org',
    ]);
}
if (!SPEEDYSPEC_COMPAT_PORT)
{
    require ABSPATH . WPINC . '/class-wp-object-cache.php';
    require ABSPATH . WPINC . '/cache.php';
    require ABSPATH . WPINC . '/class-wpdb.php';
    $GLOBALS['wpdb'] = new wpdb(DB_USER, DB_PASSWORD, DB_NAME, DB_HOST);
}
$GLOBALS['wpdb']->set_prefix('wp_');
if (SPEEDYSPEC_COMPAT_MULTISITE)
{
    // ms-settings.php: on multisite, set_prefix() leaves the blog tables to set_blog_id().
    $GLOBALS['wpdb']->set_blog_id(1, 1);
}
wp_cache_init();
// wp_start_object_cache()'s global groups.
wp_cache_add_global_groups(
    ['blog-details', 'blog-id-cache', 'blog-lookup', 'blog_meta', 'global-posts', 'image_editor', 'networks',
        'network-queries', 'sites', 'site-details', 'site-options', 'site-queries', 'site-transient', 'theme_files',
        'translation_files', 'rss', 'users', 'user-queries', 'user_meta', 'useremail', 'userlogins', 'userslugs']
);
// `init` has run, so `wp_load_translations_early()` (called by wpdb on invalid text) loads no l10n.php beside the
// stubs above.
do_action('init');

/**
 * Creates `wp_options` if needed and empties it but for `siteurl`, `home` and `blogname`.
 */
function speedyspec_compat_plugins_options_table(): void
{
    global $wpdb;
    $wpdb->suppress_errors(true);
    $wpdb->query(
        "CREATE TABLE IF NOT EXISTS wp_options (option_id bigint(20) unsigned NOT NULL auto_increment, "
        . "option_name varchar(191) NOT NULL default '', option_value longtext NOT NULL, "
        . "autoload varchar(20) NOT NULL default 'yes', PRIMARY KEY (option_id), "
        . "UNIQUE KEY option_name (option_name), KEY autoload (autoload)) "
        . "DEFAULT CHARSET=utf8mb4 COLLATE=utf8mb4_unicode_520_ci"
    );
    $wpdb->query('TRUNCATE TABLE wp_options');
    foreach (['siteurl' => 'http://example.org', 'home' => 'http://example.org', 'blogname' => 'Compat'] as $name => $value)
    {
        $wpdb->insert($wpdb->options, ['option_name' => $name, 'option_value' => $value, 'autoload' => 'on']);
    }
    if (SPEEDYSPEC_COMPAT_MULTISITE)
    {
        $wpdb->query(
            "CREATE TABLE IF NOT EXISTS wp_sitemeta (meta_id bigint(20) unsigned NOT NULL auto_increment, "
            . "site_id bigint(20) unsigned NOT NULL default '0', meta_key varchar(255) default NULL, "
            . "meta_value longtext, PRIMARY KEY (meta_id), KEY meta_key (meta_key(191)), KEY site_id (site_id)) "
            . "DEFAULT CHARSET=utf8mb4 COLLATE=utf8mb4_unicode_520_ci"
        );
        $wpdb->query('TRUNCATE TABLE wp_sitemeta');
    }
    $wpdb->suppress_errors(false);
}

/**
 * Prepares each scenario: an emptied `wp_options` and cache, `$wp_plugin_paths` as wp-settings.php leaves it, and
 *  the notice and update recorders.
 */
function speedyspec_compat_area_setup(): void
{
    speedyspec_compat_plugins_options_table();
    wp_cache_flush();
    // wp-settings.php L520.
    $GLOBALS['wp_plugin_paths'] = array();
    remove_action('doing_it_wrong_run', 'speedyspec_compat_plugins_notice');
    add_action('doing_it_wrong_run', 'speedyspec_compat_plugins_notice', 10, 3);
    remove_filter('pre_update_option_uninstall_plugins', 'speedyspec_compat_plugins_update');
    add_filter('pre_update_option_uninstall_plugins', 'speedyspec_compat_plugins_update', 10, 2);
    $GLOBALS['speedyspec_compat_plugins_log'] = [];
    SpeedySpecCompat::$report_globals = false;
    SpeedySpecCompat::$exact_bytes = true;
}
