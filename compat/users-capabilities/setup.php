<?php

declare(strict_types=1);

/**
 * Sets up the roles and capability scenarios the same way on both sides: WordPress's own files, a fresh install's
 *  tables and roles (`populate_roles()`), and a fixture of users, posts, terms and comments each step names by label.
 *
 *  `SPEEDYSPEC_COMPAT_WP_ROOT` is the release to load from and `SPEEDYSPEC_COMPAT_PORT` whether the native port is
 *  loaded. The recorder loads WordPress's hooks, object cache and `wpdb`; the port's side loads none of them (they
 *  are native), and its release copies of `capabilities.php`, `class-wp-roles.php` and `class-wp-role.php` have the
 *  ported functions and classes removed. Both need MySQL, through `SPEEDYSPEC_TEST_MYSQL_URL`, on a database of the
 *  area's own (`<database>_users_capabilities`): each scenario empties the tables and builds the fixture again.
 *
 *  Each helper (`compat_caps_*`) reports its answer with what it changed and every role and capability hook and
 *  developer notice since the last report, in order, with their arguments. Only hooks a recorder can watch without
 *  changing what WordPress does are watched (`map_meta_cap`, `role_has_cap`, `wp_roles_init` and the super-admin
 *  actions); the `auth_*` meta filters, which `map_meta_cap()` checks with `has_filter()`, report themselves through
 *  the named callbacks the scenarios add.
 *
 *  The filters the scenarios add are the named functions below.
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
    throw new RuntimeException('the roles and capability scenarios need MySQL: set SPEEDYSPEC_TEST_MYSQL_URL');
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


/** @var list<array<string, mixed>> The role and capability hooks and notices raised since the last report. */
$GLOBALS['speedyspec_compat_caps_log'] = [];

/** @var array<string, int> The fixture's ids, by label (`user:ed`, `post:publish`, `term:genre`, `comment:on_post`). */
$GLOBALS['speedyspec_compat_caps_ids'] = [];

/**
 * The hooks a recorder watches: those whose callbacks WordPress never counts, so a watcher changes nothing.
 *
 * @return list<string>
 */
function speedyspec_compat_caps_hooks(): array
{
    return ['map_meta_cap', 'role_has_cap', 'wp_roles_init', 'grant_super_admin', 'granted_super_admin',
        'revoke_super_admin', 'revoked_super_admin', 'user_has_cap'];
}

/**
 * Records a hook WordPress fires, by name and arguments, and hands the value on (a filter at the lowest priority, so
 *  it sees what the hook was given before any other callback).
 */
function speedyspec_compat_caps_seen(...$args)
{
    $GLOBALS['speedyspec_compat_caps_log'][] = ['hook' => current_filter(), 'args' => speedyspec_compat_plain($args)];
    return $args[0] ?? null;
}

/**
 * Adds or removes the recorder on the watched hooks.
 */
function speedyspec_compat_caps_watch(bool $on): void
{
    foreach (speedyspec_compat_caps_hooks() as $hook)
    {
        if ($on)
        {
            add_filter($hook, 'speedyspec_compat_caps_seen', PHP_INT_MIN, 99);
        }
        else
        {
            remove_filter($hook, 'speedyspec_compat_caps_seen', PHP_INT_MIN);
        }
    }
}

/**
 * Records a `_doing_it_wrong()` notice.
 */
function speedyspec_compat_caps_notice($function, $message, $version): void
{
    $GLOBALS['speedyspec_compat_caps_log'][] = ['notice' => [$function, $message, $version]];
}

/**
 * Records a `_deprecated_function()` notice.
 */
function speedyspec_compat_caps_deprecated($function, $replacement, $version): void
{
    $GLOBALS['speedyspec_compat_caps_log'][] = ['deprecated' => [$function, $replacement, $version]];
}

/**
 * Records a `_deprecated_hook()` notice.
 */
function speedyspec_compat_caps_deprecated_hook($hook, $replacement, $version, $message): void
{
    $GLOBALS['speedyspec_compat_caps_log'][] = ['deprecated_hook' => [$hook, $replacement, $version, $message]];
}

