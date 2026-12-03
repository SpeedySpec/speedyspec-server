<?php

declare(strict_types=1);

/**
 * Sets up the current-user scenarios the same way on both sides: WordPress's own files, a fresh install's tables and
 *  roles (`populate_roles()`), and a fixture of users (`admin`, `ed`, `sub` and `foo`) and a post, each named by label.
 *  On multisite, a second site where `ed` is an editor, and `admin` a super admin.
 *
 *  `SPEEDYSPEC_COMPAT_WP_ROOT` is the release to load from and `SPEEDYSPEC_COMPAT_PORT` whether the native port is
 *  loaded. The recorder loads WordPress's hooks, object cache and `wpdb`; the port's side loads none of them (they
 *  are native), and its release copies have the ported functions and classes removed. Both need MySQL, through
 *  `SPEEDYSPEC_TEST_MYSQL_URL`, on a database of the area's own: each scenario empties the tables, builds the fixture
 *  again, and empties the cache.
 *
 *  The step helper, `compat_current_user()`, sets the global `$current_user` to the shape a step names, runs one
 *  current-user function, and reports its answer, the global after it, the seven `setup_userdata()` globals, and every
 *  `set_current_user`, `determine_current_user`, `user_has_cap`, `map_meta_cap` and `switch_blog` call and developer
 *  notice in order, with their arguments. The callbacks the scenarios add are the named functions below.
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

/** @var list<array<string, mixed>> The current-user hooks and notices raised since the last report. */
$GLOBALS['speedyspec_compat_current_log'] = [];

/** @var array<string, int> The fixture's ids, by label (`user:admin`, `post:one`, `site:2`). */
$GLOBALS['speedyspec_compat_users_ids'] = [];

/** @var mixed What the scenario's `determine_current_user` callback answers. */
$GLOBALS['speedyspec_compat_current_determine'] = false;

/** @var mixed What the scenario's `set_current_user` listener sets the global to (`null` or a user id). */
$GLOBALS['speedyspec_compat_current_on_set'] = null;

/**
 * A value as plain data for the log and the answers: a `WP_User` becomes its class and `ID`, any other object its
 *  class and properties.
 *
 * @return mixed
 */
function speedyspec_compat_current_plain($value, int $depth = 0)
{
    if ($value instanceof WP_User)
    {
        return ['class' => get_class($value), 'ID' => $value->ID];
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
            $out[$key] = speedyspec_compat_current_plain($item, $depth + 1);
        }
        return $out;
    }
    if (is_object($value))
    {
        return ['class' => get_class($value), 'props' => speedyspec_compat_current_plain(get_object_vars($value),
            $depth + 1)];
    }
    return $value;
}

/**
 * A user object in full, for an answer: its class, `ID`, login, roles and site.
 *
 * @return mixed
 */
function speedyspec_compat_current_user_summary($value)
{
    if (!$value instanceof WP_User)
    {
        return speedyspec_compat_current_plain($value);
    }
    return [
        'class' => get_class($value),
        'ID' => $value->ID,
        'login' => is_object($value->data) ? ($value->data->user_login ?? null) : null,
        'roles' => $value->roles,
        'site_id' => $value->get_site_id(),
    ];
}

/**
 * The hooks a recorder watches, with how many arguments each passes.
 *
 * @return array<string, int>
 */
function speedyspec_compat_current_hooks(): array
{
    return ['set_current_user' => 0, 'determine_current_user' => 1, 'user_has_cap' => 4, 'map_meta_cap' => 4,
        'switch_blog' => 3];
}

/**
 * Records a hook WordPress fires, by name and arguments, and hands the value on (at the lowest priority, so it sees
 *  what the hook was given before any other callback).
 */
function speedyspec_compat_current_seen(...$args)
{
    $GLOBALS['speedyspec_compat_current_log'][] = ['hook' => current_filter(),
        'args' => speedyspec_compat_current_plain($args)];
    return $args[0] ?? null;
}

/**
 * Records a named callback's run.
 */
function speedyspec_compat_current_ran(string $name, array $args): void
{
    $GLOBALS['speedyspec_compat_current_log'][] = ['ran' => $name, 'args' => speedyspec_compat_current_plain($args)];
}

/**
 * Records a `_doing_it_wrong()` notice.
 */
function speedyspec_compat_current_notice($function, $message, $version): void
{
    $GLOBALS['speedyspec_compat_current_log'][] = ['notice' => [$function, $message, $version]];
}

/**
 * Records a `_deprecated_argument()` notice.
 */
