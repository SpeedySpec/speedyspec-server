<?php

declare(strict_types=1);

/**
 * Sets up the meta-query scenarios: WordPress's own `WP_Meta_Query` and `get_meta_sql()` with a `wpdb` (for `prepare()`
 *  and `esc_like()`), the helpers the scenarios call, and a result per step that holds all the state worth comparing:
 *  the query's properties, its SQL, the clauses it keeps (with the `alias` and `cast` each was given), and the
 *  notices and PHP errors raised.
 *
 *  `SPEEDYSPEC_COMPAT_WP_ROOT` is the release to load from and `SPEEDYSPEC_COMPAT_PORT` whether the native port is
 *  loaded. Both need MySQL, through `SPEEDYSPEC_TEST_MYSQL_URL`: `wpdb` connects, and its `prepare()` escapes through
 *  the connection. No table is read.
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
require ABSPATH . WPINC . '/class-wp-meta-query.php';

/**
 * Reads a protected property of a meta query (`table_aliases`), as nothing public does.
 *
 * @return mixed
 */
function compat_meta_protected(WP_Meta_Query $query, string $property)
{
    return Closure::bind(static fn (WP_Meta_Query $q) => $q->$property, null, WP_Meta_Query::class)($query);
}

/**
 * Builds a meta query, asks it for its SQL, and reports all of it.
 *
 * @param mixed $meta_query
 *   The query, as `WP_Meta_Query::__construct()` takes it.
 * @return array<string, mixed>
 */
function compat_meta_query($meta_query, $type, $table, $column, $context = null): array
{
    compat_reset_notices();
    $query = new WP_Meta_Query($meta_query);
    $sql = $query->get_sql($type, $table, $column, $context);
    return array(
        'queries' => $query->queries,
        'relation' => $query->relation,
        'sql' => $sql,
        'clauses' => $query->get_clauses(),
        'has_or_relation' => $query->has_or_relation(),
        'meta_table' => $query->meta_table,
        'meta_id_column' => $query->meta_id_column,
        'primary_table' => $query->primary_table,
        'primary_id_column' => $query->primary_id_column,
        'table_aliases' => compat_meta_protected($query, 'table_aliases'),
    ) + compat_diagnostics();
}

/**
 * Builds a meta query from query variables (`parse_query_vars()`), then asks for its post SQL.
 *
 * @return array<string, mixed>
 */
function compat_meta_query_vars($qv): array
{
    compat_reset_notices();
    $query = new WP_Meta_Query();
    $query->parse_query_vars($qv);
    $sql = $query->get_sql('post', 'wp_posts', 'ID');
    return array(
        'queries' => $query->queries,
        'relation' => $query->relation,
        'has_or_relation' => $query->has_or_relation(),
        'sql' => $sql,
        'clauses' => $query->get_clauses(),
    ) + compat_diagnostics();
}

/**
 * Calls the function `get_meta_sql()`.
 *
 * @return array<string, mixed>
 */
function compat_get_meta_sql($meta_query, $type, $table, $column, $context = null): array
{
    compat_reset_notices();
    return array('sql' => get_meta_sql($meta_query, $type, $table, $column, $context)) + compat_diagnostics();
}

/**
 * The SQL cast for a `type`.
 */
function compat_cast($type)
{
    return (new WP_Meta_Query())->get_cast_for_type($type);
}

/**
 * Answers `meta_query_find_compatible_table_alias`: a clause keyed `force` gets the alias `forced`.
 */
function compat_filter_alias($alias, $clause, $parent_query, $query)
{
    if (isset($clause['key']) && 'force' === $clause['key'])
    {
        return 'forced.alias';
    }
    return $alias;
}

/**
 * Answers `get_meta_sql`: marks the join and the where, and reports the filter's other arguments in the join.
 */
function compat_filter_meta_sql($sql, $queries, $type, $primary_table, $primary_id_column, $context)
{
    $sql['join'] .= ' /* filtered ' . $type . ' ' . $primary_table . '.' . $primary_id_column . ' '
        . (null === $context ? 'no-context' : get_debug_type($context)) . ' */';
    $sql['where'] .= ' AND 1 = 1';
    return $sql;
}

/**
 * Prepares each scenario once the driver is loaded.
 */
function speedyspec_compat_area_setup(): void
{
    global $wpdb;
    SpeedySpecCompat::$report_globals = false;
    // wpdb escapes the % of a LIKE value with a random string per request, which a step reports as a fixed one.
    SpeedySpecCompat::$placeholder = $wpdb->placeholder_escape();
    compat_reset_notices();
}
