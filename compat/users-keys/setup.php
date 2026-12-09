<?php

declare(strict_types=1);
/**
 * Sets up the keys and nonces scenarios the same way on both sides: WordPress's own files, a fresh install's tables
 *  and roles (`populate_roles()`), and a fixture of two users, `admin` (administrator) and `sub` (subscriber), each
 *  named by label. On multisite, `admin` is a super admin and the keys live in `wp_sitemeta`.
 *
 *  `SPEEDYSPEC_COMPAT_WP_ROOT` is the release to load from and `SPEEDYSPEC_COMPAT_PORT` whether the native port is
 *  loaded. The recorder loads WordPress's hooks, object cache and `wpdb`; the port's side loads none of them (they
 *  are native). Both need MySQL, through `SPEEDYSPEC_TEST_MYSQL_URL`, on a database of the area's own: each scenario
 *  empties the tables, builds the fixture again, and empties the cache.
 *
 *  Constants are per request, so each scenario's first step, `compat_users_keys_begin()`, defines its keys and salts
 *  and presets the options a scenario imports, before anything calls `wp_salt()`. Its `static`s are per request too,
 *  so a scenario's steps run in order: the first `wp_salt()` of a request computes the duplicated constants (and
 *  calls `__()` for the default phrase) and generates what no constant or option gives.
 *
 *  The clock is the scenario's; a step's `clock` context moves it by that many seconds for the step. What is random
 *  is normalised in every reported string: a key or salt WordPress generated is `{generated}`, an imported one (an
 *  option the scenario preset) `{imported}`, the session token `{token}`, a nonce made with a generated key `{nonce}`
 *  (`{NONCE}` mutated), and any 32 or more lowercase hex digits (an HMAC, such as an unknown scheme's salt) `{hmac}`.
 *  `wp_hash()` is reported as its first ten characters and its length, never in full, and as `{random}` when its key
 *  was generated.
 *
 *  Generated keys are learned the same way on both sides, from what the `salt` filter is given (it runs on every
 *  `wp_salt()` call): each answer is split into the known constants, imported values and earlier generated keys,
 *  and a 64-character part none of them explains is a generated key. Nothing depends on `random_password`, which the
 *  port never fires. An answer that cannot be split so is reported as `{unexplained}`, never as itself.
 *
 *  The step helper, `compat_users_keys()`, runs `wp_salt`, `wp_hash`, `wp_nonce_tick`, `wp_create_nonce`,
 *  `wp_verify_nonce`, `check_admin_referer` or `check_ajax_referer` and reports its answer (or what it threw, or the
 *  `wp_die()` it stopped with), the key options after it, every watched hook, notice and PHP error in order, with
 *  their arguments, and, apart, the key options' site-option hooks and their priming (`option_hooks`).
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
    throw new RuntimeException('the keys scenarios need MySQL: set SPEEDYSPEC_TEST_MYSQL_URL');
}
$speedyspec_db = parse_url($speedyspec_url);

foreach ([
    'ABSPATH' => SPEEDYSPEC_COMPAT_WP_ROOT,
    'WPINC' => 'wp-includes',
    'WP_CONTENT_DIR' => SPEEDYSPEC_COMPAT_WP_ROOT . 'wp-content',
    'WP_CONTENT_URL' => 'http://example.org/wp-content',
    'WP_DEBUG' => false,
    'WP_DEBUG_DISPLAY' => false,
    'DB_NAME' => ltrim($speedyspec_db['path'] ?? '', '/'),
    'DB_USER' => urldecode($speedyspec_db['user'] ?? ''),
    'DB_PASSWORD' => urldecode($speedyspec_db['pass'] ?? ''),
    'DB_HOST' => ($speedyspec_db['host'] ?? 'localhost')
        . (isset($speedyspec_db['port']) ? ':' . $speedyspec_db['port'] : ''),
    'DB_CHARSET' => 'utf8mb4',
    'DB_COLLATE' => '',
    // wp_initial_constants()'s time constants and wp_functionality_constants()' (default-constants.php is not
    // loaded).
    'MINUTE_IN_SECONDS' => 60,
    'HOUR_IN_SECONDS' => 3600,
    'DAY_IN_SECONDS' => 86400,
    'WEEK_IN_SECONDS' => 604800,
    'MONTH_IN_SECONDS' => 2592000,
    'YEAR_IN_SECONDS' => 31536000,
    'KB_IN_BYTES' => 1024,
    'MB_IN_BYTES' => 1048576,
    'AUTOSAVE_INTERVAL' => 60,
    'EMPTY_TRASH_DAYS' => 30,
    'MEDIA_TRASH' => false,
    'WP_POST_REVISIONS' => true,
    'WP_CRON_LOCK_TIMEOUT' => 60,
] as $speedyspec_name => $speedyspec_value)
{
    if (!defined($speedyspec_name))
    {
        define($speedyspec_name, $speedyspec_value);
    }
}

/**
 * Translates as l10n.php's `translate()` does with no translation loaded: the text itself, through the `gettext` and
 *  `gettext_{$domain}` filters, so a step's log sees each call (l10n.php is not loaded).
 */
function __($text, $domain = 'default')
{
    $translation = apply_filters('gettext', $text, $text, $domain);
    return apply_filters("gettext_{$domain}", $translation, $text, $domain);
}

/**
 * Translates with a context as l10n.php's `translate_with_gettext_context()` does with no translation loaded.
 */
function _x($text, $context, $domain = 'default')
{
    $translation = apply_filters('gettext_with_context', $text, $text, $context, $domain);
    return apply_filters("gettext_with_context_{$domain}", $translation, $text, $context, $domain);
}

/**
 * Picks the singular or plural without translating: l10n.php is not loaded.
 */
function _n($single, $plural, $number, $domain = 'default')
{
    return 1 === (int) $number ? $single : $plural;
}

/**
 * Escapes for HTML what `__()` answers: l10n.php is not loaded.
 */
function esc_html__($text, $domain = 'default')
{
    return esc_html(__($text, $domain));
}

/**
 * Escapes for an attribute what `__()` answers: l10n.php is not loaded.
 */
function esc_attr__($text, $domain = 'default')
{
    return esc_attr(__($text, $domain));
}

/**
 * Registers plural strings without translating them, as l10n.php's own does (the post statuses' `label_count`).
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

/**
 * Answers the site's locale: l10n.php is not loaded.
 */
function get_locale()
{
    return 'en_US';
}

foreach ([
    // wp_cookie_constants() (default-constants.php is not loaded), with a fixed hash.
    'COOKIEHASH' => md5('http://example.org'),
    'USER_COOKIE' => 'wordpressuser_' . md5('http://example.org'),
    'PASS_COOKIE' => 'wordpresspass_' . md5('http://example.org'),
    'AUTH_COOKIE' => 'wordpress_' . md5('http://example.org'),
    'SECURE_AUTH_COOKIE' => 'wordpress_sec_' . md5('http://example.org'),
    'LOGGED_IN_COOKIE' => 'wordpress_logged_in_' . md5('http://example.org'),
    'TEST_COOKIE' => 'wordpress_test_cookie',
    'COOKIEPATH' => '/',
    'SITECOOKIEPATH' => '/',
    'ADMIN_COOKIE_PATH' => '/wp-admin',
    'PLUGINS_COOKIE_PATH' => '/wp-content/plugins',
    'COOKIE_DOMAIN' => false,
    'RECOVERY_MODE_COOKIE' => 'wordpress_rec_' . md5('http://example.org'),
    // No keys or salts here: each scenario's first step defines its own (compat_users_keys_begin()).
] as $speedyspec_name => $speedyspec_value)
{
    if (!defined($speedyspec_name))
    {
        define($speedyspec_name, $speedyspec_value);
    }
}

