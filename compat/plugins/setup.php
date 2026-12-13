<?php

declare(strict_types=1);

/**
 * Sets up the plugin read scenarios the same way on both sides: WordPress's own files (the admin's `plugin.php` and
 *  `file.php` among them), `wp_options`, a fixture content directory, and the helpers the scenarios call.
 *
 *  `SPEEDYSPEC_COMPAT_WP_ROOT` is the release to load from and `SPEEDYSPEC_COMPAT_PORT` whether the native port is
 *  loaded. The recorder loads WordPress's hooks (`plugin.php`), object cache and `wpdb`; the port's side loads none of
 *  them (they are native), and its release copies of `functions.php`, `option.php`, `plugin.php` and the admin's
 *  `plugin.php` and `file.php` have the ported functions removed. Both need MySQL, through
 *  `SPEEDYSPEC_TEST_MYSQL_URL`, for `active_plugins` and the network's `active_sitewide_plugins`.
 *
 *  The fixture directory is made here, under the system's temporary directory (`{base}`): `content/` is
 *  `WP_CONTENT_DIR` (with two drop-ins), `content/plugins/` is `WP_PLUGIN_DIR` and `content/mu-plugins/` is
 *  `WPMU_PLUGIN_DIR`. `SPEEDYSPEC_PLUGINS_FIXTURE` (default `speedyspec-compat-plugins`) names it, so WordPress's own
 *  tests, which write into those directories, use a copy of their own. Helpers report paths with the base directory
 *  as `{base}`, so a recording replays on any machine.
 *
 *  l10n.php, link-template.php and capabilities are not loaded: `translate()` and its kin, the text domain loaders,
 *  `get_bloginfo()`, `admin_url()`, `network_admin_url()` and `current_user_can()` are stubs, the same on both sides,
 *  that fire WordPress's filters as WordPress's own do.
 *
 *  `SPEEDYSPEC_COMPAT_MULTISITE` (false when undefined) makes the install a multisite one.
 */

if (!defined('SPEEDYSPEC_COMPAT_MULTISITE'))
{
    define('SPEEDYSPEC_COMPAT_MULTISITE', false);
}
if (!defined('SPEEDYSPEC_PLUGINS_FIXTURE'))
{
    define('SPEEDYSPEC_PLUGINS_FIXTURE', 'speedyspec-compat-plugins');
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
    throw new RuntimeException('the plugin read scenarios need MySQL: set SPEEDYSPEC_TEST_MYSQL_URL');
}
$speedyspec_db = parse_url($speedyspec_url);

/**
 * The fixture files, by path under the base directory.
 *
 * @return array<string, string>
 */
