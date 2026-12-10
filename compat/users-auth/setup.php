<?php

declare(strict_types=1);
/**
 * Sets up the sessions and sign-in scenarios the same way on both sides: WordPress's own files, a fresh install's
 *  tables and roles (`populate_roles()`), the fixture users (`speedyspec_compat_area_setup()`), each named by label,
 *  and default-filters.php's `authenticate` and `determine_current_user` callbacks. On multisite, `admin` is a super
 *  admin and `spammer` is marked spam.
 *
 *  `SPEEDYSPEC_COMPAT_WP_ROOT` is the release to load from and `SPEEDYSPEC_COMPAT_PORT` whether the native port is
 *  loaded. The recorder loads WordPress's hooks, object cache and `wpdb`; the port's side loads none of them (they
 *  are native). Both need MySQL, through `SPEEDYSPEC_TEST_MYSQL_URL`, on a database of the area's own: each scenario
 *  empties the tables, builds the fixture again, and empties the cache.
 *
 *  Constants are per request, so each scenario's first step, `compat_users_auth_begin()`, defines the keys and salts
 *  and the scenario's own constants, sets `home`, `siteurl` and the network, and then defines the cookie constants as
 *  wp-settings.php does (wp_plugin_directory_constants(), ms_cookie_constants() on multisite, wp_cookie_constants()).
 *
 *  The clock is the scenario's; a step's `clock` context moves it by that many seconds for the step. Every step names
 *  its request: `$_SERVER` (`REQUEST_METHOD`, `REMOTE_ADDR`, `HTTP_USER_AGENT`, `HTTPS`, ...), `$_COOKIE` and
 *  `$_POST`.
 *
 *  `setcookie()` is observed through `headers_list()`, which the embedded PHP fills: each step reports the
 *  `Set-Cookie` lines (and every other header) the call sent, as PHP wrote them. `auth_redirect()`'s `exit` would end
 *  the request, so the step stops where `wp_redirect()` is about to send `Location` and reports the stop with the
 *  location and status.
 *
 *  Nothing secret is reported: a session token is `{token:<n>}` (`{token:<label>}` for a scenario's fixed ones),
 *  its verifier `{verifier:<n>}`, a cookie's HMAC `{hmac}`, the password `{password}` and a password hash `{hash}`; a cookie
 *  keeps its other parts (`login|expiration|{token:1}|{hmac}`). A stored password is reported by its kind only.
 */




