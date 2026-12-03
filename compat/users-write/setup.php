<?php

declare(strict_types=1);
/**
 * Sets up the user write scenarios the same way on both sides: WordPress's own files, a fresh install's tables and
 *  roles (`populate_roles()`), and a fixture of five users, their posts, a link and a reusable block, each named by
 *  label. On multisite, a second site with the editor as a member.
 *
 *  `SPEEDYSPEC_COMPAT_WP_ROOT` is the release to load from and `SPEEDYSPEC_COMPAT_PORT` whether the native port is
 *  loaded. The recorder loads WordPress's hooks, object cache and `wpdb`; the port's side loads none of them (they
 *  are native), and its release copies have the ported functions removed. Both need MySQL, through
 *  `SPEEDYSPEC_TEST_MYSQL_URL`, on a database of the area's own: each scenario empties the tables, builds the fixture
 *  again, and empties the cache.
 *
 *  Both sides run with default-filters.php's count and users last-changed wiring (the native area adds it itself;
 *  the recorder adds it here) and without default-filters.php L555-L556's new-user notifications (the port's side
 *  removes the area's), with `plugins_loaded` counted as fired. Nothing is sent: a named `pre_wp_mail` filter keeps
 *  each mail and answers `true`, and `send_auth_cookies` answers `false`.
 *
 *  The clock is the scenario's. What is random still is normalised in every reported string: a password hash is
 *  `{hash}` (a row's `user_pass` also reports which known plaintext `wp_check_password()` verifies), a generated
 *  password `{generated}`, an md5 `{md5}`, a password reset key `{key}`, a cookie `{cookie}` and wpdb's placeholder
 *  escape `{placeholder}`.
 *
 *  The step helper, `compat_users_write()`, runs one write and reports its answer, the rows of `wp_users`,
 *  `wp_usermeta`, `wp_posts` and `wp_links` it changed, `$_POST['email']` and the `$errors` global, the statements
 *  `$wpdb` ran, the mails, the output, and every watched hook and notice in order, with their arguments.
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
    throw new RuntimeException('the user write scenarios need MySQL: set SPEEDYSPEC_TEST_MYSQL_URL');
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
 * Translates nothing: l10n.php is not loaded.
 */
function __($text, $domain = 'default')
{
    return $text;
}

/**
 * Translates nothing, with a context: l10n.php is not loaded.
 */
function _x($text, $context, $domain = 'default')
{
    return $text;
}

/**
 * Picks the singular or plural without translating: l10n.php is not loaded.
 */
function _n($single, $plural, $number, $domain = 'default')
{
    return 1 === (int) $number ? $single : $plural;
}

/**
 * Escapes for HTML without translating: l10n.php is not loaded.
 */
function esc_html__($text, $domain = 'default')
{
    return esc_html($text);
}

/**
 * Escapes for an attribute without translating: l10n.php is not loaded.
 */
