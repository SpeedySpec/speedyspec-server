<?php

declare(strict_types=1);

/**
 * Sets up the taxonomy registry scenarios the same way on both sides: WordPress's own files, empty term and option
 *  tables, an empty registry, and the state each step reports.
 *
 *  `SPEEDYSPEC_COMPAT_WP_ROOT` is the release to load from and `SPEEDYSPEC_COMPAT_PORT` whether the native port is
 *  loaded. The recorder loads WordPress's hooks, object cache and `wpdb`; the port's side loads none of them (they
 *  are native), and its release copies of `taxonomy.php`, `class-wp-taxonomy.php` and `post.php` have the ported
 *  functions and class removed. Both need MySQL, through `SPEEDYSPEC_TEST_MYSQL_URL`, on a database of the area's
 *  own (`<database>_taxonomy_registry`): each scenario empties the tables it creates.
 *
 *  Each helper (`compat_tax_*`) reports its answer with the registry's state after it: `$wp_taxonomies`' keys, the
 *  taxonomy's object (`get_object_vars()`, nested objects as class and properties), `$wp->public_query_vars`, the
 *  rewrite tags and the taxonomy's permastruct, its `default_term_{$taxonomy}` option, and every taxonomy hook and
 *  `_doing_it_wrong()` notice since the last report, in order, with their arguments. A step's context (the admin,
 *  a permalink structure, `init` fired, the category and tag bases, theme support for post formats) is applied
 *  around the call and undone after it.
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
    throw new RuntimeException('the taxonomy registry scenarios need MySQL: set SPEEDYSPEC_TEST_MYSQL_URL');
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


/**
 * An admin screen: `is_admin()` reads `$current_screen->in_admin()` (load.php).
 */
final class SpeedySpecCompatAdminScreen
{
    public function in_admin($admin = null): bool
    {
        return true;
    }
}

/** @var list<array{0: string, 1: mixed}> The taxonomy hooks and notices raised since the last report. */
$GLOBALS['speedyspec_compat_tax_log'] = [];

/**
 * Records a taxonomy hook WordPress fires, by name and arguments, and hands the value on (a filter at the lowest
 *  priority, so it sees what the hook was given before any other callback, as an `all` callback would).
 *
 *  Not an `all` callback: the port's options area cannot yet hand an `all` callback the hooks it fires from Rust.
 */
function speedyspec_compat_tax_seen(...$args)
{
    $GLOBALS['speedyspec_compat_tax_log'][] = ['hook' => current_filter(), 'args' => speedyspec_compat_plain($args)];
    return $args[0] ?? null;
}

/**
 * The taxonomy hooks recorded for a taxonomy: the fixed ones, and those named after it.
 *
 * @return list<string>
 */
function speedyspec_compat_tax_hooks($taxonomy = null): array
{
    $hooks = ['registered_taxonomy', 'unregistered_taxonomy', 'register_taxonomy_args',
        'registered_taxonomy_for_object_type', 'unregistered_taxonomy_for_object_type', 'post_format_rewrite_base',
        'option_category_base', 'option_tag_base'];
    $names = null === $taxonomy || !is_scalar($taxonomy) ? [] : [(string) $taxonomy];
    if (null === $taxonomy)
    {
        $names = ['category', 'post_tag', 'nav_menu', 'link_category', 'post_format', 'wp_theme',
            'wp_template_part_area', 'wp_pattern_category'];
    }
    foreach ($names as $name)
    {
        $hooks[] = "registered_taxonomy_$name";
        $hooks[] = "register_{$name}_taxonomy_args";
        $hooks[] = "taxonomy_labels_$name";
    }
    return $hooks;
}

/**
 * Adds or removes the recorder on a taxonomy's hooks.
 */
function speedyspec_compat_tax_watch(bool $on, $taxonomy = null): void
{
    foreach (speedyspec_compat_tax_hooks($taxonomy) as $hook)
    {
        if ($on)
        {
            add_filter($hook, 'speedyspec_compat_tax_seen', PHP_INT_MIN, 99);
        }
        else
        {
            remove_filter($hook, 'speedyspec_compat_tax_seen', PHP_INT_MIN);
        }
    }
}