if (!defined('SPEEDYSPEC_COMPAT_MULTISITE'))
{
    define('SPEEDYSPEC_COMPAT_MULTISITE', false);
}
if (SPEEDYSPEC_COMPAT_MULTISITE)
{
    foreach ([
        'MULTISITE' => true,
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
    throw new RuntimeException('the sign-in scenarios need MySQL: set SPEEDYSPEC_TEST_MYSQL_URL');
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

// l10n.php's locale functions (l10n.php is not loaded): they switch nothing, and a step's log records each call.
if (!function_exists('switch_to_user_locale'))
{
    /**
     * Switches nothing, and records the call.
     */
    function switch_to_user_locale($user_id)
    {
        speedyspec_compat_auth_ran('switch_to_user_locale', [$user_id]);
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
        speedyspec_compat_auth_ran('switch_to_locale', [$locale]);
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
        speedyspec_compat_auth_ran('restore_previous_locale', []);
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
// wp_plugin_directory_constants() and wp_cookie_constants(), which each scenario's first step runs as wp-settings.php does.
require ABSPATH . WPINC . '/default-constants.php';
// wp_authenticate_application_password() and wp_validate_application_password(), which default-filters.php hooks.
require ABSPATH . WPINC . '/class-wp-application-passwords.php';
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
    // ms_cookie_constants().
    require ABSPATH . WPINC . '/ms-default-constants.php';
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

add_filter('wp_die_handler', 'speedyspec_compat_auth_die_handler');
add_filter('wp_die_ajax_handler', 'speedyspec_compat_auth_die_handler');
// wp_load_translations_early() loads l10n.php once unless init has fired: run it now with init counted, so a later
// call loads nothing beside the stubs above.
$GLOBALS['wp_actions']['init'] = 1;
wp_load_translations_early();
unset($GLOBALS['wp_actions']['init']);


/** The fixture users' password. Never written to a recording: it is reported as `{password}`. */
const SPEEDYSPEC_COMPAT_AUTH_PASSWORD = 'compat-password';

/** A phpass (`$P$`) hash of the fixture password, as WordPress before 6.8 stored it. Reported as `{hash}`. */
const SPEEDYSPEC_COMPAT_AUTH_PHPASS = '$P$BeOfOBdPlQbCKtd42F7LZIYzj678nC/';

/** The eight keys and salts every scenario defines, as phase 6's scenarios do. */
const SPEEDYSPEC_COMPAT_AUTH_KEYS = [
    'AUTH_KEY' => 'compat-auth-key',
    'SECURE_AUTH_KEY' => 'compat-secure-auth-key',
    'LOGGED_IN_KEY' => 'compat-logged-in-key',
    'NONCE_KEY' => 'compat-nonce-key',
    'AUTH_SALT' => 'compat-auth-salt',
    'SECURE_AUTH_SALT' => 'compat-secure-auth-salt',
    'LOGGED_IN_SALT' => 'compat-logged-in-salt',
    'NONCE_SALT' => 'compat-nonce-salt',
];

/** The cookie constants a scenario's first step reports, in wp_cookie_constants()' order. */
const SPEEDYSPEC_COMPAT_AUTH_COOKIE_CONSTANTS = ['COOKIEHASH', 'USER_COOKIE', 'PASS_COOKIE', 'AUTH_COOKIE',
    'SECURE_AUTH_COOKIE', 'LOGGED_IN_COOKIE', 'TEST_COOKIE', 'COOKIEPATH', 'SITECOOKIEPATH', 'ADMIN_COOKIE_PATH',
    'PLUGINS_COOKIE_PATH', 'COOKIE_DOMAIN', 'RECOVERY_MODE_COOKIE', 'WP_PLUGIN_URL'];

/** The `$_SERVER` entries a step sets (each step names every one it wants; the rest are unset). */
const SPEEDYSPEC_COMPAT_AUTH_SERVER = ['REQUEST_METHOD', 'REMOTE_ADDR', 'HTTP_USER_AGENT', 'HTTPS', 'SERVER_PORT',
    'REQUEST_URI', 'HTTP_HOST', 'HTTP_REFERER', 'PHP_AUTH_USER', 'PHP_AUTH_PW'];

/** @var list<array<string, mixed>> The hooks, notices and PHP errors raised since the last report. */
$GLOBALS['speedyspec_compat_auth_log'] = [];

/** @var array<string, int> The fixture's ids, by label (`user:admin`). */
$GLOBALS['speedyspec_compat_auth_ids'] = [];

/** @var list<string> The random session tokens seen in this scenario, reported as `{token:<n>}` (n from 1, in the order
 *  they were first seen). */
$GLOBALS['speedyspec_compat_auth_tokens'] = [];

/** @var list<string> The passwords and hashes this scenario knows, reported as `{password}` and `{hash}`. */
$GLOBALS['speedyspec_compat_auth_passwords'] = [];
$GLOBALS['speedyspec_compat_auth_hashes'] = [];

/** @var array<string, mixed> Values kept by a step's `as` (a cookie, a token), by name. */
$GLOBALS['speedyspec_compat_auth_kept'] = [];

/** @var int The scenario's frozen clock, which a step's `clock` moves. */
$GLOBALS['speedyspec_compat_auth_base'] = 0;

/**
 * Ends a step where WordPress ends the page: a `wp_die()` (its message and status), or `auth_redirect()`'s `exit`
 *  after `wp_redirect()` (the location and status it sent).
 */
final class SpeedySpecCompatAuthStop extends Exception
{
    /**
     * @param array<string, mixed> $report What the stop reports.
     */
    public function __construct(public array $report)
    {
        parent::__construct('stop');
    }
}

/**
 * A `session_token_manager` a plugin could name: it keeps sessions in memory and records each storage call, so a
 *  step shows `WP_Session_Tokens`' final methods reaching a subclass's storage.
 */
final class SpeedySpec_Compat_Session_Tokens extends WP_Session_Tokens
{
    /** @var array<int, array<string, array<string, mixed>>> Sessions by user, by verifier. */
    public static array $store = [];

    protected function get_sessions()
    {
        speedyspec_compat_auth_ran('SpeedySpec_Compat_Session_Tokens::get_sessions', [$this->user_id]);
        return self::$store[$this->user_id] ?? [];
    }

    protected function get_session($verifier)
    {
        speedyspec_compat_auth_ran('SpeedySpec_Compat_Session_Tokens::get_session', [$this->user_id, $verifier]);
        return self::$store[$this->user_id][$verifier] ?? null;
    }

    protected function update_session($verifier, $session = null)
    {
        speedyspec_compat_auth_ran('SpeedySpec_Compat_Session_Tokens::update_session',
            [$this->user_id, $verifier, $session]);
        if (null === $session)
        {
            unset(self::$store[$this->user_id][$verifier]);
        }
        else
        {
            self::$store[$this->user_id][$verifier] = $session;
        }
    }

    protected function destroy_other_sessions($verifier)
    {
        speedyspec_compat_auth_ran('SpeedySpec_Compat_Session_Tokens::destroy_other_sessions',
            [$this->user_id, $verifier]);
        $keep = self::$store[$this->user_id][$verifier] ?? null;
        self::$store[$this->user_id] = null === $keep ? [] : [$verifier => $keep];
    }

    protected function destroy_all_sessions()
    {
        speedyspec_compat_auth_ran('SpeedySpec_Compat_Session_Tokens::destroy_all_sessions', [$this->user_id]);
        self::$store[$this->user_id] = [];
    }

    public static function drop_sessions()
    {
        speedyspec_compat_auth_ran('SpeedySpec_Compat_Session_Tokens::drop_sessions', []);
        self::$store = [];
    }
}

/**
 * Records a named callback's, a stub's or a storage method's run.
 */
function speedyspec_compat_auth_ran(string $name, array $args): void
{
    $GLOBALS['speedyspec_compat_auth_log'][] = ['ran' => $name, 'args' => speedyspec_compat_auth_plain($args)];
}

/**
 * Throws `wp_die()`'s message and status as a stop (the `wp_die_handler` and `wp_die_ajax_handler`).
 */
function speedyspec_compat_auth_die($message, $title = '', $args = array()): void
{
    throw new SpeedySpecCompatAuthStop(['stop' => 'wp_die', 'message' => speedyspec_compat_auth_plain($message),
        'status' => is_array($args) ? ($args['response'] ?? null) : $args]);
}

/**
 * Names the handler that throws the stop.
 */
function speedyspec_compat_auth_die_handler(): string
{
    return 'speedyspec_compat_auth_die';
}

/**
 * Stops the step where `wp_redirect()` has sent its status and is about to send `Location` (the last
 *  `x_redirect_by` callback): `auth_redirect()` calls `exit` right after every `wp_redirect()`, which would end the
 *  request, so the step reports the stop instead, with the sanitised location and the status.
 */
function speedyspec_compat_auth_redirect_stop($x_redirect_by, $status, $location)
{
    throw new SpeedySpecCompatAuthStop(['stop' => 'exit', 'location' => $location, 'status' => $status]);
}

/**
 * A value as plain data: a `WP_User` is its class and `ID`, a `WP_Error` its class, errors and data, a
 *  `WP_Session_Tokens` its class, any other object its class.
 *
 * @return mixed
 */
function speedyspec_compat_auth_plain($value, int $depth = 0)
{
    if ($value instanceof WP_User)
    {
        return ['class' => get_class($value), 'ID' => $value->ID];
    }
    if ($value instanceof WP_Error)
    {
        return ['class' => 'WP_Error', 'errors' => speedyspec_compat_auth_plain($value->errors, $depth + 1),
            'error_data' => speedyspec_compat_auth_plain($value->error_data, $depth + 1)];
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
            $out[$key] = speedyspec_compat_auth_plain($item, $depth + 1);
        }
        return $out;
    }
    return $value;
}

/**
 * A fixed session token of a scenario, by label (`A`, `B`, ...): 43 letters and digits, as WP_Session_Tokens makes
 *  them. Reported as `{token:<label>}`, its verifier as `{verifier:<label>}`.
 */
function speedyspec_compat_auth_token(string $label): string
{
    return substr('CompatToken' . $label . str_repeat('x0', 30), 0, 43);
}

/** The labels a scenario's fixed tokens use. */
const SPEEDYSPEC_COMPAT_AUTH_TOKEN_LABELS = ['A', 'B', 'C', 'D'];

/**
 * Learns a random session token (43 letters and digits), so every report writes it `{token:<n>}`: from
 *  `random_password` (length 43), the token `auth_cookie`, `set_auth_cookie`, `set_logged_in_cookie` and
 *  `send_auth_cookies` pass, and what `create()` answers.
 */
function speedyspec_compat_auth_learn($token): void
{
    if (is_string($token) && 1 === preg_match('/^[A-Za-z0-9]{43}$/', $token)
        && !in_array($token, $GLOBALS['speedyspec_compat_auth_tokens'], true))
    {
        foreach (SPEEDYSPEC_COMPAT_AUTH_TOKEN_LABELS as $label)
        {
            if (speedyspec_compat_auth_token($label) === $token)
            {
                return;
            }
        }
        $GLOBALS['speedyspec_compat_auth_tokens'][] = $token;
    }
}

/**
 * A string with every secret in it replaced:
 *  - a fixed token `{token:<label>}` and its verifier `{verifier:<label>}`;
 *  - a random token `{token:<n>}` and its verifier (sha256 hex) `{verifier:<n>}`, numbered in the order the scenario
 *    first saw them, so two sessions never share a placeholder;
 *  - the fixture passwords `{password}`, password hashes `{hash}`;
 *  - any other run of 43 letters and digits `{token}` (also between `%7C`, a cookie's rawurlencoded `|`);
 *  - any other 64 lowercase hex digits (a cookie's HMAC) `{hmac}`;
 *  - a `Set-Cookie` line's `Max-Age` other than 0, which PHP counts from the real clock, not the frozen one,
 *    `Max-Age={real-clock}` (every recorded expiry is before the recording's real time, so PHP writes 0).
 */
function speedyspec_compat_auth_text(string $text): string
{
    foreach (SPEEDYSPEC_COMPAT_AUTH_TOKEN_LABELS as $label)
    {
        $token = speedyspec_compat_auth_token($label);
        $text = str_replace([$token, hash('sha256', $token)], ["{token:$label}", "{verifier:$label}"], $text);
    }
    foreach ($GLOBALS['speedyspec_compat_auth_tokens'] as $index => $token)
    {
        $number = $index + 1;
        $text = str_replace([$token, hash('sha256', $token)], ["{token:$number}", "{verifier:$number}"], $text);
    }
    foreach ($GLOBALS['speedyspec_compat_auth_hashes'] as $hash)
    {
        if ('' !== $hash)
        {
            $text = str_replace($hash, '{hash}', $text);
        }
    }
    foreach ($GLOBALS['speedyspec_compat_auth_passwords'] as $password)
    {
        if ('' !== $password)
        {
            $text = str_replace($password, '{password}', $text);
        }
    }
    $text = (string) preg_replace('~\$(?:wp\$)?2[aby]\$\d\d\$[./A-Za-z0-9]{53}~', '{hash}', $text);
    $text = (string) preg_replace('~\$[PH]\$[./A-Za-z0-9]{31}~', '{hash}', $text);
    $text = (string) preg_replace('/(?<=^|[^A-Za-z0-9]|%7C)[A-Za-z0-9]{43}(?=$|[^A-Za-z0-9])/', '{token}', $text);
    $text = (string) preg_replace('/[0-9a-f]{64}/', '{hmac}', $text);
    return (string) preg_replace('/Max-Age=[1-9][0-9]*/', 'Max-Age={real-clock}', $text);
}

/**
 * A value with every string in it, keys included, normalised (`speedyspec_compat_auth_text()`).
 *
 * @return mixed
 */
function speedyspec_compat_auth_normalised($value)
{
    if (is_string($value))
    {
        return speedyspec_compat_auth_text($value);
    }
    if (is_array($value))
    {
        $out = [];
        foreach ($value as $key => $item)
        {
            $out[is_string($key) ? speedyspec_compat_auth_text($key) : $key] = speedyspec_compat_auth_normalised($item);
        }
        return $out;
    }
    return $value;
}

/**
 * The hooks a step watches, with how many arguments each passes. The user-meta hooks are recorded only for
 *  `session_tokens`.
 *
 * @return array<string, int>
 */
function speedyspec_compat_auth_hooks(): array
{
    return [
        // The auth cookie.
        'auth_cookie_malformed' => 2, 'auth_cookie_expired' => 1, 'auth_cookie_bad_username' => 1,
        'auth_cookie_bad_hash' => 1, 'auth_cookie_bad_session_token' => 1, 'auth_cookie_valid' => 2,
        'auth_cookie' => 5, 'auth_cookie_expiration' => 3, 'secure_auth_cookie' => 2, 'secure_logged_in_cookie' => 3,
        'set_auth_cookie' => 6, 'set_logged_in_cookie' => 6, 'send_auth_cookies' => 6, 'clear_auth_cookie' => 0,
        'wp_doing_ajax' => 1,
        // Signing in and out.
        'wp_authenticate' => 2, 'secure_signon_cookie' => 2, 'authenticate' => 3, 'sanitize_user' => 3,
        'wp_authenticate_user' => 2, 'wp_login_failed' => 2, 'wp_login' => 2, 'check_is_user_spammed' => 2,
        'check_password' => 4, 'password_needs_rehash' => 3, 'wp_hash_password_algorithm' => 1,
        'wp_hash_password_options' => 2, 'wp_set_password' => 3, 'clean_user_cache' => 2, 'lostpassword_url' => 2,
        'application_password_is_api_request' => 1, 'wp_logout' => 1, 'set_current_user' => 0,
        'determine_current_user' => 1, 'gettext' => 3,
        // Sessions.
        'session_token_manager' => 1, 'attach_session_information' => 2, 'random_password' => 4,
        'get_user_metadata' => 5, 'default_user_metadata' => 5, 'add_user_metadata' => 5,
        'update_user_metadata' => 5, 'delete_user_metadata' => 5, 'sanitize_user_meta_session_tokens' => 4,
        'add_user_meta' => 3, 'added_user_meta' => 4, 'update_user_meta' => 4, 'updated_user_meta' => 4,
        'delete_user_meta' => 4, 'deleted_user_meta' => 4,
        // auth_redirect().
        'secure_auth_redirect' => 1, 'auth_redirect_scheme' => 1, 'auth_redirect' => 1,
        'get_user_option_use_ssl' => 3, 'nocache_headers' => 1, 'login_url' => 3, 'wp_redirect' => 2,
        'wp_redirect_status' => 2, 'status_header' => 4, 'x_redirect_by' => 3,
    ];
}

/**
 * Records a watched hook, by name and arguments, and hands the value on (at the lowest priority, so it sees what
 *  the hook was given before any other callback). It learns the random tokens it sees. A user-meta hook is recorded
 *  only for `session_tokens`.
 */
function speedyspec_compat_auth_seen(...$args)
{
    $hook = current_filter();
    $meta_key = match ($hook)
    {
        'add_user_meta' => $args[1] ?? null,
        'get_user_metadata', 'default_user_metadata', 'add_user_metadata', 'update_user_metadata',
        'delete_user_metadata', 'added_user_meta', 'update_user_meta', 'updated_user_meta', 'delete_user_meta',
        'deleted_user_meta' => $args[2] ?? null,
        default => 'session_tokens',
    };
    if ('session_tokens' !== $meta_key)
    {
        return $args[0] ?? null;
    }
    if ('random_password' === $hook && 43 === ($args[1] ?? null))
    {
        speedyspec_compat_auth_learn($args[0] ?? null);
    }
    if (in_array($hook, ['set_auth_cookie', 'set_logged_in_cookie', 'send_auth_cookies'], true))
    {
        speedyspec_compat_auth_learn($args[5] ?? null);
    }
    if ('auth_cookie' === $hook)
    {
        speedyspec_compat_auth_learn($args[4] ?? null);
    }
    $GLOBALS['speedyspec_compat_auth_log'][] = ['hook' => $hook, 'args' => speedyspec_compat_auth_plain($args)];
    return $args[0] ?? null;
}

/**
 * Records a `_doing_it_wrong()` notice.
 */
function speedyspec_compat_auth_notice($function, $message, $version): void
{
    $GLOBALS['speedyspec_compat_auth_log'][] = ['notice' => [$function, $message, $version]];
}

/**
 * Records a PHP error raised while a step's call runs, by level and message.
 */
function speedyspec_compat_auth_php_error(int $errno, string $errstr): bool
{
    $levels = [E_WARNING => 'E_WARNING', E_NOTICE => 'E_NOTICE', E_DEPRECATED => 'E_DEPRECATED',
        E_USER_WARNING => 'E_USER_WARNING', E_USER_NOTICE => 'E_USER_NOTICE', E_USER_DEPRECATED => 'E_USER_DEPRECATED'];
    $GLOBALS['speedyspec_compat_auth_log'][] = ['php' => [$levels[$errno] ?? $errno, $errstr]];
    return true;
}

/** Answers an hour (`auth_cookie_expiration`). */
function speedyspec_compat_auth_expiration_hour($length, $user_id, $remember): int
{
    return HOUR_IN_SECONDS;
}

/** Answers true (`secure_auth_cookie`, `secure_logged_in_cookie`, `secure_signon_cookie`, `secure_auth_redirect`). */
function speedyspec_compat_auth_true(...$args): bool
{
    return true;
}

/** Answers false (`secure_auth_cookie`, `secure_logged_in_cookie`, `send_auth_cookies`). */
function speedyspec_compat_auth_false(...$args): bool
{
    return false;
}

/** Changes the username to `admin` through the reference `wp_authenticate` passes. */
function speedyspec_compat_auth_rename(&$user_login, &$user_password): void
{
    $user_login = 'admin';
}

/** Adds two keys to a new session (`attach_session_information`), one of them `expiration`, which create() overwrites. */
function speedyspec_compat_auth_attach($session, $user_id): array
{
    return ['compat' => 'attached', 'expiration' => 1, 'user' => $user_id];
}

/** Names the test subclass (`session_token_manager`). */
function speedyspec_compat_auth_manager($manager): string
{
    return 'SpeedySpec_Compat_Session_Tokens';
}

/** Answers user 5 (`determine_current_user`, before wp_validate_auth_cookie()). */
function speedyspec_compat_auth_user_5($user_id): int
{
    return 5;
}

/** Answers `logged_in` (`auth_redirect_scheme`). */
function speedyspec_compat_auth_scheme_logged_in($scheme): string
{
    return 'logged_in';
}

/**
 * The callbacks a step's `filters` context may add, by name: [hook, callback, priority, accepted arguments].
 *
 * @return array<string, array{0: string, 1: string, 2: int, 3: int}>
 */
function speedyspec_compat_auth_filters(): array
{
    return [
        'expiration_hour' => ['auth_cookie_expiration', 'speedyspec_compat_auth_expiration_hour', 10, 3],
        'secure_true' => ['secure_auth_cookie', 'speedyspec_compat_auth_true', 10, 2],
        'secure_false' => ['secure_auth_cookie', 'speedyspec_compat_auth_false', 10, 2],
        'logged_in_secure_true' => ['secure_logged_in_cookie', 'speedyspec_compat_auth_true', 10, 3],
        'logged_in_secure_false' => ['secure_logged_in_cookie', 'speedyspec_compat_auth_false', 10, 3],
        'send_false' => ['send_auth_cookies', 'speedyspec_compat_auth_false', 10, 6],
        'send_true' => ['send_auth_cookies', 'speedyspec_compat_auth_true', 10, 6],
        'signon_secure_true' => ['secure_signon_cookie', 'speedyspec_compat_auth_true', 10, 2],
        'signon_rename' => ['wp_authenticate', 'speedyspec_compat_auth_rename', 10, 2],
        'attach' => ['attach_session_information', 'speedyspec_compat_auth_attach', 10, 2],
        'manager_subclass' => ['session_token_manager', 'speedyspec_compat_auth_manager', 10, 1],
        'determine_5' => ['determine_current_user', 'speedyspec_compat_auth_user_5', 5, 1],
        'redirect_scheme_logged_in' => ['auth_redirect_scheme', 'speedyspec_compat_auth_scheme_logged_in', 10, 1],
        'secure_redirect_true' => ['secure_auth_redirect', 'speedyspec_compat_auth_true', 10, 1],
        'ajax' => ['wp_doing_ajax', 'speedyspec_compat_auth_true', 10, 1],
        'not_spammed' => ['check_is_user_spammed', 'speedyspec_compat_auth_false', 10, 2],
    ];
}

/**
 * Adds (or removes) the named filters.
 *
 * @param list<string> $names
 */
function speedyspec_compat_auth_toggle(array $names, bool $add): void
{
    $filters = speedyspec_compat_auth_filters();
    foreach ($names as $name)
    {
        if (!isset($filters[$name]))
        {
            throw new LogicException("no filter named $name");
        }
        [$hook, $callback, $priority, $accepted] = $filters[$name];
        if ($add)
        {
            add_filter($hook, $callback, $priority, $accepted);
        }
        else
        {
            remove_filter($hook, $callback, $priority);
        }
    }
}

/**
 * A user label's id (`admin`, `sub`, ...), or the int itself.
 */
function speedyspec_compat_auth_user($label): int
{
    if (is_string($label))
    {
        if (!isset($GLOBALS['speedyspec_compat_auth_ids']["user:$label"]))
        {
            throw new LogicException("no user labelled $label");
        }
        return $GLOBALS['speedyspec_compat_auth_ids']["user:$label"];
    }
    return (int) $label;
}

/**
 * Sets the clock to the scenario's, moved by `$offset` seconds.
 */
function speedyspec_compat_auth_clock(int $offset): void
{
    $GLOBALS['speedyspec_compat_clock'] = $GLOBALS['speedyspec_compat_auth_base'] + $offset;
}

/**
 * A user's `user_pass` as stored, read past every cache and filter.
 */
function speedyspec_compat_auth_stored_pass(int $user_id): string
{
    global $wpdb;
    return (string) $wpdb->get_var($wpdb->prepare("SELECT user_pass FROM $wpdb->users WHERE ID = %d", $user_id));
}

/**
 * Makes an auth cookie the way wp_generate_auth_cookie() does, from the stored hash, without any hook and without
 *  creating a session, so a step's input never depends on the code under test. Spec:
 *  - `user` (label, default `admin`) whose hash gives `$pass_frag`; `login` the cookie's username (default the
 *    user's login) and `hash_login` the username the HMAC is made with (default `login`);
 *  - `expiration` (seconds from the scenario's clock, default two days), `scheme` (default `auth`), `token` (a fixed
 *    token's label, default `A`);
 *  - `tamper`: `hmac` (its last character changed), `parts3` (no HMAC), `parts5` (a fifth part).
 */
function speedyspec_compat_auth_make_cookie(array $spec): string
{
    $id = speedyspec_compat_auth_user($spec['user'] ?? 'admin');
    $user_login = (string) $GLOBALS['wpdb']->get_var(
        $GLOBALS['wpdb']->prepare("SELECT user_login FROM {$GLOBALS['wpdb']->users} WHERE ID = %d", $id)
    );
    $login = $spec['login'] ?? $user_login;
    $hash_login = $spec['hash_login'] ?? $login;
    $expiration = $GLOBALS['speedyspec_compat_auth_base'] + (int) ($spec['expiration'] ?? 2 * DAY_IN_SECONDS);
    $scheme = $spec['scheme'] ?? 'auth';
    $token = speedyspec_compat_auth_token($spec['token'] ?? 'A');
    $pass = speedyspec_compat_auth_stored_pass($id);
    $frag = (str_starts_with($pass, '$P$') || str_starts_with($pass, '$2y$')) ? substr($pass, 8, 4) : substr($pass, -4);
    $key = wp_hash($hash_login . '|' . $frag . '|' . $expiration . '|' . $token, $scheme);
    $hmac = hash_hmac('sha256', $hash_login . '|' . $expiration . '|' . $token, $key);
    $cookie = $login . '|' . $expiration . '|' . $token . '|' . $hmac;
    return match ($spec['tamper'] ?? null)
    {
        null => $cookie,
        'hmac' => substr($cookie, 0, -1) . ('0' === substr($cookie, -1) ? '1' : '0'),
        'parts3' => $login . '|' . $expiration . '|' . $token,
        'parts5' => $cookie . '|extra',
        default => throw new LogicException('no tamper named ' . $spec['tamper']),
    };
}

/**
 * A step's argument or context value resolved: `{"user": label}` an id, `{"wp_user": label}` a `WP_User`,
 *  `{"token": label}` a fixed token, `{"make": spec}` a cookie (`speedyspec_compat_auth_make_cookie()`),
 *  `{"kept": name}` a value an earlier step kept
 *  with `as`, `{"clock": offset}` the scenario's clock moved; anything else itself, arrays resolved item by item.
 *
 * @return mixed
 */
function speedyspec_compat_auth_arg($value)
{
    if (is_array($value) && 1 === count($value))
    {
        $key = array_key_first($value);
        switch ($key)
        {
            case 'user':
                return speedyspec_compat_auth_user($value['user']);
            case 'wp_user':
                return new WP_User(speedyspec_compat_auth_user($value['wp_user']));
            case 'token':
                return speedyspec_compat_auth_token($value['token']);
            case 'make':
                return speedyspec_compat_auth_make_cookie($value['make']);
            case 'kept':
                if (!array_key_exists($value['kept'], $GLOBALS['speedyspec_compat_auth_kept']))
                {
                    throw new LogicException('nothing kept as ' . $value['kept']);
                }
                return $GLOBALS['speedyspec_compat_auth_kept'][$value['kept']];
            case 'clock':
                return $GLOBALS['speedyspec_compat_auth_base'] + (int) $value['clock'];
        }
    }
    if (is_array($value))
    {
        $out = [];
        foreach ($value as $key => $item)
        {
            $out[$key] = speedyspec_compat_auth_arg($item);
        }
        return $out;
    }
    return $value;
}

/**
 * Sets `$_COOKIE` from a step's `cookie` context: a name is a cookie constant's name (`AUTH_COOKIE`,
 *  `SECURE_AUTH_COOKIE`, `LOGGED_IN_COOKIE`) or a literal one, a value as `speedyspec_compat_auth_arg()` resolves it.
 *
 * @param array<string, mixed> $cookies
 */
function speedyspec_compat_auth_cookies(array $cookies): void
{
    $_COOKIE = [];
    foreach ($cookies as $name => $value)
    {
        if (in_array($name, ['AUTH_COOKIE', 'SECURE_AUTH_COOKIE', 'LOGGED_IN_COOKIE'], true))
        {
            $name = constant($name);
        }
        $_COOKIE[$name] = speedyspec_compat_auth_arg($value);
    }
}

/**
 * Sets the `$_SERVER` entries a step names (null leaves one unset); every other entry of
 *  `SPEEDYSPEC_COMPAT_AUTH_SERVER` is unset.
 *
 * @param array<string, string|null> $server
 */
function speedyspec_compat_auth_server(array $server): void
{
    foreach (SPEEDYSPEC_COMPAT_AUTH_SERVER as $name)
    {
        unset($_SERVER[$name]);
    }
    foreach ($server as $name => $value)
    {
        if (!in_array($name, SPEEDYSPEC_COMPAT_AUTH_SERVER, true))
        {
            throw new LogicException("the step sets \$_SERVER['$name'], which the area does not reset");
        }
        if (null !== $value)
        {
            $_SERVER[$name] = $value;
        }
    }
}

/**
 * Replaces users' `session_tokens` rows, past every hook and cache: `{label: {token label: spec}}`, where a spec is
 *  an int (a bare expiration, seconds from the scenario's clock, as WordPress before 4.0 stored it) or an object whose
 *  `expiration` is seconds from the clock and whose other keys are stored as given. An empty object deletes the row.
 *
 * @param array<string, array<string, mixed>> $sessions
 */
function speedyspec_compat_auth_preset_sessions(array $sessions): void
{
    global $wpdb;
    foreach ($sessions as $label => $tokens)
    {
        $id = speedyspec_compat_auth_user($label);
        $stored = [];
        foreach ($tokens as $token => $spec)
        {
            $verifier = hash('sha256', speedyspec_compat_auth_token((string) $token));
            if (is_int($spec))
            {
                $stored[$verifier] = $GLOBALS['speedyspec_compat_auth_base'] + $spec;
                continue;
            }
            $session = $spec;
            $session['expiration'] = $GLOBALS['speedyspec_compat_auth_base'] + (int) ($spec['expiration'] ?? 0);
            $stored[$verifier] = $session;
        }
        $wpdb->delete($wpdb->usermeta, ['user_id' => $id, 'meta_key' => 'session_tokens']);
        if ([] !== $stored)
        {
            $wpdb->insert($wpdb->usermeta,
                ['user_id' => $id, 'meta_key' => 'session_tokens', 'meta_value' => serialize($stored)]);
        }
        wp_cache_delete($id, 'user_meta');
    }
}

/**
 * Every user's `session_tokens` row as stored, unserialised, by label (users without one left out).
 *
 * @return array<string, mixed>
 */
function speedyspec_compat_auth_sessions(): array
{
    global $wpdb;
    $out = [];
    foreach ($GLOBALS['speedyspec_compat_auth_ids'] as $key => $id)
    {
        $rows = $wpdb->get_col($wpdb->prepare(
            "SELECT meta_value FROM $wpdb->usermeta WHERE user_id = %d AND meta_key = 'session_tokens' ORDER BY umeta_id",
            $id
        ));
        if ([] !== $rows)
        {
            $out[substr($key, 5)] = array_map('maybe_unserialize', $rows);
        }
    }
    return $out;
}

/**
 * What a stored password hash is, never the hash: `wp-bcrypt-<cost>` (`$wp$2y$`), `bcrypt-<cost>` (`$2y$`),
 *  `phpass` (`$P$`), `md5` (32 hex digits) or `other`.
 */
function speedyspec_compat_auth_kind(string $hash): string
{
    if (1 === preg_match('/^\$wp\$2y\$(\d\d)\$/', $hash, $m))
    {
        return "wp-bcrypt-{$m[1]}";
    }
    if (1 === preg_match('/^\$2y\$(\d\d)\$/', $hash, $m))
    {
        return "bcrypt-{$m[1]}";
    }
    if (str_starts_with($hash, '$P$'))
    {
        return 'phpass';
    }
    return 1 === preg_match('/^[0-9a-f]{32}$/', $hash) ? 'md5' : 'other';
}

/**
 * Each user's password kind, whether its stored `user_activation_key` is set, and whether the `users` cache holds a
 *  set one (false when the user is not cached), by label.
 *
 * @return array<string, array{pass: string, activation_key: bool, cached_activation_key: bool}>
 */
function speedyspec_compat_auth_users(): array
{
    global $wpdb;
    $out = [];
    foreach ($GLOBALS['speedyspec_compat_auth_ids'] as $key => $id)
    {
        $row = $wpdb->get_row($wpdb->prepare("SELECT user_pass, user_activation_key FROM $wpdb->users WHERE ID = %d", $id));
        $cached = wp_cache_get($id, 'users');
        $out[substr($key, 5)] = [
            'pass' => speedyspec_compat_auth_kind((string) $row->user_pass),
            'activation_key' => '' !== (string) $row->user_activation_key,
            'cached_activation_key' => is_object($cached) && '' !== (string) $cached->user_activation_key,
        ];
        if ('' !== (string) $row->user_pass && !in_array($row->user_pass, $GLOBALS['speedyspec_compat_auth_hashes'], true))
        {
            $GLOBALS['speedyspec_compat_auth_hashes'][] = (string) $row->user_pass;
        }
    }
    return $out;
}

/**
 * The users whose entry changed between `$before` and `$after`, each `{"before", "after"}`.
 *
 * @return array<string, array{before: mixed, after: mixed}>
 */
function speedyspec_compat_auth_changed(array $before, array $after): array
{
    $out = [];
    foreach ($after as $label => $entry)
    {
        if (($before[$label] ?? null) !== $entry)
        {
            $out[$label] = ['before' => $before[$label] ?? null, 'after' => $entry];
        }
    }
    return $out;
}

/**
 * The cookie constants as defined (null for an undefined one).
 *
 * @return array<string, mixed>
 */
function speedyspec_compat_auth_constants(): array
{
    $out = [];
    foreach (SPEEDYSPEC_COMPAT_AUTH_COOKIE_CONSTANTS as $name)
    {
        $out[$name] = defined($name) ? constant($name) : null;
    }
    return $out;
}

/**
 * A scenario's first step, which does what a request's start does, in wp-settings.php's order:
 *  - defines the eight keys and salts (`SPEEDYSPEC_COMPAT_AUTH_KEYS`) and the scenario's own `constants` (a
 *    predefined `COOKIEPATH`, `COOKIE_DOMAIN` or `WP_PLUGIN_URL` as wp-config.php would), and `SUBDOMAIN_INSTALL`
 *    (`subdomain`, default false) on multisite;
 *  - sets `home` and `siteurl` (`home`, `siteurl`, default `http://example.org`; the network's `siteurl` too) and, on
 *    multisite, the network (`network`: `domain`, `path`, `cookie_domain`);
 *  - `force_ssl_admin` (true calls `force_ssl_admin( true )`), `use_ssl` (user labels whose `use_ssl` option is
 *    on), `activation_key` (user labels given a `user_activation_key`) and `sessions`
 *    (`speedyspec_compat_auth_preset_sessions()`);
 *  - runs wp_plugin_directory_constants(), ms_cookie_constants() on multisite, then wp_cookie_constants();
 *  - empties the cache.
 *  Reports the cookie constants.
 *
 * @param array<string, mixed> $config
 * @return array<string, mixed>
 */
function compat_users_auth_begin(array $config = []): array
{
    global $wpdb;
    foreach (SPEEDYSPEC_COMPAT_AUTH_KEYS as $name => $value)
    {
        define($name, $value);
    }
    foreach ($config['constants'] ?? [] as $name => $value)
    {
        define($name, $value);
    }
    $home = $config['home'] ?? 'http://example.org';
    $siteurl = $config['siteurl'] ?? 'http://example.org';
    update_option('home', $home);
    update_option('siteurl', $siteurl);
    if (SPEEDYSPEC_COMPAT_MULTISITE)
    {
        define('SUBDOMAIN_INSTALL', (bool) ($config['subdomain'] ?? false));
        $network = ($config['network'] ?? []) + ['domain' => 'example.org', 'path' => '/', 'cookie_domain' => ''];
        update_site_option('siteurl', $siteurl);
        $wpdb->update($wpdb->site, ['domain' => $network['domain'], 'path' => $network['path']], ['id' => 1]);
        $wpdb->update($wpdb->blogs, ['domain' => $network['domain'], 'path' => $network['path']], ['blog_id' => 1]);
        $GLOBALS['current_site'] = new WP_Network((object) [
            'id' => 1,
            'domain' => $network['domain'],
            'path' => $network['path'],
            'blog_id' => 1,
            'site_name' => 'Compat Network',
            'cookie_domain' => $network['cookie_domain'],
        ]);
    }
    if (!empty($config['force_ssl_admin']))
    {
        force_ssl_admin(true);
    }
    foreach ($config['use_ssl'] ?? [] as $label)
    {
        update_user_meta(speedyspec_compat_auth_user($label), 'use_ssl', 1);
    }
    foreach ($config['activation_key'] ?? [] as $label)
    {
        $wpdb->update($wpdb->users, ['user_activation_key' => 'compat-activation-key'],
            ['ID' => speedyspec_compat_auth_user($label)]);
    }
    speedyspec_compat_auth_preset_sessions($config['sessions'] ?? []);
    wp_plugin_directory_constants();
    if (SPEEDYSPEC_COMPAT_MULTISITE)
    {
        ms_cookie_constants();
    }
    wp_cookie_constants();
    wp_cache_flush();
    $GLOBALS['wp_roles'] = new WP_Roles();
    wp_set_current_user(0);
    return ['constants' => speedyspec_compat_auth_constants(), 'is_subdomain_install' => SPEEDYSPEC_COMPAT_MULTISITE
        ? is_subdomain_install() : null];
}

/**
 * Runs one call with the step's context and reports:
 *  - `result`: its answer (a `WP_User` as class and `ID`, a `WP_Error` as its errors and data);
 *    `{"threw": class, "message": ..}` for a throwable; `{"stop": "exit", "location": .., "status": ..}` where
 *    auth_redirect() would `exit` after `wp_redirect()`, `{"stop": "wp_die", ..}` for a `wp_die()`;
 *  - `current`: the current user's id after the call (null when none is set);
 *  - `login_grace_period` and `auth_secure_cookie`: the globals after the call (null when unset);
 *  - `headers`: `headers_list()` (every `Set-Cookie` and other header the call sent, `X-Powered-By` left out); a
 *    redirect's status line is in the log, as the `status_header` filter saw it;
 *  - `sessions`: every user's `session_tokens` row as stored, by label;
 *  - `users`: the users whose password kind or activation key the call changed;
 *  - `authenticate_cookie`: the priority wp_authenticate_cookie() is hooked at on `authenticate` (false if not);
 *  - `log`: every watched hook (`speedyspec_compat_auth_hooks()`), storage call of the test subclass,
 *    `_doing_it_wrong()` notice and PHP error, with its arguments, in order.
 *  Every string is normalised (`speedyspec_compat_auth_text()`): no token, HMAC, cookie value, password or hash.
 *
 *  Ops: `wp_parse_auth_cookie`, `wp_validate_auth_cookie`, `wp_generate_auth_cookie`, `wp_set_auth_cookie`,
 *  `wp_clear_auth_cookie`, `wp_logout`, `wp_authenticate`, `wp_signon`, `wp_authenticate_username_password`,
 *  `wp_authenticate_email_password`, `wp_authenticate_cookie`, `wp_authenticate_spam_check`,
 *  `wp_validate_logged_in_cookie`, `determine_current_user` (`apply_filters( 'determine_current_user', false )`),
 *  `wp_get_session_token`, `wp_get_all_sessions`, `wp_destroy_current_session`, `wp_destroy_other_sessions`,
 *  `wp_destroy_all_sessions`, `auth_redirect`, `wp_set_password`, `session_manager` (`get_instance( $user )`'s
 *  class), `session` (`[user, method, ...args]` on `WP_Session_Tokens::get_instance( user )`),
 *  `destroy_all_for_all_users`, and `make_cookie` (`[spec]`: makes a cookie, see
 *  `speedyspec_compat_auth_make_cookie()`, with nothing watched).
 *
 *  Context, each required so that every step names its request: `server` (`$_SERVER` entries, see
 *  `SPEEDYSPEC_COMPAT_AUTH_SERVER`), `cookie` (`$_COOKIE`, see `speedyspec_compat_auth_cookies()`) and `post`
 *  (`$_POST`). Optional: `current` (a user label, default nobody), `clock` (seconds added to the scenario's clock),
 *  `filters` (named, `speedyspec_compat_auth_filters()`), `auth_secure_cookie` (the global, preset), `sessions`
 *  (preset before the call) and `as` (keeps the raw answer under a name for a later `{"kept": name}`).
 *
 * @return array<string, mixed>
 */
function compat_users_auth(string $op, array $args = [], array $context = []): array
{
    foreach (['server', 'cookie', 'post'] as $required)
    {
        if (!array_key_exists($required, $context))
        {
            throw new LogicException("a step names its $required");
        }
    }
    speedyspec_compat_auth_preset_sessions($context['sessions'] ?? []);
    speedyspec_compat_auth_clock((int) ($context['clock'] ?? 0));
    $args = speedyspec_compat_auth_arg($args);
    speedyspec_compat_auth_server($context['server']);
    speedyspec_compat_auth_cookies($context['cookie']);
    $_POST = speedyspec_compat_auth_arg($context['post']);
    $_GET = [];
    $_REQUEST = $_POST;
    wp_set_current_user(isset($context['current']) ? speedyspec_compat_auth_user($context['current']) : 0);
    unset($GLOBALS['login_grace_period'], $GLOBALS['auth_secure_cookie']);
    if (array_key_exists('auth_secure_cookie', $context))
    {
        $GLOBALS['auth_secure_cookie'] = $context['auth_secure_cookie'];
    }
    header_remove();
    $users = speedyspec_compat_auth_users();
    $filters = $context['filters'] ?? [];
    speedyspec_compat_auth_toggle($filters, true);
    $watched = 'make_cookie' === $op ? [] : speedyspec_compat_auth_hooks();
    foreach ($watched as $hook => $accepted)
    {
        add_filter($hook, 'speedyspec_compat_auth_seen', PHP_INT_MIN, $accepted);
    }
    add_filter('x_redirect_by', 'speedyspec_compat_auth_redirect_stop', PHP_INT_MAX, 3);
    $GLOBALS['speedyspec_compat_auth_log'] = [];
    $result = null;
    set_error_handler('speedyspec_compat_auth_php_error');
    try
    {
        $result = match ($op)
        {
            'wp_parse_auth_cookie' => wp_parse_auth_cookie(...$args),
            'wp_validate_auth_cookie' => wp_validate_auth_cookie(...$args),
            'wp_generate_auth_cookie' => wp_generate_auth_cookie(...$args),
            'wp_set_auth_cookie' => wp_set_auth_cookie(...$args),
            'wp_clear_auth_cookie' => wp_clear_auth_cookie(),
            'wp_logout' => wp_logout(),
            'wp_authenticate' => wp_authenticate(...$args),
            'wp_signon' => wp_signon(...$args),
            'wp_authenticate_username_password' => wp_authenticate_username_password(...$args),
            'wp_authenticate_email_password' => wp_authenticate_email_password(...$args),
            'wp_authenticate_cookie' => wp_authenticate_cookie(...$args),
            'wp_authenticate_spam_check' => wp_authenticate_spam_check(...$args),
            'wp_validate_logged_in_cookie' => wp_validate_logged_in_cookie(...$args),
            'determine_current_user' => apply_filters('determine_current_user', false),
            'wp_get_session_token' => wp_get_session_token(),
            'wp_get_all_sessions' => wp_get_all_sessions(),
            'wp_destroy_current_session' => wp_destroy_current_session(),
            'wp_destroy_other_sessions' => wp_destroy_other_sessions(),
            'wp_destroy_all_sessions' => wp_destroy_all_sessions(),
            'auth_redirect' => auth_redirect(),
            'wp_set_password' => wp_set_password(...$args),
            'session_manager' => get_class(WP_Session_Tokens::get_instance(...$args)),
            'session' => WP_Session_Tokens::get_instance($args[0])->{$args[1]}(...array_slice($args, 2)),
            'destroy_all_for_all_users' => WP_Session_Tokens::destroy_all_for_all_users(),
            'make_cookie' => speedyspec_compat_auth_make_cookie($args[0]),
        };
    }
    catch (SpeedySpecCompatAuthStop $stop)
    {
        $result = speedyspec_compat_auth_plain($stop->report);
    }
    catch (Throwable $e)
    {
        $result = ['threw' => get_class($e), 'message' => $e->getMessage()];
    }
    finally
    {
        restore_error_handler();
        foreach ($watched as $hook => $accepted)
        {
            remove_filter($hook, 'speedyspec_compat_auth_seen', PHP_INT_MIN);
        }
        remove_filter('x_redirect_by', 'speedyspec_compat_auth_redirect_stop', PHP_INT_MAX);
        speedyspec_compat_auth_toggle($filters, false);
    }
    if (isset($context['as']))
    {
        $GLOBALS['speedyspec_compat_auth_kept'][$context['as']] = $result;
    }
    if ('session' === $op && 'create' === ($args[1] ?? null))
    {
        speedyspec_compat_auth_learn($result);
    }
    $log = $GLOBALS['speedyspec_compat_auth_log'];
    $GLOBALS['speedyspec_compat_auth_log'] = [];
    $headers = array_values(array_filter(headers_list(),
        static fn (string $header): bool => !str_starts_with($header, 'X-Powered-By:')));
    header_remove();
    $current = ($GLOBALS['current_user'] ?? null) instanceof WP_User ? $GLOBALS['current_user']->ID : null;
    $report = [
        'result' => speedyspec_compat_auth_plain($result),
        'current' => $current,
        'login_grace_period' => $GLOBALS['login_grace_period'] ?? null,
        'auth_secure_cookie' => $GLOBALS['auth_secure_cookie'] ?? null,
        'headers' => $headers,
        'sessions' => speedyspec_compat_auth_sessions(),
        'users' => speedyspec_compat_auth_changed($users, speedyspec_compat_auth_users()),
        'authenticate_cookie' => has_filter('authenticate', 'wp_authenticate_cookie'),
        'log' => $log,
    ];
    speedyspec_compat_auth_clock(0);
    $_COOKIE = [];
    $_POST = [];
    $_REQUEST = [];
    return speedyspec_compat_auth_normalised($report);
}

/**
 * Creates a user through `wp_insert_user()` with the fixture password and keeps its id under `user:<login>`; a
 *  `$hash` replaces the stored password hash afterwards.
 */
function speedyspec_compat_auth_new_user(string $login, string $role, string $email = '', ?string $hash = null): int
{
    global $wpdb;
    $id = wp_insert_user(['user_login' => $login, 'user_pass' => SPEEDYSPEC_COMPAT_AUTH_PASSWORD,
        'user_email' => '' === $email ? "$login@example.org" : $email, 'role' => $role]);
    if (is_wp_error($id))
    {
        throw new RuntimeException($id->get_error_message());
    }
    if (null !== $hash)
    {
        $wpdb->update($wpdb->users, ['user_pass' => $hash], ['ID' => $id]);
        clean_user_cache($id);
    }
    $GLOBALS['speedyspec_compat_auth_ids']["user:$login"] = $id;
    return $id;
}

/**
 * Prepares each scenario: empty tables and cache, a fresh install's roles, the fixture users, user 0 as the current
 *  user, `plugins_loaded` counted as fired, default-filters.php's `authenticate` and `determine_current_user`
 *  callbacks (lines 530-536, in its order), and the notice recorder; the clock the scenario froze is the base a
 *  step's `clock` moves. The users, all with the password `compat-password`:
 *  - `admin` (administrator) and `sub` (subscriber), hashed as RC2 hashes (`$wp$2y$`);
 *  - `phpass` (`$P$`), `md5user` (raw MD5), `bcrypt` (plain `$2y$10$`), `lowcost` (`$wp$2y$04$`, the wrong cost);
 *  - `oneil`, whose email has an apostrophe (`o'neil@example.org`);
 *  - `spammer`, marked spam on multisite (the column is multisite's).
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
    $GLOBALS['speedyspec_compat_auth_ids'] = [];
    $GLOBALS['speedyspec_compat_auth_tokens'] = [];
    $GLOBALS['speedyspec_compat_auth_kept'] = [];
    $GLOBALS['speedyspec_compat_auth_passwords'] = [SPEEDYSPEC_COMPAT_AUTH_PASSWORD, 'compat-new-password'];
    $GLOBALS['speedyspec_compat_auth_hashes'] = [SPEEDYSPEC_COMPAT_AUTH_PHPASS, md5(SPEEDYSPEC_COMPAT_AUTH_PASSWORD)];
    $GLOBALS['speedyspec_compat_auth_base'] = (int) ($GLOBALS['speedyspec_compat_clock'] ?? time());
    SpeedySpec_Compat_Session_Tokens::$store = [];
    populate_roles();
    update_option('home', 'http://example.org');
    update_option('siteurl', 'http://example.org');
    update_option('blogname', 'Compat Auth');
    speedyspec_compat_auth_new_user('admin', 'administrator');
    speedyspec_compat_auth_new_user('sub', 'subscriber');
    speedyspec_compat_auth_new_user('phpass', 'subscriber', '', SPEEDYSPEC_COMPAT_AUTH_PHPASS);
    speedyspec_compat_auth_new_user('md5user', 'subscriber', '', md5(SPEEDYSPEC_COMPAT_AUTH_PASSWORD));
    speedyspec_compat_auth_new_user('bcrypt', 'subscriber', '',
        password_hash(SPEEDYSPEC_COMPAT_AUTH_PASSWORD, PASSWORD_BCRYPT, ['cost' => 10]));
    speedyspec_compat_auth_new_user('lowcost', 'subscriber', '', '$wp' . password_hash(
        base64_encode(hash_hmac('sha384', SPEEDYSPEC_COMPAT_AUTH_PASSWORD, 'wp-sha384', true)),
        PASSWORD_BCRYPT,
        ['cost' => 4]
    ));
    speedyspec_compat_auth_new_user('oneil', 'subscriber', "o'neil@example.org");
    $spammer = speedyspec_compat_auth_new_user('spammer', 'subscriber');
    if (SPEEDYSPEC_COMPAT_MULTISITE)
    {
        update_site_option('site_admins', ['admin']);
        update_site_option('siteurl', 'http://example.org');
        $wpdb->update($wpdb->users, ['spam' => 1], ['ID' => $spammer]);
        clean_user_cache($spammer);
        if (!did_action('ms_loaded'))
        {
            // ms-settings.php's last step.
            do_action('ms_loaded');
        }
    }
    // default-filters.php L530-L536.
    add_filter('authenticate', 'wp_authenticate_username_password', 20, 3);
    add_filter('authenticate', 'wp_authenticate_email_password', 20, 3);
    add_filter('authenticate', 'wp_authenticate_application_password', 20, 3);
    add_filter('authenticate', 'wp_authenticate_spam_check', 99);
    add_filter('determine_current_user', 'wp_validate_auth_cookie');
    add_filter('determine_current_user', 'wp_validate_logged_in_cookie', 20);
    add_filter('determine_current_user', 'wp_validate_application_password', 20);
    wp_set_current_user(0);
    // Each scenario starts with nothing cached.
    wp_cache_flush();
    $GLOBALS['wp_roles'] = new WP_Roles();
    remove_action('doing_it_wrong_run', 'speedyspec_compat_auth_notice');
    add_action('doing_it_wrong_run', 'speedyspec_compat_auth_notice', 10, 3);
    $GLOBALS['speedyspec_compat_auth_log'] = [];
    $_COOKIE = [];
    $_POST = [];
    $_REQUEST = [];
    SpeedySpecCompat::$report_globals = false;
    SpeedySpecCompat::$exact_bytes = true;
}
