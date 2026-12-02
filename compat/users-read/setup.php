<?php

declare(strict_types=1);

/**
 * Sets up the user read scenarios the same way on both sides: WordPress's own files, a fresh install's tables and
 *  roles (`populate_roles()`), and a fixture of users (one with an empty email, one with the login `0`, one with a cap
 *  that isn't a role, one with two roles, one whose caps meta is a string), a post and a link, each named by label.
 *  On multisite, a second site, an archived third, and a spam user.
 *
 *  `SPEEDYSPEC_COMPAT_WP_ROOT` is the release to load from and `SPEEDYSPEC_COMPAT_PORT` whether the native port is
 *  loaded. The recorder loads WordPress's hooks, object cache and `wpdb`; the port's side loads none of them (they
 *  are native), and its release copies have the ported functions and classes removed. Both need MySQL, through
 *  `SPEEDYSPEC_TEST_MYSQL_URL`, on a database of the area's own (`<database>_users_read`): each scenario empties the
 *  tables, builds the fixture again, and empties the cache.
 *
 *  Each helper (`compat_user_*`, `compat_membership`) reports its answer, every statement `$wpdb` ran (the `query`
 *  filter), the fixture users' cache entries after it, and every user hook and developer notice in order, with their
 *  arguments. The filters the scenarios add are the named functions below.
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
    throw new RuntimeException('the user read scenarios need MySQL: set SPEEDYSPEC_TEST_MYSQL_URL');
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

/**
 * A value as plain data the driver can report: an object becomes its class and properties (a fixture callback stays
 *  its label).
 *
 * @return mixed
 */
function speedyspec_compat_plain($value, int $depth = 0)
{
    if ($depth > 8)
    {
        return is_object($value) ? ['class' => get_class($value)] : $value;
    }
    if (is_array($value))
    {
        $out = [];
        foreach ($value as $key => $item)
        {
            $out[$key] = speedyspec_compat_plain($item, $depth + 1);
        }
        return $out;
    }
    if (is_object($value))
    {
        $label = SpeedySpecCompat::$labels[spl_object_id($value)] ?? null;
        if ($label !== null && !str_starts_with($label, '$'))
        {
            return ['callback' => $label];
        }
        if ($value instanceof Closure)
        {
            return ['class' => 'Closure'];
        }
        return [
            'class' => get_class($value),
            'props' => speedyspec_compat_plain(get_object_vars($value), $depth + 1),
        ];
    }
    return $value;
}


/** @var list<array<string, mixed>> The user hooks and notices raised since the last report. */
$GLOBALS['speedyspec_compat_users_log'] = [];

/** @var list<string> The statements `$wpdb` ran since the last report (the `query` filter). */
$GLOBALS['speedyspec_compat_users_sql'] = [];

/** @var array<string, int> The fixture's ids, by label (`user:ed`, `post:by_au`, `link:by_au`, `site:two`). */
$GLOBALS['speedyspec_compat_users_ids'] = [];

/** @var array<string, array{0: string, 1: string, 2: string}> Each fixture user's login, email and nicename. */
$GLOBALS['speedyspec_compat_users_keys'] = [];

/**
 * The hooks a recorder watches: each is fired whatever its callbacks, so a watcher changes nothing.
 *
 * @return list<string>
 */
function speedyspec_compat_users_hooks(): array
{
    return ['sanitize_user', 'user_has_cap', 'clean_user_cache', 'wp_cache_set_last_changed', 'get_blogs_of_user',
        'is_user_member_of_blog', 'can_add_user_to_blog', 'add_user_to_blog', 'remove_user_from_blog',
        'add_user_role', 'remove_user_role', 'set_user_role', 'add_user_meta', 'added_user_meta', 'update_user_meta',
        'updated_user_meta', 'delete_user_meta', 'deleted_user_meta', 'user_contactmethods', 'password_hint'];
}

/**
 * The `sanitize_user_field()` hooks a field may fire (user.php L1945-L2010).
 *
 * @return list<string>
 */
function speedyspec_compat_users_field_hooks(string $field): array
{
    return ["edit_$field", "edit_user_$field", "pre_$field", "pre_user_$field", $field, "user_$field"];
}

/**
 * Records a hook WordPress fires, by name and arguments, and hands the value on (at the lowest priority, so it sees
 *  what the hook was given before any other callback).
 */
function speedyspec_compat_users_seen(...$args)
{
    $GLOBALS['speedyspec_compat_users_log'][] = ['hook' => current_filter(), 'args' => speedyspec_compat_plain($args)];
    return $args[0] ?? null;
}

