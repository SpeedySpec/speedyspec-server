<?php

declare(strict_types=1);

/**
 * Sets up the user query and count scenarios the same way on both sides: WordPress's own files, a fresh install's
 *  tables and roles (`populate_roles()`), and a fixture of twelve users, their meta and a few posts, each named by
 *  label. On multisite, a second site with three members.
 *
 *  `SPEEDYSPEC_COMPAT_WP_ROOT` is the release to load from and `SPEEDYSPEC_COMPAT_PORT` whether the native port is
 *  loaded. The recorder loads WordPress's hooks, object cache and `wpdb`; the port's side loads none of them (they
 *  are native), and its release copies have the ported functions and classes removed. Both need MySQL, through
 *  `SPEEDYSPEC_TEST_MYSQL_URL`, on a database of the area's own: each scenario empties the tables, builds the fixture
 *  again, and empties the cache.
 *
 *  Both sides run with default-filters.php's count and users last-changed wiring (the native area adds it itself;
 *  the recorder adds it here), and with `plugins_loaded` counted as fired. wpdb's placeholder escape is reported as
 *  `{placeholder}`.
 *
 *  The step helper, `compat_users_query()`, runs one `WP_User_Query`, `get_users()` or count function and reports its
 *  answer, the query's eleven properties, its statements, the cache entries it wrote, the `user_count` option, the
 *  count's cron events, and every watched hook and notice in order, with their arguments. The callbacks the
 *  scenarios add are the named functions below.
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
    throw new RuntimeException('the user query scenarios need MySQL: set SPEEDYSPEC_TEST_MYSQL_URL');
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


/** @var list<array<string, mixed>> The query and count hooks and notices raised since the last report. */
$GLOBALS['speedyspec_compat_uq_log'] = [];

/** @var list<string> The statements `$wpdb` ran since the last report (the `query` filter). */
$GLOBALS['speedyspec_compat_uq_sql'] = [];

/** @var list<WP_User_Query> The user queries `pre_user_query` saw during the running step. */
$GLOBALS['speedyspec_compat_uq_objects'] = [];

/** @var array<string, int> The fixture's ids, by label (`user:ed`, `post:by_au`, `site:2`). */
$GLOBALS['speedyspec_compat_users_ids'] = [];

/**
 * A value as plain data for the log and the answers: a `WP_User` becomes its class, `ID` and site; a
 *  `WP_User_Query` its class, query vars and five clauses (its state when a hook saw it); a `WP_Error` its codes and
 *  messages; any other object its class and public properties.
 *
 * @return mixed
 */
function speedyspec_compat_uq_plain($value, int $depth = 0)
{
    if ($value instanceof WP_User)
    {
        return ['class' => get_class($value), 'ID' => $value->ID, 'site_id' => $value->get_site_id()];
    }
    if ($value instanceof WP_User_Query)
    {
        return [
            'class' => get_class($value),
            'query_vars' => speedyspec_compat_uq_plain($value->query_vars, $depth + 1),
            'query_fields' => $value->query_fields,
            'query_from' => $value->query_from,
            'query_where' => $value->query_where,
            'query_orderby' => $value->query_orderby,
            'query_limit' => $value->query_limit,
        ];
    }
    if ($value instanceof WP_Error)
    {
        return ['class' => 'WP_Error', 'errors' => $value->errors];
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
            $out[$key] = speedyspec_compat_uq_plain($item, $depth + 1);
        }
        return $out;
    }
    if (is_object($value))
    {
        return ['class' => get_class($value), 'props' => speedyspec_compat_uq_plain(get_object_vars($value),
            $depth + 1)];
    }
    return $value;
}

/**
 * The hooks a recorder watches, with how many arguments each passes.
 *
 * @return array<string, int>
 */
function speedyspec_compat_uq_hooks(): array
{
    return ['pre_get_users' => 1, 'user_search_columns' => 3, 'pre_user_query' => 1, 'users_pre_query' => 2,
        'found_users_query' => 2, 'get_meta_sql' => 6, 'get_date_sql' => 2, 'sanitize_key' => 2,
        'pre_count_users' => 3, 'wp_is_large_user_count' => 3, 'enable_live_network_counts' => 2,
        'get_usernumposts' => 4, 'pre_count_many_users_posts' => 4, 'wp_cache_set_last_changed' => 3,
        'switch_blog' => 3];
}