function speedyspec_compat_current_deprecated_argument($function, $message, $version): void
{
    $GLOBALS['speedyspec_compat_current_log'][] = ['deprecated_argument' => [$function, $message, $version]];
}

/**
 * Answers the scenario's user (`determine_current_user`).
 */
function speedyspec_compat_current_determine($user_id)
{
    speedyspec_compat_current_ran(__FUNCTION__, [$user_id]);
    return $GLOBALS['speedyspec_compat_current_determine'];
}

/**
 * Replaces the current user (`set_current_user`): with `null`, or a new `WP_User` of the scenario's id; `'unset'`
 *  unsets the global instead.
 */
function speedyspec_compat_current_on_set(): void
{
    speedyspec_compat_current_ran(__FUNCTION__, []);
    $id = $GLOBALS['speedyspec_compat_current_on_set'];
    if ('unset' === $id)
    {
        unset($GLOBALS['current_user']);
        return;
    }
    $GLOBALS['current_user'] = null === $id ? null : new WP_User($id);
}

/**
 * Empties the current user (`switch_blog`).
 */
function speedyspec_compat_current_on_switch($new, $old, $context): void
{
    speedyspec_compat_current_ran(__FUNCTION__, [$new, $old, $context]);
    $GLOBALS['current_user'] = null;
}

/**
 * A fixture label's id (`user:ed`), or the value itself. `string:user:ed` is the id as a string, and
 *  `['raw' => $value]` passes a value through unchanged.
 *
 * @return mixed
 */
function speedyspec_compat_current_id($value)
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
 * Sets the global `$current_user` a step names:
 *  - `'unset'`, `'null'`, `'int0'` (`0`), `'str0'` (`'0'`), `'empty'` (`''`), `'array'` (`array()`), `'int5'` (`5`)
 *    or `'abc'`;
 *  - `['stdclass' => label]`, a `stdClass` holding that `ID` (`['stdclass' => null]` holds none);
 *  - `['wp_user' => label]`, a `WP_User`, and `['compat_user' => label]`, the subclass `Compat_User`;
 *  - `['id_as_string' => label]`, a `WP_User` whose `ID` property holds a string.
 */
function speedyspec_compat_current_set_global($spec): void
{
    if (is_string($spec))
    {
        if ('unset' === $spec)
        {
            unset($GLOBALS['current_user']);
            return;
        }
        $GLOBALS['current_user'] = match ($spec)
        {
            'null' => null,
            'int0' => 0,
            'str0' => '0',
            'empty' => '',
            'array' => [],
            'int5' => 5,
            'abc' => 'abc',
        };
        return;
    }
    if (array_key_exists('stdclass', $spec))
    {
        $object = new stdClass();
        if (null !== $spec['stdclass'])
        {
            $object->ID = speedyspec_compat_current_id($spec['stdclass']);
        }
        $GLOBALS['current_user'] = $object;
        return;
    }
    if (isset($spec['wp_user']))
    {
        $GLOBALS['current_user'] = new WP_User(speedyspec_compat_current_id($spec['wp_user']));
        return;
    }
    if (isset($spec['compat_user']))
    {
        $GLOBALS['current_user'] = new Compat_User(speedyspec_compat_current_id($spec['compat_user']));
        return;
    }
    $user = new WP_User(speedyspec_compat_current_id($spec['id_as_string']));
    $user->ID = (string) $user->ID;
    $GLOBALS['current_user'] = $user;
}

/**
 * The global `$current_user` as it is: its class (or type), its `ID` and whether it is the object `$result` is.
 *
 * @return array<string, mixed>
 */
function speedyspec_compat_current_global($result): array
{
    if (!array_key_exists('current_user', $GLOBALS))
    {
        return ['unset' => true];
    }
    $current = $GLOBALS['current_user'];
    return [
        'class' => is_object($current) ? get_class($current) : gettype($current),
        'ID' => is_object($current) && isset($current->ID) ? $current->ID : null,
        'same' => is_object($current) && is_object($result) && spl_object_id($current) === spl_object_id($result),
    ];
}

/**
 * The seven globals `setup_userdata()` sets, as they are (`userdata` as its `ID`).
 *
 * @return array<string, mixed>
 */
function speedyspec_compat_current_userdata(): array
{
    $out = [];
    foreach (['user_login', 'userdata', 'user_level', 'user_ID', 'user_email', 'user_url', 'user_identity'] as $name)
    {
        if (!array_key_exists($name, $GLOBALS))
        {
            $out[$name] = ['unset' => true];
            continue;
        }
        $value = $GLOBALS[$name];
        $out[$name] = 'userdata' === $name
            ? (is_object($value) ? ['class' => get_class($value), 'ID' => $value->ID] : $value)
            : $value;
    }
    return $out;
}