/**
 * Records a statement `$wpdb` runs.
 */
function speedyspec_compat_users_query($sql)
{
    $GLOBALS['speedyspec_compat_users_sql'][] = $sql;
    return $sql;
}

/**
 * Adds or removes the recorders.
 *
 * @param list<string> $extra More hooks to watch (a field's).
 */
function speedyspec_compat_users_watch(bool $on, array $extra = []): void
{
    foreach (array_merge(speedyspec_compat_users_hooks(), $extra) as $hook)
    {
        if ($on)
        {
            add_filter($hook, 'speedyspec_compat_users_seen', PHP_INT_MIN, 99);
        }
        else
        {
            remove_filter($hook, 'speedyspec_compat_users_seen', PHP_INT_MIN);
        }
    }
    if ($on)
    {
        add_filter('query', 'speedyspec_compat_users_query', PHP_INT_MIN);
    }
    else
    {
        remove_filter('query', 'speedyspec_compat_users_query', PHP_INT_MIN);
    }
}

/**
 * Records a `_doing_it_wrong()` notice.
 */
function speedyspec_compat_users_notice($function, $message, $version): void
{
    $GLOBALS['speedyspec_compat_users_log'][] = ['notice' => [$function, $message, $version]];
}

/**
 * Records a `_deprecated_argument()` notice.
 */
function speedyspec_compat_users_deprecated_argument($function, $message, $version): void
{
    $GLOBALS['speedyspec_compat_users_log'][] = ['deprecated_argument' => [$function, $message, $version]];
}

/**
 * Records a `_deprecated_function()` notice.
 */
function speedyspec_compat_users_deprecated($function, $replacement, $version): void
{
    $GLOBALS['speedyspec_compat_users_log'][] = ['deprecated' => [$function, $replacement, $version]];
}

/**
 * A fixture label's id (`user:ed`), or the value itself. `string:user:ed` is the id as a string, and
 *  `['raw' => $value]` passes a value through unchanged.
 *
 * @return mixed
 */
function speedyspec_compat_users_id($value)
{
    if (is_array($value) && array_key_exists('raw', $value) && count($value) === 1)
    {
        return $value['raw'];
    }
    if (is_string($value) && isset($GLOBALS['speedyspec_compat_users_ids'][$value]))
    {
        return $GLOBALS['speedyspec_compat_users_ids'][$value];
    }
    if (is_string($value) && str_starts_with($value, 'string:')
        && isset($GLOBALS['speedyspec_compat_users_ids'][substr($value, 7)]))
    {
        return (string) $GLOBALS['speedyspec_compat_users_ids'][substr($value, 7)];
    }
    return $value;
}

/**
 * Builds the user object a step names:
 *  - a label (`user:ed`): `new WP_User( $id )`;
 *  - `['login' => …]`: `new WP_User( 0, $login )`;
 *  - `['data' => label]`: `new WP_User( WP_User::get_data_by( 'id', $id ) )`, the cache entry;
 *  - `['stdclass' => props]`: `new WP_User( (object) $props )`;
 *  - `['wp_user' => label]`: `new WP_User( new WP_User( $id ) )`;
 *  - `['site' => [label, $site]]`: `new WP_User( $id, '', $site )`;
 *  - `['raw' => value]`: `new WP_User( $value )`;
 *  - `['none' => true]`: `new WP_User()`.
 */
function speedyspec_compat_users_user($spec): WP_User
{
    if (is_string($spec))
    {
        return new WP_User(speedyspec_compat_users_id($spec));
    }
    if (isset($spec['login']))
    {
        return new WP_User(0, $spec['login']);
    }
    if (isset($spec['data']))
    {
        return new WP_User(WP_User::get_data_by('id', speedyspec_compat_users_id($spec['data'])));
    }
    if (isset($spec['stdclass']))
    {
        return new WP_User((object) array_map('speedyspec_compat_users_id', $spec['stdclass']));
    }
    if (isset($spec['wp_user']))
    {
        return new WP_User(new WP_User(speedyspec_compat_users_id($spec['wp_user'])));
    }
    if (isset($spec['site']))
    {
        return new WP_User(speedyspec_compat_users_id($spec['site'][0]), '', $spec['site'][1]);
    }
    if (array_key_exists('raw', $spec))
    {
        return new WP_User($spec['raw']);
    }
    return new WP_User();
}