/**
 * Records a hook WordPress fires, by name and arguments, and hands the value on (at the lowest priority, so it sees
 *  what the hook was given before any other callback).
 */
function speedyspec_compat_uq_seen(...$args)
{
    // update_meta_cache()'s and WP_Meta_Query's sanitize_key( 'user_id' ) are the meta area's, not the query's.
    if ('sanitize_key' !== current_filter() || 'user_id' !== ($args[1] ?? null))
    {
        $GLOBALS['speedyspec_compat_uq_log'][] = ['hook' => current_filter(), 'args' => speedyspec_compat_uq_plain($args)];
    }
    return $args[0] ?? null;
}

/**
 * Keeps each user query `pre_user_query` sees, so the step can report the cache entry its request wrote.
 */
function speedyspec_compat_uq_keep($query): void
{
    $GLOBALS['speedyspec_compat_uq_objects'][] = $query;
}

/**
 * Records a statement `$wpdb` runs.
 */
function speedyspec_compat_uq_query($sql)
{
    $GLOBALS['speedyspec_compat_uq_sql'][] = $sql;
    return $sql;
}

/**
 * Records a `_doing_it_wrong()` notice.
 */
function speedyspec_compat_uq_notice($function, $message, $version): void
{
    $GLOBALS['speedyspec_compat_uq_log'][] = ['notice' => [$function, $message, $version]];
}

/**
 * Records a `_deprecated_argument()` notice.
 */
function speedyspec_compat_uq_deprecated_argument($function, $message, $version): void
{
    $GLOBALS['speedyspec_compat_uq_log'][] = ['deprecated_argument' => [$function, $message, $version]];
}

/**
 * Records a `wp_trigger_error()` notice.
 */
function speedyspec_compat_uq_trigger_error($function, $message, $level): void
{
    $GLOBALS['speedyspec_compat_uq_log'][] = ['trigger_error' => [$function, $message, $level]];
}

/**
 * Records a named callback's run.
 */
function speedyspec_compat_uq_ran(string $name, array $args): void
{
    $GLOBALS['speedyspec_compat_uq_log'][] = ['ran' => $name, 'args' => speedyspec_compat_uq_plain($args)];
}

/**
 * Unsets `number` and `fields` (`pre_get_users`): `prepare_query()` fills them again.
 */
function speedyspec_compat_uq_pre_get_users($query): void
{
    speedyspec_compat_uq_ran(__FUNCTION__, []);
    unset($query->query_vars['number'], $query->query_vars['fields']);
}

/**
 * Sets `fields` to `display_name` (`pre_get_users`): the `SELECT` changes.
 */
function speedyspec_compat_uq_pre_get_users_fields($query): void
{
    speedyspec_compat_uq_ran(__FUNCTION__, []);
    $query->query_vars['fields'] = 'display_name';
}

/**
 * Appends ` AND 1=1` to `query_where` (`pre_user_query`).
 */
function speedyspec_compat_uq_pre_user_query($query): void
{
    speedyspec_compat_uq_ran(__FUNCTION__, []);
    $query->query_where .= ' AND 1=1';
}

/**
 * Answers `array( 555 )` and sets `total_users` to 1 through `__set` (`users_pre_query`).
 */
function speedyspec_compat_uq_users_pre_query($results, $query)
{
    speedyspec_compat_uq_ran(__FUNCTION__, []);
    $query->total_users = 1;
    return [555];
}

/**
 * Answers `array( 'display_name' )` (`user_search_columns`).
 */
function speedyspec_compat_uq_search_columns($columns, $search, $query): array
{
    speedyspec_compat_uq_ran(__FUNCTION__, [$columns, $search]);
    return ['display_name'];
}

/**
 * Appends ` AND 1=0` to the user query's `query_where` through its `$context` (`get_meta_sql`): the clause the meta
 *  SQL is appended to.
 */
function speedyspec_compat_uq_meta_sql_where($sql, $queries, $type, $primary_table, $primary_id_column, $context)
{
    speedyspec_compat_uq_ran(__FUNCTION__, [$type, $primary_table, $primary_id_column]);
    if ($context instanceof WP_User_Query)
    {
        $context->query_where .= ' AND 1=0';
    }
    return $sql;
}

/**
 * Sets `exclude` (user:ed) and a `date_query` on the query's `query_vars` and answers the columns unchanged
 *  (`user_search_columns`): the exclude and date clauses read them after the filter.
 */
