<?php

declare(strict_types=1);

/**
 * Sets up the date-query scenarios: WordPress's own `WP_Date_Query` with a `wpdb` (for `prepare()`), the options table
 *  the time zone is read from (`timezone_string` and `gmt_offset`, set by a scenario's step), the helpers the
 *  scenarios call, and a result per step that holds all the state worth comparing: the query's properties, its SQL,
 *  and the notices (`_doing_it_wrong()`) and PHP errors raised.
 *
 *  `SPEEDYSPEC_COMPAT_WP_ROOT` is the release to load from and `SPEEDYSPEC_COMPAT_PORT` whether the native port is
 *  loaded. Both need MySQL, through `SPEEDYSPEC_TEST_MYSQL_URL`. A step that depends on the current time sets `clock`.
 *
 *  Hooks the scenarios add are the named functions below.
 */

if (!defined('SPEEDYSPEC_COMPAT_MULTISITE'))
{
    define('SPEEDYSPEC_COMPAT_MULTISITE', false);
}
if (SPEEDYSPEC_COMPAT_MULTISITE)
{
    // wp-config.php and ms-settings.php's constants, so is_multisite() is true and wpdb knows the global tables.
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
    throw new RuntimeException('the compatibility scenarios need MySQL: set SPEEDYSPEC_TEST_MYSQL_URL');
}
$speedyspec_db = parse_url($speedyspec_url);