/**
 * A user object's properties, read from `WP_User`'s scope (so the private `site_id` too), and its back-compat key
 *  map.
 *
 * @return array<string, mixed>
 */
function speedyspec_compat_users_props(WP_User $user): array
{
    $read = Closure::bind(static fn (WP_User $u) => [get_object_vars($u), WP_User::$back_compat_keys], null,
        WP_User::class);
    [$vars, $keys] = $read($user);
    return ['vars' => speedyspec_compat_plain($vars), 'back_compat_keys' => $keys];
}

/**
 * The fixture users' cache entries: `users`, `userlogins`, `useremail`, `userslugs` and `user_meta`, each with
 *  whether it is cached, and the `users` group's `last_changed`.
 *
 * @return array<string, mixed>
 */
function speedyspec_compat_users_cache(): array
{
    $out = [];
    foreach ($GLOBALS['speedyspec_compat_users_keys'] as $label => [$login, $email, $nicename])
    {
        $id = $GLOBALS['speedyspec_compat_users_ids'][$label];
        $entry = [];
        foreach ([['users', $id], ['userlogins', $login], ['useremail', $email], ['userslugs', $nicename],
            ['user_meta', $id]] as [$group, $key])
        {
            // wp_cache_get() leaves $found as it was for an invalid key (an empty email), so it starts false.
            $found = false;
            $value = wp_cache_get($key, $group, false, $found);
            if ($found)
            {
                $entry[$group] = speedyspec_compat_plain($value);
            }
        }
        if ([] !== $entry)
        {
            $out[$label] = $entry;
        }
    }
    $out['last_changed'] = wp_cache_get('last_changed', 'users');
    return $out;
}

/**
 * The stored `{prefix}capabilities` and `{prefix}user_level` of a user, read past the cache.
 *
 * @return array<string, mixed>
 */
function speedyspec_compat_users_stored(int $id): array
{
    global $wpdb;
    $out = [];
    foreach ($wpdb->get_results($wpdb->prepare("SELECT meta_key, meta_value FROM $wpdb->usermeta WHERE user_id = %d"
        . " AND (meta_key LIKE '%%capabilities' OR meta_key LIKE '%%user_level') ORDER BY umeta_id", $id)) as $row)
    {
        $out[$row->meta_key] = $row->meta_value;
    }
    return $out;
}

/**
 * Applies a step's context, and returns what undoes it.
 *
 *  Keys: `filters` (hook => [callback, priority, accepted args]), `options` and `site_options` (name => value,
 *  written, and deleted after), `user` (the current user, by label) and `blog` (switched to, and restored after).
 */
function speedyspec_compat_users_context(array $context): callable
{
    $undo = [];
    foreach ($context['options'] ?? [] as $name => $value)
    {
        update_option($name, $value);
        $undo[] = static function () use ($name): void
        {
            delete_option($name);
        };
    }
    foreach ($context['site_options'] ?? [] as $name => $value)
    {
        update_site_option($name, $value);
        $undo[] = static function () use ($name): void
        {
            delete_site_option($name);
        };
    }
    foreach ($context['filters'] ?? [] as $hook => [$callback, $priority, $accepted])
    {
        add_filter($hook, $callback, $priority, $accepted);
        $undo[] = static function () use ($hook, $callback, $priority): void
        {
            remove_filter($hook, $callback, $priority);
        };
    }
    if (isset($context['user']))
    {
        $before = get_current_user_id();
        wp_set_current_user(speedyspec_compat_users_id($context['user']));
        $undo[] = static function () use ($before): void
        {
            wp_set_current_user($before);
        };
    }
    if (isset($context['blog']))
    {
        switch_to_blog(speedyspec_compat_users_id($context['blog']));
        $undo[] = static function (): void
        {
            restore_current_blog();
        };
    }
    return static function () use ($undo): void
    {
        foreach (array_reverse($undo) as $step)
        {
            $step();
        }
    };
}

/**
 * Runs `$work` in a step's context, and reports its answer, the statements it ran, the cache after it and the log.
 *
 * @param list<string> $extra More hooks to watch.
 * @return array<string, mixed>
 */