function speedyspec_compat_uq_search_columns_vars($columns, $search, $query): array
{
    speedyspec_compat_uq_ran(__FUNCTION__, [$columns, $search]);
    $query->query_vars['exclude'] = [$GLOBALS['speedyspec_compat_users_ids']['user:ed']];
    $query->query_vars['date_query'] = [['after' => '2000-01-01']];
    return $columns;
}

/**
 * Answers a count of its own (`pre_count_users`).
 */
function speedyspec_compat_uq_pre_count_users($pre, $strategy, $site_id): array
{
    speedyspec_compat_uq_ran(__FUNCTION__, [$strategy, $site_id]);
    return ['total_users' => 99, 'avail_roles' => ['none' => 99]];
}

/**
 * Answers `false` (`enable_live_network_counts`).
 */
function speedyspec_compat_uq_no_live_counts($small, $context): bool
{
    speedyspec_compat_uq_ran(__FUNCTION__, [$small, $context]);
    return false;
}

/**
 * Answers `true` (`wp_is_large_user_count`).
 */
function speedyspec_compat_uq_large($large, $count, $network_id): bool
{
    speedyspec_compat_uq_ran(__FUNCTION__, [$large, $count, $network_id]);
    return true;
}

/**
 * Answers counts of its own (`pre_count_many_users_posts`).
 */
function speedyspec_compat_uq_pre_many($pre, $users, $post_type, $public_only): array
{
    speedyspec_compat_uq_ran(__FUNCTION__, [$users, $post_type, $public_only]);
    return [1 => '7'];
}

/**
 * Answers `'42'` (`get_usernumposts`).
 */
function speedyspec_compat_uq_numposts($count, $userid, $post_type, $public_only): string
{
    speedyspec_compat_uq_ran(__FUNCTION__, [$count, $userid, $post_type, $public_only]);
    return '42';
}

/**
 * The callbacks a step's context may add: context key => [hook, callback, accepted arguments].
 *
 * @return array<string, array{0: string, 1: string, 2: int}>
 */
function speedyspec_compat_uq_callbacks(): array
{
    return [
        'pre_get_users' => ['pre_get_users', 'speedyspec_compat_uq_pre_get_users', 1],
        'pre_get_users_fields' => ['pre_get_users', 'speedyspec_compat_uq_pre_get_users_fields', 1],
        'pre_user_query' => ['pre_user_query', 'speedyspec_compat_uq_pre_user_query', 1],
        'users_pre_query' => ['users_pre_query', 'speedyspec_compat_uq_users_pre_query', 2],
        'user_search_columns' => ['user_search_columns', 'speedyspec_compat_uq_search_columns', 3],
        'meta_sql_where' => ['get_meta_sql', 'speedyspec_compat_uq_meta_sql_where', 6],
        'search_columns_vars' => ['user_search_columns', 'speedyspec_compat_uq_search_columns_vars', 3],
        'pre_count_users' => ['pre_count_users', 'speedyspec_compat_uq_pre_count_users', 3],
        'no_live_counts' => ['enable_live_network_counts', 'speedyspec_compat_uq_no_live_counts', 2],
        'large' => ['wp_is_large_user_count', 'speedyspec_compat_uq_large', 3],
        'pre_many' => ['pre_count_many_users_posts', 'speedyspec_compat_uq_pre_many', 4],
        'numposts' => ['get_usernumposts', 'speedyspec_compat_uq_numposts', 4],
    ];
}

/**
 * A fixture label's id (`user:ed`, `post:by_au`, `site:2`) wherever it stands in a value, or the value itself.
 *  `string:user:ed` is the id as a string.
 *
 * @return mixed
 */
function speedyspec_compat_uq_id($value)
{
    if (is_array($value))
    {
        $out = [];
        foreach ($value as $key => $item)
        {
            $out[$key] = speedyspec_compat_uq_id($item);
        }
        return $out;
    }
    $ids = $GLOBALS['speedyspec_compat_users_ids'];
    if (is_string($value) && isset($ids[$value]))
    {
        return $ids[$value];
    }
    if (is_string($value) && str_starts_with($value, 'string:') && isset($ids[substr($value, 7)]))
    {
        return (string) $ids[substr($value, 7)];
    }
    return $value;
}

/**
 * A user query's eleven properties as the object holds them, the private ones read in its scope.
 *
 * @return array<string, mixed>
 */