foreach ([
    'ABSPATH' => SPEEDYSPEC_COMPAT_WP_ROOT,
    'WPINC' => 'wp-includes',
    'WP_CONTENT_DIR' => SPEEDYSPEC_COMPAT_WP_ROOT . 'wp-content',
    'WP_DEBUG' => false,
    'WP_DEBUG_DISPLAY' => false,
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
 * Starts a step's list of notices and PHP errors again.
 */
function compat_reset_notices(): void
{
    $GLOBALS['compat_notices'] = array();
    $GLOBALS['compat_php_errors'] = array();
}

/**
 * Records a `_doing_it_wrong()` notice (hooked on `doing_it_wrong_run`).
 */
function compat_record_notice($function_name, $message, $version)
{
    $GLOBALS['compat_notices'][] = array('function' => $function_name, 'message' => $message, 'version' => $version);
}

/**
 * Records a PHP warning or notice WordPress raises, without its file and line, so a step reports it.
 */
function compat_record_php_error($level, $message)
{
    $GLOBALS['compat_php_errors'][] = array('level' => $level, 'message' => $message);
    return true;
}

/**
 * The notices and PHP errors since the step began.
 *
 * @return array<string, mixed>
 */
function compat_diagnostics(): array
{
    return array('notices' => $GLOBALS['compat_notices'], 'php_errors' => $GLOBALS['compat_php_errors']);
}

if (!SPEEDYSPEC_COMPAT_PORT)
{
    require ABSPATH . WPINC . '/plugin.php';
}
require ABSPATH . WPINC . '/load.php';
require ABSPATH . WPINC . '/compat.php';
require ABSPATH . WPINC . '/class-wp-error.php';
require ABSPATH . WPINC . '/formatting.php';
require ABSPATH . WPINC . '/functions.php';
require ABSPATH . WPINC . '/kses.php';
require_once ABSPATH . WPINC . '/option.php';
require ABSPATH . WPINC . '/meta.php';
if (!SPEEDYSPEC_COMPAT_PORT)
{
    require ABSPATH . WPINC . '/class-wp-object-cache.php';
    require ABSPATH . WPINC . '/cache.php';
    require ABSPATH . WPINC . '/class-wpdb.php';
    $GLOBALS['wpdb'] = new wpdb(DB_USER, DB_PASSWORD, DB_NAME, DB_HOST);
}
if (SPEEDYSPEC_COMPAT_MULTISITE)
{
    // ms-settings.php: the current site, before the object cache reads the blog id.
    $GLOBALS['blog_id'] = 1;
    $GLOBALS['site_id'] = 1;
}
$GLOBALS['wpdb']->set_prefix('wp_');
if (SPEEDYSPEC_COMPAT_MULTISITE)
{
    // ms-settings.php: on multisite, set_prefix() leaves the blog tables to set_blog_id().
    $GLOBALS['wpdb']->set_blog_id(1, 1);
}
// The custom meta type's table, as a plugin declares it.
$GLOBALS['wpdb']->thingmeta = 'wp_thingmeta';
wp_cache_init();
do_action('init');
add_action('doing_it_wrong_run', 'compat_record_notice', 10, 3);
set_error_handler('compat_record_php_error');
compat_reset_notices();
require ABSPATH . WPINC . '/class-wp-date-query.php';

/**
 * Sets the site's time zone: `timezone_string` and `gmt_offset`.
 *
 * @return bool
 *   Always true; the options are read back by what the step asks next.
 */
function compat_set_timezone($timezone_string, $gmt_offset)
{
    update_option('timezone_string', $timezone_string);
    update_option('gmt_offset', $gmt_offset);
    return true;
}

/**
 * Builds a date query and reports all of it.
 *
 * @return array<string, mixed>
 */
function compat_date_query($date_query, $column = 'post_date'): array
{
    compat_reset_notices();
    $query = new WP_Date_Query($date_query, $column);
    $sql = $query->get_sql();
    return array(
        'queries' => $query->queries,
        'relation' => $query->relation,
        'column' => $query->column,
        'compare' => $query->compare,
        'sql' => $sql,
    ) + compat_diagnostics();
}

/**
 * `WP_Date_Query::build_value()`.
 */
function compat_date_build_value($compare, $value): array
{
    compat_reset_notices();
    return array('value' => (new WP_Date_Query(array()))->build_value($compare, $value)) + compat_diagnostics();
}

/**
 * `WP_Date_Query::build_mysql_datetime()`.
 */
function compat_date_build_mysql_datetime($datetime, $default_to_max = false): array
{
    compat_reset_notices();
    return array('value' => (new WP_Date_Query(array()))->build_mysql_datetime($datetime, $default_to_max))
        + compat_diagnostics();
}

/**
 * `WP_Date_Query::build_time_query()`.
 */
function compat_date_build_time_query($column, $compare, $hour = null, $minute = null, $second = null): array
{
    compat_reset_notices();
    return array('value' => (new WP_Date_Query(array()))->build_time_query($column, $compare, $hour, $minute, $second))
        + compat_diagnostics();
}

/**
 * `WP_Date_Query::validate_column()`.
 */
function compat_date_validate_column($column): array
{
    compat_reset_notices();
    return array('value' => (new WP_Date_Query(array()))->validate_column($column)) + compat_diagnostics();
}

/**
 * `WP_Date_Query::validate_date_values()`.
 */
function compat_date_validate_values($date_query): array
{
    compat_reset_notices();
    return array('value' => (new WP_Date_Query(array()))->validate_date_values($date_query)) + compat_diagnostics();
}

/**
 * `WP_Date_Query::get_compare()` and `sanitize_relation()`.
 */
function compat_date_compare($query, $relation): array
{
    compat_reset_notices();
    $date_query = new WP_Date_Query(array());
    return array(
        'compare' => $date_query->get_compare($query),
        'relation' => $date_query->sanitize_relation($relation),
    ) + compat_diagnostics();
}

/**
 * Answers `date_query_valid_columns`: adds a column of a plugin's own.
 */
function compat_filter_date_columns($columns)
{
    $columns[] = 'custom_date';
    $columns[] = 'registered';
    return $columns;
}

/**
 * Answers `get_date_sql`: wraps the where in a marker, and reports the query's column.
 */
function compat_filter_date_sql($where, $query)
{
    return $where . ' /* filtered ' . $query->column . ' */';
}

/**
 * Creates `wp_options` if needed and empties it.
 */
function compat_date_options_table(): void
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
    $wpdb->suppress_errors(false);
}

/**
 * Prepares each scenario once the driver is loaded: an emptied options table, so no time zone is set.
 */
function speedyspec_compat_area_setup(): void
{
    global $wpdb;
    compat_date_options_table();
    wp_cache_flush();
    SpeedySpecCompat::$report_globals = false;
    // wpdb escapes the % of a LIKE value with a random string per request, which a step reports as a fixed one.
    SpeedySpecCompat::$placeholder = $wpdb->placeholder_escape();
    compat_reset_notices();
}