function speedyspec_compat_users_report(array $context, callable $work, array $extra = []): array
{
    $undo = speedyspec_compat_users_context($context);
    $GLOBALS['speedyspec_compat_users_log'] = [];
    $GLOBALS['speedyspec_compat_users_sql'] = [];
    speedyspec_compat_users_watch(true, $extra);
    try
    {
        $result = $work();
    }
    finally
    {
        speedyspec_compat_users_watch(false, $extra);
        $log = $GLOBALS['speedyspec_compat_users_log'];
        $sql = $GLOBALS['speedyspec_compat_users_sql'];
        $GLOBALS['speedyspec_compat_users_log'] = [];
        $GLOBALS['speedyspec_compat_users_sql'] = [];
        $undo();
    }
    return ['result' => speedyspec_compat_plain($result), 'sql' => $sql, 'log' => $log];
}

/**
 * `WP_User::get_data_by( $field, $value )`, with fixture labels resolved.
 *
 * @return array<string, mixed>
 */
function compat_user_data_by($field, $value, array $context = []): array
{
    $value = speedyspec_compat_users_id($value);
    $report = speedyspec_compat_users_report($context, static fn () => WP_User::get_data_by($field, $value));
    $report['cache'] = speedyspec_compat_users_cache();
    return $report;
}

/**
 * Builds a user object, then runs `$ops` on it in order, each one of:
 *  - `['->', $name]` reads a property (`__get`), `['->=', $name, $value]` writes one (`__set`), `['isset', $name]`
 *    and `['unset', $name]`;
 *  - `[$method, ...$args]` calls a method, with fixture labels resolved in the arguments.
 *
 *  Reports each op's answer, the object's properties after them, its stored caps and level, the cache and the log.
 *
 * @return array<string, mixed>
 */
function compat_user_object($user, array $ops = [], array $context = []): array
{
    $object = null;
    $report = speedyspec_compat_users_report($context, static function () use ($user, $ops, &$object): array
    {
        $object = speedyspec_compat_users_user($user);
        $out = [];
        foreach ($ops as $op)
        {
            $name = array_shift($op);
            $args = array_map('speedyspec_compat_users_id', $op);
            try
            {
                $out[] = match ($name)
                {
                    '->' => $object->{$args[0]},
                    '->=' => ($object->{$args[0]} = $args[1]),
                    'isset' => isset($object->{$args[0]}),
                    'unset' => (static function () use ($object, $args): null
                    {
                        unset($object->{$args[0]});
                        return null;
                    })(),
                    default => $object->$name(...$args),
                };
            }
            catch (Throwable $e)
            {
                $out[] = ['threw' => get_class($e), 'message' => $e->getMessage()];
            }
        }
        return $out;
    });
    if ($object instanceof WP_User)
    {
        $report['props'] = speedyspec_compat_users_props($object);
        $report['stored'] = $object->ID ? speedyspec_compat_users_stored((int) $object->ID) : [];
    }
    $report['cache'] = speedyspec_compat_users_cache();
    return $report;
}

/**
 * `WP_User`'s role and capability methods (`add_role`, `set_role`, `has_cap` and the rest), as `compat_user_object`.
 *
 * @return array<string, mixed>
 */
function compat_user_caps($user, array $ops, array $context = []): array
{
    return compat_user_object($user, $ops, $context);
}

/**
 * `sanitize_user_field( $field, $value, $user_id, $context )`, with the field's hooks watched.
 *
 * @return array<string, mixed>
 */
function compat_user_field($field, $value, $user, $context_name, array $context = []): array
{
    $user = speedyspec_compat_users_id($user);
    return speedyspec_compat_users_report(
        $context,
        static fn () => sanitize_user_field($field, $value, $user, $context_name),
        is_string($field) ? speedyspec_compat_users_field_hooks($field) : []
    );
}

/**
 * The user cache functions: `update_user_caches` (with a label's `WP_User`, `['missing' => true]`'s non-existing one,
 *  or `['stdclass' => label]`'s cache entry), `clean_user_cache` (with a label's id, or `['object' => label]`'s
 *  `WP_User`), `cache_users` (with a list, labels resolved) and `wp_cache_set_users_last_changed`.
 *
 * @return array<string, mixed>
 */