function speedyspec_compat_uq_props(WP_User_Query $query): array
{
    $read = Closure::bind(static function (WP_User_Query $query): array
    {
        // get_object_vars() in the class's scope: an unset property is missing, and reading it would run __get().
        $vars = get_object_vars($query);
        $out = [];
        foreach (['query_vars', 'results', 'total_users', 'meta_query', 'request', 'compat_fields', 'query_fields',
            'query_from', 'query_where', 'query_orderby', 'query_limit'] as $name)
        {
            $out[$name] = array_key_exists($name, $vars) ? $vars[$name] : ['unset' => true];
        }
        return $out;
    }, null, WP_User_Query::class);
    return speedyspec_compat_uq_plain($read($query));
}

/**
 * The `user-queries` entries the step's queries wrote (their keys rebuilt from each `request`, as
 *  `generate_cache_key()` builds them), and the `post-queries` entries of the count steps.
 *
 * @param list<array{0: string, 1: string}> $post_keys
 * @return array<string, mixed>
 */
function speedyspec_compat_uq_cache(array $post_keys): array
{
    global $wpdb;
    $out = [];
    foreach ($GLOBALS['speedyspec_compat_uq_objects'] as $query)
    {
        if (!is_string($query->request))
        {
            continue;
        }
        $key = 'get_users:' . md5($wpdb->remove_placeholder_escape($query->request));
        // wp_cache_get() leaves $found as it was for an invalid key, so it starts false.
        $found = false;
        $value = wp_cache_get($key, 'user-queries', false, $found);
        $out['user-queries'][$key] = $found ? speedyspec_compat_uq_plain($value) : ['missing' => true];
    }
    foreach ($post_keys as [$group, $key])
    {
        $found = false;
        $value = wp_cache_get($key, $group, false, $found);
        $out[$group][$key] = $found ? speedyspec_compat_uq_plain($value) : ['missing' => true];
    }
    foreach (['users', 'posts'] as $group)
    {
        $found = false;
        $value = wp_cache_get('last_changed', $group, false, $found);
        $out['last_changed'][$group] = $found ? $value : null;
    }
    return $out;
}

/**
 * The `post-queries` key `count_user_posts()` or `count_many_users_posts()` uses for a step's arguments.
 *
 * @return list<array{0: string, 1: string}>
 */
function speedyspec_compat_uq_post_keys(string $op, array $args): array
{
    global $wpdb;
    if ('count_user_posts' === $op)
    {
        $post_type = array_unique((array) ($args[1] ?? 'post'));
        sort($post_type);
        $where = get_posts_by_author_sql($post_type, true, $args[0] ?? 0, $args[2] ?? false);
        return [['post-queries', 'count_user_posts:' . md5("SELECT COUNT(*) FROM $wpdb->posts $where")]];
    }
    if ('count_many_users_posts' === $op && !empty($args[0]) && is_array($args[0]))
    {
        $users = array_unique(array_filter(array_map('intval', $args[0])));
        sort($users);
        $post_type = array_unique((array) ($args[1] ?? 'post'));
        sort($post_type);
        $userlist = implode(',', $users);
        $where = get_posts_by_author_sql($post_type, true, null, $args[2] ?? false);
        return [['post-queries', 'count_many_users_posts:' . md5("SELECT post_author, COUNT(*) FROM $wpdb->posts"
            . " $where AND post_author IN ($userlist) GROUP BY post_author")]];
    }
    return [];
}

/**
 * The cron entries of `wp_update_user_counts`, by timestamp.
 *
 * @return array<int|string, mixed>
 */
function speedyspec_compat_uq_cron(): array
{
    $out = [];
    foreach (_get_cron_array() as $timestamp => $hooks)
    {
        if (isset($hooks['wp_update_user_counts']))
        {
            $out[$timestamp] = $hooks['wp_update_user_counts'];
        }
    }
    return $out;
}

/**
 * Runs one write between two reads: `update_user` (`wp_update_user`), `delete_post` (`wp_delete_post`),
 *  `set_role` (`WP_User::set_role`), `update_meta` (`update_user_meta`) or `remove_roles` (every role of the site
 *  removed with `remove_role()`).
 *
 * @return mixed
 */
function speedyspec_compat_uq_write(string $what, array $args)
{
    return match ($what)
    {
        'update_user' => wp_update_user($args[0]),
        'delete_post' => wp_delete_post($args[0], true),
        'set_role' => (new WP_User($args[0]))->set_role($args[1]),
        'update_meta' => update_user_meta($args[0], $args[1], $args[2]),
        'remove_roles' => array_map('remove_role', array_keys(wp_roles()->get_names())),
    };
}