/**
 * Runs one current-user op with the step's context, and reports its answer, the global `$current_user`, the seven
 *  `setup_userdata()` globals, and every hook and notice in order.
 *
 *  Ops: `set` (`wp_set_current_user`), `get` (`wp_get_current_user`), `id` (`get_current_user_id`), `logged_in`
 *  (`is_user_logged_in`), `can` (`current_user_can`), `can_for_site` (`current_user_can_for_site`), `setup`
 *  (`setup_userdata`), and `add_to_blog` (`add_user_to_blog`, to change a membership between steps). Arguments are
 *  fixture labels or values.
 *
 *  Context: `current` (the global's shape, as `speedyspec_compat_current_set_global()` takes it), `determine` (a
 *  `determine_current_user` callback answering that value, labels resolved), `on_set` (a `set_current_user` listener
 *  setting the global to `null` or that user, or unsetting it for `'unset'`), `on_switch` (a `switch_blog` listener
 *  nulling the global), `switch_roles` (default-filters.php's `wp_switch_roles_and_user` on `switch_blog`, with init
 *  counted as fired), `site` (the step runs switched to that site, before the global is set, and restored after its
 *  report) and `xmlrpc` (defines `XMLRPC_REQUEST` as `true`; the scenario that uses it comes last). Each callback is
 *  removed after its step.
 *
 * @return array<string, mixed>
 */