function compat_user_cache(string $op, $arg = null, array $context = []): array
{
    $report = speedyspec_compat_users_report($context, static function () use ($op, $arg)
    {
        switch ($op)
        {
            case 'update_user_caches':
                if (is_array($arg) && isset($arg['missing']))
                {
                    return update_user_caches(new WP_User(999999));
                }
                if (is_array($arg) && isset($arg['stdclass']))
                {
                    return update_user_caches(WP_User::get_data_by('id', speedyspec_compat_users_id($arg['stdclass'])));
                }
                return update_user_caches(new WP_User(speedyspec_compat_users_id($arg)));
            case 'clean_user_cache':
                if (is_array($arg) && isset($arg['object']))
                {
                    return clean_user_cache(new WP_User(speedyspec_compat_users_id($arg['object'])));
                }
                return clean_user_cache(speedyspec_compat_users_id($arg));
            case 'cache_users':
                return cache_users(array_map('speedyspec_compat_users_id', $arg));
            case 'wp_cache_set_users_last_changed':
                return wp_cache_set_users_last_changed();
        }
        throw new InvalidArgumentException("unknown cache op $op");
    });
    $report['cache'] = speedyspec_compat_users_cache();
    return $report;
}

/**
 * `get_user_option`, `update_user_option` or `delete_user_option`, with labels resolved.
 *
 * @return array<string, mixed>
 */
function compat_user_option(string $fn, array $args, array $context = []): array
{
    $args = array_map('speedyspec_compat_users_id', $args);
    $extra = 'get_user_option' === $fn ? ['get_user_option_' . $args[0]] : [];
    $report = speedyspec_compat_users_report($context, static fn () => $fn(...$args), $extra);
    $report['cache'] = speedyspec_compat_users_cache();
    return $report;
}

/**
 * `add_user_meta`, `get_user_meta`, `update_user_meta` or `delete_user_meta`, with labels resolved.
 *
 * @return array<string, mixed>
 */
function compat_user_meta(string $fn, array $args, array $context = []): array
{
    $args = array_map('speedyspec_compat_users_id', $args);
    $report = speedyspec_compat_users_report($context, static fn () => $fn(...$args));
    $report['cache'] = speedyspec_compat_users_cache();
    return $report;
}

/**
 * `user_can`, `author_can`, `user_can_for_site`, `get_user`, `get_userdata` or `get_user_by`, with labels resolved.
 *  A `['user' => label]` argument is that user's `WP_User`, and `['post' => label]` that post's `WP_Post`.
 *
 * @return array<string, mixed>
 */
function compat_user_can(string $fn, array $args, array $context = []): array
{
    $args = array_map(static function ($arg)
    {
        if (is_array($arg) && isset($arg['user']))
        {
            return new WP_User(speedyspec_compat_users_id($arg['user']));
        }
        if (is_array($arg) && isset($arg['post']))
        {
            return get_post(speedyspec_compat_users_id($arg['post']));
        }
        return speedyspec_compat_users_id($arg);
    }, $args);
    $report = speedyspec_compat_users_report($context, static fn () => $fn(...$args));
    $report['cache'] = speedyspec_compat_users_cache();
    return $report;
}

/**
 * `wp_get_user_contact_methods`, `_wp_get_user_contactmethods` or `wp_get_password_hint`.
 *
 * @return array<string, mixed>
 */
function compat_user_misc(string $fn, array $args = [], array $context = []): array
{
    $args = array_map(static fn ($arg) => is_array($arg) && isset($arg['user'])
        ? new WP_User(speedyspec_compat_users_id($arg['user'])) : speedyspec_compat_users_id($arg), $args);
    return speedyspec_compat_users_report($context, static fn () => $fn(...$args));
}

/**
 * `get_blogs_of_user`, `is_user_member_of_blog`, `add_user_to_blog`, `remove_user_from_blog` or `is_user_spammy`,
 *  with labels resolved, and the user's membership meta after it.
 *
 * @return array<string, mixed>
 */
function compat_membership(string $fn, array $args, array $context = []): array
{
    global $wpdb;
    $args = array_map(static fn ($arg) => is_array($arg) && isset($arg['user'])
        ? new WP_User(speedyspec_compat_users_id($arg['user'])) : speedyspec_compat_users_id($arg), $args);
    $extra = 'get_blogs_of_user' === $fn ? ['pre_get_blogs_of_user'] : [];
    $report = speedyspec_compat_users_report($context, static fn () => $fn(...$args), $extra);
    $named = 'add_user_to_blog' === $fn ? $args[1] : ($args[0] ?? get_current_user_id());
    $user = $named instanceof WP_User ? $named->ID : (int) $named;
    $meta = [];
    foreach ($wpdb->get_results($wpdb->prepare("SELECT meta_key, meta_value FROM $wpdb->usermeta WHERE user_id = %d"
        . " AND (meta_key LIKE '%%capabilities' OR meta_key LIKE '%%user_level' OR meta_key = 'primary_blog'"
        . " OR meta_key = 'source_domain') ORDER BY umeta_id", $user)) as $row)
    {
        $meta[$row->meta_key] = $row->meta_value;
    }
    $report['meta'] = $meta;
    $report['owners'] = [
        'posts' => $wpdb->get_col("SELECT post_author FROM $wpdb->posts ORDER BY ID"),
        'links' => $wpdb->get_col("SELECT link_owner FROM $wpdb->links ORDER BY link_id"),
    ];
    $report['cache'] = speedyspec_compat_users_cache();
    return $report;
}