function speedyspec_compat_reads_files(): array
{
    return [
        'content/plugins/alpha/alpha.php' => "<?php\n/**\n * Plugin Name: Alpha <em>Plugin</em> <script>x</script>\n"
            . " * Plugin URI: https://example.org/alpha?a=1&b=2\n"
            . " * Description: Alpha's \"description\" -- with <strong>markup</strong>, <img src=x> and <cite>a cite</cite>.\n"
            . " * Version: 1.0 <b>beta</b>\n * Author: Alpha <a href=\"https://example.org/a\">Team</a>\n"
            . " * Author URI: https://example.org/author\n * Text Domain: alpha\n * Domain Path: /languages\n"
            . " * Requires at least: 5.0\n * Requires PHP: 7.4\n */\n",
        'content/plugins/alpha/includes/helper.php' => "<?php\n// A helper.\n",
        'content/plugins/alpha/includes/deep/deeper.php' => "<?php\n// Deeper.\n",
        'content/plugins/alpha/readme.txt' => "Alpha\n",
        'content/plugins/alpha/node_modules/dep.js' => "// dep\n",
        'content/plugins/alpha/vendor/lib.php' => "<?php\n",
        'content/plugins/alpha/.hidden.php' => "<?php\n/* Plugin Name: Hidden In Folder */\n",
        'content/plugins/alpha/second.php' => "<?php\n/* Plugin Name: Alpha Second */\n",
        'content/plugins/beta.php' => "<?php\n/*\nPlugin Name: beta single\nNetwork: TRUE\n*/\n",
        'content/plugins/hello.php' => "<?php\n/*\nPlugin Name: Hello Fixture\nPlugin URI: http://example.org/hello\n"
            . "Description: It's a \"hello\" -- plugin...\nAuthor: Matt\nAuthor URI: http://example.org/matt\n"
            . "Version: 2.0\n*/\n",
        'content/plugins/sitewide/sitewide.php' => "<?php\n/*\nPlugin Name: Sitewide Old\nSite Wide Only: true\n*/\n",
        'content/plugins/gamma10/gamma.php' => "<?php\n/* Plugin Name: Gamma 10 */\n",
        'content/plugins/gamma9/gamma.php' => "<?php\n/* Plugin Name: Gamma 9 */\n",
        'content/plugins/gamma9/other.php' => "<?php\n/* Plugin Name: gamma 9 */\n",
        'content/plugins/needs-php.php' => "<?php\n/*\nPlugin Name: Needs PHP\nRequires PHP: 99.0\n*/\n",
        'content/plugins/needs-wp.php' => "<?php\n/*\nPlugin Name: Needs WP\nRequires at least: 99.0\n*/\n",
        'content/plugins/needs-both.php' => "<?php\n/*\nPlugin Name: Needs Both\nRequires at least: 99.0\n"
            . "Requires PHP: 99.1\n*/\n",
        'content/plugins/needs-deps.php' => "<?php\n/*\nPlugin Name: Needs Deps\nRequires Plugins: alpha, missing-plugin\n*/\n",
        'content/plugins/noheader.php' => "<?php\n// No header here.\n",
        'content/plugins/.dot.php' => "<?php\n/* Plugin Name: Dotfile */\n",
        'content/plugins/notes.txt' => "Plugin Name: Not PHP\n",
        'content/mu-plugins/mu-one.php' => "<?php\n/* Plugin Name: MU One\nVersion: 3 */\n",
        'content/mu-plugins/mu-noname.php' => "<?php\n// Must use, no name.\n",
        'content/mu-plugins/zeta.php' => "<?php\n/* Plugin Name: aardvark */\n",
        'content/mu-plugins/index.php' => "<?php // Silence is golden.",
        'content/mu-plugins/readme.txt' => "Plugin Name: Not PHP\n",
        'content/advanced-cache.php' => "<?php\n/*\nPlugin Name: Cache Dropin\nDescription: Caches.\n*/\n",
        'content/db.php' => "<?php\n// A custom database class.\n",
        'content/sunrise.php' => "<?php\n/* Plugin Name: Sunrise */\n",
        'content/not-a-dropin.php' => "<?php\n/* Plugin Name: Not A Dropin */\n",
    ];
}

/**
 * The fixture directory, made once per request: the same files on both sides, written only when they differ, and an
 *  empty folder in the alpha plugin.
 */
function speedyspec_compat_reads_base(): string
{
    static $base = null;
    if (null !== $base)
    {
        return $base;
    }
    $root = rtrim((string) realpath(sys_get_temp_dir()), '/') . '/' . SPEEDYSPEC_PLUGINS_FIXTURE;
    foreach (speedyspec_compat_reads_files() as $path => $content)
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
    if (!is_dir("$root/content/plugins/alpha/empty"))
    {
        @mkdir("$root/content/plugins/alpha/empty", 0777, true);
    }
    return $base = $root;
}