/**
 * The log since the last report, emptied.
 *
 * @return list<array<string, mixed>>
 */
function speedyspec_compat_caps_drain(): array
{
    $log = $GLOBALS['speedyspec_compat_caps_log'];
    $GLOBALS['speedyspec_compat_caps_log'] = [];
    return $log;
}

/**
 * A fixture label's id (`post:publish`), or the value itself: a step names fixture rows by label so ids never reach
 *  the comparison. `['raw' => $value]` passes a value through unchanged, label-like or not.
 *
 * @return mixed
 */
function speedyspec_compat_caps_id($value)
{
    if (is_array($value) && array_key_exists('raw', $value) && count($value) === 1)
    {
        return $value['raw'];
    }
    if (is_string($value) && isset($GLOBALS['speedyspec_compat_caps_ids'][$value]))
    {
        return $GLOBALS['speedyspec_compat_caps_ids'][$value];
    }
    if (is_string($value) && str_starts_with($value, 'string:') && isset($GLOBALS['speedyspec_compat_caps_ids'][substr($value, 7)]))
    {
        // The id as a string ('5'), for the strict comparisons.
        return (string) $GLOBALS['speedyspec_compat_caps_ids'][substr($value, 7)];
    }
    return $value;
}

/**
 * A value with fixture ids turned back into their labels, so a result that names a row compares on both sides.
 *
 * @return mixed
 */
function speedyspec_compat_caps_unlabel($value)
{
    return speedyspec_compat_plain($value);
}

/**
 * Applies a step's context, and returns what undoes it.
 *
 *  Keys: `wp_user_roles` (the global, set), `super_admins` (the global, set), `options` (name => value, written, and
 *  deleted after), `site_options` (the same for network options), `meta_caps` (`$post_type_meta_caps` entries),
 *  `filters` (hook => [callback, priority, accepted args]) and `user` (the current user, by label).
 */