/**
 * The fixture's `wp_users` and `wp_usermeta` rows, as stored, and its labels, so a Rust replay can seed its own
 *  repositories from them.
 *
 * @return array<string, mixed>
 */
function compat_users_read_rows(): array
{
    global $wpdb;
    return [
        'ids' => $GLOBALS['speedyspec_compat_users_ids'],
        'users' => $wpdb->get_results("SELECT * FROM $wpdb->users ORDER BY ID", ARRAY_A),
        'usermeta' => $wpdb->get_results("SELECT * FROM $wpdb->usermeta ORDER BY umeta_id", ARRAY_A),
        'base_prefix' => $wpdb->base_prefix,
        'prefix' => $wpdb->prefix,
        'multisite' => is_multisite(),
    ];
}

// The callbacks the scenarios add, by name. Each logs itself, so a scenario sees it ran and with what.

/**
 * Logs a named callback's run.
 */
function speedyspec_compat_users_ran(string $name, array $args): void
{
    $GLOBALS['speedyspec_compat_users_log'][] = ['ran' => $name, 'args' => speedyspec_compat_plain($args)];
}

/**
 * Sanitizes every login to `''` (`sanitize_user`).
 */
function speedyspec_compat_users_blank_login($username, $raw, $strict): string
{
    speedyspec_compat_users_ran(__FUNCTION__, [$username, $raw, $strict]);
    return '';
}

/**
 * Upper-cases a login (`sanitize_user`).
 */
function speedyspec_compat_users_upper_login($username, $raw, $strict): string
{
    speedyspec_compat_users_ran(__FUNCTION__, [$username, $raw, $strict]);
    return strtoupper((string) $username);
}

/**
 * Grants `granted_by_filter` (`user_has_cap`).
 */
function speedyspec_compat_users_grant($allcaps, $caps, $args, $user): array
{
    speedyspec_compat_users_ran(__FUNCTION__, [$caps, $args, $user->ID]);
    $allcaps['granted_by_filter'] = true;
    return $allcaps;
}

/**
 * Marks a field's value (any `sanitize_user_field()` hook).
 */
function speedyspec_compat_users_mark($value, ...$args)
{
    speedyspec_compat_users_ran(__FUNCTION__, array_merge([$value], $args));
    return is_string($value) ? $value . '+' : $value;
}

/**
 * Adds a contact method (`user_contactmethods`).
 */
function speedyspec_compat_users_contact($methods, $user): array
{
    speedyspec_compat_users_ran(__FUNCTION__, [$methods, $user instanceof WP_User ? $user->ID : $user]);
    $methods['mastodon'] = 'Mastodon';
    return $methods;
}

/**
 * Replaces the password hint (`password_hint`).
 */
function speedyspec_compat_users_hint($hint): string
{
    speedyspec_compat_users_ran(__FUNCTION__, [$hint]);
    return 'Use a long passphrase.';
}

/**
 * Short-circuits `get_blogs_of_user()` (`pre_get_blogs_of_user`).
 */
function speedyspec_compat_users_pre_blogs($sites, $user_id, $all)
{
    speedyspec_compat_users_ran(__FUNCTION__, [$sites, $user_id, $all]);
    return ['short' => 'circuit'];
}

/**
 * Refuses a membership (`is_user_member_of_blog`).
 */
function speedyspec_compat_users_not_member($is_member, $user_id, $blog_id): bool
{
    speedyspec_compat_users_ran(__FUNCTION__, [$is_member, $user_id, $blog_id]);
    return false;
}

/**
 * Refuses an addition with a `WP_Error` (`can_add_user_to_blog`).
 */
function speedyspec_compat_users_cannot_add($can, $user_id, $blog_id, $role)
{
    speedyspec_compat_users_ran(__FUNCTION__, [$can, $user_id, $blog_id, $role]);
    return new WP_Error('compat_refused', 'Refused by the scenario.');
}

/**
 * Refuses an addition with `false` (`can_add_user_to_blog`).
 */