function compat_current_user(string $op, array $args = [], array $context = []): array
{
    if (!empty($context['switch_roles']))
    {
        // It switches nothing until init has fired.
        $GLOBALS['wp_actions']['init'] = 1;
        add_action('switch_blog', 'wp_switch_roles_and_user', 1, 2);
    }
    if (array_key_exists('site', $context))
    {
        switch_to_blog(speedyspec_compat_current_id($context['site']));
    }
    if (array_key_exists('current', $context))
    {
        speedyspec_compat_current_set_global($context['current']);
    }
    if (!empty($context['xmlrpc']) && !defined('XMLRPC_REQUEST'))
    {
        define('XMLRPC_REQUEST', true);
    }
    $added = [];
    if (array_key_exists('determine', $context))
    {
        $GLOBALS['speedyspec_compat_current_determine'] = speedyspec_compat_current_id($context['determine']);
        $added[] = ['determine_current_user', 'speedyspec_compat_current_determine', 1];
    }
    if (array_key_exists('on_set', $context))
    {
        $GLOBALS['speedyspec_compat_current_on_set'] = speedyspec_compat_current_id($context['on_set']);
        $added[] = ['set_current_user', 'speedyspec_compat_current_on_set', 0];
    }
    if (!empty($context['on_switch']))
    {
        $added[] = ['switch_blog', 'speedyspec_compat_current_on_switch', 3];
    }
    foreach ($added as [$hook, $callback, $accepted])
    {
        add_filter($hook, $callback, 10, $accepted);
    }
    foreach (speedyspec_compat_current_hooks() as $hook => $accepted)
    {
        add_filter($hook, 'speedyspec_compat_current_seen', PHP_INT_MIN, $accepted);
    }
    $GLOBALS['speedyspec_compat_current_log'] = [];
    $args = array_map('speedyspec_compat_current_id', $args);
    $threw = null;
    $result = null;
    try
    {
        $result = match ($op)
        {
            'set' => wp_set_current_user(...$args),
            'get' => wp_get_current_user(),
            'id' => get_current_user_id(),
            'logged_in' => is_user_logged_in(),
            'can' => current_user_can(...$args),
            'can_for_site' => current_user_can_for_site(...$args),
            'setup' => setup_userdata(...$args),
            'add_to_blog' => add_user_to_blog(...$args),
        };
    }
    catch (Throwable $e)
    {
        $threw = ['class' => get_class($e), 'message' => $e->getMessage()];
    }
    finally
    {
        foreach (speedyspec_compat_current_hooks() as $hook => $accepted)
        {
            remove_filter($hook, 'speedyspec_compat_current_seen', PHP_INT_MIN);
        }
        foreach ($added as [$hook, $callback])
        {
            remove_filter($hook, $callback, 10);
        }
    }
    $log = $GLOBALS['speedyspec_compat_current_log'];
    $GLOBALS['speedyspec_compat_current_log'] = [];
    $report = [
        'result' => speedyspec_compat_current_user_summary($result),
        'threw' => $threw,
        'current' => speedyspec_compat_current_global($result),
        'globals' => speedyspec_compat_current_userdata(),
        'hooks' => $log,
        'blog' => get_current_blog_id(),
    ];
    if (array_key_exists('site', $context))
    {
        restore_current_blog();
    }
    if (!empty($context['switch_roles']))
    {
        remove_action('switch_blog', 'wp_switch_roles_and_user', 1);
        unset($GLOBALS['wp_actions']['init']);
    }
    return $report;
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
 * A plugin's subclass of `WP_User`: `_wp_get_current_user()` keeps it as it is.
 */
class Compat_User extends WP_User
{
}

/**
 * Creates a user with a role and keeps its id under `user:<login>`, with a fixed password hash.
 */
function speedyspec_compat_current_user_row(string $login, string $role): int
{
    global $wpdb;
    $id = wp_insert_user([
        'user_login' => $login,
        'user_pass' => 'compat-password',
        'user_email' => $login . '@example.org',
        'user_url' => "https://$login.example.org",
        'display_name' => ucfirst($login),
        'role' => $role,
    ]);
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
 * Builds the fixture: a fresh install's roles, `admin` (administrator), `ed` (editor), `sub` (subscriber) and `foo`
 *  (subscriber), and a post by `admin`. On multisite, a second site where `ed` is an editor, and `admin` a super
 *  admin.
 */
function compat_users_current_fixture(): void
{
    global $wpdb;
    $GLOBALS['speedyspec_compat_users_ids'] = [];
    populate_roles();
    update_option('default_role', 'subscriber');
    foreach (['admin' => 'administrator', 'ed' => 'editor', 'sub' => 'subscriber', 'foo' => 'subscriber'] as $login
        => $role)
    {
        speedyspec_compat_current_user_row($login, $role);
    }
    $ids = &$GLOBALS['speedyspec_compat_users_ids'];
    if (SPEEDYSPEC_COMPAT_MULTISITE)
    {
        $wpdb->insert($wpdb->blogs, ['blog_id' => 2, 'site_id' => 1, 'domain' => 'example.org', 'path' => '/two/',
            'registered' => '2020-01-01 00:00:00', 'last_updated' => '2020-01-01 00:00:00']);
        $wpdb->insert('wp_2_options', ['option_name' => 'blogname', 'option_value' => 'Site 2', 'autoload' => 'on']);
        $wpdb->insert('wp_2_options', ['option_name' => 'siteurl', 'option_value' => 'http://example.org/two/',
            'autoload' => 'on']);
        $wpdb->insert('wp_2_options', ['option_name' => 'wp_2_user_roles',
            'option_value' => serialize(['subscriber' => ['name' => 'Subscriber', 'capabilities' => ['read' => true]],
                'editor' => ['name' => 'Editor', 'capabilities' => ['read' => true, 'edit_posts' => true,
                    'edit_others_posts' => true]]]),
            'autoload' => 'on']);
        $ids['site:2'] = 2;
        update_user_meta($ids['user:ed'], 'wp_2_capabilities', ['editor' => true]);
        update_user_meta($ids['user:ed'], 'wp_2_user_level', 7);
        update_site_option('site_admins', ['admin']);
        update_option('blogname', 'Compat Network');
        update_option('siteurl', 'http://example.org/');
    }
    else
    {
        update_option('blogname', 'Compat Site');
        update_option('siteurl', 'http://example.org');
    }
    $ids['post:one'] = wp_insert_post(['post_title' => 'One', 'post_content' => '', 'post_status' => 'publish',
        'post_author' => $ids['user:admin']], true);
}

/**
 * Prepares each scenario: empty tables and cache, a fresh `$wp_roles`, the fixture, user 0 as the current user, an
 *  empty cache, and the notice recorders.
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
    compat_users_current_fixture();
    if (SPEEDYSPEC_COMPAT_MULTISITE && !did_action('ms_loaded'))
    {
        // ms-settings.php's last step: WP_Site's blogname, siteurl, post_count and home read nothing before it.
        do_action('ms_loaded');
    }
    wp_set_current_user(0);
    // Each scenario starts with nothing cached, so the first read of a user is a miss.
    wp_cache_flush();
    $GLOBALS['wp_roles'] = new WP_Roles();
    foreach (['doing_it_wrong_run' => ['speedyspec_compat_current_notice', 3],
        'deprecated_argument_run' => ['speedyspec_compat_current_deprecated_argument', 3]] as $hook
        => [$callback, $accepted])
    {
        remove_action($hook, $callback);
        add_action($hook, $callback, 10, $accepted);
    }
    $GLOBALS['speedyspec_compat_current_log'] = [];
    SpeedySpecCompat::$report_globals = false;
    SpeedySpecCompat::$exact_bytes = true;
}