foreach ([
    'ABSPATH' => SPEEDYSPEC_COMPAT_WP_ROOT,
    'WPINC' => 'wp-includes',
    'WP_CONTENT_DIR' => speedyspec_compat_reads_base() . '/content',
    'WP_PLUGIN_DIR' => speedyspec_compat_reads_base() . '/content/plugins',
    'WPMU_PLUGIN_DIR' => speedyspec_compat_reads_base() . '/content/mu-plugins',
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

/** @var array<string, true> The text domains the `load_plugin_textdomain()` stub loaded. */
$GLOBALS['speedyspec_compat_reads_domains'] = [];

/** @var array<string, bool> What the `current_user_can()` stub answers, by capability. */
$GLOBALS['speedyspec_compat_reads_caps'] = [];

/** @var list<array<string, mixed>> The text domain loads and deprecation notices since the last report. */
$GLOBALS['speedyspec_compat_reads_log'] = [];

if (!function_exists('translate'))
{
    /**
     * `translate()` without translations: l10n.php's filters, in its order.
     */
    function translate($text, $domain = 'default')
    {
        $translation = apply_filters('gettext', $text, $text, $domain);
        return apply_filters("gettext_{$domain}", $translation, $text, $domain);
    }
}

if (!function_exists('__'))
{
    /**
     * `__()`, as l10n.php has it.
     */
    function __($text, $domain = 'default')
    {
        return translate($text, $domain);
    }
}

if (!function_exists('translate_with_gettext_context'))
{
    /**
     * `translate_with_gettext_context()` without translations: l10n.php's filters, in its order.
     */
    function translate_with_gettext_context($text, $context, $domain = 'default')
    {
        $translation = apply_filters('gettext_with_context', $text, $text, $context, $domain);
        return apply_filters("gettext_with_context_{$domain}", $translation, $text, $context, $domain);
    }
}

if (!function_exists('_x'))
{
    /**
     * `_x()`, as l10n.php has it.
     */
    function _x($text, $context, $domain = 'default')
    {
        return translate_with_gettext_context($text, $context, $domain);
    }
}

if (!function_exists('_n'))
{
    /**
     * `_n()` without translations: the singular for 1, l10n.php's filters, in its order.
     */
    function _n($single, $plural, $number, $domain = 'default')
    {
        $translation = 1 === (int) $number ? $single : $plural;
        $translation = apply_filters('ngettext', $translation, $single, $plural, $number, $domain);
        return apply_filters("ngettext_{$domain}", $translation, $single, $plural, $number, $domain);
    }
}

if (!function_exists('is_textdomain_loaded'))
{
    /**
     * Whether the `load_plugin_textdomain()` stub loaded the domain.
     */
    function is_textdomain_loaded($domain)
    {
        return isset($GLOBALS['speedyspec_compat_reads_domains'][$domain]);
    }
}

if (!function_exists('load_plugin_textdomain'))
{
    /**
     * Records the load (its domain and the plugin-relative path) and marks the domain loaded; no file is read.
     */
    function load_plugin_textdomain($domain, $deprecated = false, $plugin_rel_path = false)
    {
        $GLOBALS['speedyspec_compat_reads_log'][] = ['load_plugin_textdomain' => [$domain, $plugin_rel_path]];
        $GLOBALS['speedyspec_compat_reads_domains'][$domain] = true;
        return false;
    }
}

if (!function_exists('wp_get_list_item_separator'))
{
    /**
     * l10n.php's answer without a `WP_Locale`.
     */
    function wp_get_list_item_separator()
    {
        return __(', ');
    }
}

if (!function_exists('get_bloginfo'))
{
    /**
     * `get_bloginfo( 'version' )`: the global `$wp_version`, as general-template.php reads it.
     */
    function get_bloginfo($show = '', $filter = 'raw')
    {
        return 'version' === $show ? $GLOBALS['wp_version'] : '';
    }
}

if (!function_exists('admin_url'))
{
    /**
     * `admin_url()` over the fixture site, through its `admin_url` filter.
     */
    function admin_url($path = '', $scheme = 'admin')
    {
        $url = 'http://example.org/wp-admin/' . ltrim((string) $path, '/');
        return apply_filters('admin_url', $url, $path, null, $scheme);
    }
}

if (!function_exists('network_admin_url'))
{
    /**
     * `network_admin_url()` over the fixture network, through its `network_admin_url` filter.
     */
    function network_admin_url($path = '', $scheme = 'admin')
    {
        $url = 'http://example.org/wp-admin/network/' . ltrim((string) $path, '/');
        return apply_filters('network_admin_url', $url, $path, $scheme);
    }
}

if (!function_exists('current_user_can'))
{
    /**
     * What the scenario granted (`compat_reads_grant()`).
     */
    function current_user_can($capability, ...$args)
    {
        return (bool) ($GLOBALS['speedyspec_compat_reads_caps'][$capability] ?? false);
    }
}

/**
 * A reported value with the fixture directory written as `{base}`, and a `WP_Error` as its codes, messages and data.
 *
 * @return mixed
 */
function speedyspec_compat_reads_report($value)
{
    if (is_string($value))
    {
        return str_replace(speedyspec_compat_reads_base(), '{base}', $value);
    }
    if ($value instanceof WP_Error)
    {
        return ['wp_error' => [
            'codes' => $value->get_error_codes(),
            'messages' => speedyspec_compat_reads_report($value->get_error_messages()),
            'data' => speedyspec_compat_reads_report($value->get_error_data()),
        ]];
    }
    if (is_array($value))
    {
        $out = [];
        foreach ($value as $key => $item)
        {
            $out[speedyspec_compat_reads_report($key)] = speedyspec_compat_reads_report($item);
        }
        return $out;
    }
    return $value;
}

/**
 * A path with `{base}`, `{content}`, `{plugins}` and `{mu}` replaced by the fixture directories.
 *
 * @return mixed
 */
function speedyspec_compat_reads_path($path)
{
    if (!is_string($path))
    {
        return $path;
    }
    return strtr($path, [
        '{plugins}' => WP_PLUGIN_DIR,
        '{mu}' => WPMU_PLUGIN_DIR,
        '{content}' => WP_CONTENT_DIR,
        '{base}' => speedyspec_compat_reads_base(),
    ]);
}

/**
 * Records a deprecation notice.
 */
function speedyspec_compat_reads_deprecated($function, $message, $version): void
{
    $GLOBALS['speedyspec_compat_reads_log'][] = ['deprecated_argument' => [$function, $message, $version]];
}

/**
 * The log since the last report, emptied.
 *
 * @return list<array<string, mixed>>
 */
function speedyspec_compat_reads_drain(): array
{
    $log = $GLOBALS['speedyspec_compat_reads_log'];
    $GLOBALS['speedyspec_compat_reads_log'] = [];
    return $log;
}

/**
 * Runs `$work` and reports what it answered (or threw) with the log after it.
 *
 * @return array<string, mixed>
 */
function speedyspec_compat_reads_after(callable $work): array
{
    try
    {
        $answer = speedyspec_compat_reads_report($work());
    }
    catch (Throwable $e)
    {
        $answer = ['threw' => get_class($e), 'message' => speedyspec_compat_reads_report($e->getMessage())];
    }
    return [
        'answer' => $answer,
        'log' => speedyspec_compat_reads_report(speedyspec_compat_reads_drain()),
    ];
}

/**
 * `get_plugins( $folder )`.
 *
 * @return array<string, mixed>
 */
function compat_reads_get_plugins($folder = ''): array
{
    return speedyspec_compat_reads_after(static fn () => get_plugins($folder));
}

/**
 * `wp_cache_get( 'plugins', 'plugins' )`: what `get_plugins()` cached.
 *
 * @return array<string, mixed>
 */
function compat_reads_cache(): array
{
    return speedyspec_compat_reads_after(static fn () => wp_cache_get('plugins', 'plugins'));
}

/**
 * `wp_cache_set( 'plugins', $value, 'plugins' )`, as a plugin or an earlier request left it.
 */
function compat_reads_seed_cache($value): bool
{
    return wp_cache_set('plugins', $value, 'plugins');
}

/**
 * `get_plugin_data()` of a fixture file.
 *
 * @return array<string, mixed>
 */
function compat_reads_plugin_data($file, $markup = true, $translate = true): array
{
    return speedyspec_compat_reads_after(
        static fn () => get_plugin_data(speedyspec_compat_reads_path($file), $markup, $translate)
    );
}

/**
 * `_get_plugin_data_markup_translate()` of a fixture file and a header array.
 *
 * @return array<string, mixed>
 */
function compat_reads_markup_translate($file, $data, $markup = true, $translate = true): array
{
    return speedyspec_compat_reads_after(
        static fn () => _get_plugin_data_markup_translate(speedyspec_compat_reads_path($file), $data, $markup, $translate)
    );
}

/**
 * `get_plugin_files( $plugin )`.
 *
 * @return array<string, mixed>
 */
function compat_reads_plugin_files($plugin): array
{
    return speedyspec_compat_reads_after(static fn () => get_plugin_files($plugin));
}

/**
 * `get_mu_plugins()`.
 *
 * @return array<string, mixed>
 */
function compat_reads_mu_plugins(): array
{
    return speedyspec_compat_reads_after(static fn () => get_mu_plugins());
}

/**
 * `get_dropins()`.
 *
 * @return array<string, mixed>
 */
function compat_reads_dropins(): array
{
    return speedyspec_compat_reads_after(static fn () => get_dropins());
}

/**
 * `_get_dropins()`.
 *
 * @return array<string, mixed>
 */
function compat_reads_dropin_table(): array
{
    return speedyspec_compat_reads_after(static fn () => _get_dropins());
}

/**
 * Calls a plugin read function by name with its arguments (`is_plugin_active()` and the rest).
 *
 * @return array<string, mixed>
 */
function compat_reads_call(string $function, ...$args): array
{
    return speedyspec_compat_reads_after(static fn () => $function(...array_map('speedyspec_compat_reads_path', $args)));
}

/**
 * Sets `active_plugins`.
 */
function compat_reads_activate($plugins): bool
{
    $done = update_option('active_plugins', $plugins);
    speedyspec_compat_reads_drain();
    return $done;
}

/**
 * Sets the network's `active_sitewide_plugins`.
 */
function compat_reads_activate_network($plugins): bool
{
    $done = update_site_option('active_sitewide_plugins', $plugins);
    speedyspec_compat_reads_drain();
    return $done;
}

/**
 * Sets (or with null, unsets) the `_paused_plugins` global, as recovery mode leaves it.
 */
function compat_reads_pause($paused): bool
{
    if (null === $paused)
    {
        unset($GLOBALS['_paused_plugins']);
    }
    else
    {
        $GLOBALS['_paused_plugins'] = $paused;
    }
    return true;
}

/**
 * Grants (or takes away) a capability for the `current_user_can()` stub.
 */
function compat_reads_grant(string $capability, bool $granted): bool
{
    $GLOBALS['speedyspec_compat_reads_caps'][$capability] = $granted;
    return $granted;
}

/**
 * Sets the `update_plugins` site transient, so `wp_clean_plugins_cache()` has one to delete.
 */
function compat_reads_seed_update_plugins(): bool
{
    return set_site_transient('update_plugins', 'stale');
}

/**
 * Reads the `update_plugins` site transient.
 *
 * @return mixed
 */
function compat_reads_update_plugins()
{
    return get_site_transient('update_plugins');
}

/**
 * A `validate_plugin_requirements` filter answering a `WP_Error`.
 */
function speedyspec_compat_reads_requirements_error($met, $plugin)
{
    return new WP_Error('compat_refused', 'Refused ' . $plugin, ['plugin' => $plugin]);
}

/**
 * An `editable_extensions` filter answering a string, which the reader casts to an array.
 */
function speedyspec_compat_reads_extensions_string($types, $plugin)
{
    return 'txt';
}

/**
 * An `extra_plugin_headers` filter adding one header.
 *
 * @return list<string>
 */
function speedyspec_compat_reads_extra_headers($headers)
{
    return array_merge((array) $headers, ['License']);
}

/**
 * A `plugin_files_exclusions` filter that also excludes `includes`.
 *
 * @return list<string>
 */
function speedyspec_compat_reads_exclude_includes($exclusions)
{
    return array_merge((array) $exclusions, ['includes']);
}

/**
 * A `gettext` filter that marks every translation, so the scenarios see where each string was translated.
 */
function speedyspec_compat_reads_mark_gettext($translation, $text, $domain)
{
    return "[$domain]$translation";
}

/**
 * A `gettext` filter that throws for the plugin's name and calls `is_plugin_active()` for every other string, so a
 *  native runs inside a callback of another native.
 */
function speedyspec_compat_reads_nested_gettext($translation, $text, $domain)
{
    if ('Hello Fixture' === $text)
    {
        throw new RuntimeException('nested translation');
    }
    is_plugin_active('alpha/alpha.php');
    return $translation;
}

if (!SPEEDYSPEC_COMPAT_PORT)
{
    require ABSPATH . WPINC . '/plugin.php';
}
require ABSPATH . WPINC . '/load.php';
require ABSPATH . WPINC . '/compat-utf8.php';
require ABSPATH . WPINC . '/compat.php';
require ABSPATH . WPINC . '/class-wp-token-map.php';
require ABSPATH . WPINC . '/utf8.php';
require ABSPATH . WPINC . '/class-wp-error.php';
require ABSPATH . WPINC . '/formatting.php';
require ABSPATH . WPINC . '/functions.php';
require ABSPATH . WPINC . '/kses.php';
require ABSPATH . WPINC . '/http.php';
// kses reads attributes through the HTML API.
foreach ([
    'html5-named-character-references.php', 'class-wp-html-attribute-token.php', 'class-wp-html-span.php',
    'class-wp-html-doctype-info.php', 'class-wp-html-text-replacement.php', 'class-wp-html-decoder.php',
    'class-wp-html-tag-processor.php', 'class-wp-html-unsupported-exception.php',
    'class-wp-html-active-formatting-elements.php', 'class-wp-html-open-elements.php', 'class-wp-html-token.php',
    'class-wp-html-stack-event.php', 'class-wp-html-processor-state.php', 'class-wp-html-processor.php',
] as $speedyspec_file)
{
    require ABSPATH . WPINC . '/html-api/' . $speedyspec_file;
}
(static function (): void
{
    require ABSPATH . WPINC . '/version.php';
    $GLOBALS['wp_version'] = $wp_version;
})();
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
// shortcodes.php's registry, which wptexturize() reads: none registered.
$GLOBALS['shortcode_tags'] = [];
require ABSPATH . WPINC . '/class-wp-plugin-dependencies.php';
require_once ABSPATH . 'wp-admin/includes/plugin.php';
require_once ABSPATH . 'wp-admin/includes/file.php';
// `init` has run, so `wp_load_translations_early()` (called by wpdb on invalid text) loads no l10n.php beside the
// stubs above.
do_action('init');

/**
 * Creates `wp_options` (and on multisite `wp_sitemeta`) if needed and empties it but for `siteurl`, `home` and
 *  `blogname`.
 */
function speedyspec_compat_reads_options_table(): void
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
 * Prepares each scenario: an emptied `wp_options` and cache, `$wp_plugin_paths` as wp-settings.php leaves it, no
 *  paused plugins, no capabilities and no loaded text domains, and the log recorders.
 */
function speedyspec_compat_area_setup(): void
{
    speedyspec_compat_reads_options_table();
    wp_cache_flush();
    // wp-settings.php L520.
    $GLOBALS['wp_plugin_paths'] = array();
    unset($GLOBALS['_paused_plugins']);
    $GLOBALS['speedyspec_compat_reads_caps'] = [];
    $GLOBALS['speedyspec_compat_reads_domains'] = [];
    remove_action('deprecated_argument_run', 'speedyspec_compat_reads_deprecated');
    add_action('deprecated_argument_run', 'speedyspec_compat_reads_deprecated', 10, 3);
    $GLOBALS['speedyspec_compat_reads_log'] = [];
    SpeedySpecCompat::$report_globals = false;
    SpeedySpecCompat::$exact_bytes = true;
    SpeedySpecCompat::$arguments = 'speedyspec_compat_reads_report';
}