function speedyspec_compat_users_cannot_add_false($can, $user_id, $blog_id, $role): bool
{
    speedyspec_compat_users_ran(__FUNCTION__, [$can, $user_id, $blog_id, $role]);
    return false;
}

/**
 * Changes a user option (`get_user_option_{$option}`).
 */
function speedyspec_compat_users_option($result, $option, $user)
{
    speedyspec_compat_users_ran(__FUNCTION__, [$result, $option, $user->ID]);
    return 'filtered';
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
function speedyspec_compat_users_read_tables(): array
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
        $statements[] = wp_get_db_schema('blog', 3);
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
foreach (speedyspec_compat_users_read_tables() as $speedyspec_table)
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
}
else
{
    // default-filters.php L130-L135, which the native area adds itself: the recordings ran without
    // default-filters.php, so the port's side runs without them too.
    foreach (['added_user_meta', 'updated_user_meta', 'deleted_user_meta', 'add_user_role', 'set_user_role',
        'remove_user_role'] as $speedyspec_hook)
    {
        remove_action($speedyspec_hook, 'wp_cache_set_users_last_changed');
    }
}
// wp_load_translations_early() loads l10n.php once unless init has fired: run it now with init counted, so a later
// call loads nothing beside the stubs above.
$GLOBALS['wp_actions']['init'] = 1;
wp_load_translations_early();
unset($GLOBALS['wp_actions']['init']);

/**

/**
 * Creates a user with a role and keeps its id under `user:<login>`, with a fixed password hash.
 */
function speedyspec_compat_users_user_row(string $login, string $role, ?string $email = null): int
{
    global $wpdb;
    $id = wp_insert_user([
        'user_login' => $login,
        'user_pass' => 'compat-password',
        'user_email' => $email ?? $login . '@example.org',
        'role' => $role,
    ]);
    if (is_wp_error($id))
    {
        throw new RuntimeException($id->get_error_message());
    }
    // A fixed hash: the steps report user rows, and a fresh hash's salt differs on every run.
    $wpdb->update($wpdb->users, ['user_pass' => '$generic$compat-fixture'], ['ID' => $id]);
    $GLOBALS['speedyspec_compat_users_ids']["user:$login"] = $id;
    return $id;
}

/**
 * Builds the fixture: a fresh install's roles, the users each scenario reads, a post and a link by `au`, and on
 *  multisite a second site, an archived third, and a spam user.
 */