/**
 * Records a `_doing_it_wrong()` notice.
 */
function speedyspec_compat_tax_notice($function, $message, $version): void
{
    $GLOBALS['speedyspec_compat_tax_log'][] = ['notice' => [$function, $message, $version]];
}

/**
 * The log since the last report, emptied.
 *
 * @return list<array<string, mixed>>
 */
function speedyspec_compat_tax_drain(): array
{
    $log = $GLOBALS['speedyspec_compat_tax_log'];
    $GLOBALS['speedyspec_compat_tax_log'] = [];
    return $log;
}

/**
 * Applies a step's context, and returns what undoes it.
 *
 *  Keys: `admin` (an admin screen), `permalinks` (a permalink structure, `/%postname%/`, or `index` for
 *  `/index.php/%postname%/`), `did_init` (`init` counted as fired or not), `category_base`, `tag_base`, and
 *  `post_formats` (the theme supports post formats).
 */
function speedyspec_compat_tax_context(array $context): callable
{
    global $wp_rewrite;
    $undo = [];
    if (!empty($context['admin']))
    {
        $GLOBALS['current_screen'] = new SpeedySpecCompatAdminScreen();
        $undo[] = static function (): void
        {
            unset($GLOBALS['current_screen']);
        };
    }
    $options = [];
    if (isset($context['permalinks']))
    {
        $options['permalink_structure'] = 'index' === $context['permalinks'] ? '/index.php/%postname%/' : '/%postname%/';
    }
    foreach (['category_base', 'tag_base'] as $base)
    {
        if (isset($context[$base]))
        {
            $options[$base] = $context[$base];
        }
    }
    foreach ($options as $name => $value)
    {
        update_option($name, $value);
        $undo[] = static function () use ($name): void
        {
            delete_option($name);
        };
    }
    if ($options !== [])
    {
        $wp_rewrite->init();
        $undo[] = static function (): void
        {
            $GLOBALS['wp_rewrite']->init();
        };
    }
    if (array_key_exists('did_init', $context))
    {
        $had = $GLOBALS['wp_actions']['init'] ?? null;
        if ($context['did_init'])
        {
            $GLOBALS['wp_actions']['init'] = 1;
        }
        else
        {
            unset($GLOBALS['wp_actions']['init']);
        }
        $undo[] = static function () use ($had): void
        {
            if (null === $had)
            {
                unset($GLOBALS['wp_actions']['init']);
            }
            else
            {
                $GLOBALS['wp_actions']['init'] = $had;
            }
        };
    }
    if (!empty($context['post_formats']))
    {
        $GLOBALS['_wp_theme_features']['post-formats'] = true;
        $undo[] = static function (): void
        {
            unset($GLOBALS['_wp_theme_features']['post-formats']);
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
 * Runs `$work` in a step's context, and reports its answer with the registry's state after it.
 *
 * @return array<string, mixed>
 */
function speedyspec_compat_tax_report(array $context, callable $work, $name = null): array
{
    global $wp_taxonomies, $wp, $wp_rewrite;
    $undo = speedyspec_compat_tax_context($context);
    speedyspec_compat_tax_watch(true, $name);
    try
    {
        $result = $work();
    }
    finally
    {
        speedyspec_compat_tax_watch(false, $name);
        $report = speedyspec_compat_tax_state($name);
        $undo();
    }
    return array_merge(['result' => speedyspec_compat_tax_value($result)], $report);
}

/**
 * The registry's state: its keys, a taxonomy's object, query vars, permastruct and rewrite tags, its default-term
 *  option, and the hooks and notices since the last report.
 *
 * @return array<string, mixed>
 */
function speedyspec_compat_tax_state($name = null): array
{
    global $wp_taxonomies, $wp, $wp_rewrite;
    $state = ['keys' => is_array($wp_taxonomies) ? array_keys($wp_taxonomies) : speedyspec_compat_plain($wp_taxonomies)];
    if (null !== $name && is_scalar($name))
    {
        // The key PHP stores the name under (a float truncated), without the engine's deprecation.
        $name = is_float($name) ? (int) $name : $name;
        $state['stored'] = isset($wp_taxonomies[$name]) ? speedyspec_compat_plain(get_object_vars($wp_taxonomies[$name])) : null;
        $state['permastruct'] = speedyspec_compat_plain($wp_rewrite->extra_permastructs[$name] ?? null);
        // A name that is not UTF-8 would make wpdb load l10n.php early (its invalid-text check): not read.
        $state['default_term_option'] = mb_check_encoding((string) $name, 'UTF-8')
            ? get_option('default_term_' . $name, null)
            : null;
    }
    $state['query_vars'] = $wp->public_query_vars;
    $state['tags'] = [$wp_rewrite->rewritecode, $wp_rewrite->rewritereplace, $wp_rewrite->queryreplace];
    $state['log'] = speedyspec_compat_tax_drain();
    return $state;
}

/**
 * A result as plain data: a `WP_Error` as its code and message, an object as its class and properties.
 */
function speedyspec_compat_tax_value($value)
{
    if ($value instanceof WP_Error)
    {
        return ['WP_Error' => [$value->get_error_code(), $value->get_error_message()]];
    }
    return speedyspec_compat_plain($value);
}

/**
 * `register_taxonomy()` in a context.
 */
function compat_tax_register($taxonomy, $object_type, $args = array(), array $context = []): array
{
    return speedyspec_compat_tax_report($context, static fn () => register_taxonomy($taxonomy, $object_type, $args), $taxonomy);
}

/**
 * `register_taxonomy()` given its args as an object (`wp_parse_args()` takes `get_object_vars()`).
 */
function compat_tax_register_object($taxonomy, $object_type, array $args, array $context = []): array
{
    return compat_tax_register($taxonomy, $object_type, (object) $args, $context);
}

/**
 * `unregister_taxonomy()` in a context.
 */
function compat_tax_unregister($taxonomy, array $context = []): array
{
    return speedyspec_compat_tax_report($context, static fn () => unregister_taxonomy($taxonomy), $taxonomy);
}

/**
 * `register_taxonomy_for_object_type()` (`add`) or `unregister_taxonomy_for_object_type()` (`remove`).
 */
function compat_tax_for_object_type(string $op, $taxonomy, $object_type): array
{
    $work = 'add' === $op
        ? static fn () => register_taxonomy_for_object_type($taxonomy, $object_type)
        : static fn () => unregister_taxonomy_for_object_type($taxonomy, $object_type);
    return speedyspec_compat_tax_report([], $work, $taxonomy);
}

/**
 * `get_taxonomies()`, with whether each object it answers is the registry's own.
 */
function compat_tax_list($args = array(), $output = 'names', $operator = 'and'): array
{
    global $wp_taxonomies;
    $found = get_taxonomies($args, $output, $operator);
    $same = [];
    foreach ($found as $key => $value)
    {
        $same[$key] = is_object($value) ? ($value === ($wp_taxonomies[$key] ?? null)) : null;
    }
    return ['result' => is_array($found) ? (('names' === $output) ? $found : array_keys($found)) : $found, 'same' => $same];
}

/**
 * `get_object_taxonomies()`. `$object` may be a type, a list of types, `['post' => $type]` (a `WP_Post` of that
 *  type) or `['attachment' => $mime]` (an attachment post).
 */
function compat_tax_object($object, $output = 'names'): array
{
    if (is_array($object) && isset($object['post']))
    {
        $object = new WP_Post((object) ['ID' => 0, 'post_type' => $object['post'], 'filter' => 'raw']);
    }
    elseif (is_array($object) && isset($object['attachment']))
    {
        $object = new WP_Post((object) ['ID' => 0, 'post_type' => 'attachment', 'post_mime_type' => $object['attachment'], 'filter' => 'raw']);
    }
    $found = get_object_taxonomies($object, $output);
    return ['result' => 'names' === $output ? $found : array_keys((array) $found)];
}

/**
 * `get_taxonomy()`: the object's properties, or what it answers.
 */
function compat_tax_get($taxonomy)
{
    $found = get_taxonomy($taxonomy);
    return is_object($found) ? speedyspec_compat_plain(get_object_vars($found)) : $found;
}

/**
 * `taxonomy_exists()`.
 */
function compat_tax_exists($taxonomy)
{
    return taxonomy_exists($taxonomy);
}

/**
 * `is_taxonomy_hierarchical()`.
 */
function compat_tax_hierarchical($taxonomy)
{
    return is_taxonomy_hierarchical($taxonomy);
}

/**
 * `is_taxonomy_viewable()`, given a name, or `['object' => $name]` for the registered object.
 */
function compat_tax_viewable($taxonomy)
{
    if (is_array($taxonomy) && isset($taxonomy['object']))
    {
        $taxonomy = get_taxonomy($taxonomy['object']);
    }
    return is_taxonomy_viewable($taxonomy);
}

/**
 * `get_taxonomy_labels()` of an object built from `$vars`, and that object afterwards.
 */
function compat_tax_labels(array $vars): array
{
    $tax = (object) $vars;
    speedyspec_compat_tax_watch(true, $vars['name'] ?? null);
    $labels = get_taxonomy_labels($tax);
    speedyspec_compat_tax_watch(false, $vars['name'] ?? null);
    return ['labels' => speedyspec_compat_plain($labels), 'argument' => speedyspec_compat_plain(get_object_vars($tax)), 'log' => speedyspec_compat_tax_drain()];
}

/**
 * `create_initial_taxonomies()` in a context, and the eight built-in objects after it.
 */
function compat_tax_initial(array $context = []): array
{
    global $wp_taxonomies;
    $report = speedyspec_compat_tax_report($context, static fn () => create_initial_taxonomies());
    $report['objects'] = [];
    foreach ((array) $wp_taxonomies as $key => $object)
    {
        $report['objects'][$key] = speedyspec_compat_plain(get_object_vars($object));
    }
    return $report;
}

/**
 * `WP_Taxonomy::get_default_labels()`, from a reset cache.
 */
function compat_tax_default_labels(): array
{
    WP_Taxonomy::reset_default_labels();
    return WP_Taxonomy::get_default_labels();
}

/**
 * Changes a property of a registered taxonomy, as a plugin does after registering it.
 */
function compat_tax_mutate($taxonomy, string $property, $value): bool
{
    $GLOBALS['wp_taxonomies'][$taxonomy]->$property = $value;
    return true;
}

/**
 * Appends a type to a registered taxonomy's `object_type`, as a plugin does.
 */
function compat_tax_append_type($taxonomy, $type): bool
{
    $GLOBALS['wp_taxonomies'][$taxonomy]->object_type[] = $type;
    return true;
}

/**
 * Changes a registered taxonomy's label, as a plugin does (`$tax->labels->name = …`).
 */
function compat_tax_relabel($taxonomy, string $label): bool
{
    $GLOBALS['wp_taxonomies'][$taxonomy]->labels->name = $label;
    return true;
}

/**
 * `do_action( 'change_locale', $locale )` with create_initial_taxonomies() hooked as default-filters.php hooks it,
 *  and the built-in objects after it.
 */
function compat_tax_change_locale(string $locale): array
{
    global $wp_taxonomies;
    add_action('change_locale', 'create_initial_taxonomies');
    speedyspec_compat_tax_watch(true);
    do_action('change_locale', $locale);
    speedyspec_compat_tax_watch(false);
    remove_action('change_locale', 'create_initial_taxonomies');
    $objects = [];
    foreach ((array) $wp_taxonomies as $key => $object)
    {
        $objects[$key] = speedyspec_compat_plain(get_object_vars($object));
    }
    return ['objects' => $objects, 'log' => speedyspec_compat_tax_drain()];
}

/**
 * Registers the `book` post type, which the object-type scenarios attach taxonomies to.
 */
function compat_tax_book(): bool
{
    register_post_type('book', ['public' => true, 'rewrite' => false, 'query_var' => false]);
    speedyspec_compat_tax_drain();
    return true;
}

// The filters the scenarios add, by name.

/**
 * Makes every taxonomy hierarchical (`register_taxonomy_args`).
 */
function speedyspec_compat_tax_args_hierarchical($args, $taxonomy, $object_type): array
{
    $args['hierarchical'] = true;
    $args['added_by_filter'] = $taxonomy . ':' . implode(',', $object_type);
    return $args;
}

/**
 * Makes the `genre` taxonomy private (`register_genre_taxonomy_args`).
 */
function speedyspec_compat_tax_args_private($args): array
{
    $args['public'] = false;
    return $args;
}

/**
 * Answers labels as a partial array (`taxonomy_labels_genre`).
 */
function speedyspec_compat_tax_labels_partial($labels): array
{
    return ['name' => 'Kinds', 'extra_label' => 'Extra'];
}

/**
 * Answers labels as an object with one change (`taxonomy_labels_genre`).
 */
function speedyspec_compat_tax_labels_object($labels): stdClass
{
    $labels->singular_name = 'Kind';
    return $labels;
}

/**
 * Answers a scalar for the labels (`taxonomy_labels_genre`).
 */
function speedyspec_compat_tax_labels_scalar($labels): string
{
    return 'nope';
}

/**
 * Answers the post format rewrite base (`post_format_rewrite_base`).
 */
function speedyspec_compat_tax_format_base($base): string
{
    return 'kind';
}

/**
 * Answers no post format rewrite base (`post_format_rewrite_base`).
 */
function speedyspec_compat_tax_no_format_base($base): string
{
    return '';
}

/**
 * Throws from a filter, so the scenarios see what a throwing callback leaves.
 */
function speedyspec_compat_tax_throw($value)
{
    throw new RuntimeException('thrown by a taxonomy hook');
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
if (SPEEDYSPEC_COMPAT_MULTISITE)
{
    require ABSPATH . WPINC . '/class-wp-network.php';
    require ABSPATH . WPINC . '/class-wp-site.php';
    require ABSPATH . WPINC . '/ms-network.php';
    require ABSPATH . WPINC . '/ms-site.php';
    require ABSPATH . WPINC . '/ms-blogs.php';
    require ABSPATH . WPINC . '/ms-functions.php';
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


/**
 * The tables the scenarios use, by name: their `CREATE TABLE` statements (wp-admin/includes/schema.php's).
 *
 * @return array<string, string>
 */
function speedyspec_compat_taxonomy_registry_tables(): array
{
    $charset = 'DEFAULT CHARSET=utf8mb4 COLLATE=utf8mb4_unicode_520_ci';
    return [
        'wp_options' => "CREATE TABLE IF NOT EXISTS wp_options (option_id bigint(20) unsigned NOT NULL auto_increment, "
            . "option_name varchar(191) NOT NULL default '', option_value longtext NOT NULL, "
            . "autoload varchar(20) NOT NULL default 'yes', PRIMARY KEY (option_id), "
            . "UNIQUE KEY option_name (option_name), KEY autoload (autoload)) $charset",
        'wp_terms' => "CREATE TABLE IF NOT EXISTS wp_terms (term_id bigint(20) unsigned NOT NULL auto_increment, "
            . "name varchar(200) NOT NULL default '', slug varchar(200) NOT NULL default '', "
            . "term_group bigint(10) NOT NULL default 0, PRIMARY KEY (term_id), KEY slug (slug(191)), "
            . "KEY name (name(191))) $charset",
        'wp_term_taxonomy' => "CREATE TABLE IF NOT EXISTS wp_term_taxonomy "
            . "(term_taxonomy_id bigint(20) unsigned NOT NULL auto_increment, "
            . "term_id bigint(20) unsigned NOT NULL default 0, taxonomy varchar(32) NOT NULL default '', "
            . "description longtext NOT NULL, parent bigint(20) unsigned NOT NULL default 0, "
            . "count bigint(20) NOT NULL default 0, PRIMARY KEY (term_taxonomy_id), "
            . "UNIQUE KEY term_id_taxonomy (term_id,taxonomy), KEY taxonomy (taxonomy)) $charset",
        'wp_term_relationships' => "CREATE TABLE IF NOT EXISTS wp_term_relationships "
            . "(object_id bigint(20) unsigned NOT NULL default 0, "
            . "term_taxonomy_id bigint(20) unsigned NOT NULL default 0, term_order int(11) NOT NULL default 0, "
            . "PRIMARY KEY (object_id,term_taxonomy_id), KEY term_taxonomy_id (term_taxonomy_id)) $charset",
        'wp_termmeta' => "CREATE TABLE IF NOT EXISTS wp_termmeta (meta_id bigint(20) unsigned NOT NULL auto_increment, "
            . "term_id bigint(20) unsigned NOT NULL default '0', meta_key varchar(255) default NULL, "
            . "meta_value longtext, PRIMARY KEY (meta_id), KEY term_id (term_id), "
            . "KEY meta_key (meta_key(191))) $charset",
    ];
}

foreach (speedyspec_compat_taxonomy_registry_tables() as $speedyspec_table)
{
    $GLOBALS['wpdb']->query($speedyspec_table);
}

add_filter('wp_die_handler', static fn () => 'speedyspec_compat_wp_die');
// default-filters.php's filters register_taxonomy()'s default term reaches through wp_insert_term().
add_filter('sanitize_title', 'sanitize_title_with_dashes', 10, 3);
add_filter('pre_term_slug', 'sanitize_title');
// The core post types register_taxonomy_for_object_type() checks.
create_initial_post_types();
// wp_load_translations_early() loads l10n.php once unless init has fired: run it now with init counted, so a later
// call (wpdb's invalid-text check, sanitize_option()) loads nothing beside the stubs above.
$GLOBALS['wp_actions']['init'] = 1;
wp_load_translations_early();
unset($GLOBALS['wp_actions']['init']);

/**
 * Prepares each scenario: empty tables and cache, an empty registry, a fresh `$wp` and `$wp_rewrite`, no
 *  permalink structure, `init` not yet fired, and the hook and notice recorders.
 */
function speedyspec_compat_area_setup(): void
{
    global $wpdb;
    foreach (array_keys(speedyspec_compat_taxonomy_registry_tables()) as $table)
    {
        $wpdb->query("TRUNCATE TABLE $table");
    }
    wp_cache_flush();
    unset($GLOBALS['wp_actions']['init'], $GLOBALS['current_screen'], $GLOBALS['_wp_theme_features']['post-formats']);
    // default-filters.php's registration of the built-in taxonomies, which a native area adds itself: the
    // scenarios register what they need, so both sides start from an empty registry.
    remove_action('init', 'create_initial_taxonomies', 0);
    remove_action('change_locale', 'create_initial_taxonomies');
    $GLOBALS['wp_taxonomies'] = array();
    WP_Taxonomy::reset_default_labels();
    $GLOBALS['wp'] = new WP();
    $GLOBALS['wp_rewrite'] = new WP_Rewrite();
    remove_action('doing_it_wrong_run', 'speedyspec_compat_tax_notice');
    add_action('doing_it_wrong_run', 'speedyspec_compat_tax_notice', 10, 3);
    $GLOBALS['speedyspec_compat_tax_log'] = [];
    SpeedySpecCompat::$report_globals = false;
    SpeedySpecCompat::$exact_bytes = true;
}