/**
 * Runs one user query or count op with the step's context, and reports:
 *  - `result`, its answer (a `WP_User` as class, `ID` and site; a row as its properties);
 *  - for `query`, `props`: the eleven properties as the object holds them, `request` included;
 *  - `sql`, the `query` filter's statements; `cache`, the `user-queries` and `post-queries` entries written and the
 *    two `last_changed` values; `user_count`, the network option; `cron`, the `wp_update_user_counts` events;
 *  - `log`, the watched hooks and every notice, with their arguments, in order; `threw`, a throwable's class and
 *    message.
 *
 *  Ops: `query` (`new WP_User_Query( $args[0] )`, or the subclass with `class`), `get_users`, `count_users`,
 *  `get_user_count`, `wp_is_large_user_count`, `wp_maybe_update_user_counts`, `wp_update_user_counts`,
 *  `wp_schedule_update_user_counts`, `wp_get_users_with_no_role`, `count_user_posts`, `count_many_users_posts`, each
 *  with `$args` as its arguments; `magic` (`$args`: an op of `get`, `set`, `isset` or `unset`, a name, and for `set`
 *  a value, on a query of `$args[3]`); `search_sql` (`__call( 'get_search_sql', … )`); and `write`
 *  (`speedyspec_compat_uq_write()`). Arguments are fixture labels or values.
 *
 *  Context: the callbacks of `speedyspec_compat_uq_callbacks()` by key (`true` adds one), `plugins_loaded` (`false`:
 *  the step runs with `plugins_loaded` not counted as fired), `site` (the step runs switched to that site, restored
 *  after its report) and `installing` (`wp_installing( true )` for the step). Each callback is removed after its step.
 *
 * @return array<string, mixed>
 */
function compat_users_query(string $op, array $args = [], array $context = []): array
{
    $added = [];
    foreach (speedyspec_compat_uq_callbacks() as $name => $callback)
    {
        if (!empty($context[$name]))
        {
            $added[] = $callback;
        }
    }
    if (array_key_exists('plugins_loaded', $context) && false === $context['plugins_loaded'])
    {
        unset($GLOBALS['wp_actions']['plugins_loaded']);
    }
    if (array_key_exists('site', $context))
    {
        switch_to_blog(speedyspec_compat_uq_id($context['site']));
    }
    if (!empty($context['installing']))
    {
        wp_installing(true);
    }
    foreach ($added as [$hook, $callback, $accepted])
    {
        add_filter($hook, $callback, 10, $accepted);
    }
    foreach (speedyspec_compat_uq_hooks() as $hook => $accepted)
    {
        add_filter($hook, 'speedyspec_compat_uq_seen', PHP_INT_MIN, $accepted);
    }
    add_action('pre_user_query', 'speedyspec_compat_uq_keep', PHP_INT_MAX);
    // After wpdb's own priority-0 removal of its placeholder escape (wpdb::add_placeholder_escape()), as the statement is
    // sent.
    add_filter('query', 'speedyspec_compat_uq_query', PHP_INT_MAX);
    $GLOBALS['speedyspec_compat_uq_log'] = [];
    $GLOBALS['speedyspec_compat_uq_sql'] = [];
    $GLOBALS['speedyspec_compat_uq_objects'] = [];
    $args = speedyspec_compat_uq_id($args);
    $threw = null;
    $result = null;
    $query = null;
    try
    {
        $result = match ($op)
        {
            'query' => $query = (isset($context['class']) ? new Compat_User_Query(...$args)
                : new WP_User_Query(...$args)),
            'get_users' => get_users(...$args),
            'count_users' => count_users(...$args),
            'get_user_count' => get_user_count(...$args),
            'wp_is_large_user_count' => wp_is_large_user_count(...$args),
            'wp_maybe_update_user_counts' => wp_maybe_update_user_counts(...$args),
            'wp_update_user_counts' => wp_update_user_counts(...$args),
            'wp_schedule_update_user_counts' => wp_schedule_update_user_counts(),
            'wp_get_users_with_no_role' => wp_get_users_with_no_role(...$args),
            'count_user_posts' => count_user_posts(...$args),
            'count_many_users_posts' => count_many_users_posts(...$args),
            'magic' => speedyspec_compat_uq_magic($args),
            'search_sql' => (new WP_User_Query())->get_search_sql(...$args),
            'write' => speedyspec_compat_uq_write($args[0], array_slice($args, 1)),
        };
    }
    catch (Throwable $e)
    {
        $threw = ['class' => get_class($e), 'message' => $e->getMessage()];
    }
    finally
    {
        remove_filter('query', 'speedyspec_compat_uq_query', PHP_INT_MAX);
        remove_action('pre_user_query', 'speedyspec_compat_uq_keep', PHP_INT_MAX);
        foreach (speedyspec_compat_uq_hooks() as $hook => $accepted)
        {
            remove_filter($hook, 'speedyspec_compat_uq_seen', PHP_INT_MIN);
        }
        foreach ($added as [$hook, $callback])
        {
            remove_filter($hook, $callback, 10);
        }
        if (!empty($context['installing']))
        {
            wp_installing(false);
        }
    }
    $log = $GLOBALS['speedyspec_compat_uq_log'];
    $sql = $GLOBALS['speedyspec_compat_uq_sql'];
    $GLOBALS['speedyspec_compat_uq_log'] = [];
    $GLOBALS['speedyspec_compat_uq_sql'] = [];
    $report = [
        'result' => $query instanceof WP_User_Query ? ['class' => get_class($query)]
            : speedyspec_compat_uq_plain($result),
        'threw' => $threw,
    ];
    if ($query instanceof WP_User_Query)
    {
        $report['props'] = speedyspec_compat_uq_props($query);
    }
    // A write between two reads is the fixture's plumbing (the posts and users areas own its statements).
    $report['sql'] = 'write' === $op ? [] : $sql;
    // Of a write, only the last-changed values it moves: the rest is the posts, meta and taxonomy areas'.
    $report['log'] = 'write' === $op
        ? array_values(array_filter($log, static fn ($e) => 'wp_cache_set_last_changed' === ($e['hook'] ?? null)))
        : $log;
    $report['cache'] = speedyspec_compat_uq_cache(speedyspec_compat_uq_post_keys($op, $args));
    $GLOBALS['speedyspec_compat_uq_objects'] = [];
    $report['user_count'] = get_network_option(null, 'user_count', null);
    $report['cron'] = speedyspec_compat_uq_cron();
    $report['blog'] = get_current_blog_id();
    if (array_key_exists('site', $context))
    {
        restore_current_blog();
    }
    $GLOBALS['wp_actions']['plugins_loaded'] = 1;
    return $report;
}