// l10n.php's locale functions (l10n.php is not loaded): they switch nothing, and a step's log records each call.
if (!function_exists('switch_to_user_locale'))
{
    /**
     * Switches nothing, and records the call.
     */
    function switch_to_user_locale($user_id)
    {
        speedyspec_compat_keys_ran('switch_to_user_locale', [$user_id]);
        return false;
    }
}
if (!function_exists('switch_to_locale'))
{
    /**
     * Switches nothing, and records the call.
     */
    function switch_to_locale($locale)
    {
        speedyspec_compat_keys_ran('switch_to_locale', [$locale]);
        return false;
    }
}
if (!function_exists('restore_previous_locale'))
{
    /**
     * Restores nothing, and records the call.
     */
    function restore_previous_locale()
    {
        speedyspec_compat_keys_ran('restore_previous_locale', []);
        return false;
    }
}
if (!function_exists('get_available_languages'))
{
    /**
     * Answers one installed language, `de_DE`.
     */
    function get_available_languages($dir = null)
    {
        return ['de_DE'];
    }
}
if (!function_exists('get_user_locale'))
{
    /**
     * Answers the site's locale: l10n.php is not loaded.
     */
    function get_user_locale($user = 0)
    {
        return 'en_US';
    }
}

if (!SPEEDYSPEC_COMPAT_PORT)
{
    require ABSPATH . WPINC . '/plugin.php';
}
require ABSPATH . WPINC . '/load.php';
// The port's release copies stub these two out (speedyspec-wp-utf8-php), as wp-settings.php orders them.
require ABSPATH . WPINC . '/compat-utf8.php';
require ABSPATH . WPINC . '/compat.php';
require ABSPATH . WPINC . '/class-wp-list-util.php';
require ABSPATH . WPINC . '/class-wp-token-map.php';
require ABSPATH . WPINC . '/utf8.php';
require ABSPATH . WPINC . '/class-wp-error.php';
require ABSPATH . WPINC . '/formatting.php';
require ABSPATH . WPINC . '/meta.php';
require ABSPATH . WPINC . '/functions.php';
require ABSPATH . WPINC . '/class-wp-meta-query.php';
require ABSPATH . WPINC . '/class-wp-matchesmapregex.php';
require ABSPATH . WPINC . '/kses.php';
// The HTML API kses uses on content a user without `unfiltered_html` saves.
require ABSPATH . WPINC . '/html-api/html5-named-character-references.php';
require ABSPATH . WPINC . '/html-api/class-wp-html-attribute-token.php';
require ABSPATH . WPINC . '/html-api/class-wp-html-span.php';
require ABSPATH . WPINC . '/html-api/class-wp-html-doctype-info.php';
require ABSPATH . WPINC . '/html-api/class-wp-html-text-replacement.php';
require ABSPATH . WPINC . '/html-api/class-wp-html-decoder.php';
require ABSPATH . WPINC . '/html-api/class-wp-html-tag-processor.php';
require ABSPATH . WPINC . '/html-api/class-wp-html-unsupported-exception.php';
require ABSPATH . WPINC . '/html-api/class-wp-html-active-formatting-elements.php';
require ABSPATH . WPINC . '/html-api/class-wp-html-open-elements.php';
require ABSPATH . WPINC . '/html-api/class-wp-html-token.php';
require ABSPATH . WPINC . '/html-api/class-wp-html-stack-event.php';
require ABSPATH . WPINC . '/html-api/class-wp-html-processor-state.php';
require ABSPATH . WPINC . '/html-api/class-wp-html-processor.php';
require ABSPATH . WPINC . '/capabilities.php';
require ABSPATH . WPINC . '/class-wp-roles.php';
require ABSPATH . WPINC . '/class-wp-role.php';
require ABSPATH . WPINC . '/class-wp-user.php';
require ABSPATH . WPINC . '/class-wp-user-query.php';
// The revisions wp_save_post_revision() looks up through get_children().
require ABSPATH . WPINC . '/class-wp-query.php';
require ABSPATH . WPINC . '/query.php';
require ABSPATH . WPINC . '/class-wp-date-query.php';
// wp_get_theme()'s page templates.
require ABSPATH . WPINC . '/theme.php';
require ABSPATH . WPINC . '/class-wp-theme.php';
require ABSPATH . WPINC . '/user.php';
require ABSPATH . WPINC . '/general-template.php';
// get_permalink() for the GUID.
require ABSPATH . WPINC . '/link-template.php';
require ABSPATH . WPINC . '/author-template.php';
require ABSPATH . WPINC . '/post.php';
require ABSPATH . WPINC . '/class-wp-post-type.php';
require ABSPATH . WPINC . '/class-wp-post.php';
require ABSPATH . WPINC . '/post-template.php';
require ABSPATH . WPINC . '/revision.php';
require ABSPATH . WPINC . '/category.php';
require ABSPATH . WPINC . '/category-template.php';
require ABSPATH . WPINC . '/comment.php';
require ABSPATH . WPINC . '/class-wp-comment.php';
require ABSPATH . WPINC . '/class-wp-comment-query.php';
require ABSPATH . WPINC . '/rewrite.php';
require ABSPATH . WPINC . '/class-wp-rewrite.php';
require ABSPATH . WPINC . '/cron.php';
require ABSPATH . WPINC . '/taxonomy.php';
require ABSPATH . WPINC . '/class-wp-taxonomy.php';
require ABSPATH . WPINC . '/class-wp-term.php';
require ABSPATH . WPINC . '/class-wp-term-query.php';
require ABSPATH . WPINC . '/class-wp-tax-query.php';
// $wp, whose public query vars add_rewrite_rules() extends, and get_attachment_taxonomies().
require ABSPATH . WPINC . '/class-wp.php';
// media.php registers its shortcodes as it loads.
if (!function_exists('add_shortcode'))
{
    require ABSPATH . WPINC . '/shortcodes.php';
}
require ABSPATH . WPINC . '/media.php';
require ABSPATH . WPINC . '/pluggable.php';
// remove_user_from_blog()'s clean_bookmark_cache().
require ABSPATH . WPINC . '/bookmark.php';
require ABSPATH . WPINC . '/class-wp-block-editor-context.php';
if (SPEEDYSPEC_COMPAT_MULTISITE)
{
    require ABSPATH . WPINC . '/class-wp-network.php';
    require ABSPATH . WPINC . '/class-wp-site.php';
    require ABSPATH . WPINC . '/ms-network.php';
    require ABSPATH . WPINC . '/ms-site.php';
    // get_blogs_of_user()'s get_sites().
    require ABSPATH . WPINC . '/class-wp-site-query.php';
    require ABSPATH . WPINC . '/ms-blogs.php';
    require ABSPATH . WPINC . '/ms-functions.php';
    require ABSPATH . WPINC . '/ms-load.php';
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
if (!SPEEDYSPEC_COMPAT_MULTISITE)
{
    // wp-settings.php: a single site's `$blog_id` is 1, which WP_User_Query's `blog_id` default reads.
    $GLOBALS['blog_id'] = 1;
}
if (!SPEEDYSPEC_COMPAT_PORT)
{
    require ABSPATH . WPINC . '/class-wp-object-cache.php';
    require ABSPATH . WPINC . '/cache.php';
    require ABSPATH . WPINC . '/class-wpdb.php';
    $GLOBALS['wpdb'] = new wpdb(DB_USER, DB_PASSWORD, DB_NAME, DB_HOST);
}
// wp_cache_get_salted() and friends, as wp-settings.php loads them.
require ABSPATH . WPINC . '/cache-compat.php';
$GLOBALS['wpdb']->set_prefix('wp_');
if (SPEEDYSPEC_COMPAT_MULTISITE)
{
    // ms-settings.php: on multisite, set_prefix() leaves the blog tables to set_blog_id().
    $GLOBALS['wpdb']->set_blog_id(1, 1);
}
$GLOBALS['table_prefix'] = 'wp_';
wp_cache_init();
// wp_start_object_cache()'s global groups.
wp_cache_add_global_groups(
    ['blog-details', 'blog-id-cache', 'blog-lookup', 'blog_meta', 'global-posts', 'image_editor', 'networks',
        'network-queries', 'sites', 'site-details', 'site-options', 'site-queries', 'site-transient', 'theme_files',
        'translation_files', 'rss', 'users', 'user-queries', 'user_meta', 'useremail', 'userlogins', 'userslugs']
);
// wp_get_db_schema() and populate_roles(), for a fresh install's tables and roles.
// The session a current user's password change starts when it has no logged-in cookie.
require_once ABSPATH . WPINC . '/class-wp-session-tokens.php';
require_once ABSPATH . WPINC . '/class-wp-user-meta-session-tokens.php';
// wp_delete_user() and get_editable_roles(), and wp_delete_user()'s wp_delete_link(), as the admin loads them.
require ABSPATH . 'wp-admin/includes/user.php';
require ABSPATH . 'wp-admin/includes/bookmark.php';
require ABSPATH . 'wp-admin/includes/schema.php';

/**
 * The `CREATE TABLE` statements of the tables the scenarios use: a fresh install's (wp_get_db_schema()), made
 *  idempotent. On multisite, site 2's blog tables too.
 *
 * @return list<string>
 */
function speedyspec_compat_current_tables(): array
{
    global $wpdb;
    $statements = [];
    $scopes = SPEEDYSPEC_COMPAT_MULTISITE ? ['global', 'blog', 'ms_global'] : ['global', 'blog'];
    foreach ($scopes as $scope)
    {
        $statements[] = wp_get_db_schema($scope);
    }
    if (SPEEDYSPEC_COMPAT_MULTISITE)
    {
        $statements[] = wp_get_db_schema('blog', 2);
    }
    $out = [];
    foreach ($statements as $sql)
    {
        foreach (preg_split('/;\s*\n/', $sql) as $statement)
        {
            $statement = trim($statement);
            if ('' !== $statement)
            {
                $out[] = preg_replace('/^CREATE TABLE /', 'CREATE TABLE IF NOT EXISTS ', $statement);
            }
        }
    }
    return $out;
}

// The tables are made afresh on every request: single site and multisite share the area's database, and their
// users tables differ (multisite adds `spam` and `deleted`).
foreach ($GLOBALS['wpdb']->get_col('SHOW TABLES') as $speedyspec_table)
{
    $GLOBALS['wpdb']->query("DROP TABLE `$speedyspec_table`");
}
foreach (speedyspec_compat_current_tables() as $speedyspec_table)
{
    $GLOBALS['wpdb']->query($speedyspec_table);
}

add_filter('wp_die_handler', 'speedyspec_compat_keys_die_handler');
add_filter('wp_die_ajax_handler', 'speedyspec_compat_keys_die_handler');
// wp_load_translations_early() loads l10n.php once unless init has fired: run it now with init counted, so a later
// call loads nothing beside the stubs above.
$GLOBALS['wp_actions']['init'] = 1;
wp_load_translations_early();
unset($GLOBALS['wp_actions']['init']);

/** The default phrase of wp-config-sample.php, which `wp_salt()` ignores. */
const SPEEDYSPEC_COMPAT_KEYS_PHRASE = 'put your unique phrase here';

/** The 92 characters `wp_generate_password( 64, true, true )` draws from. */
const SPEEDYSPEC_COMPAT_KEYS_ALPHABET = 'abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789!@#$%^&*()-_ []{}<>~`+=,.;:/?|';

/** The session token of the administrator's logged-in cookie (43 characters, as `WP_Session_Tokens` makes them). */
const SPEEDYSPEC_COMPAT_KEYS_TOKEN = 'CompatSessionToken0123456789abcdefghijklmno';

/** @var list<array<string, mixed>> The hooks, notices and PHP errors raised since the last report. */
$GLOBALS['speedyspec_compat_keys_log'] = [];

/** @var list<array<string, mixed>> The key and salt options' site-option hooks and priming since the last report. */
$GLOBALS['speedyspec_compat_keys_option_log'] = [];

/** @var list<string> The keys and salts WordPress generated in this request, learned from the `salt` filter. */
$GLOBALS['speedyspec_compat_keys_generated'] = [];

/** @var list<string> The truthy constant values the scenario defined, which a salt may be made of. */
$GLOBALS['speedyspec_compat_keys_constants'] = [];

/** @var list<string> The `salt` filter's values that could not be split into known and generated parts. */
$GLOBALS['speedyspec_compat_keys_unexplained'] = [];

/** @var list<string> The values the scenario preset as options to import. */
$GLOBALS['speedyspec_compat_keys_imported'] = [];

/** @var list<string> The nonces made with a generated key. */
$GLOBALS['speedyspec_compat_keys_nonces'] = [];

/** @var array<string, int> The fixture's ids, by label (`user:admin`). */
$GLOBALS['speedyspec_compat_keys_ids'] = [];

/** @var int The scenario's frozen clock, which a step's `clock` moves. */
$GLOBALS['speedyspec_compat_keys_base'] = 0;

/** @var string|null The administrator's logged-in cookie, made once per request with the scenario's keys. */
$GLOBALS['speedyspec_compat_keys_cookie'] = null;

/**
 * Ends a step where WordPress would end the page: `wp_die()`'s message and response status.
 */
final class SpeedySpecCompatKeysStop extends Exception
{
    /**
     * @param mixed $stop_message What `wp_die()` was given.
     * @param mixed $status       Its response status.
     */
    public function __construct(public $stop_message, public $status)
    {
        parent::__construct('wp_die');
    }
}

/**
 * Throws `wp_die()`'s message and status, so a step reports the stop (the `wp_die_handler` and
 *  `wp_die_ajax_handler`).
 */
function speedyspec_compat_keys_die($message, $title = '', $args = array()): void
{
    throw new SpeedySpecCompatKeysStop($message, is_array($args) ? ($args['response'] ?? null) : $args);
}

/**
 * Names the handler that throws the stop (`wp_die_handler` and `wp_die_ajax_handler`).
 */
function speedyspec_compat_keys_die_handler(): string
{
    return 'speedyspec_compat_keys_die';
}

/**
 * Records a named callback's or a stub's run.
 */
function speedyspec_compat_keys_ran(string $name, array $args): void
{
    $GLOBALS['speedyspec_compat_keys_log'][] = ['ran' => $name, 'args' => speedyspec_compat_keys_plain($args)];
}

/**
 * A value as plain data, its strings left for the report to normalise: a `WP_User` becomes its class and `ID`, any
 *  other object its class.
 *
 * @return mixed
 */
function speedyspec_compat_keys_plain($value, int $depth = 0)
{
    if ($value instanceof WP_User)
    {
        return ['class' => get_class($value), 'ID' => $value->ID];
    }
    if (is_object($value))
    {
        return ['class' => get_class($value)];
    }
    if (is_array($value) && $depth < 8)
    {
        $out = [];
        foreach ($value as $key => $item)
        {
            $out[$key] = speedyspec_compat_keys_plain($item, $depth + 1);
        }
        return $out;
    }
    return $value;
}

/**
 * A string with what is random or secret in it replaced: generated and imported keys, the session token, nonces made
 *  with a generated key, and HMACs.
 */
function speedyspec_compat_keys_text(string $text): string
{
    foreach ($GLOBALS['speedyspec_compat_keys_unexplained'] as $value)
    {
        if ('' !== $value)
        {
            $text = str_replace($value, '{unexplained}', $text);
        }
    }
    foreach ([['speedyspec_compat_keys_generated', '{generated}'], ['speedyspec_compat_keys_imported', '{imported}']]
        as [$list, $label])
    {
        foreach ($GLOBALS[$list] as $value)
        {
            if ('' !== $value)
            {
                $text = str_replace($value, $label, $text);
            }
        }
    }
    $text = str_replace(SPEEDYSPEC_COMPAT_KEYS_TOKEN, '{token}', $text);
    foreach ($GLOBALS['speedyspec_compat_keys_nonces'] as $nonce)
    {
        $text = str_replace([$nonce, speedyspec_compat_keys_mutate($nonce)], ['{nonce}', '{NONCE}'], $text);
    }
    return (string) preg_replace('/[0-9a-f]{32,}/', '{hmac}', $text);
}

/**
 * A value with every string in it normalised (`speedyspec_compat_keys_text()`), keys included.
 *
 * @return mixed
 */
function speedyspec_compat_keys_normalised($value)
{
    if (is_string($value))
    {
        return speedyspec_compat_keys_text($value);
    }
    if (is_array($value))
    {
        $out = [];
        foreach ($value as $key => $item)
        {
            $out[is_string($key) ? speedyspec_compat_keys_text($key) : $key] = speedyspec_compat_keys_normalised($item);
        }
        return $out;
    }
    return $value;
}

/**
 * Whether a salt holds a key or salt WordPress generated, so what is made with it differs on every run.
 */
function speedyspec_compat_keys_random($salt): bool
{
    if (!is_string($salt))
    {
        return false;
    }
    foreach ($GLOBALS['speedyspec_compat_keys_generated'] as $value)
    {
        if ('' !== $value && str_contains($salt, $value))
        {
            return true;
        }
    }
    return false;
}

/**
 * A string's length and whether every character of it is in the 92-character alphabet.
 *
 * @return array{length: int, alphabet: bool}
 */
function speedyspec_compat_keys_shape(string $value): array
{
    return ['length' => strlen($value),
        'alphabet' => strspn($value, SPEEDYSPEC_COMPAT_KEYS_ALPHABET) === strlen($value)];
}

/**
 * The hooks a step watches, with how many arguments each passes.
 *
 * @return array<string, int>
 */
function speedyspec_compat_keys_hooks(): array
{
    return ['salt' => 2, 'nonce_life' => 2, 'nonce_user_logged_out' => 2, 'wp_verify_nonce_failed' => 4,
        'check_admin_referer' => 2, 'check_ajax_referer' => 2, 'random_password' => 4, 'gettext' => 3];
}

/**
 * The option names WordPress keeps keys and salts in: `{scheme}_{type}` for the four schemes, and `secret_key`.
 *
 * @return list<string>
 */
function speedyspec_compat_keys_option_names(): array
{
    $names = [];
    foreach (['auth', 'secure_auth', 'logged_in', 'nonce'] as $scheme)
    {
        foreach (['key', 'salt'] as $type)
        {
            $names[] = "{$scheme}_{$type}";
        }
    }
    $names[] = 'secret_key';
    return $names;
}

/**
 * The site-option hooks a step watches for the key and salt options (`option_hooks`), with how many arguments each
 *  passes: `get_site_option()`'s `pre_site_option_{name}`, `pre_site_option`, `default_site_option_{name}` and
 *  `site_option_{name}`; `update_site_option()`'s `pre_update_site_option_{name}`, `update_site_option_{name}` and
 *  `update_site_option`; and, for a row it adds, `pre_add_site_option_{name}`, `add_site_option_{name}` and
 *  `add_site_option`. The generic hooks are recorded only for the key and salt options.
 *
 * @return array<string, int>
 */
function speedyspec_compat_keys_option_hooks(): array
{
    $hooks = ['pre_site_option' => 4, 'update_site_option' => 4, 'add_site_option' => 3];
    foreach (speedyspec_compat_keys_option_names() as $name)
    {
        $hooks["pre_site_option_{$name}"] = 4;
        $hooks["default_site_option_{$name}"] = 3;
        $hooks["site_option_{$name}"] = 3;
        $hooks["pre_update_site_option_{$name}"] = 4;
        $hooks["update_site_option_{$name}"] = 4;
        $hooks["pre_add_site_option_{$name}"] = 3;
        $hooks["add_site_option_{$name}"] = 3;
    }
    return $hooks;
}

/**
 * Records a site-option hook of a key or salt option, by name and arguments, and hands the value on (at the lowest
 *  priority). The values are normalised with the rest of the step's report, so a key is `{generated}` or
 *  `{imported}`, never itself.
 */
function speedyspec_compat_keys_option_seen(...$args)
{
    $hook = current_filter();
    // The generic hooks pass the option's name first (`add_site_option`, `update_site_option`) or second
    // (`pre_site_option`).
    $name = match ($hook)
    {
        'pre_site_option' => $args[1] ?? null,
        'update_site_option', 'add_site_option' => $args[0] ?? null,
        default => null,
    };
    if (in_array($hook, ['pre_site_option', 'update_site_option', 'add_site_option'], true)
        && !in_array($name, speedyspec_compat_keys_option_names(), true))
    {
        return $args[0] ?? null;
    }
    $GLOBALS['speedyspec_compat_keys_option_log'][] = ['hook' => $hook, 'args' => speedyspec_compat_keys_plain($args)];
    return $args[0] ?? null;
}

/**
 * Records `wp_prime_site_option_caches()` priming key or salt options, which no hook announces: its one statement
 *  (`wp_prime_option_caches()`'s on a single site, `wp_prime_network_option_caches()`'s on multisite), seen through
 *  `wpdb`'s `query` filter, as `{"prime": [names]}`. The statement is handed on unchanged.
 */
function speedyspec_compat_keys_prime_seen($query)
{
    if (is_string($query)
        && preg_match('/^\s*SELECT\s+(?:option_name,\s*option_value|meta_key,\s*meta_value)\s+FROM\s+\S+\s+WHERE\s+(?:option_name|meta_key)\s+IN\s*\(([^)]*)\)/i', $query, $match))
    {
        preg_match_all("/'([^']*)'/", $match[1], $names);
        $primed = array_values(array_intersect($names[1], speedyspec_compat_keys_option_names()));
        if ([] !== $primed)
        {
            sort($primed);
            $GLOBALS['speedyspec_compat_keys_option_log'][] = ['prime' => $primed];
        }
    }
    return $query;
}

/**
 * Records a hook WordPress fires, by name and arguments, and hands the value on (at the lowest priority, so it sees
 *  what the hook was given before any other callback).
 */
function speedyspec_compat_keys_seen(...$args)
{
    $GLOBALS['speedyspec_compat_keys_log'][] = ['hook' => current_filter(),
        'args' => speedyspec_compat_keys_plain($args)];
    return $args[0] ?? null;
}

/**
 * Records a `_doing_it_wrong()` notice.
 */
function speedyspec_compat_keys_notice($function, $message, $version): void
{
    $GLOBALS['speedyspec_compat_keys_log'][] = ['notice' => [$function, $message, $version]];
}

/**
 * Records a PHP error raised while a step's call runs (a warning, a deprecation), by level and message.
 */
function speedyspec_compat_keys_php_error(int $errno, string $errstr): bool
{
    $levels = [E_WARNING => 'E_WARNING', E_NOTICE => 'E_NOTICE', E_DEPRECATED => 'E_DEPRECATED',
        E_USER_WARNING => 'E_USER_WARNING', E_USER_NOTICE => 'E_USER_NOTICE', E_USER_DEPRECATED => 'E_USER_DEPRECATED'];
    $GLOBALS['speedyspec_compat_keys_log'][] = ['php' => [$levels[$errno] ?? $errno, $errstr]];
    return true;
}

/**
 * The values a salt may be made of: the truthy constants, the imported values and the keys generated so far.
 *
 * @return list<string>
 */
function speedyspec_compat_keys_known(): array
{
    $known = [];
    foreach (array_merge($GLOBALS['speedyspec_compat_keys_constants'], $GLOBALS['speedyspec_compat_keys_imported'],
        $GLOBALS['speedyspec_compat_keys_generated']) as $value)
    {
        if (is_string($value) && '' !== $value && '0' !== $value)
        {
            $known[] = $value;
        }
    }
    return $known;
}

/**
 * Splits `wp_salt( $scheme )`'s answer into the parts it was made of, or `null` when it cannot be explained.
 *
 *  For `auth`, `secure_auth`, `logged_in` and `nonce` the answer is key then salt, each a known value or 64
 *  characters. For any other scheme it is a key (known, or 64 characters) then `hash_hmac( 'md5', $scheme, $key )`.
 *
 * @param list<string> $known
 * @return list<string>|null
 */
function speedyspec_compat_keys_split(string $salt, string $scheme, array $known): ?array
{
    $fits = static fn (string $part): bool => in_array($part, $known, true) || 64 === strlen($part);
    if (!in_array($scheme, ['auth', 'secure_auth', 'logged_in', 'nonce'], true))
    {
        if (strlen($salt) <= 32)
        {
            return null;
        }
        $key = substr($salt, 0, -32);
        return hash_equals(hash_hmac('md5', $scheme, $key), substr($salt, -32)) && $fits($key) ? [$key] : null;
    }
    $cuts = [];
    foreach ($known as $value)
    {
        if (str_starts_with($salt, $value))
        {
            $cuts[] = strlen($value);
        }
    }
    $cuts[] = 64;
    foreach (array_unique($cuts) as $cut)
    {
        if (strlen($salt) <= $cut)
        {
            continue;
        }
        $key = substr($salt, 0, $cut);
        $rest = substr($salt, $cut);
        if ($fits($key) && $fits($rest))
        {
            return [$key, $rest];
        }
    }
    return null;
}

/**
 * Learns the keys and salts WordPress generated from what the `salt` filter is given (at the lowest priority, on
 *  both sides): a part of the answer no known value explains is generated. An answer that cannot be split is kept
 *  as unexplained, so it is never reported as itself.
 */
function speedyspec_compat_keys_learn($salt, $scheme)
{
    if (!is_string($salt))
    {
        return $salt;
    }
    $known = speedyspec_compat_keys_known();
    $parts = speedyspec_compat_keys_split($salt, (string) $scheme, $known);
    if (null === $parts)
    {
        $GLOBALS['speedyspec_compat_keys_unexplained'][] = $salt;
        return $salt;
    }
    foreach ($parts as $part)
    {
        if (!in_array($part, $known, true))
        {
            $GLOBALS['speedyspec_compat_keys_generated'][] = $part;
        }
    }
    return $salt;
}

/**
 * A nonce changed so that it can never verify while keeping it recognisable: its letters uppercased, and, when it
 *  has none (all digits, about 0.9% of random nonces), its last digit replaced by `A`.
 */
function speedyspec_compat_keys_mutate(string $nonce): string
{
    $upper = strtoupper($nonce);
    return $upper === $nonce ? substr($nonce, 0, -1) . 'A' : $upper;
}

/**
 * Answers a fixed salt (`salt`).
 */
function speedyspec_compat_keys_salt_fixed($salt, $scheme): string
{
    return 'compat-filtered-salt';
}

/**
 * Answers an int (`salt`).
 */
function speedyspec_compat_keys_salt_int($salt, $scheme): int
{
    return 12345;
}

/**
 * Answers `null` (`salt`).
 */
function speedyspec_compat_keys_salt_null($salt, $scheme)
{
    return null;
}

/**
 * Answers an array (`salt`).
 *
 * @return list<string>
 */
function speedyspec_compat_keys_salt_array($salt, $scheme): array
{
    return ['compat'];
}

/**
 * Answers `0` (`nonce_life`): `wp_nonce_tick()` divides by zero.
 */
function speedyspec_compat_keys_life_0($life, $action): int
{
    return 0;
}

/**
 * Answers `'abc'` (`nonce_life`): `wp_nonce_tick()` divides a string.
 */
function speedyspec_compat_keys_life_abc($life, $action): string
{
    return 'abc';
}

/**
 * Answers `'5x'` (`nonce_life`): a leading-numeric string.
 */
function speedyspec_compat_keys_life_5x($life, $action): string
{
    return '5x';
}

/**
 * Answers `'10'` (`nonce_life`): a numeric string.
 */
function speedyspec_compat_keys_life_10($life, $action): string
{
    return '10';
}

/**
 * Answers `1.5` (`nonce_life`).
 */
function speedyspec_compat_keys_life_float($life, $action): float
{
    return 1.5;
}

/**
 * Answers `null` (`nonce_life`).
 */
function speedyspec_compat_keys_life_null($life, $action)
{
    return null;
}

/**
 * Answers `true` (`nonce_life`).
 */
function speedyspec_compat_keys_life_true($life, $action): bool
{
    return true;
}

/**
 * Answers an hour (`nonce_life`): a tick is half an hour.
 */
function speedyspec_compat_keys_life_hour($life, $action): int
{
    return HOUR_IN_SECONDS;
}

/**
 * Answers 7 (`nonce_user_logged_out`): a logged-out nonce is made for user 7.
 */
function speedyspec_compat_keys_logged_out_7($uid, $action): int
{
    return 7;
}

/**
 * Translates the default phrase (`gettext`), as a localised wp-config-sample.php's phrase would be.
 */
function speedyspec_compat_keys_gettext_phrase($translation, $text, $domain)
{
    return SPEEDYSPEC_COMPAT_KEYS_PHRASE === $text ? 'compat translated phrase' : $translation;
}

/**
 * Answers `true` (`wp_doing_ajax`): the step runs as an Ajax request.
 */
function speedyspec_compat_keys_doing_ajax($doing): bool
{
    return true;
}

/**
 * The callbacks a step's `filters` context may add, by name: [hook, callback, accepted arguments].
 *
 * @return array<string, array{0: string, 1: string, 2: int}>
 */
function speedyspec_compat_keys_filters(): array
{
    $out = [];
    foreach (['fixed', 'int', 'null', 'array'] as $name)
    {
        $out["salt_$name"] = ['salt', "speedyspec_compat_keys_salt_$name", 2];
    }
    foreach (['0', 'abc', '5x', '10', 'float', 'null', 'true', 'hour'] as $name)
    {
        $out["life_$name"] = ['nonce_life', "speedyspec_compat_keys_life_$name", 2];
    }
    $out['logged_out_7'] = ['nonce_user_logged_out', 'speedyspec_compat_keys_logged_out_7', 2];
    $out['gettext_phrase'] = ['gettext', 'speedyspec_compat_keys_gettext_phrase', 3];
    return $out;
}

/**
 * Adds (or removes) the named filters.
 *
 * @param list<string> $names
 */
function speedyspec_compat_keys_toggle(array $names, bool $add): void
{
    $filters = speedyspec_compat_keys_filters();
    foreach ($names as $name)
    {
        if (!isset($filters[$name]))
        {
            throw new LogicException("no filter named $name");
        }
        [$hook, $callback, $accepted] = $filters[$name];
        if ($add)
        {
            add_filter($hook, $callback, 10, $accepted);
        }
        else
        {
            remove_filter($hook, $callback, 10);
        }
    }
}

/**
 * A user label's id (`admin`, `sub`), or 0.
 */
function speedyspec_compat_keys_user($label): int
{
    return is_string($label) ? $GLOBALS['speedyspec_compat_keys_ids']["user:$label"] : (int) $label;
}

/**
 * The administrator's logged-in cookie, made once per request with the scenario's keys (`wp_generate_auth_cookie()`
 *  at the scenario's clock, expiring in 14 days) and the fixed session token, so `wp_get_session_token()` answers the
 *  token. It is made outside any step's log.
 */
function speedyspec_compat_keys_cookie(): string
{
    if (null === $GLOBALS['speedyspec_compat_keys_cookie'])
    {
        $GLOBALS['speedyspec_compat_keys_cookie'] = wp_generate_auth_cookie(
            $GLOBALS['speedyspec_compat_keys_ids']['user:admin'],
            $GLOBALS['speedyspec_compat_keys_base'] + 14 * DAY_IN_SECONDS,
            'logged_in',
            SPEEDYSPEC_COMPAT_KEYS_TOKEN
        );
    }
    return $GLOBALS['speedyspec_compat_keys_cookie'];
}

/**
 * Sets the clock to the scenario's, moved by `$offset` seconds.
 */
function speedyspec_compat_keys_clock(int $offset): void
{
    $GLOBALS['speedyspec_compat_clock'] = $GLOBALS['speedyspec_compat_keys_base'] + $offset;
}

/**
 * Sets the current user and the logged-in cookie.
 */
function speedyspec_compat_keys_as($current, bool $cookie): void
{
    $value = $cookie ? speedyspec_compat_keys_cookie() : null;
    $_COOKIE = null === $value ? [] : [LOGGED_IN_COOKIE => $value];
    wp_set_current_user(speedyspec_compat_keys_user($current ?? 0));
}

/**
 * Makes a nonce for a step's argument, outside the step's log: `{"make": action}` with `at` (clock offset, default
 *  0), `current` (a user label, default logged out), `cookie` (the administrator's logged-in cookie), `filters`
 *  (named, for the making only) and `upper` (answer it mutated, `speedyspec_compat_keys_mutate()`). A nonce made
 *  with a generated key is reported as `{nonce}`, and its mutation as `{NONCE}`.
 */
function speedyspec_compat_keys_make(array $spec): string
{
    speedyspec_compat_keys_clock((int) ($spec['at'] ?? 0));
    speedyspec_compat_keys_as($spec['current'] ?? 0, !empty($spec['cookie']));
    $filters = $spec['filters'] ?? [];
    speedyspec_compat_keys_toggle($filters, true);
    // What the making raises (an array action's warning) is caught, and the step's log starts after it.
    set_error_handler('speedyspec_compat_keys_php_error');
    try
    {
        $nonce = wp_create_nonce($spec['make']);
    }
    finally
    {
        restore_error_handler();
        speedyspec_compat_keys_toggle($filters, false);
    }
    if (speedyspec_compat_keys_random(wp_salt('nonce')))
    {
        $GLOBALS['speedyspec_compat_keys_nonces'][] = $nonce;
    }
    speedyspec_compat_keys_clock(0);
    speedyspec_compat_keys_as(0, false);
    return empty($spec['upper']) ? $nonce : speedyspec_compat_keys_mutate($nonce);
}

/**
 * A step's arguments with each `{"make": ...}` replaced by the nonce it makes.
 *
 * @return mixed
 */
function speedyspec_compat_keys_args($value)
{
    if (is_array($value) && array_key_exists('make', $value))
    {
        return speedyspec_compat_keys_make($value);
    }
    if (is_array($value))
    {
        $out = [];
        foreach ($value as $key => $item)
        {
            $out[$key] = speedyspec_compat_keys_args($item);
        }
        return $out;
    }
    return $value;
}

/**
 * The key and salt option rows (`{scheme}_{type}` and `secret_key`) as they are stored: `wp_options` on a single
 *  site, the network's `wp_sitemeta` on multisite. A missing row is left out.
 *
 * @return array<string, string>
 */
function speedyspec_compat_keys_rows(): array
{
    return array_map('speedyspec_compat_keys_text', speedyspec_compat_keys_raw_rows());
}

/**
 * The key and salt option rows as stored, not yet normalised (normalising waits until the step's generated keys
 *  are known).
 *
 * @return array<string, string>
 */
function speedyspec_compat_keys_raw_rows(): array
{
    global $wpdb;
    $names = [];
    foreach (['auth', 'secure_auth', 'logged_in', 'nonce'] as $scheme)
    {
        foreach (['key', 'salt'] as $type)
        {
            $names[] = "{$scheme}_{$type}";
        }
    }
    $names[] = 'secret_key';
    $in = "'" . implode("', '", $names) . "'";
    $rows = is_multisite()
        ? $wpdb->get_results("SELECT meta_key AS name, meta_value AS value FROM $wpdb->sitemeta WHERE site_id = 1 AND meta_key IN ($in)", ARRAY_A)
        : $wpdb->get_results("SELECT option_name AS name, option_value AS value FROM $wpdb->options WHERE option_name IN ($in)", ARRAY_A);
    $out = [];
    foreach ($rows as $row)
    {
        $out[$row['name']] = (string) $row['value'];
    }
    ksort($out);
    return $out;
}

/**
 * The key rows a step changed: each row whose value differs between `$before` and `$after`, as
 *  `{"before": value or null, "after": value or null}` (null for a missing row).
 *
 * @param array<string, string> $before
 * @param array<string, string> $after
 * @return array<string, array{before: string|null, after: string|null}>
 */
function speedyspec_compat_keys_changed(array $before, array $after): array
{
    $out = [];
    foreach (array_unique(array_merge(array_keys($before), array_keys($after))) as $name)
    {
        if (($before[$name] ?? null) !== ($after[$name] ?? null))
        {
            $out[$name] = ['before' => $before[$name] ?? null, 'after' => $after[$name] ?? null];
        }
    }
    ksort($out);
    return $out;
}

/**
 * The value a scenario imports as `$name`'s option: 64 characters of the alphabet, the same on every run, never
 *  written to a recording (it is reported as `{imported}`).
 */
function speedyspec_compat_keys_imported_value(string $name): string
{
    return substr(hash('sha512', "compat-imported-$name"), 0, 64);
}

/**
 * A scenario's first step: defines its keys and salts (`$constants`, name => value) and presets the options it
 *  imports (`$options`, name => value, where `"imported"` is the 64-character value of
 *  `speedyspec_compat_keys_imported_value()`), then empties the cache, as a fresh request finds them. Reports which
 *  constants were defined and the option rows.
 *
 * @param array<string, string> $constants
 * @param array<string, string> $options
 * @return array<string, mixed>
 */
function compat_users_keys_begin(array $constants = [], array $options = []): array
{
    $defined = [];
    foreach ($constants as $name => $value)
    {
        $defined[$name] = define($name, $value);
        $GLOBALS['speedyspec_compat_keys_constants'][] = $value;
    }
    foreach ($options as $name => $value)
    {
        if ('imported' === $value)
        {
            $value = speedyspec_compat_keys_imported_value($name);
            $GLOBALS['speedyspec_compat_keys_imported'][] = $value;
        }
        update_site_option($name, $value);
    }
    wp_cache_flush();
    return ['defined' => $defined, 'options' => speedyspec_compat_keys_rows()];
}

/**
 * Runs one call with the step's context, and reports:
 *  - `result`: its answer; `{"threw": class, "message": ..}` for a throwable (for `wp_hash()`'s unsupported
 *    algorithm, the running PHP's algorithm list is `{algos}` and `algos` says the message ended with it);
 *    `{"stop": message, "status": ..}` for a `wp_die()`. `wp_salt()`'s string is normalised, with `salt` (its
 *    length, whether it is in the 92-character alphabet, whether a second call answers the same, and for an unknown
 *    scheme with a key that was not generated, `hmac`, the first eight characters of its salt); `wp_hash()`'s is
 *    `{"hmac": first ten characters or "{random}", "length": ..}`;
 *  - `generated`: the length and alphabet of each key or salt generated during the step;
 *  - `options`: the `{scheme}_{type}` and `secret_key` rows the step changed, each `{"before", "after"}`;
 *  - `log`: every watched hook (`salt`, `nonce_life`, `nonce_user_logged_out`, `wp_verify_nonce_failed`,
 *    `check_admin_referer`, `check_ajax_referer`, `random_password`, `gettext`), `_doing_it_wrong()` notice and PHP
 *    error, with its arguments, in order;
 *  - `option_hooks`: every site-option hook of the key and salt options (`speedyspec_compat_keys_option_hooks()`),
 *    with its arguments, and `{"prime": [names]}` where `wp_prime_site_option_caches()` primed them, in order.
 *
 *  Ops: `wp_salt`, `wp_hash`, `wp_nonce_tick`, `wp_create_nonce`, `wp_verify_nonce`, `check_admin_referer` and
 *  `check_ajax_referer`, each with `$args` as its arguments (`{"make": ...}` is a nonce, see
 *  `speedyspec_compat_keys_make()`).
 *
 *  Context: `current` (a user label, default logged out); `cookie` (the administrator's logged-in cookie); `request`
 *  (`$_REQUEST`, whose values may be `{"make": ...}`); `referer` (`$_SERVER['HTTP_REFERER']`); `ajax` (the request is
 *  an Ajax one, through a named `wp_doing_ajax` filter); `clock` (seconds added to the scenario's clock); `filters`
 *  (named, `speedyspec_compat_keys_filters()`). Each is undone after the step.
 *
 * @return array<string, mixed>
 */
function compat_users_keys(string $op, array $args = [], array $context = []): array
{
    $args = speedyspec_compat_keys_args($args);
    $request = speedyspec_compat_keys_args($context['request'] ?? []);
    speedyspec_compat_keys_as($context['current'] ?? 0, !empty($context['cookie']));
    speedyspec_compat_keys_clock((int) ($context['clock'] ?? 0));
    $_REQUEST = $request;
    $_GET = [];
    $_POST = [];
    $_SERVER['REQUEST_URI'] = empty($context['ajax']) ? '/wp-admin/admin.php' : '/wp-admin/admin-ajax.php';
    unset($_SERVER['HTTP_REFERER']);
    if (isset($context['referer']))
    {
        $_SERVER['HTTP_REFERER'] = $context['referer'];
    }
    $filters = $context['filters'] ?? [];
    speedyspec_compat_keys_toggle($filters, true);
    if (!empty($context['ajax']))
    {
        add_filter('wp_doing_ajax', 'speedyspec_compat_keys_doing_ajax');
    }
    $generated = count($GLOBALS['speedyspec_compat_keys_generated']);
    $rows = speedyspec_compat_keys_raw_rows();
    $watched = speedyspec_compat_keys_hooks();
    foreach ($watched as $hook => $accepted)
    {
        add_filter($hook, 'speedyspec_compat_keys_seen', PHP_INT_MIN, $accepted);
    }
    $option_hooks = speedyspec_compat_keys_option_hooks();
    foreach ($option_hooks as $hook => $accepted)
    {
        add_filter($hook, 'speedyspec_compat_keys_option_seen', PHP_INT_MIN, $accepted);
    }
    add_filter('query', 'speedyspec_compat_keys_prime_seen', PHP_INT_MIN);
    $GLOBALS['speedyspec_compat_keys_log'] = [];
    $GLOBALS['speedyspec_compat_keys_option_log'] = [];
    $result = null;
    set_error_handler('speedyspec_compat_keys_php_error');
    try
    {
        $result = match ($op)
        {
            'wp_salt' => wp_salt(...$args),
            'wp_hash' => wp_hash(...$args),
            'wp_nonce_tick' => wp_nonce_tick(...$args),
            'wp_create_nonce' => wp_create_nonce(...$args),
            'wp_verify_nonce' => wp_verify_nonce(...$args),
            'check_admin_referer' => check_admin_referer(...$args),
            'check_ajax_referer' => check_ajax_referer(...$args),
        };
    }
    catch (SpeedySpecCompatKeysStop $stop)
    {
        $result = ['stop' => speedyspec_compat_keys_plain($stop->stop_message), 'status' => $stop->status];
        $op = 'stopped';
    }
    catch (Throwable $e)
    {
        $result = ['threw' => get_class($e), 'message' => $e->getMessage()];
        if ($e instanceof InvalidArgumentException && 'wp_hash' === $op)
        {
            // The algorithm list is the running PHP's: recorded as `{algos}`, with whether it is that list.
            $algos = implode(', ', hash_hmac_algos());
            $result['algos'] = str_ends_with($result['message'], $algos);
            $result['message'] = str_replace($algos, '{algos}', $result['message']);
        }
        $op = 'threw';
    }
    finally
    {
        restore_error_handler();
        foreach ($watched as $hook => $accepted)
        {
            remove_filter($hook, 'speedyspec_compat_keys_seen', PHP_INT_MIN);
        }
        foreach ($option_hooks as $hook => $accepted)
        {
            remove_filter($hook, 'speedyspec_compat_keys_option_seen', PHP_INT_MIN);
        }
        remove_filter('query', 'speedyspec_compat_keys_prime_seen', PHP_INT_MIN);
    }
    $log = $GLOBALS['speedyspec_compat_keys_log'];
    $GLOBALS['speedyspec_compat_keys_log'] = [];
    $option_log = $GLOBALS['speedyspec_compat_keys_option_log'];
    $GLOBALS['speedyspec_compat_keys_option_log'] = [];
    $report = [];
    if ('wp_salt' === $op)
    {
        $again = wp_salt(...$args);
        $report['salt'] = (is_string($result) ? speedyspec_compat_keys_shape($result) : [])
            + ['same' => $again === $result];
        $scheme = (string) ($args[0] ?? 'auth');
        if (is_string($result) && !in_array($scheme, ['auth', 'secure_auth', 'logged_in', 'nonce'], true)
            && empty($filters) && strlen($result) > 32 && !speedyspec_compat_keys_random($result))
        {
            // An unknown scheme's salt, hash_hmac( 'md5', $scheme, $key ), made with a fixed or imported key: its
            // first eight characters.
            $report['salt']['hmac'] = substr($result, -32, 8);
        }
    }
    if ('wp_hash' === $op && is_string($result))
    {
        $random = speedyspec_compat_keys_random(wp_salt(...array_slice(array_values($args), 1, 1)));
        $result = ['hmac' => $random ? '{random}' : substr($result, 0, 10), 'length' => strlen($result)];
    }
    if ('wp_create_nonce' === $op && is_string($result) && speedyspec_compat_keys_random(wp_salt('nonce')))
    {
        $GLOBALS['speedyspec_compat_keys_nonces'][] = $result;
    }
    speedyspec_compat_keys_toggle($filters, false);
    remove_filter('wp_doing_ajax', 'speedyspec_compat_keys_doing_ajax');
    speedyspec_compat_keys_clock(0);
    speedyspec_compat_keys_as(0, false);
    $_REQUEST = [];
    unset($_SERVER['HTTP_REFERER']);
    $made = [];
    foreach (array_slice($GLOBALS['speedyspec_compat_keys_generated'], $generated) as $value)
    {
        $made[] = speedyspec_compat_keys_shape($value);
    }
    return speedyspec_compat_keys_normalised(['result' => $result] + $report + [
        'generated' => $made,
        'options' => speedyspec_compat_keys_changed($rows, speedyspec_compat_keys_raw_rows()),
        'log' => $log,
        'option_hooks' => $option_log,
    ]);
}

/**
 * Creates a user through `wp_insert_user()` and keeps its id under `user:<login>`.
 */
function speedyspec_compat_keys_new_user(string $login, string $role): int
{
    $id = wp_insert_user(['user_login' => $login, 'user_pass' => 'compat-password',
        'user_email' => "$login@example.org", 'role' => $role]);
    if (is_wp_error($id))
    {
        throw new RuntimeException($id->get_error_message());
    }
    $GLOBALS['speedyspec_compat_keys_ids']["user:$login"] = $id;
    return $id;
}

/**
 * Prepares each scenario: empty tables and cache, a fresh install's roles, the two users, user 0 as the current
 *  user, `plugins_loaded` counted as fired, the generated-key capture and the notice recorder; the clock the
 *  scenario froze is the base a step's `clock` moves.
 */
function speedyspec_compat_area_setup(): void
{
    global $wpdb;
    foreach ($wpdb->get_col('SHOW TABLES') as $table)
    {
        $wpdb->query("TRUNCATE TABLE `$table`");
    }
    wp_cache_flush();
    unset($GLOBALS['wp_user_roles'], $GLOBALS['super_admins']);
    $GLOBALS['wp_rewrite'] = new WP_Rewrite();
    $GLOBALS['wp'] = new WP();
    $GLOBALS['wp_roles'] = new WP_Roles();
    create_initial_post_types();
    create_initial_taxonomies();
    if (SPEEDYSPEC_COMPAT_MULTISITE)
    {
        $wpdb->insert($wpdb->site, ['id' => 1, 'domain' => 'example.org', 'path' => '/']);
        $wpdb->insert($wpdb->blogs, ['blog_id' => 1, 'site_id' => 1, 'domain' => 'example.org', 'path' => '/',
            'registered' => '2020-01-01 00:00:00', 'last_updated' => '2020-01-01 00:00:00']);
    }
    $GLOBALS['wp_actions']['plugins_loaded'] = 1;
    $GLOBALS['speedyspec_compat_keys_generated'] = [];
    $GLOBALS['speedyspec_compat_keys_constants'] = [];
    $GLOBALS['speedyspec_compat_keys_unexplained'] = [];
    $GLOBALS['speedyspec_compat_keys_imported'] = [];
    $GLOBALS['speedyspec_compat_keys_nonces'] = [];
    $GLOBALS['speedyspec_compat_keys_ids'] = [];
    $GLOBALS['speedyspec_compat_keys_cookie'] = null;
    $GLOBALS['speedyspec_compat_keys_base'] = (int) ($GLOBALS['speedyspec_compat_clock'] ?? time());
    remove_filter('salt', 'speedyspec_compat_keys_learn', PHP_INT_MIN);
    add_filter('salt', 'speedyspec_compat_keys_learn', PHP_INT_MIN, 2);
    populate_roles();
    update_option('home', 'http://example.org');
    update_option('siteurl', 'http://example.org');
    update_option('blogname', 'Compat Keys');
    speedyspec_compat_keys_new_user('admin', 'administrator');
    speedyspec_compat_keys_new_user('sub', 'subscriber');
    if (SPEEDYSPEC_COMPAT_MULTISITE)
    {
        update_site_option('site_admins', ['admin']);
        if (!did_action('ms_loaded'))
        {
            // ms-settings.php's last step.
            do_action('ms_loaded');
        }
    }
    wp_set_current_user(0);
    // Each scenario starts with nothing cached.
    wp_cache_flush();
    $GLOBALS['wp_roles'] = new WP_Roles();
    remove_action('doing_it_wrong_run', 'speedyspec_compat_keys_notice');
    add_action('doing_it_wrong_run', 'speedyspec_compat_keys_notice', 10, 3);
    $GLOBALS['speedyspec_compat_keys_log'] = [];
    $_COOKIE = [];
    $_REQUEST = [];
    SpeedySpecCompat::$report_globals = false;
    SpeedySpecCompat::$exact_bytes = true;
}