function speedyspec_compat_caps_context(array $context): callable
{
    $undo = [];
    foreach (['wp_user_roles', 'super_admins'] as $global)
    {
        if (array_key_exists($global, $context))
        {
            $had = array_key_exists($global, $GLOBALS) ? [$GLOBALS[$global]] : null;
            $GLOBALS[$global] = $context[$global];
            $undo[] = static function () use ($global, $had): void
            {
                if (null === $had)
                {
                    unset($GLOBALS[$global]);
                }
                else
                {
                    $GLOBALS[$global] = $had[0];
                }
            };
        }
    }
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
    foreach ($context['meta_caps'] ?? [] as $cap => $primitive)
    {
        $GLOBALS['post_type_meta_caps'][$cap] = $primitive;
        $undo[] = static function () use ($cap): void
        {
            unset($GLOBALS['post_type_meta_caps'][$cap]);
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
        wp_set_current_user(speedyspec_compat_caps_id($context['user']));
        $undo[] = static function () use ($before): void
        {
            wp_set_current_user($before);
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
 * Runs `$work` in a step's context, and reports its answer, the stored roles and the log.
 *
 * @return array<string, mixed>
 */
function speedyspec_compat_caps_report(array $context, callable $work): array
{
    $undo = speedyspec_compat_caps_context($context);
    speedyspec_compat_caps_watch(true);
    try
    {
        $result = $work();
    }
    finally
    {
        speedyspec_compat_caps_watch(false);
        $log = speedyspec_compat_caps_drain();
        $undo();
    }
    return ['result' => speedyspec_compat_plain($result), 'log' => $log];
}

/**
 * `map_meta_cap( $cap, $user, ...$args )`, with fixture labels resolved.
 *
 * @return array<string, mixed>
 */
function compat_caps_map($cap, $user, array $args = [], array $context = []): array
{
    $user = speedyspec_compat_caps_id($user);
    $args = array_map('speedyspec_compat_caps_id', $args);
    if (isset($context['block_context']))
    {
        $args = [speedyspec_compat_caps_block_context($context['block_context'])];
    }
    if (isset($context['post_object']))
    {
        $args = [speedyspec_compat_caps_post_object($context['post_object'])];
    }
    return speedyspec_compat_caps_report($context, static fn () => map_meta_cap($cap, $user, ...$args));
}

/**
 * A `WP_Post` that isn't the stored row: a fixture post's fields with some changed in memory (`['post' => $label,
 *  'post_status' => …]`), or an unsaved one (`['post' => null, 'post_type' => …, …]`, ID 0).
 */
function speedyspec_compat_caps_post_object(array $spec): WP_Post
{
    $fields = isset($spec['post']) ? get_object_vars(get_post(speedyspec_compat_caps_id($spec['post']))) : ['ID' => 0, 'filter' => 'raw'];
    unset($spec['post']);
    foreach ($spec as $field => $value)
    {
        $fields[$field] = speedyspec_compat_caps_id($value);
    }
    return new WP_Post((object) $fields);
}

/**
 * The block editor context `edit_block_binding` reads: `['post' => $label]`, `['name' => $name]` or `[]`.
 */
function speedyspec_compat_caps_block_context(array $spec): object
{
    $context = new stdClass();
    if (isset($spec['post']))
    {
        $context->post = get_post(speedyspec_compat_caps_id($spec['post']));
    }
    if (isset($spec['name']))
    {
        $context->name = $spec['name'];
    }
    return $context;
}

/**
 * `user_can( $user, $cap, ...$args )`, which reaches `map_meta_cap()`, `WP_User::has_cap()` and the `user_has_cap`
 *  defaults.
 *
 * @return array<string, mixed>
 */
function compat_caps_user_can($user, $cap, array $args = [], array $context = []): array
{
    $user = speedyspec_compat_caps_id($user);
    $args = array_map('speedyspec_compat_caps_id', $args);
    return speedyspec_compat_caps_report($context, static fn () => user_can($user, $cap, ...$args));
}

/**
 * A role operation and the state after it: `$wp_roles`' properties (the protected `site_id` included), the stored
 *  option, `default_role`, and the log.
 *
 *  `$op` is a function (`wp_roles`, `get_role`, `add_role`, `remove_role`), a `WP_Roles` method
 *  (`roles->add_cap`, `roles->remove_cap`, `roles->get_names`, `roles->is_role`, `roles->get_role`,
 *  `roles->for_site`, `roles->reinit`, `roles->_init`, `roles->get_site_id`, `roles->init_roles`), a `WP_Role`
 *  method on a role by name (`role->add_cap`, `role->remove_cap`, `role->has_cap`, first argument the role), or
 *  `new` (`new WP_Roles( $site_id )`, which then becomes `$wp_roles`).
 *
 * @return array<string, mixed>
 */
function compat_caps_roles(string $op, array $args = [], array $context = []): array
{
    $work = static function () use ($op, $args)
    {
        if ('new' === $op)
        {
            $GLOBALS['wp_roles'] = new WP_Roles(...$args);
            return true;
        }
        if (str_starts_with($op, 'roles->'))
        {
            $method = substr($op, 7);
            return wp_roles()->$method(...$args);
        }
        if (str_starts_with($op, 'role->'))
        {
            $method = substr($op, 6);
            $role = get_role(array_shift($args));
            return $role ? $role->$method(...$args) : 'no such role';
        }
        return $op(...$args);
    };
    $report = speedyspec_compat_caps_report($context, $work);
    $report['state'] = speedyspec_compat_caps_roles_state();
    return $report;
}

/**
 * `$wp_roles`' properties, read from inside the class so the protected `site_id` shows, the option it stores to,
 *  and `default_role`.
 *
 * @return array<string, mixed>
 */
function speedyspec_compat_caps_roles_state(): array
{
    $roles = $GLOBALS['wp_roles'] ?? null;
    $vars = $roles instanceof WP_Roles
        ? (fn () => get_object_vars($this))->call($roles)
        : null;
    $key = $roles instanceof WP_Roles ? $roles->role_key : null;
    global $wpdb;
    $stored = null;
    if (is_string($key))
    {
        // Read past the cache and the option filters, so the check changes nothing.
        $raw = $wpdb->get_var($wpdb->prepare("SELECT option_value FROM $wpdb->options WHERE option_name = %s", $key));
        $stored = null === $raw ? null : maybe_unserialize($raw);
    }
    $default_role = $wpdb->get_var("SELECT option_value FROM $wpdb->options WHERE option_name = 'default_role'");
    return [
        'vars' => speedyspec_compat_plain($vars),
        'stored' => speedyspec_compat_plain($stored),
        'default_role' => $default_role,
    ];
}

/**
 * A super-admin function (`get_super_admins`, `is_super_admin`, `grant_super_admin`, `revoke_super_admin`) and
 *  the stored `site_admins` after it.
 *
 * @return array<string, mixed>
 */
function compat_caps_super(string $fn, array $args = [], array $context = []): array
{
    $args = array_map('speedyspec_compat_caps_id', $args);
    $report = speedyspec_compat_caps_report($context, static fn () => $fn(...$args));
    global $wpdb;
    $report['site_admins'] = is_multisite()
        ? maybe_unserialize($wpdb->get_var("SELECT meta_value FROM $wpdb->sitemeta WHERE meta_key = 'site_admins' AND site_id = 1"))
        : null;
    return $report;
}

/**
 * One of the `wp_maybe_grant_*` filters, called directly, with a user by label for the site-health one.
 *
 * @return array<string, mixed>
 */
function compat_caps_grant(string $fn, array $allcaps, $user = null, array $context = []): array
{
    $user = null === $user ? null : get_userdata(speedyspec_compat_caps_id($user));
    $work = 'wp_maybe_grant_site_health_caps' === $fn
        ? static fn () => $fn($allcaps, [], [], $user)
        : static fn () => $fn($allcaps);
    return speedyspec_compat_caps_report($context, $work);
}

/**
 * Changes `$wp_roles` directly, as a plugin does: `['roles', $role, $cap, $grant]` sets a capability in `roles`,
 *  `['role_objects', $role, $cap, $grant]` on a role object.
 */
function compat_caps_mutate(string $where, string $role, string $cap, $grant): bool
{
    if ('roles' === $where)
    {
        $GLOBALS['wp_roles']->roles[$role]['capabilities'][$cap] = $grant;
    }
    else
    {
        $GLOBALS['wp_roles']->role_objects[$role]->capabilities[$cap] = $grant;
    }
    return true;
}

/**
 * The facts `map_meta_cap()`'s ports answer for the fixture, so the Rust rules can be replayed without PHP: each
 *  post, post type, status, term, taxonomy capability, comment, object subtype, protected key, option, file-mod
 *  answer, constant, and user (login, `has_cap( 'delete_users' )`, `user_can( 'manage_network_users' )`).
 *
 * @return array<string, mixed>
 */
function compat_caps_world(): array
{
    $world = ['ids' => $GLOBALS['speedyspec_compat_caps_ids'], 'posts' => [], 'post_types' => [], 'statuses' => [],
        'terms' => [], 'taxonomies' => [], 'comments' => [], 'subtypes' => [], 'options' => [], 'site_options' => [],
        'file_mods' => [], 'constants' => [], 'users' => [], 'multisite' => is_multisite(),
        'protected' => [], 'meta_caps' => $GLOBALS['post_type_meta_caps'] ?? []];
    foreach ($GLOBALS['speedyspec_compat_caps_ids'] as $label => $id)
    {
        [$kind] = explode(':', $label, 2);
        if ('post' === $kind)
        {
            $post = get_post($id);
            $world['posts'][$id] = $post ? ['ID' => $post->ID, 'post_type' => $post->post_type,
                'post_author' => $post->post_author, 'post_status' => $post->post_status,
                'post_parent' => $post->post_parent, 'status' => get_post_status($post),
                'trash_meta_status' => get_post_meta($post->ID, '_wp_trash_meta_status', true),
                'subtype' => get_object_subtype('post', $post->ID)] : null;
        }
        elseif ('term' === $kind)
        {
            $term = get_term($id);
            $world['terms'][$id] = $term && !is_wp_error($term)
                ? ['term_id' => $term->term_id, 'taxonomy' => $term->taxonomy, 'subtype' => get_object_subtype('term', $id)]
                : null;
        }
        elseif ('comment' === $kind)
        {
            $comment = get_comment($id);
            $world['comments'][$id] = $comment
                ? ['comment_post_ID' => $comment->comment_post_ID, 'subtype' => get_object_subtype('comment', $id)]
                : null;
        }
        elseif ('user' === $kind)
        {
            $user = get_userdata($id);
            $world['users'][$id] = ['login' => $user ? $user->user_login : null,
                'delete_users' => $user ? $user->has_cap('delete_users') : false,
                'manage_network_users' => user_can($id, 'manage_network_users'),
                'subtype' => get_object_subtype('user', $id)];
        }
    }
    foreach (get_post_types([], 'objects') as $name => $type)
    {
        $world['post_types'][$name] = ['map_meta_cap' => (bool) $type->map_meta_cap,
            'cap' => get_object_vars($type->cap)];
    }
    foreach (get_post_stati([], 'objects') as $name => $status)
    {
        $world['statuses'][$name] = ['public' => (bool) $status->public, 'private' => (bool) $status->private];
    }
    foreach (get_taxonomies([], 'objects') as $name => $tax)
    {
        $world['taxonomies'][$name] = get_object_vars($tax->cap);
    }
    foreach (['page_for_posts', 'page_on_front', 'wp_page_for_privacy_policy', 'link_manager_enabled',
        'default_category', 'default_post_tag', 'default_term_genre'] as $option)
    {
        $world['options'][$option] = get_option($option);
    }
    if (is_multisite())
    {
        foreach (['menu_items', 'add_new_users', 'site_admins'] as $option)
        {
            $world['site_options'][$option] = get_site_option($option);
        }
    }
    foreach (['capability_edit_themes', 'capability_update_core', 'can_install_language_pack'] as $context)
    {
        $world['file_mods'][$context] = wp_is_file_mod_allowed($context);
    }
    foreach (['ALLOW_UNFILTERED_UPLOADS', 'DISALLOW_UNFILTERED_HTML', 'DISALLOW_FILE_EDIT'] as $constant)
    {
        $world['constants'][$constant] = defined($constant) && constant($constant);
    }
    foreach (['post', 'comment', 'term', 'user'] as $type)
    {
        foreach (['_secret', 'public_key', '_wp_trash_meta_status'] as $key)
        {
            $world['protected'][$type][$key] = is_protected_meta($key, $type);
        }
    }
    return speedyspec_compat_plain($world);
}

/**
 * Defines a constant for the rest of the scenario's request (a scenario runs in a fresh request, so it never
 *  leaks).
 */
function compat_caps_define(string $name, $value): bool
{
    return define($name, $value);
}

// The callbacks the scenarios add, by name. Each logs itself, so a scenario sees it ran and with what.

/**
 * Logs a callback's run.
 */
function speedyspec_compat_caps_ran(string $name, array $args): void
{
    $GLOBALS['speedyspec_compat_caps_log'][] = ['ran' => $name, 'args' => speedyspec_compat_plain($args)];
}

/**
 * Allows a meta key (`auth_{type}_meta_{key}` and its `_for_{subtype}` form).
 */
function speedyspec_compat_caps_allow(...$args): bool
{
    speedyspec_compat_caps_ran(__FUNCTION__, $args);
    return true;
}

/**
 * Refuses a meta key.
 */
function speedyspec_compat_caps_refuse(...$args): bool
{
    speedyspec_compat_caps_ran(__FUNCTION__, $args);
    return false;
}

/**
 * Adds `edit_others_posts` to every mapping (`map_meta_cap`).
 */
function speedyspec_compat_caps_add_cap($caps, ...$args): array
{
    speedyspec_compat_caps_ran(__FUNCTION__, array_merge([$caps], $args));
    $caps[] = 'edit_others_posts';
    return $caps;
}

/**
 * Answers a scalar from `map_meta_cap`, which WordPress returns as given.
 */
function speedyspec_compat_caps_scalar($caps, ...$args): string
{
    speedyspec_compat_caps_ran(__FUNCTION__, array_merge([$caps], $args));
    return 'exist';
}

/**
 * Calls `map_meta_cap()` again from inside the `map_meta_cap` filter, once, and appends what it answered.
 */
function speedyspec_compat_caps_reenter($caps, $cap, $user_id, $args): array
{
    static $depth = 0;
    speedyspec_compat_caps_ran(__FUNCTION__, [$caps, $cap, $user_id, $args]);
    if ($depth === 0)
    {
        $depth++;
        try
        {
            $caps = array_merge($caps, (array) map_meta_cap('customize', $user_id));
        }
        finally
        {
            $depth--;
        }
    }
    return $caps;
}

/**
 * Grants a capability through `role_has_cap`.
 */
function speedyspec_compat_caps_role_grant($capabilities, $cap, $name): array
{
    speedyspec_compat_caps_ran(__FUNCTION__, [$cap, $name]);
    $capabilities['granted_by_filter'] = true;
    return $capabilities;
}

/**
 * Adds a role from `wp_roles_init`, as a plugin may.
 */
function speedyspec_compat_caps_on_init(WP_Roles $roles): void
{
    speedyspec_compat_caps_ran(__FUNCTION__, [array_keys((array) $roles->roles)]);
    $roles->role_names['from_init'] = 'From init';
}

/**
 * Throws from a hook, so the scenarios see what a throwing callback leaves.
 */
function speedyspec_compat_caps_throw(...$args)
{
    throw new RuntimeException('thrown by a capability hook');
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
require ABSPATH . WPINC . '/class-wp-block-editor-context.php';
if (SPEEDYSPEC_COMPAT_MULTISITE)
{
    require ABSPATH . WPINC . '/class-wp-network.php';
    require ABSPATH . WPINC . '/class-wp-site.php';
    require ABSPATH . WPINC . '/ms-network.php';
    require ABSPATH . WPINC . '/ms-site.php';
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
function speedyspec_compat_users_capabilities_tables(): array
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
foreach (speedyspec_compat_users_capabilities_tables() as $speedyspec_table)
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
// wp_load_translations_early() loads l10n.php once unless init has fired: run it now with init counted, so a later
// call loads nothing beside the stubs above.
$GLOBALS['wp_actions']['init'] = 1;
wp_load_translations_early();
unset($GLOBALS['wp_actions']['init']);

/**
 * Creates a user with a role and keeps its id under `user:<login>`.
 */
function speedyspec_compat_caps_user(string $login, string $role): void
{
    $id = wp_insert_user([
        'user_login' => $login,
        'user_pass' => 'compat-password',
        'user_email' => $login . '@example.org',
        'role' => $role,
    ]);
    if (is_wp_error($id))
    {
        throw new RuntimeException($id->get_error_message());
    }
    // A fixed hash: the steps report user objects, and a fresh hash's salt differs on every run.
    global $wpdb;
    $wpdb->update($wpdb->users, ['user_pass' => '$generic$compat-fixture'], ['ID' => $id]);
    clean_user_cache($id);
    $GLOBALS['speedyspec_compat_caps_ids']["user:$login"] = $id;
}

/**
 * Creates a post and keeps its id under `post:<label>`.
 */
function speedyspec_compat_caps_post(string $label, array $args): int
{
    $id = wp_insert_post(array_merge(['post_title' => $label, 'post_content' => ''], $args), true);
    if (is_wp_error($id))
    {
        throw new RuntimeException($id->get_error_message());
    }
    $GLOBALS['speedyspec_compat_caps_ids']["post:$label"] = $id;
    return $id;
}

/**
 * Builds the fixture: a fresh install's roles, the users, posts of each kind and status, terms and comments, and the
 *  options that point at fixture pages.
 */
function speedyspec_compat_caps_fixture(): void
{
    global $wpdb;
    $GLOBALS['speedyspec_compat_caps_ids'] = [];
    populate_roles();
    update_option('default_role', 'subscriber');
    $author = static fn () => $GLOBALS['speedyspec_compat_caps_ids']['user:au'];
    foreach (['admin' => 'administrator', 'ed' => 'editor', 'au' => 'author', 'co' => 'contributor',
        'sub' => 'subscriber', 'none' => ''] as $login => $role)
    {
        speedyspec_compat_caps_user($login, $role);
    }
    // The post types and taxonomy the scenarios check against: a mapped custom type, one without meta-cap mapping,
    // and a custom taxonomy.
    register_post_type('book', ['public' => true, 'capability_type' => 'book', 'map_meta_cap' => true]);
    register_post_type('legacy', ['public' => true, 'map_meta_cap' => false]);
    register_taxonomy('genre', 'post', ['public' => true]);
    foreach (['publish', 'future', 'draft', 'pending', 'private'] as $status)
    {
        speedyspec_compat_caps_post($status, ['post_status' => $status, 'post_author' => $author(),
            'post_date' => 'future' === $status ? '2099-01-01 00:00:00' : '2020-01-01 00:00:00']);
    }
    foreach (['trash_was_published' => 'publish', 'trash_was_draft' => 'draft'] as $label => $was)
    {
        $id = speedyspec_compat_caps_post($label, ['post_status' => 'trash', 'post_author' => $author()]);
        update_post_meta($id, '_wp_trash_meta_status', $was);
    }
    speedyspec_compat_caps_post('by_editor', ['post_status' => 'publish',
        'post_author' => $GLOBALS['speedyspec_compat_caps_ids']['user:ed']]);
    speedyspec_compat_caps_post('no_author', ['post_status' => 'draft', 'post_author' => 0]);
    $page = speedyspec_compat_caps_post('page', ['post_type' => 'page', 'post_status' => 'publish', 'post_author' => $author()]);
    speedyspec_compat_caps_post('front_page', ['post_type' => 'page', 'post_status' => 'publish', 'post_author' => $author()]);
    speedyspec_compat_caps_post('posts_page', ['post_type' => 'page', 'post_status' => 'publish', 'post_author' => $author()]);
    speedyspec_compat_caps_post('privacy_page', ['post_type' => 'page', 'post_status' => 'draft', 'post_author' => $author()]);
    speedyspec_compat_caps_post('revision', ['post_type' => 'revision', 'post_status' => 'inherit',
        'post_parent' => $GLOBALS['speedyspec_compat_caps_ids']['post:draft'], 'post_author' => $author()]);
    speedyspec_compat_caps_post('orphan_revision', ['post_type' => 'revision', 'post_status' => 'inherit',
        'post_parent' => 999999, 'post_author' => $author()]);
    speedyspec_compat_caps_post('book', ['post_type' => 'book', 'post_status' => 'publish', 'post_author' => $author()]);
    speedyspec_compat_caps_post('legacy', ['post_type' => 'legacy', 'post_status' => 'publish', 'post_author' => $author()]);
    speedyspec_compat_caps_post('attachment', ['post_type' => 'attachment', 'post_status' => 'inherit',
        'post_parent' => $page, 'post_author' => $author()]);
    // A post of a type nobody registered, and one in a status nobody registered, written past wp_insert_post().
    foreach (['unregistered_type' => ['post_type' => 'nobody_registered', 'post_status' => 'publish'],
        'unregistered_status' => ['post_type' => 'post', 'post_status' => 'nobody_registered']] as $label => $row)
    {
        $wpdb->insert($wpdb->posts, array_merge($row, ['post_author' => $author(), 'post_title' => $label,
            'post_content' => '', 'post_excerpt' => '', 'to_ping' => '', 'pinged' => '', 'post_content_filtered' => '',
            'post_date' => '2020-01-01 00:00:00', 'post_date_gmt' => '2020-01-01 00:00:00',
            'post_modified' => '2020-01-01 00:00:00', 'post_modified_gmt' => '2020-01-01 00:00:00']));
        $GLOBALS['speedyspec_compat_caps_ids']["post:$label"] = (int) $wpdb->insert_id;
    }
    update_option('page_on_front', $GLOBALS['speedyspec_compat_caps_ids']['post:front_page']);
    update_option('page_for_posts', $GLOBALS['speedyspec_compat_caps_ids']['post:posts_page']);
    update_option('wp_page_for_privacy_policy', $GLOBALS['speedyspec_compat_caps_ids']['post:privacy_page']);
    foreach (['category' => 'Uncategorized', 'post_tag' => 'A tag', 'genre' => 'A genre'] as $taxonomy => $name)
    {
        $term = wp_insert_term($name, $taxonomy);
        $GLOBALS['speedyspec_compat_caps_ids']["term:$taxonomy"] = (int) $term['term_id'];
    }
    $other = wp_insert_term('Other', 'category');
    $GLOBALS['speedyspec_compat_caps_ids']['term:other_category'] = (int) $other['term_id'];
    update_option('default_category', $GLOBALS['speedyspec_compat_caps_ids']['term:category']);
    update_option('default_term_genre', $GLOBALS['speedyspec_compat_caps_ids']['term:genre']);
    $GLOBALS['speedyspec_compat_caps_ids']['comment:on_post'] = (int) wp_insert_comment([
        'comment_post_ID' => $GLOBALS['speedyspec_compat_caps_ids']['post:publish'], 'comment_content' => 'Hi',
        'user_id' => $GLOBALS['speedyspec_compat_caps_ids']['user:sub'],
    ]);
    $GLOBALS['speedyspec_compat_caps_ids']['comment:orphan'] = (int) wp_insert_comment([
        'comment_post_ID' => 999999, 'comment_content' => 'Lost',
    ]);
    if (SPEEDYSPEC_COMPAT_MULTISITE)
    {
        // Site 2 has its own roles: one, written as populate_roles() would for it.
        $wpdb->insert('wp_2_options', ['option_name' => 'wp_2_user_roles', 'option_value' => serialize([
            'site_two_role' => ['name' => 'Site two', 'capabilities' => ['read' => true, 'edit_posts' => true]],
        ]), 'autoload' => 'on']);
        $wpdb->insert($wpdb->blogs, ['blog_id' => 2, 'site_id' => 1, 'domain' => 'example.org', 'path' => '/two/',
            'registered' => '2020-01-01 00:00:00', 'last_updated' => '2020-01-01 00:00:00']);
    }
}

/**
 * Prepares each scenario: empty tables and cache, a fresh `$wp_roles`, the fixture, and the recorders.
 */
function speedyspec_compat_area_setup(): void
{
    global $wpdb;
    foreach ($wpdb->get_col('SHOW TABLES') as $table)
    {
        $wpdb->query("TRUNCATE TABLE `$table`");
    }
    wp_cache_flush();
    unset($GLOBALS['wp_user_roles'], $GLOBALS['super_admins'], $GLOBALS['post_type_meta_caps']);
    // wp-settings.php: the rewrite object the fixture's permalinks (each post's GUID) read, and $wp_roles (L726).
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
    speedyspec_compat_caps_fixture();
    wp_set_current_user(0);
    foreach (['doing_it_wrong_run' => ['speedyspec_compat_caps_notice', 3],
        'deprecated_function_run' => ['speedyspec_compat_caps_deprecated', 3],
        'deprecated_hook_run' => ['speedyspec_compat_caps_deprecated_hook', 4]] as $hook => [$callback, $accepted])
    {
        remove_action($hook, $callback);
        add_action($hook, $callback, 10, $accepted);
    }
    $GLOBALS['speedyspec_compat_caps_log'] = [];
    SpeedySpecCompat::$report_globals = false;
    SpeedySpecCompat::$exact_bytes = true;
}