function speedyspec_compat_users_read_fixture(): void
{
    global $wpdb;
    $GLOBALS['speedyspec_compat_users_ids'] = [];
    populate_roles();
    update_option('default_role', 'subscriber');
    foreach (['admin' => 'administrator', 'ed' => 'editor', 'au' => 'author', 'caps_only' => 'subscriber',
        'two_roles' => 'editor', 'bad_caps' => 'subscriber'] as $login => $role)
    {
        speedyspec_compat_users_user_row($login, $role);
    }
    speedyspec_compat_users_user_row('empty_mail', 'subscriber', '');
    $ids = &$GLOBALS['speedyspec_compat_users_ids'];
    update_user_meta($ids['user:ed'], 'first_name', 'Ed');
    update_user_meta($ids['user:ed'], 'description', 'An editor.');
    update_user_meta($ids['user:ed'], $wpdb->get_blog_prefix() . 'user-settings', 'm=o');
    $prefix = $wpdb->get_blog_prefix();
    update_user_meta($ids['user:caps_only'], $prefix . 'capabilities', ['subscriber' => true, 'edit_posts' => true]);
    update_user_meta($ids['user:two_roles'], $prefix . 'capabilities', ['editor' => true, 'author' => true]);
    update_user_meta($ids['user:bad_caps'], $prefix . 'capabilities', 'garbage');
    // wp_insert_user() refuses an empty() login, so `0` is written past it.
    $wpdb->insert($wpdb->users, ['user_login' => '0', 'user_pass' => '$generic$compat-fixture', 'user_nicename' => '0',
        'user_email' => 'zero@example.org', 'user_url' => '', 'user_registered' => '2026-01-01 00:00:00',
        'user_activation_key' => '', 'user_status' => 0, 'display_name' => '0']);
    $ids['user:zero'] = (int) $wpdb->insert_id;
    update_user_meta($ids['user:zero'], $prefix . 'capabilities', ['subscriber' => true]);
    if (SPEEDYSPEC_COMPAT_MULTISITE)
    {
        speedyspec_compat_users_user_row('spammer', 'subscriber');
        $wpdb->update($wpdb->users, ['spam' => 1], ['ID' => $ids['user:spammer']]);
        foreach ([2 => ['/two/', '0'], 3 => ['/three/', '1']] as $blog => [$path, $archived])
        {
            $wpdb->insert($wpdb->blogs, ['blog_id' => $blog, 'site_id' => 1, 'domain' => 'example.org', 'path' => $path,
                'registered' => '2020-01-01 00:00:00', 'last_updated' => '2020-01-01 00:00:00',
                'archived' => $archived]);
            $wpdb->insert("wp_{$blog}_options", ['option_name' => 'blogname', 'option_value' => "Site $blog",
                'autoload' => 'on']);
            $wpdb->insert("wp_{$blog}_options", ['option_name' => 'siteurl',
                'option_value' => "http://example.org$path", 'autoload' => 'on']);
            $wpdb->insert("wp_{$blog}_options", ['option_name' => "wp_{$blog}_user_roles",
                'option_value' => serialize(['subscriber' => ['name' => 'Subscriber', 'capabilities' => ['read' => true]],
                    'editor' => ['name' => 'Editor', 'capabilities' => ['read' => true, 'edit_posts' => true]]]),
                'autoload' => 'on']);
            $ids["site:$blog"] = $blog;
        }
        // `ed` belongs to site 2 too, with site 2 as its primary site.
        update_user_meta($ids['user:ed'], 'wp_2_capabilities', ['editor' => true]);
        update_user_meta($ids['user:ed'], 'wp_2_user_level', 7);
        update_user_meta($ids['user:ed'], 'primary_blog', 2);
        update_user_meta($ids['user:au'], 'wp_3_capabilities', ['subscriber' => true]);
        update_option('blogname', 'Compat Network');
        update_option('siteurl', 'http://example.org/');
    }
    else
    {
        update_option('blogname', 'Compat Site');
        update_option('siteurl', 'http://example.org');
    }
    $GLOBALS['speedyspec_compat_users_ids']['post:by_au'] = wp_insert_post(['post_title' => 'By au',
        'post_content' => '', 'post_status' => 'publish', 'post_author' => $ids['user:au']], true);
    $wpdb->insert($wpdb->links, ['link_url' => 'https://example.org/', 'link_name' => 'By au',
        'link_owner' => $ids['user:au'], 'link_image' => '', 'link_target' => '', 'link_description' => '',
        'link_visible' => 'Y', 'link_rel' => '', 'link_notes' => '', 'link_rss' => '']);
    $GLOBALS['speedyspec_compat_users_ids']['link:by_au'] = (int) $wpdb->insert_id;
    $GLOBALS['speedyspec_compat_users_keys'] = [];
    foreach ($ids as $label => $id)
    {
        if (str_starts_with($label, 'user:'))
        {
            $row = $wpdb->get_row($wpdb->prepare("SELECT user_login, user_email, user_nicename FROM $wpdb->users WHERE ID = %d", $id));
            $GLOBALS['speedyspec_compat_users_keys'][$label] = [$row->user_login, $row->user_email, $row->user_nicename];
        }
    }
}

/**
 * Prepares each scenario: empty tables and cache, a fresh `$wp_roles`, the fixture, an empty cache, and the
 *  recorders.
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
    speedyspec_compat_users_read_fixture();
    if (SPEEDYSPEC_COMPAT_MULTISITE && !did_action('ms_loaded'))
    {
        // ms-settings.php's last step: WP_Site's blogname, siteurl, post_count and home read nothing before it.
        do_action('ms_loaded');
    }
    wp_set_current_user(0);
    // Each scenario starts with nothing cached, so the first read of a user is a miss.
    wp_cache_flush();
    $GLOBALS['wp_roles'] = new WP_Roles();
    foreach (['doing_it_wrong_run' => ['speedyspec_compat_users_notice', 3],
        'deprecated_argument_run' => ['speedyspec_compat_users_deprecated_argument', 3],
        'deprecated_function_run' => ['speedyspec_compat_users_deprecated', 3]] as $hook => [$callback, $accepted])
    {
        remove_action($hook, $callback);
        add_action($hook, $callback, 10, $accepted);
    }
    $GLOBALS['speedyspec_compat_users_log'] = [];
    $GLOBALS['speedyspec_compat_users_sql'] = [];
    SpeedySpecCompat::$report_globals = false;
    SpeedySpecCompat::$exact_bytes = true;
}