/**
 * Reaches a query's private `results` and `total_users`, or an undeclared name, through its magic methods.
 *
 * @return mixed
 */
function speedyspec_compat_uq_magic(array $args)
{
    [$what, $name] = $args;
    $query = new WP_User_Query($args[3] ?? ['include' => [$GLOBALS['speedyspec_compat_users_ids']['user:ed']]]);
    $out = match ($what)
    {
        'get' => $query->$name,
        'set' => $query->$name = $args[2],
        'isset' => isset($query->$name),
        'unset' => (static function () use ($query, $name)
        {
            unset($query->$name);
            return null;
        })(),
    };
    return ['answer' => $out, 'props' => speedyspec_compat_uq_props($query)];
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

/**
 * A plugin's subclass of `WP_User`: `_wp_get_current_user()` keeps it as it is.

/**
 * A plugin's subclass of `WP_User_Query` that overrides four steps, each logging and calling the parent.
 */
class Compat_User_Query extends WP_User_Query
{
    public static function fill_query_vars($args)
    {
        speedyspec_compat_uq_ran('Compat_User_Query::fill_query_vars', []);
        return parent::fill_query_vars($args);
    }

    protected function parse_orderby($orderby)
    {
        speedyspec_compat_uq_ran('Compat_User_Query::parse_orderby', [$orderby, $this->query_from]);
        return parent::parse_orderby($orderby);
    }

    protected function get_search_sql($search, $columns, $wild = false)
    {
        speedyspec_compat_uq_ran('Compat_User_Query::get_search_sql', [$search, $columns, $wild]);
        return parent::get_search_sql($search, $columns, $wild);
    }

    protected function generate_cache_key(array $deprecated, $sql)
    {
        speedyspec_compat_uq_ran('Compat_User_Query::generate_cache_key', [$sql]);
        return parent::generate_cache_key($deprecated, $sql);
    }
}

/**
 * Creates a user and keeps its id under `user:<login>`, with a fixed password hash and the given columns.
 *
 * @param array<string, mixed> $columns
 */
function speedyspec_compat_uq_user_row(string $login, string $role, array $columns): int
{
    global $wpdb;
    $id = wp_insert_user(array_merge([
        'user_login' => $login,
        'user_pass' => 'compat-password',
        'role' => $role,
    ], $columns));
    if (is_wp_error($id))
    {
        throw new RuntimeException($id->get_error_message());
    }
    // A fixed hash: a fresh hash's salt differs on every run.
    $wpdb->update($wpdb->users, ['user_pass' => '$generic$compat-fixture'], ['ID' => $id]);
    $GLOBALS['speedyspec_compat_users_ids']["user:$login"] = $id;
    return $id;
}

/**
 * Builds the fixture: a fresh install's roles and twelve users across the five default roles, among them `two`
 *  (editor and author), `norole` (no capabilities row), `empty` (an empty capabilities array), `gone` (a role that is
 *  then removed), `direct` (a subscriber granted `edit_posts` directly) and `odd` (a capabilities value that isn't an
 *  array). Logins, nicenames, emails, URLs, display names and registration dates are chosen so every order differs.
 *  Meta `rank` (numeric) and `team`; published posts and a page by `au`, `ed` and `admin`, a draft by `co`. On
 *  multisite, site 2 with `ed` (editor), `sub` (subscriber) and `au` (author) as members.
 */
function compat_users_query_fixture(): void
{
    global $wpdb;
    $GLOBALS['speedyspec_compat_users_ids'] = [];
    populate_roles();
    update_option('default_role', 'subscriber');
    $users = [
        // login => [role, nicename, email, url, display name, registered, rank, team]
        'admin' => ['administrator', 'zed-admin', 'mail@admin.example.org', 'https://k.example.org', 'Admin Person',
            '2019-05-01 10:00:00', '10', 'red'],
        'ed' => ['editor', 'ed', 'ed@example.org', 'http://ed.example.org', 'Zoe Editor', '2021-03-02 10:00:00', '2',
            'blue'],
        'au' => ['author', 'writer', 'b-au@example.org', 'https://a.example.org', 'Mia Author',
            '2020-07-04 10:00:00', '30', 'blue'],
        'co' => ['contributor', 'helper', 'z-co@example.org', 'https://z.example.org', 'Bo Contributor',
            '2022-01-09 10:00:00', '4', 'red'],
        'sub' => ['subscriber', 'reader', 'c-sub@example.org', 'https://c.example.org', 'Ann Sub',
            '2018-11-11 10:00:00', '100', 'green'],
        'two' => ['editor', 'both', 'y-two@example.org', 'https://y.example.org', 'Kim Two', '2023-06-06 10:00:00',
            '7', 'blue'],
        'norole' => ['subscriber', 'nobody', 'n@example.org', 'https://n.example.org', 'Lee Norole',
            '2017-02-02 10:00:00', '1', ''],
        'empty' => ['subscriber', 'void', 'e@example.org', 'https://e.example.org', 'Ed Empty', '2024-08-08 10:00:00',
            '50', 'green'],
        'gone' => ['subscriber', 'ghost', 'g@example.org', 'https://g.example.org', 'Gus Gone', '2016-04-04 10:00:00',
            '9', 'red'],
        'direct' => ['subscriber', 'granted', 'd@example.org', 'https://d.example.org', 'Dee Direct',
            '2025-01-01 10:00:00', '3', 'blue'],
        'odd' => ['subscriber', 'strange', 'o@example.org', 'https://o.example.org', 'Oz Odd', '2015-09-09 10:00:00',
            '20', 'green'],
        'sub2' => ['subscriber', 'another', 'x-sub2@example.org', 'https://x.example.org', 'Cy Second',
            '2026-02-02 10:00:00', '8', 'red'],
    ];
    foreach ($users as $login => [$role, $nicename, $email, $url, $display, $registered, $rank, $team])
    {
        $id = speedyspec_compat_uq_user_row($login, $role, ['user_nicename' => $nicename, 'user_email' => $email,
            'user_url' => $url, 'display_name' => $display, 'user_registered' => $registered]);
        update_user_meta($id, 'rank', $rank);
        if ('' !== $team)
        {
            update_user_meta($id, 'team', $team);
        }
    }
    $ids = &$GLOBALS['speedyspec_compat_users_ids'];
    (new WP_User($ids['user:two']))->add_role('author');
    delete_user_meta($ids['user:norole'], $wpdb->get_blog_prefix() . 'capabilities');
    delete_user_meta($ids['user:norole'], $wpdb->get_blog_prefix() . 'user_level');
    (new WP_User($ids['user:empty']))->set_role('');
    add_role('gone_role', 'Gone', ['read' => true]);
    (new WP_User($ids['user:gone']))->set_role('gone_role');
    remove_role('gone_role');
    (new WP_User($ids['user:direct']))->add_cap('edit_posts');
    update_user_meta($ids['user:odd'], $wpdb->get_blog_prefix() . 'capabilities', 'garbage');
    if (SPEEDYSPEC_COMPAT_MULTISITE)
    {
        $wpdb->insert($wpdb->blogs, ['blog_id' => 2, 'site_id' => 1, 'domain' => 'example.org', 'path' => '/two/',
            'registered' => '2020-01-01 00:00:00', 'last_updated' => '2020-01-01 00:00:00']);
        $wpdb->insert('wp_2_options', ['option_name' => 'blogname', 'option_value' => 'Site 2', 'autoload' => 'on']);
        $wpdb->insert('wp_2_options', ['option_name' => 'siteurl', 'option_value' => 'http://example.org/two/',
            'autoload' => 'on']);
        $wpdb->insert('wp_2_options', ['option_name' => 'wp_2_user_roles',
            'option_value' => serialize(['subscriber' => ['name' => 'Subscriber', 'capabilities' => ['read' => true]],
                'author' => ['name' => 'Author', 'capabilities' => ['read' => true, 'edit_posts' => true,
                    'publish_posts' => true]],
                'editor' => ['name' => 'Editor', 'capabilities' => ['read' => true, 'edit_posts' => true,
                    'edit_others_posts' => true]]]),
            'autoload' => 'on']);
        $ids['site:2'] = 2;
        foreach (['ed' => 'editor', 'sub' => 'subscriber', 'au' => 'author'] as $login => $role)
        {
            update_user_meta($ids["user:$login"], 'wp_2_capabilities', [$role => true]);
        }
        update_site_option('site_admins', ['admin']);
        update_option('blogname', 'Compat Network');
        update_option('siteurl', 'http://example.org/');
    }
    else
    {
        update_option('blogname', 'Compat Site');
        update_option('siteurl', 'http://example.org');
    }
    foreach ([['by_au', 'au', 'post', 'publish'], ['by_au_2', 'au', 'post', 'publish'],
        ['page_by_ed', 'ed', 'page', 'publish'], ['by_admin', 'admin', 'post', 'publish'],
        ['draft_by_co', 'co', 'post', 'draft']] as [$label, $author, $type, $status])
    {
        $ids["post:$label"] = wp_insert_post(['post_title' => $label, 'post_content' => '', 'post_type' => $type,
            'post_status' => $status, 'post_author' => $ids["user:$author"]], true);
    }
}

/**
 * Prepares each scenario: empty tables and cache, a fresh `$wp_roles`, the fixture, user 0 as the current user,
 *  `plugins_loaded` counted as fired, an empty cache, and the notice recorders.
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
    compat_users_query_fixture();
    if (SPEEDYSPEC_COMPAT_MULTISITE && !did_action('ms_loaded'))
    {
        // ms-settings.php's last step: WP_Site's blogname, siteurl, post_count and home read nothing before it.
        do_action('ms_loaded');
    }
    wp_set_current_user(0);
    // User queries run after plugins_loaded (WP_User_Query::query()'s notice); one scenario unsets it.
    $GLOBALS['wp_actions']['plugins_loaded'] = 1;
    // Each scenario starts with nothing cached.
    wp_cache_flush();
    $GLOBALS['wp_roles'] = new WP_Roles();
    foreach (['doing_it_wrong_run' => ['speedyspec_compat_uq_notice', 3],
        'deprecated_argument_run' => ['speedyspec_compat_uq_deprecated_argument', 3],
        'wp_trigger_error_run' => ['speedyspec_compat_uq_trigger_error', 3]] as $hook => [$callback, $accepted])
    {
        remove_action($hook, $callback);
        add_action($hook, $callback, 10, $accepted);
    }
    $GLOBALS['speedyspec_compat_uq_log'] = [];
    SpeedySpecCompat::$report_globals = false;
    SpeedySpecCompat::$exact_bytes = true;
    if (property_exists(SpeedySpecCompat::class, 'placeholder'))
    {
        SpeedySpecCompat::$placeholder = $wpdb->placeholder_escape();
    }
}