function esc_attr__($text, $domain = 'default')
{
    return esc_attr($text);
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

/**
 * Ends a scenario step where WordPress would end the page, as WordPress's test suite does.
 */
class WPDieException extends Exception
{
}

/**
 * Throws the message `wp_die()` was given, so a step reports it.
 */
function speedyspec_compat_wp_die($message, $title = '', $args = array())
{
    throw new WPDieException(is_string($message) ? $message : '');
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
    // Fixed keys and salts, so wp_salt() writes no option and a nonce is the same on every run.
    'AUTH_KEY' => 'compat-auth-key',
    'SECURE_AUTH_KEY' => 'compat-secure-auth-key',
    'LOGGED_IN_KEY' => 'compat-logged-in-key',
    'NONCE_KEY' => 'compat-nonce-key',
    'AUTH_SALT' => 'compat-auth-salt',
    'SECURE_AUTH_SALT' => 'compat-secure-auth-salt',
    'LOGGED_IN_SALT' => 'compat-logged-in-salt',
    'NONCE_SALT' => 'compat-nonce-salt',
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
        speedyspec_compat_uw_ran('switch_to_user_locale', [$user_id]);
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
        speedyspec_compat_uw_ran('switch_to_locale', [$locale]);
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
        speedyspec_compat_uw_ran('restore_previous_locale', []);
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

add_filter('wp_die_handler', static fn () => 'speedyspec_compat_wp_die');
// default-filters.php's filters the fixture's terms and posts reach.
add_filter('sanitize_title', 'sanitize_title_with_dashes', 10, 3);
add_filter('pre_term_slug', 'sanitize_title');
if (!SPEEDYSPEC_COMPAT_PORT)
{
    // default-filters.php L790-L792, which the native area adds itself.
    add_filter('user_has_cap', 'wp_maybe_grant_install_languages_cap', 1);
    add_filter('user_has_cap', 'wp_maybe_grant_resume_extensions_caps', 1);
    add_filter('user_has_cap', 'wp_maybe_grant_site_health_caps', 1, 4);
    // default-filters.php L117-L122 and L130-L135, which the native area adds itself: the counts and the users
    // last-changed value, as a stock request has them. ms-default-filters.php L91-L92 removes the two schedule
    // actions on multisite.
    add_action('admin_init', 'wp_schedule_update_user_counts');
    add_action('wp_update_user_counts', 'wp_schedule_update_user_counts', 10, 0);
    foreach (['user_register', 'deleted_user'] as $speedyspec_hook)
    {
        add_action($speedyspec_hook, 'wp_maybe_update_user_counts', 10, 0);
    }
    foreach (['added_user_meta', 'updated_user_meta', 'deleted_user_meta', 'add_user_role', 'set_user_role',
        'remove_user_role'] as $speedyspec_hook)
    {
        add_action($speedyspec_hook, 'wp_cache_set_users_last_changed');
    }
    if (SPEEDYSPEC_COMPAT_MULTISITE)
    {
        remove_action('admin_init', 'wp_schedule_update_user_counts');
        remove_action('wp_update_user_counts', 'wp_schedule_update_user_counts');
    }
}
// wp_load_translations_early() loads l10n.php once unless init has fired: run it now with init counted, so a later
// call loads nothing beside the stubs above.
$GLOBALS['wp_actions']['init'] = 1;
wp_load_translations_early();
unset($GLOBALS['wp_actions']['init']);

if (SPEEDYSPEC_COMPAT_PORT)
{
    // default-filters.php L555-L556, which the native area adds itself: the recordings run without the new-user
    // notifications on registration (their own scenario calls wp_send_new_user_notifications()).
    remove_action('register_new_user', 'wp_send_new_user_notifications');
    remove_action('edit_user_created_user', 'wp_send_new_user_notifications');
}

/** @var list<array<string, mixed>> The hooks and notices raised since the last report. */
$GLOBALS['speedyspec_compat_uw_log'] = [];

/** @var list<string> The statements `$wpdb` ran since the last report (the `query` filter). */
$GLOBALS['speedyspec_compat_uw_sql'] = [];

/** @var list<array<string, mixed>> The mails `wp_mail()` was given since the last report. */
$GLOBALS['speedyspec_compat_uw_mails'] = [];

/** @var list<string> The passwords `wp_generate_password()` made during the step. */
$GLOBALS['speedyspec_compat_uw_generated'] = [];

/** @var list<string> The plaintexts a stored hash may verify against. */
$GLOBALS['speedyspec_compat_uw_plain'] = [];

/** @var array<string, int> The fixture's ids, by label (`user:ed`, `post:ed_post`, `link:ed`). */
$GLOBALS['speedyspec_compat_users_ids'] = [];

/**
 * A string with what is random in it replaced: password hashes, generated passwords, md5s and reset keys.
 */
function speedyspec_compat_uw_text(string $text): string
{
    foreach ($GLOBALS['speedyspec_compat_uw_generated'] as $generated)
    {
        if ('' !== $generated)
        {
            $text = str_replace($generated, '{generated}', $text);
        }
    }
    $text = preg_replace('/\$(?:wp)?\$?(?:2y|argon2id|argon2i|generic)\$[^\'"\s,)]+/', '{hash}', $text);
    $text = preg_replace('/\b[0-9a-f]{64}\b/', '{sha256}', $text);
    $text = preg_replace('/\b[0-9a-f]{32}\b/', '{md5}', $text);
    return preg_replace('/([?&](?:amp;)?key=)[A-Za-z0-9]{20}/', '$1{key}', $text);
}

/**
 * A value as plain data: a `WP_User` becomes its class, `ID`, `user_login`, `user_email` and `user_pass`; a
 *  `WP_Error` its errors and data in order; any other object its class and public properties. Strings are normalised.
 *
 * @return mixed
 */
function speedyspec_compat_uw_plain($value, int $depth = 0)
{
    if ($value instanceof WP_User)
    {
        return ['class' => get_class($value), 'ID' => $value->ID,
            'user_login' => speedyspec_compat_uw_plain($value->user_login, $depth + 1),
            'user_email' => speedyspec_compat_uw_plain($value->user_email, $depth + 1),
            'user_pass' => is_string($value->user_pass)
                ? speedyspec_compat_uw_verifies($value->user_pass, (int) $value->ID) : $value->user_pass];
    }
    if ($value instanceof WP_Error)
    {
        return ['class' => 'WP_Error', 'errors' => speedyspec_compat_uw_plain($value->errors, $depth + 1),
            'error_data' => speedyspec_compat_uw_plain($value->error_data, $depth + 1)];
    }
    if (is_string($value))
    {
        return speedyspec_compat_uw_text($value);
    }
    if ($depth > 8)
    {
        return is_object($value) ? ['class' => get_class($value)] : $value;
    }
    if (is_array($value))
    {
        $out = [];
        foreach ($value as $key => $item)
        {
            $out[$key] = speedyspec_compat_uw_plain($item, $depth + 1);
        }
        return $out;
    }
    if (is_object($value))
    {
        return ['class' => get_class($value), 'props' => speedyspec_compat_uw_plain(get_object_vars($value),
            $depth + 1)];
    }
    return $value;
}

/**
 * The hooks a recorder watches, with how many arguments each passes.
 *
 * @return array<string, int>
 */
function speedyspec_compat_uw_hooks(): array
{
    return ['pre_user_login' => 1, 'pre_user_nicename' => 1, 'pre_user_email' => 1, 'pre_user_url' => 1,
        'pre_user_nickname' => 1, 'pre_user_first_name' => 1, 'pre_user_last_name' => 1,
        'pre_user_display_name' => 1, 'pre_user_description' => 1, 'illegal_user_logins' => 1,
        'wp_pre_insert_user_data' => 4, 'insert_user_meta' => 4, 'insert_custom_user_meta' => 4,
        'wp_set_password' => 3, 'user_register' => 2, 'profile_update' => 3, 'make_spam_user' => 1,
        'make_ham_user' => 1, 'send_password_change_email' => 3, 'send_email_change_email' => 3,
        'password_change_email' => 3, 'email_change_email' => 3, 'auth_cookie_expiration' => 3,
        'wp_update_user' => 3, 'delete_user' => 3, 'post_types_to_delete_with_user' => 2, 'deleted_user' => 3,
        'remove_user_from_blog' => 3, 'editable_roles' => 1, 'username_exists' => 2, 'email_exists' => 2,
        'validate_username' => 2, 'user_registration_email' => 1, 'register_post' => 3, 'registration_errors' => 3,
        'register_new_user' => 1, 'new_user_email_content' => 2, 'clean_user_cache' => 2,
        'wp_cache_set_last_changed' => 3, 'switch_blog' => 3, 'set_auth_cookie' => 6, 'set_logged_in_cookie' => 6,
        'clear_auth_cookie' => 0, 'wp_send_new_user_notifications' => 2, 'add_user_role' => 2,
        'set_user_role' => 3];
}

/**
 * Records a hook WordPress fires, by name and arguments, and hands the value on (at the lowest priority, so it sees
 *  what the hook was given before any other callback). A cookie's value and expiry are reported as `{cookie}`.
 */
function speedyspec_compat_uw_seen(...$args)
{
    $hook = current_filter();
    $seen = $args;
    if ('set_auth_cookie' === $hook || 'set_logged_in_cookie' === $hook)
    {
        // The cookie, its expire (0 unless remembered) and its expiration; the user, scheme and token as given.
        $seen = ['{cookie}', 0 === $args[1] ? 0 : '{cookie}', '{cookie}', $args[3], $args[4], $args[5]];
    }
    $GLOBALS['speedyspec_compat_uw_log'][] = ['hook' => $hook, 'args' => speedyspec_compat_uw_plain($seen)];
    return $args[0] ?? null;
}

/**
 * Records a statement `$wpdb` runs.
 */
function speedyspec_compat_uw_query($sql)
{
    $GLOBALS['speedyspec_compat_uw_sql'][] = $sql;
    return $sql;
}

/**
 * Keeps a mail and answers `true`, so nothing is sent (`pre_wp_mail`).
 */
function speedyspec_compat_uw_mail($pre, $atts)
{
    $GLOBALS['speedyspec_compat_uw_mails'][] = ['to' => $atts['to'], 'subject' => $atts['subject'],
        'message' => $atts['message'], 'headers' => $atts['headers']];
    return true;
}

/**
 * Sends no cookie (`send_auth_cookies`).
 */
function speedyspec_compat_uw_no_cookies(): bool
{
    return false;
}

/**
 * Keeps a password `wp_generate_password()` made, so it is reported as `{generated}` (`random_password`).
 */
function speedyspec_compat_uw_generated($password)
{
    $GLOBALS['speedyspec_compat_uw_generated'][] = $password;
    $GLOBALS['speedyspec_compat_uw_plain'][] = $password;
    return $password;
}

/**
 * Records a `_doing_it_wrong()` notice.
 */
function speedyspec_compat_uw_notice($function, $message, $version): void
{
    $GLOBALS['speedyspec_compat_uw_log'][] = ['notice' => [$function, $message, $version]];
}

/**
 * Records a `wp_trigger_error()` notice.
 */
function speedyspec_compat_uw_trigger_error($function, $message, $level): void
{
    $GLOBALS['speedyspec_compat_uw_log'][] = ['trigger_error' => [$function, $message, $level]];
}

/**
 * Records a named callback's or a stub's run.
 */
function speedyspec_compat_uw_ran(string $name, array $args): void
{
    $GLOBALS['speedyspec_compat_uw_log'][] = ['ran' => $name, 'args' => speedyspec_compat_uw_plain($args)];
}

/**
 * Answers `null` (`pre_user_login`).
 */
function speedyspec_compat_uw_login_null($login)
{
    speedyspec_compat_uw_ran(__FUNCTION__, [$login]);
    return null;
}

/**
 * Answers the int 123 (`pre_user_login`).
 */
function speedyspec_compat_uw_login_int($login)
{
    speedyspec_compat_uw_ran(__FUNCTION__, [$login]);
    return 123;
}

/**
 * Answers the string `blocked` (`illegal_user_logins`), which RC2 casts with `(array)`.
 */
function speedyspec_compat_uw_illegal_string($logins)
{
    speedyspec_compat_uw_ran(__FUNCTION__, [$logins]);
    return 'Blocked';
}

/**
 * Answers `false` (`wp_pre_insert_user_data`): nothing is written.
 */
function speedyspec_compat_uw_data_false($data, $update, $user_id, $userdata)
{
    speedyspec_compat_uw_ran(__FUNCTION__, [$update, $user_id]);
    return false;
}

/**
 * Removes `display_name` and `user_url` from the row (`wp_pre_insert_user_data`): an update leaves them alone.
 */
function speedyspec_compat_uw_data_less($data, $update, $user_id, $userdata)
{
    speedyspec_compat_uw_ran(__FUNCTION__, [$update, $user_id]);
    unset($data['display_name'], $data['user_url']);
    return $data;
}

/**
 * Answers numeric and string keys (`insert_custom_user_meta`), which `array_merge()` renumbers.
 */
function speedyspec_compat_uw_custom_meta($custom, $user, $update, $userdata)
{
    speedyspec_compat_uw_ran(__FUNCTION__, [$custom, $update]);
    return [5 => 'five', 'compat_key' => 'compat value', 7 => 'seven'];
}

/**
 * Drops `description` and adds a key (`insert_user_meta`).
 */
function speedyspec_compat_uw_user_meta($meta, $user, $update, $userdata)
{
    speedyspec_compat_uw_ran(__FUNCTION__, [$update]);
    unset($meta['description']);
    $meta['compat_added'] = 'added';
    return $meta;
}

/**
 * Answers the string `yes` (`username_exists`).
 */
function speedyspec_compat_uw_exists_string($user_id, $username)
{
    speedyspec_compat_uw_ran(__FUNCTION__, [$user_id, $username]);
    return 'yes';
}

/**
 * Answers `true` (`validate_username`).
 */
function speedyspec_compat_uw_valid($valid, $username)
{
    speedyspec_compat_uw_ran(__FUNCTION__, [$valid, $username]);
    return true;
}

/**
 * Adds an error to the registration's `WP_Error` (`register_post`).
 */
function speedyspec_compat_uw_register_post($login, $email, $errors): void
{
    speedyspec_compat_uw_ran(__FUNCTION__, [$login, $email]);
    $errors->add('compat_error', 'A plugin refused it.', ['plugin' => true]);
}

/**
 * Answers a new `WP_Error` of its own (`registration_errors`).
 */
function speedyspec_compat_uw_registration_errors($errors, $login, $email)
{
    speedyspec_compat_uw_ran(__FUNCTION__, [$login, $email]);
    return new WP_Error('compat_replaced', 'Replaced by a plugin.');
}

/**
 * Answers a post type name holding a quote (`post_types_to_delete_with_user`), which reaches the statement as it is.
 */
function speedyspec_compat_uw_post_types($types, $id)
{
    speedyspec_compat_uw_ran(__FUNCTION__, [$types, $id]);
    return ['post', "po'st"];
}

/**
 * Answers `false` (`send_password_change_email` and `send_email_change_email`).
 */
function speedyspec_compat_uw_no_mail($send, $user, $userdata): bool
{
    speedyspec_compat_uw_ran(__FUNCTION__, [$send]);
    return false;
}

/**
 * Changes the mail's subject (`password_change_email` and `email_change_email`).
 */
function speedyspec_compat_uw_mail_subject($mail, $user, $userdata)
{
    speedyspec_compat_uw_ran(__FUNCTION__, [$mail['subject']]);
    $mail['subject'] = 'Changed: %s';
    return $mail;
}

/**
 * Answers a year (`auth_cookie_expiration`).
 */
function speedyspec_compat_uw_cookie_life($life, $user_id, $remember)
{
    speedyspec_compat_uw_ran(__FUNCTION__, [$life, $user_id, $remember]);
    return YEAR_IN_SECONDS;
}

/**
 * Answers a mail body of its own (`new_user_email_content`).
 */
function speedyspec_compat_uw_email_content($content, $new)
{
    speedyspec_compat_uw_ran(__FUNCTION__, [$new]);
    return 'Hello ###USERNAME###, confirm ###ADMIN_URL### for ###EMAIL### on ###SITENAME### (###SITEURL###).';
}

/**
 * Removes the author role (`editable_roles`).
 */
function speedyspec_compat_uw_editable($roles)
{
    speedyspec_compat_uw_ran(__FUNCTION__, [array_keys($roles)]);
    unset($roles['author']);
    return $roles;
}

/**
 * Adds a contact method, `compat_im` (`user_contactmethods`).
 */
function speedyspec_compat_uw_contact_methods($methods, $user)
{
    $methods['compat_im'] = 'Compat IM';
    return $methods;
}

/**
 * The callbacks a step's context may add: context key => [hook, callback, accepted arguments].
 *
 * @return array<string, array{0: string, 1: string, 2: int}>
 */
function speedyspec_compat_uw_callbacks(): array
{
    return [
        'login_null' => ['pre_user_login', 'speedyspec_compat_uw_login_null', 1],
        'login_int' => ['pre_user_login', 'speedyspec_compat_uw_login_int', 1],
        'illegal_string' => ['illegal_user_logins', 'speedyspec_compat_uw_illegal_string', 1],
        'data_false' => ['wp_pre_insert_user_data', 'speedyspec_compat_uw_data_false', 4],
        'data_less' => ['wp_pre_insert_user_data', 'speedyspec_compat_uw_data_less', 4],
        'custom_meta' => ['insert_custom_user_meta', 'speedyspec_compat_uw_custom_meta', 4],
        'user_meta' => ['insert_user_meta', 'speedyspec_compat_uw_user_meta', 4],
        'exists_string' => ['username_exists', 'speedyspec_compat_uw_exists_string', 2],
        'valid' => ['validate_username', 'speedyspec_compat_uw_valid', 2],
        'register_post' => ['register_post', 'speedyspec_compat_uw_register_post', 3],
        'registration_errors' => ['registration_errors', 'speedyspec_compat_uw_registration_errors', 3],
        'post_types' => ['post_types_to_delete_with_user', 'speedyspec_compat_uw_post_types', 2],
        'no_password_mail' => ['send_password_change_email', 'speedyspec_compat_uw_no_mail', 3],
        'no_email_mail' => ['send_email_change_email', 'speedyspec_compat_uw_no_mail', 3],
        'password_subject' => ['password_change_email', 'speedyspec_compat_uw_mail_subject', 3],
        'email_subject' => ['email_change_email', 'speedyspec_compat_uw_mail_subject', 3],
        'cookie_life' => ['auth_cookie_expiration', 'speedyspec_compat_uw_cookie_life', 3],
        'email_content' => ['new_user_email_content', 'speedyspec_compat_uw_email_content', 2],
        'editable' => ['editable_roles', 'speedyspec_compat_uw_editable', 1],
        'contact_methods' => ['user_contactmethods', 'speedyspec_compat_uw_contact_methods', 2],
    ];
}

/**
 * A fixture label's id (`user:ed`) wherever it stands in a value, or the value itself. `string:user:ed` is the id as
 *  a string; `{"__object": {...}}` is a `stdClass` with those properties.
 *
 * @return mixed
 */
function speedyspec_compat_uw_id($value)
{
    if (is_array($value) && ['__object'] === array_keys($value) && is_array($value['__object']))
    {
        return (object) speedyspec_compat_uw_id($value['__object']);
    }
    if (is_array($value))
    {
        $out = [];
        foreach ($value as $key => $item)
        {
            $out[$key] = speedyspec_compat_uw_id($item);
        }
        return $out;
    }
    $ids = $GLOBALS['speedyspec_compat_users_ids'];
    if (is_string($value) && isset($ids[$value]))
    {
        return $ids[$value];
    }
    if (is_string($value) && str_starts_with($value, 'stored_pass:') && isset($ids[substr($value, 12)]))
    {
        // The stored hash, read without the cache.
        global $wpdb;
        return $wpdb->get_var($wpdb->prepare("SELECT user_pass FROM $wpdb->users WHERE ID = %d", $ids[substr($value, 12)]));
    }
    if (is_string($value) && str_starts_with($value, 'junk:') && isset($ids[substr($value, 5)]))
    {
        return $ids[substr($value, 5)] . 'abc';
    }
    if (is_string($value) && str_starts_with($value, 'string:') && isset($ids[substr($value, 7)]))
    {
        return (string) $ids[substr($value, 7)];
    }
    return $value;
}

/**
 * Every row of the tables a write touches, keyed by table and primary key.
 *
 * @return array<string, array<int|string, array<string, mixed>>>
 */
function speedyspec_compat_uw_rows(): array
{
    global $wpdb;
    $out = [];
    foreach ([$wpdb->users => 'ID', $wpdb->usermeta => 'umeta_id', $wpdb->posts => 'ID', $wpdb->links => 'link_id']
        as $table => $key)
    {
        $out[$table] = [];
        $query = "SELECT * FROM `$table` ORDER BY `$key`";
        if ($wpdb->posts === $table)
        {
            $query = "SELECT ID, post_author, post_type, post_status FROM `$table` ORDER BY ID";
        }
        // The snapshot is the fixture's plumbing: it reaches no recorder.
        remove_filter('query', 'speedyspec_compat_uw_query', PHP_INT_MAX);
        foreach ($wpdb->get_results($query, ARRAY_A) as $row)
        {
            $out[$table][$row[$key]] = $row;
        }
    }
    return $out;
}

/**
 * The rows that differ between two snapshots: each changed or added row as it is now, a removed one as `null`. A
 *  `user_pass` is reported as `{hash}` with the known plaintext it verifies.
 *
 * @return array<string, array<int|string, mixed>>
 */
function speedyspec_compat_uw_changed(array $before, array $after): array
{
    $out = [];
    foreach ($after as $table => $rows)
    {
        foreach ($rows as $key => $row)
        {
            if (($before[$table][$key] ?? null) !== $row)
            {
                if (array_key_exists('user_pass', $row))
                {
                    $row['user_pass'] = speedyspec_compat_uw_verifies($row['user_pass'], (int) $row['ID']);
                }
                $out[$table][$key] = speedyspec_compat_uw_plain($row);
            }
        }
        foreach (array_diff_key($before[$table] ?? [], $rows) as $key => $row)
        {
            $out[$table][$key] = null;
        }
    }
    return $out;
}

/**
 * A stored password as `{hash}` and the known plaintext `wp_check_password()` verifies against it (`null` if none).
 *
 * @return array<string, mixed>|string
 */
function speedyspec_compat_uw_verifies(string $hash, int $id)
{
    if ('' === $hash)
    {
        return '';
    }
    $verifies = null;
    foreach (array_unique(array_merge(['compat-password', ''], $GLOBALS['speedyspec_compat_uw_plain'])) as $plain)
    {
        if (is_string($plain) && wp_check_password($plain, $hash, $id))
        {
            $verifies = speedyspec_compat_uw_text($plain);
            break;
        }
    }
    return ['hash' => speedyspec_compat_uw_text($hash), 'verifies' => $verifies];
}

/**
 * The plaintexts a step's arguments hold: every `user_pass` and the password arguments.
 */
function speedyspec_compat_uw_plaintexts(string $op, array $args): void
{
    $found = &$GLOBALS['speedyspec_compat_uw_plain'];
    array_walk_recursive($args, static function ($value, $key) use (&$found): void
    {
        if ('user_pass' === $key && is_string($value))
        {
            $found[] = $value;
        }
    });
    if ('wp_create_user' === $op && is_string($args[1] ?? null))
    {
        $found[] = $args[1];
    }
    if ('wp_set_password' === $op && is_string($args[0] ?? null))
    {
        $found[] = $args[0];
    }
}

/**
 * A user's data in one of the shapes `wp_insert_user()` takes: `array`, `object` (`stdClass`), `user` (a `WP_User`
 *  over the stored user `$args['ID']`, its data then set from the rest) and `array_object` (`ArrayObject`).
 *
 * @return mixed
 */
function speedyspec_compat_uw_shape(string $shape, array $data)
{
    if ('object' === $shape)
    {
        return (object) $data;
    }
    if ('array_object' === $shape)
    {
        return new ArrayObject($data);
    }
    if ('user' === $shape)
    {
        $user = new WP_User($data['ID'] ?? 0);
        foreach ($data as $key => $value)
        {
            $user->$key = $value;
        }
        return $user;
    }
    return $data;
}

/**
 * The logged-in cookie a step's context sets: `long` expires in 14 days (longer than the default life, so
 *  `wp_update_user()` remembers it), `short` in one day.
 */
function speedyspec_compat_uw_cookie(string $life, string $login): void
{
    $expiration = time() + ('long' === $life ? 14 * DAY_IN_SECONDS : DAY_IN_SECONDS);
    $_COOKIE[LOGGED_IN_COOKIE] = $login . '|' . $expiration . '|compat-session-token|compat-hmac';
}

/**
 * Runs one write with the step's context, and reports:
 *  - `result`, its answer (a `WP_Error` as its errors and data; a `WP_User` as class, `ID`, login, email and hash);
 *  - `rows`, the rows of `wp_users`, `wp_usermeta`, `wp_posts` (id, author, type, status) and `wp_links` it changed;
 *  - `post_email` and `errors`, `$_POST['email']` and the `$errors` global after it;
 *  - `sql`, the `query` filter's statements; `mails`, what `wp_mail()` was given; `output`, what it printed;
 *  - `meta_key`, for `wp_register_persisted_preferences_meta`, the key's entry in `$wp_meta_keys`;
 *  - `log`, the watched hooks, named callbacks, stubs and notices, with their arguments, in order; `threw`, a
 *    throwable's class and message.
 *
 *  Ops: `wp_insert_user` (`$args`: the shape and the data), `wp_update_user` (the same), `wp_create_user`,
 *  `wp_set_password`, `wp_delete_user`, `get_editable_roles`, `username_exists`, `email_exists`, `validate_username`,
 *  `register_new_user`, `wp_send_new_user_notifications`, `send_confirmation_on_profile_email`,
 *  `new_user_email_admin_notice` and `wp_register_persisted_preferences_meta`, each with `$args` as its arguments.
 *  Arguments are fixture labels or values.
 *
 *  Context: the callbacks of `speedyspec_compat_uw_callbacks()` by key (`true` adds one); `current` (a user label made
 *  the current user for the step); `post` (`$_POST` for the step); `pagenow`; `cookie` (`long` or `short`, the current
 *  user's logged-in cookie); `wp_lang` (`$_COOKIE['wp_lang']`); `errors` (`object` sets the `$errors` global to a
 *  `WP_Error` first); `site` (the step runs switched to that site); `unwatched` (no hook is watched, so the step's
 *  hooks have no callback). Each callback and value is removed after its step.
 *
 * @return array<string, mixed>
 */
function compat_users_write(string $op, array $args = [], array $context = []): array
{
    global $wpdb;
    $added = [];
    foreach (speedyspec_compat_uw_callbacks() as $name => $callback)
    {
        if (!empty($context[$name]))
        {
            $added[] = $callback;
        }
    }
    $args = speedyspec_compat_uw_id($args);
    $GLOBALS['speedyspec_compat_uw_generated'] = [];
    $GLOBALS['speedyspec_compat_uw_plain'] = [];
    speedyspec_compat_uw_plaintexts($op, $args);
    $_POST = isset($context['post']) ? speedyspec_compat_uw_id($context['post']) : [];
    $_COOKIE = [];
    if (isset($context['wp_lang']))
    {
        $_COOKIE['wp_lang'] = $context['wp_lang'];
    }
    unset($GLOBALS['errors']);
    if ('object' === ($context['errors'] ?? null))
    {
        $GLOBALS['errors'] = new WP_Error('earlier', 'An earlier error.');
    }
    $GLOBALS['pagenow'] = $context['pagenow'] ?? 'index.php';
    if (array_key_exists('site', $context))
    {
        switch_to_blog(speedyspec_compat_uw_id($context['site']));
    }
    wp_set_current_user(isset($context['current']) ? speedyspec_compat_uw_id($context['current']) : 0);
    if (isset($context['cookie']))
    {
        speedyspec_compat_uw_cookie($context['cookie'], wp_get_current_user()->user_login);
    }
    $before = speedyspec_compat_uw_rows();
    foreach ($added as [$hook, $callback, $accepted])
    {
        add_filter($hook, $callback, 10, $accepted);
    }
    $watched = empty($context['unwatched']) ? speedyspec_compat_uw_hooks() : [];
    foreach ($watched as $hook => $accepted)
    {
        add_filter($hook, 'speedyspec_compat_uw_seen', PHP_INT_MIN, $accepted);
    }
    add_filter('query', 'speedyspec_compat_uw_query', PHP_INT_MAX);
    $GLOBALS['speedyspec_compat_uw_log'] = [];
    $GLOBALS['speedyspec_compat_uw_sql'] = [];
    $GLOBALS['speedyspec_compat_uw_mails'] = [];
    $threw = null;
    $result = null;
    ob_start();
    try
    {
        $result = match ($op)
        {
            'wp_insert_user' => wp_insert_user(speedyspec_compat_uw_shape($args[0], $args[1])),
            'wp_update_user' => wp_update_user(speedyspec_compat_uw_shape($args[0], $args[1])),
            'wp_create_user' => wp_create_user(...$args),
            'wp_set_password' => wp_set_password(...$args),
            'wp_delete_user' => wp_delete_user(...$args),
            'get_editable_roles' => get_editable_roles(),
            'username_exists' => username_exists(...$args),
            'email_exists' => email_exists(...$args),
            'validate_username' => validate_username(...$args),
            'register_new_user' => register_new_user(...$args),
            'wp_send_new_user_notifications' => wp_send_new_user_notifications(...$args),
            'send_confirmation_on_profile_email' => send_confirmation_on_profile_email(...$args),
            'new_user_email_admin_notice' => new_user_email_admin_notice(),
            'wp_register_persisted_preferences_meta' => wp_register_persisted_preferences_meta(),
        };
    }
    catch (Throwable $e)
    {
        $threw = ['class' => get_class($e), 'message' => $e->getMessage()];
    }
    finally
    {
        $output = ob_get_clean();
        remove_filter('query', 'speedyspec_compat_uw_query', PHP_INT_MAX);
        foreach ($watched as $hook => $accepted)
        {
            remove_filter($hook, 'speedyspec_compat_uw_seen', PHP_INT_MIN);
        }
        foreach ($added as [$hook, $callback])
        {
            remove_filter($hook, $callback, 10);
        }
    }
    $report = [
        'result' => speedyspec_compat_uw_plain($result),
        'threw' => $threw,
        'rows' => speedyspec_compat_uw_changed($before, speedyspec_compat_uw_rows()),
        'post_email' => array_key_exists('email', $_POST) ? speedyspec_compat_uw_plain($_POST['email']) : ['unset' => true],
        'errors' => speedyspec_compat_uw_plain($GLOBALS['errors'] ?? null),
        'sql' => array_map('speedyspec_compat_uw_text', $GLOBALS['speedyspec_compat_uw_sql']),
        'mails' => speedyspec_compat_uw_plain($GLOBALS['speedyspec_compat_uw_mails']),
        'output' => speedyspec_compat_uw_text($output),
        'log' => $GLOBALS['speedyspec_compat_uw_log'],
    ];
    if ('wp_register_persisted_preferences_meta' === $op)
    {
        $key = $wpdb->get_blog_prefix() . 'persisted_preferences';
        $report['meta_key'] = speedyspec_compat_uw_plain($GLOBALS['wp_meta_keys']['user'][''][$key] ?? null);
        unregister_meta_key('user', $key);
    }
    $GLOBALS['speedyspec_compat_uw_log'] = [];
    $GLOBALS['speedyspec_compat_uw_sql'] = [];
    $GLOBALS['speedyspec_compat_uw_mails'] = [];
    if (array_key_exists('site', $context))
    {
        restore_current_blog();
    }
    $_POST = [];
    $_COOKIE = [];
    wp_set_current_user(0);
    return $report;
}

/**
 * Creates a user through `wp_insert_user()` and keeps its id under `user:<login>`.
 *
 * @param array<string, mixed> $columns
 */
function speedyspec_compat_uw_user(string $login, string $role, array $columns = []): int
{
    $id = wp_insert_user(array_merge([
        'user_login' => $login,
        'user_pass' => 'compat-password',
        'user_email' => "$login@example.org",
        'role' => $role,
    ], $columns));
    if (is_wp_error($id))
    {
        throw new RuntimeException($id->get_error_message());
    }
    $GLOBALS['speedyspec_compat_users_ids']["user:$login"] = $id;
    return $id;
}

/**
 * Registers the fixture's two post types: `compat_with_user` (`delete_with_user` true, no author support) and
 *  `compat_null` (`delete_with_user` null, no author support), so `wp_delete_user()` deletes the first's posts and
 *  keeps the second's.
 */
function speedyspec_compat_uw_post_types_register(): void
{
    register_post_type('compat_with_user', ['public' => false, 'delete_with_user' => true,
        'supports' => ['title']]);
    register_post_type('compat_null', ['public' => false, 'supports' => ['title']]);
}

/**
 * Builds the fixture: a fresh install's roles and five users — `admin` (administrator), `ed` (editor, with two
 *  published posts, a `compat_with_user` and a `compat_null` post, a `wp_block` and a link), `au` (author, with a
 *  draft), `sub` (subscriber, with a pending `_new_email`) and `taken` (a subscriber whose nicename is `newbie`, a
 *  login no one has). On multisite, site 2 with `ed` as an editor.
 */
function compat_users_write_fixture(): void
{
    global $wpdb;
    $GLOBALS['speedyspec_compat_users_ids'] = [];
    populate_roles();
    update_option('default_role', 'subscriber');
    update_option('admin_email', 'admin@example.org');
    update_option('home', 'http://example.org');
    $ids = &$GLOBALS['speedyspec_compat_users_ids'];
    speedyspec_compat_uw_user('admin', 'administrator', ['display_name' => 'Site Admin']);
    speedyspec_compat_uw_user('ed', 'editor', ['first_name' => 'Ed', 'last_name' => 'Itor']);
    speedyspec_compat_uw_user('au', 'author');
    speedyspec_compat_uw_user('sub', 'subscriber');
    speedyspec_compat_uw_user('taken', 'subscriber', ['user_nicename' => 'newbie']);
    update_user_meta($ids['user:sub'], '_new_email', ['hash' => md5('compat'), 'newemail' => 'sub-new@example.org']);
    speedyspec_compat_uw_post_types_register();
    foreach ([['ed_post', 'ed', 'post', 'publish'], ['ed_post_2', 'ed', 'post', 'publish'],
        ['ed_with_user', 'ed', 'compat_with_user', 'publish'], ['ed_null', 'ed', 'compat_null', 'publish'],
        ['ed_block', 'ed', 'wp_block', 'publish'], ['au_draft', 'au', 'post', 'draft']]
        as [$label, $author, $type, $status])
    {
        $ids["post:$label"] = wp_insert_post(['post_title' => $label, 'post_content' => '', 'post_type' => $type,
            'post_status' => $status, 'post_author' => $ids["user:$author"]], true);
    }
    $wpdb->insert($wpdb->links, ['link_url' => 'https://example.org/ed', 'link_name' => 'Ed',
        'link_owner' => $ids['user:ed'], 'link_visible' => 'Y']);
    $ids['link:ed'] = (int) $wpdb->insert_id;
    if (SPEEDYSPEC_COMPAT_MULTISITE)
    {
        $wpdb->insert($wpdb->blogs, ['blog_id' => 2, 'site_id' => 1, 'domain' => 'example.org', 'path' => '/two/',
            'registered' => '2020-01-01 00:00:00', 'last_updated' => '2020-01-01 00:00:00']);
        $wpdb->insert('wp_2_options', ['option_name' => 'blogname', 'option_value' => 'Site 2', 'autoload' => 'on']);
        $wpdb->insert('wp_2_options', ['option_name' => 'siteurl', 'option_value' => 'http://example.org/two/',
            'autoload' => 'on']);
        $wpdb->insert('wp_2_options', ['option_name' => 'wp_2_user_roles',
            'option_value' => serialize(['subscriber' => ['name' => 'Subscriber', 'capabilities' => ['read' => true]],
                'editor' => ['name' => 'Editor', 'capabilities' => ['read' => true, 'edit_posts' => true]]]),
            'autoload' => 'on']);
        $ids['site:2'] = 2;
        update_user_meta($ids['user:ed'], 'wp_2_capabilities', ['editor' => true]);
        update_site_option('site_admins', ['admin']);
        update_option('blogname', "Compat & Network's");
        update_option('siteurl', 'http://example.org/');
    }
    else
    {
        update_option('blogname', "Compat & Site's");
        update_option('siteurl', 'http://example.org');
    }
}

/**
 * Prepares each scenario: empty tables and cache, a fresh `$wp_roles`, the fixture, user 0 as the current user,
 *  `plugins_loaded` counted as fired, an empty cache, the mail and cookie capture, and the notice recorders.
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
    foreach (['pre_wp_mail' => ['speedyspec_compat_uw_mail', 2], 'send_auth_cookies' => ['speedyspec_compat_uw_no_cookies', 0],
        'random_password' => ['speedyspec_compat_uw_generated', 1]] as $hook => [$callback, $accepted])
    {
        remove_filter($hook, $callback, PHP_INT_MAX);
        add_filter($hook, $callback, PHP_INT_MAX, $accepted);
    }
    compat_users_write_fixture();
    if (SPEEDYSPEC_COMPAT_MULTISITE && !did_action('ms_loaded'))
    {
        // ms-settings.php's last step: WP_Site's blogname, siteurl, post_count and home read nothing before it.
        do_action('ms_loaded');
    }
    wp_set_current_user(0);
    // Each scenario starts with nothing cached.
    wp_cache_flush();
    $GLOBALS['wp_roles'] = new WP_Roles();
    foreach (['doing_it_wrong_run' => ['speedyspec_compat_uw_notice', 3],
        'wp_trigger_error_run' => ['speedyspec_compat_uw_trigger_error', 3]] as $hook => [$callback, $accepted])
    {
        remove_action($hook, $callback);
        add_action($hook, $callback, 10, $accepted);
    }
    $GLOBALS['speedyspec_compat_uw_log'] = [];
    SpeedySpecCompat::$report_globals = false;
    SpeedySpecCompat::$exact_bytes = true;
    if (property_exists(SpeedySpecCompat::class, 'placeholder'))
    {
        SpeedySpecCompat::$placeholder = $wpdb->placeholder_escape();
    }
}
