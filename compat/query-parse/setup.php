<?php

declare(strict_types=1);

/**
 * Sets up the query-parse scenarios the same way on both sides: WordPress's own `WP_Query` and the functions its
 *  parsing calls, the same tables and seed, and the state each step reports.
 *
 *  `SPEEDYSPEC_COMPAT_WP_ROOT` is the release to load from and `SPEEDYSPEC_COMPAT_PORT` whether the native port is
 *  loaded. Both sides load stock `post.php`, `class-wp-post*.php`, the taxonomy files, `user.php`, `pluggable.php`,
 *  `capabilities.php`, `class-wp-user.php`, `class-wp-roles.php`, `formatting.php` and `functions.php`, and stock
 *  `class-wp-query.php` and `query.php` unless the port has declared `WP_Query` and `have_posts()` (then its own
 *  are used); `post.php` must not still declare `get_posts()` when the port does (the prepared release strips it).
 *  The port's side skips the hooks, the object cache and `wpdb` (they are native). Each step reaches `WP_Query`'s methods through {@link compat_query_call()}, a plain method call on
 *  both sides: stock WordPress's class when recording, the class the port declares when replaying.
 *
 *  Both need MySQL, through `SPEEDYSPEC_TEST_MYSQL_URL`, on a database of the area's own
 *  (`<database>_query_parse`): the seed empties every table it creates.
 *
 *  The seed, by fixed ID (Task 3's `tests/support/site.rs` mirrors these):
 *
 *  - Terms (a `term_taxonomy_id` equals its `term_id`): 1 `uncategorized` and 5 `cat-a` (category); 6 `tag-a`
 *    (post_tag); 7 `tax-slug2` (`testtax`); 8 `parent` and 9 `child` (`wptests_tax`, 9 under 8); 10 `noqv-term`
 *    (`noqv`).
 *  - Posts: 1 post `hello-world`; 2 page `about`; 3 page `team` (child of 2); 10 page `front`; 11 page `blog`;
 *    12 page `privacy-policy`; 13 attachment `photo`; 14 post `photo`; 15 post `2-clash`; 16 `book` `about`.
 *    Post N is dated 2026-01-NN 10:00:00.
 *  - Users: 1 `compat` (administrator), 2 `user-a` (author), 3 login `clash` with nicename `2-clash` (author).
 *  - Taxonomies: WordPress's own (`create_initial_taxonomies()` before `init`, then the permalinked rewrite of
 *    category, post_tag and post_format); `testtax` (public, a query var, not hierarchical); `wptests_tax`
 *    (hierarchical, query var `wptests_tax`, `rewrite['hierarchical']`); `noqv` (`query_var => false`).
 *  - Post types: WordPress's own; `book` (public, `has_archive`); `nobook` (public, no archive).
 *
 *  Each step reports the query's state as plain data (objects as their class and properties, never an object ID),
 *  as a diff from a fresh `new WP_Query()` and from fill_query_vars()'s defaults (compat_query_diff() and
 *  compat_query_vars_diff() say how to rebuild the full state; the `defaults` scenario records both baselines), the
 *  hooks the named recorders saw, and the notices and PHP errors raised.
 *
 *  Hooks the scenarios add are the named functions below, never closures.
 */

if (!defined('SPEEDYSPEC_COMPAT_MULTISITE'))
{
    define('SPEEDYSPEC_COMPAT_MULTISITE', false);
}

$speedyspec_url = getenv('SPEEDYSPEC_TEST_MYSQL_URL');
if (!$speedyspec_url)
{
    throw new RuntimeException('the query-parse compatibility scenarios need MySQL: set SPEEDYSPEC_TEST_MYSQL_URL');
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
 * Translates nothing, but runs the filters `translate_with_gettext_context()` runs, so a scenario can translate the
 *  search stopwords (compat_filter_gettext_stopwords()).
 */
function _x($text, $context, $domain = 'default')
{
    $translation = apply_filters('gettext_with_context', $text, $text, $context, $domain);
    return apply_filters("gettext_with_context_{$domain}", $translation, $text, $context, $domain);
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
 * Registers plural strings with a context without translating them, as l10n.php's own does.
 *
 * @return array<int|string, string|null>
 */
function _nx_noop($singular, $plural, $context, $domain = null)
{
    return array(
        0 => $singular,
        1 => $plural,
        2 => $context,
        'singular' => $singular,
        'plural' => $plural,
        'context' => $context,
        'domain' => $domain,
    );
}

/**
 * Starts a step's list of notices, PHP errors and recorded hooks again.
 */
function compat_reset_notices(): void
{
    $GLOBALS['compat_notices'] = array();
    $GLOBALS['compat_php_errors'] = array();
    $GLOBALS['compat_hooks'] = array();
}

/**
 * Records a `_doing_it_wrong()` notice (hooked on `doing_it_wrong_run`).
 */
function compat_record_notice($function_name, $message, $version)
{
    $GLOBALS['compat_notices'][] = array('function' => $function_name, 'message' => $message, 'version' => $version);
}

/**
 * Records a `_deprecated_function()` notice (hooked on `deprecated_function_run`).
 */
function compat_record_deprecated($function_name, $replacement, $version)
{
    $GLOBALS['compat_notices'][] = array(
        'deprecated' => $function_name,
        'replacement' => $replacement,
        'version' => $version,
    );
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
    require_once ABSPATH . WPINC . '/plugin.php';
}
require_once ABSPATH . WPINC . '/load.php';
require_once ABSPATH . WPINC . '/compat-utf8.php';
require_once ABSPATH . WPINC . '/compat.php';
require_once ABSPATH . WPINC . '/utf8.php';
require_once ABSPATH . WPINC . '/class-wp-error.php';
require_once ABSPATH . WPINC . '/formatting.php';
require_once ABSPATH . WPINC . '/functions.php';
require_once ABSPATH . WPINC . '/kses.php';
require_once ABSPATH . WPINC . '/class-wp-list-util.php';
require_once ABSPATH . WPINC . '/option.php';
require_once ABSPATH . WPINC . '/class-wp-meta-query.php';
require_once ABSPATH . WPINC . '/meta.php';
require_once ABSPATH . WPINC . '/class-wp-post.php';
require_once ABSPATH . WPINC . '/class-wp-post-type.php';
// post.php: a port that declares get_posts(), get_children(), get_pages() and wp_get_recent_posts() must be given the
// release its prepare_release() stripped of them; WordPress's own file would redeclare them.
if (function_exists('get_posts')
    && preg_match('/^function get_posts\(/m', (string) file_get_contents(ABSPATH . WPINC . '/post.php')))
{
    throw new LogicException('post.php still declares get_posts(), which the port declares: load the prepared release');
}
require_once ABSPATH . WPINC . '/post.php';
require_once ABSPATH . WPINC . '/class-wp-term.php';
require_once ABSPATH . WPINC . '/class-wp-taxonomy.php';
require_once ABSPATH . WPINC . '/class-wp-term-query.php';
require_once ABSPATH . WPINC . '/class-wp-tax-query.php';
require_once ABSPATH . WPINC . '/taxonomy.php';
require_once ABSPATH . WPINC . '/category.php';
require_once ABSPATH . WPINC . '/class-wp-role.php';
require_once ABSPATH . WPINC . '/class-wp-roles.php';
require_once ABSPATH . WPINC . '/class-wp-user.php';
require_once ABSPATH . WPINC . '/capabilities.php';
require_once ABSPATH . WPINC . '/user.php';
require_once ABSPATH . WPINC . '/pluggable.php';
// A port that declares WP_Query and query.php's functions itself is not given WordPress's.
if (!class_exists('WP_Query', false))
{
    require_once ABSPATH . WPINC . '/class-wp-query.php';
}
if (!function_exists('have_posts'))
{
    require_once ABSPATH . WPINC . '/query.php';
}
// is_comments_popup(), which the conditionals test calls with the other conditional tags.
require_once ABSPATH . WPINC . '/deprecated.php';
if (!SPEEDYSPEC_COMPAT_PORT)
{
    require_once ABSPATH . WPINC . '/class-wp-object-cache.php';
    require_once ABSPATH . WPINC . '/cache.php';
    require_once ABSPATH . WPINC . '/class-wpdb.php';
    $GLOBALS['wpdb'] = new wpdb(DB_USER, DB_PASSWORD, DB_NAME, DB_HOST);
}
// wp_cache_get_salted() and friends, which get_page_by_path() uses, as wp-settings.php loads them.
require_once ABSPATH . WPINC . '/cache-compat.php';
$GLOBALS['wpdb']->set_prefix('wp_');
wp_cache_init();
// wp_start_object_cache()'s global groups.
wp_cache_add_global_groups(
    ['blog-details', 'blog-id-cache', 'blog-lookup', 'blog_meta', 'global-posts', 'image_editor', 'networks',
        'network-queries', 'sites', 'site-details', 'site-options', 'site-queries', 'site-transient', 'theme_files',
        'translation_files', 'rss', 'users', 'user-queries', 'user_meta', 'useremail', 'userlogins', 'userslugs']
);

/**
 * The tables the seed creates and empties, by name: their `CREATE TABLE` statements (wp-admin/includes/schema.php's).
 *
 * @return array<string, string>
 */
function compat_query_tables(): array
{
    $charset = 'DEFAULT CHARSET=utf8mb4 COLLATE=utf8mb4_unicode_520_ci';
    $meta = static fn (string $table, string $id, string $object): string =>
        "CREATE TABLE IF NOT EXISTS $table ($id bigint(20) unsigned NOT NULL auto_increment, "
        . "$object bigint(20) unsigned NOT NULL default '0', meta_key varchar(255) default NULL, meta_value longtext, "
        . "PRIMARY KEY ($id), KEY $object ($object), KEY meta_key (meta_key(191))) $charset";
    return [
        'wp_posts' => "CREATE TABLE IF NOT EXISTS wp_posts (ID bigint(20) unsigned NOT NULL auto_increment, "
            . "post_author bigint(20) unsigned NOT NULL default '0', "
            . "post_date datetime NOT NULL default '0000-00-00 00:00:00', "
            . "post_date_gmt datetime NOT NULL default '0000-00-00 00:00:00', post_content longtext NOT NULL, "
            . "post_title text NOT NULL, post_excerpt text NOT NULL, post_status varchar(20) NOT NULL default 'publish', "
            . "comment_status varchar(20) NOT NULL default 'open', ping_status varchar(20) NOT NULL default 'open', "
            . "post_password varchar(255) NOT NULL default '', post_name varchar(200) NOT NULL default '', "
            . "to_ping text NOT NULL, pinged text NOT NULL, "
            . "post_modified datetime NOT NULL default '0000-00-00 00:00:00', "
            . "post_modified_gmt datetime NOT NULL default '0000-00-00 00:00:00', post_content_filtered longtext NOT NULL, "
            . "post_parent bigint(20) unsigned NOT NULL default '0', guid varchar(255) NOT NULL default '', "
            . "menu_order int(11) NOT NULL default '0', post_type varchar(20) NOT NULL default 'post', "
            . "post_mime_type varchar(100) NOT NULL default '', comment_count bigint(20) NOT NULL default '0', "
            . "PRIMARY KEY (ID), KEY post_name (post_name(191)), "
            . "KEY type_status_date (post_type,post_status,post_date,ID), KEY post_parent (post_parent), "
            . "KEY post_author (post_author)) $charset",
        'wp_postmeta' => $meta('wp_postmeta', 'meta_id', 'post_id'),
        'wp_usermeta' => $meta('wp_usermeta', 'umeta_id', 'user_id'),
        'wp_users' => "CREATE TABLE IF NOT EXISTS wp_users (ID bigint(20) unsigned NOT NULL auto_increment, "
            . "user_login varchar(60) NOT NULL default '', user_pass varchar(255) NOT NULL default '', "
            . "user_nicename varchar(50) NOT NULL default '', user_email varchar(100) NOT NULL default '', "
            . "user_url varchar(100) NOT NULL default '', "
            . "user_registered datetime NOT NULL default '0000-00-00 00:00:00', "
            . "user_activation_key varchar(255) NOT NULL default '', user_status int(11) NOT NULL default '0', "
            . "display_name varchar(250) NOT NULL default '', PRIMARY KEY (ID)) $charset",
        'wp_options' => "CREATE TABLE IF NOT EXISTS wp_options (option_id bigint(20) unsigned NOT NULL auto_increment, "
            . "option_name varchar(191) NOT NULL default '', option_value longtext NOT NULL, "
            . "autoload varchar(20) NOT NULL default 'yes', PRIMARY KEY (option_id), "
            . "UNIQUE KEY option_name (option_name), KEY autoload (autoload)) $charset",
        'wp_terms' => "CREATE TABLE IF NOT EXISTS wp_terms (term_id bigint(20) unsigned NOT NULL auto_increment, "
            . "name varchar(200) NOT NULL default '', slug varchar(200) NOT NULL default '', "
            . "term_group bigint(10) NOT NULL default 0, PRIMARY KEY (term_id)) $charset",
        'wp_term_taxonomy' => "CREATE TABLE IF NOT EXISTS wp_term_taxonomy "
            . "(term_taxonomy_id bigint(20) unsigned NOT NULL auto_increment, "
            . "term_id bigint(20) unsigned NOT NULL default 0, taxonomy varchar(32) NOT NULL default '', "
            . "description longtext NOT NULL, parent bigint(20) unsigned NOT NULL default 0, "
            . "count bigint(20) NOT NULL default 0, PRIMARY KEY (term_taxonomy_id), "
            . "UNIQUE KEY term_id_taxonomy (term_id,taxonomy)) $charset",
        'wp_term_relationships' => "CREATE TABLE IF NOT EXISTS wp_term_relationships "
            . "(object_id bigint(20) unsigned NOT NULL default 0, "
            . "term_taxonomy_id bigint(20) unsigned NOT NULL default 0, term_order int(11) NOT NULL default 0, "
            . "PRIMARY KEY (object_id,term_taxonomy_id)) $charset",
        'wp_termmeta' => $meta('wp_termmeta', 'meta_id', 'term_id'),
        'wp_comments' => "CREATE TABLE IF NOT EXISTS wp_comments (comment_ID bigint(20) unsigned NOT NULL auto_increment, "
            . "comment_post_ID bigint(20) unsigned NOT NULL default '0', comment_author tinytext NOT NULL, "
            . "comment_author_email varchar(100) NOT NULL default '', comment_author_url varchar(200) NOT NULL default '', "
            . "comment_author_IP varchar(100) NOT NULL default '', "
            . "comment_date datetime NOT NULL default '0000-00-00 00:00:00', "
            . "comment_date_gmt datetime NOT NULL default '0000-00-00 00:00:00', comment_content text NOT NULL, "
            . "comment_karma int(11) NOT NULL default '0', comment_approved varchar(20) NOT NULL default '1', "
            . "comment_agent varchar(255) NOT NULL default '', comment_type varchar(20) NOT NULL default 'comment', "
            . "comment_parent bigint(20) unsigned NOT NULL default '0', user_id bigint(20) unsigned NOT NULL default '0', "
            . "PRIMARY KEY (comment_ID)) $charset",
        'wp_commentmeta' => $meta('wp_commentmeta', 'meta_id', 'comment_id'),
    ];
}

/**
 * A seeded post row: the type, name and parent, with the rest defaulted from the ID.
 *
 * @return array<string, int|string>
 */
function compat_query_post_row(int $id, string $type, string $name, int $parent, array $more = []): array
{
    $day = sprintf('%02d', $id);
    return array_merge([
        'ID' => $id,
        'post_author' => 1,
        'post_date' => "2026-01-$day 10:00:00",
        'post_date_gmt' => "2026-01-$day 08:00:00",
        'post_content' => "Content $id",
        'post_title' => "Title $id",
        'post_excerpt' => '',
        'post_status' => 'attachment' === $type ? 'inherit' : 'publish',
        'post_name' => $name,
        'to_ping' => '',
        'pinged' => '',
        'post_modified' => "2026-02-$day 10:00:00",
        'post_modified_gmt' => "2026-02-$day 08:00:00",
        'post_content_filtered' => '',
        'post_parent' => $parent,
        'guid' => "http://example.org/?p=$id",
        'post_type' => $type,
    ], $more);
}

/**
 * Creates the tables if needed, empties them, and seeds the posts, users, terms and roles the scenarios read, all
 *  with explicit IDs.
 */
function compat_query_seed(): void
{
    global $wpdb;
    $wpdb->suppress_errors(true);
    foreach (compat_query_tables() as $table => $create)
    {
        $wpdb->query($create);
        $wpdb->query("TRUNCATE TABLE $table");
    }
    foreach ([
        compat_query_post_row(1, 'post', 'hello-world', 0, ['post_title' => 'Hello world']),
        compat_query_post_row(2, 'page', 'about', 0, ['post_title' => 'About']),
        compat_query_post_row(3, 'page', 'team', 2, ['post_title' => 'Team']),
        compat_query_post_row(10, 'page', 'front', 0, ['post_title' => 'Front']),
        compat_query_post_row(11, 'page', 'blog', 0, ['post_title' => 'Blog']),
        compat_query_post_row(12, 'page', 'privacy-policy', 0, ['post_title' => 'Privacy Policy']),
        compat_query_post_row(13, 'attachment', 'photo', 0, ['post_title' => 'photo', 'post_mime_type' => 'image/jpeg']),
        compat_query_post_row(14, 'post', 'photo', 0, ['post_title' => 'photo']),
        compat_query_post_row(15, 'post', '2-clash', 0, ['post_title' => '2 clash']),
        compat_query_post_row(16, 'book', 'about', 0, ['post_title' => 'About the book']),
    ] as $row)
    {
        $wpdb->insert('wp_posts', $row);
    }
    foreach ([
        1 => ['compat', 'compat', 'administrator'],
        2 => ['user-a', 'user-a', 'author'],
        3 => ['clash', '2-clash', 'author'],
    ] as $id => [$login, $nicename, $role])
    {
        $wpdb->insert('wp_users', [
            'ID' => $id, 'user_login' => $login, 'user_pass' => '', 'user_nicename' => $nicename,
            'user_email' => "$login@example.org", 'user_registered' => '2026-01-01 00:00:00',
            'display_name' => ucfirst($login),
        ]);
        $wpdb->insert('wp_usermeta', [
            'user_id' => $id, 'meta_key' => 'wp_capabilities', 'meta_value' => serialize([$role => true]),
        ]);
    }
    $wpdb->insert('wp_options', [
        'option_name' => 'wp_user_roles',
        'autoload' => 'on',
        'option_value' => serialize([
            'administrator' => ['name' => 'Administrator', 'capabilities' => [
                'read' => true, 'edit_posts' => true, 'edit_others_posts' => true, 'publish_posts' => true,
                'read_private_posts' => true, 'edit_pages' => true, 'read_private_pages' => true,
                'manage_options' => true,
            ]],
            'author' => ['name' => 'Author', 'capabilities' => [
                'read' => true, 'edit_posts' => true, 'edit_published_posts' => true, 'publish_posts' => true,
            ]],
        ]),
    ]);
    foreach ([
        1 => ['Uncategorized', 'uncategorized', 'category', 0],
        5 => ['Cat A', 'cat-a', 'category', 0],
        6 => ['Tag A', 'tag-a', 'post_tag', 0],
        7 => ['Tax Slug 2', 'tax-slug2', 'testtax', 0],
        8 => ['Parent', 'parent', 'wptests_tax', 0],
        9 => ['Child', 'child', 'wptests_tax', 8],
        10 => ['No query var', 'noqv-term', 'noqv', 0],
    ] as $id => [$name, $slug, $taxonomy, $parent])
    {
        $wpdb->insert('wp_terms', ['term_id' => $id, 'name' => $name, 'slug' => $slug]);
        $wpdb->insert('wp_term_taxonomy', [
            'term_taxonomy_id' => $id, 'term_id' => $id, 'taxonomy' => $taxonomy, 'description' => "About $slug",
            'parent' => $parent, 'count' => 1,
        ]);
    }
    foreach ([[1, 1], [1, 5], [1, 6], [1, 7], [1, 9], [14, 5]] as [$object, $term])
    {
        $wpdb->insert('wp_term_relationships', ['object_id' => $object, 'term_taxonomy_id' => $term]);
    }
    $wpdb->suppress_errors(false);
}

if (!function_exists('current_theme_supports'))
{
    /**
     * Supports no theme feature: theme.php is not loaded (create_initial_taxonomies() asks about post formats).
     */
    function current_theme_supports($feature, ...$args)
    {
        return false;
    }
}

// The seed runs before WordPress registers anything, as an installed site's tables exist before the request.
compat_query_seed();

// Before `init`, as wp-settings.php orders it, so the core taxonomies are registered without $wp_rewrite.
create_initial_taxonomies();
// The rewrite a permalinked site gives the core taxonomies (WP_Taxonomy::set_props() with a permalink structure),
// which parse_tax_query() reads for `rewrite['hierarchical']`.
foreach ([
    'category' => ['slug' => 'category', 'with_front' => true, 'hierarchical' => true, 'ep_mask' => 512],
    'post_tag' => ['slug' => 'tag', 'with_front' => true, 'hierarchical' => false, 'ep_mask' => 1024],
    'post_format' => ['slug' => 'type', 'with_front' => true, 'hierarchical' => false, 'ep_mask' => 0],
] as $speedyspec_taxonomy => $speedyspec_rewrite)
{
    $GLOBALS['wp_taxonomies'][$speedyspec_taxonomy]->rewrite = $speedyspec_rewrite;
}
register_taxonomy('testtax', 'post', ['public' => true]);
register_taxonomy('wptests_tax', 'post', [
    'hierarchical' => true,
    'query_var' => 'wptests_tax',
    'rewrite' => ['hierarchical' => true],
    'public' => true,
]);
register_taxonomy('noqv', 'post', ['public' => true, 'query_var' => false]);

// `init` has run, so `wp_load_translations_early()` (called by wpdb on invalid text) loads no l10n.php beside the
// stubs above.
do_action('init');
// default-filters.php's one filter sanitize_title_for_query() depends on.
add_filter('sanitize_title', 'sanitize_title_with_dashes', 10, 3);
create_initial_post_types();
register_post_type('book', ['public' => true, 'has_archive' => true, 'rewrite' => false]);
register_post_type('nobook', ['public' => true, 'has_archive' => false, 'rewrite' => false]);
add_action('doing_it_wrong_run', 'compat_record_notice', 10, 3);
add_action('deprecated_function_run', 'compat_record_deprecated', 10, 3);
set_error_handler('compat_record_php_error');
compat_reset_notices();

/**
 * A screen for `is_admin()`, which reads `$GLOBALS['current_screen']->in_admin()` (WP_Screen's, without wp-admin).
 */
final class Compat_Screen
{
    public function __construct(public bool $admin)
    {
    }

    public function in_admin($admin = null): bool
    {
        return $this->admin;
    }
}

/**
 * An object with `__toString()`, for the odd values a query var may hold.
 */
final class Compat_Stringable
{
    public function __construct(public string $text)
    {
    }

    public function __toString(): string
    {
        return $this->text;
    }
}

/**
 * The scenario JSON's markers as PHP values: `{"compat_object": fields}` a `stdClass`, `{"compat_stringable": text}`
 *  a {@link Compat_Stringable}, `{"compat_array_object": entries}` an `ArrayObject`, anywhere in an array.
 *
 * @return mixed
 */
function compat_value($value)
{
    if (!is_array($value))
    {
        return $value;
    }
    if (1 === count($value) && array_key_exists('compat_object', $value))
    {
        return (object) compat_value($value['compat_object']);
    }
    if (1 === count($value) && array_key_exists('compat_stringable', $value))
    {
        return new Compat_Stringable((string) $value['compat_stringable']);
    }
    if (1 === count($value) && array_key_exists('compat_array_object', $value))
    {
        return new ArrayObject(compat_value($value['compat_array_object']));
    }
    $out = array();
    foreach ($value as $key => $item)
    {
        $out[$key] = compat_value($item);
    }
    return $out;
}

/**
 * A value as plain data the driver can report: an object becomes its class and properties (a `WP_Tax_Query` its
 *  class, `queries`, `relation` and `queried_terms`; an `ArrayObject` its class and entries), never its object ID, and wpdb's placeholder escape in a string
 *  becomes `{placeholder}`.
 *
 * @return mixed
 */
function compat_plain($value, int $depth = 0)
{
    if (is_string($value))
    {
        // The driver reports wpdb's random LIKE escape as `{placeholder}` only in valid UTF-8 text; a latin1 search
        // needs it replaced before the driver turns the string into bytes.
        $placeholder = SpeedySpecCompat::$placeholder;
        return null !== $placeholder && '' !== $placeholder ? str_replace($placeholder, '{placeholder}', $value) : $value;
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
            $out[$key] = compat_plain($item, $depth + 1);
        }
        return $out;
    }
    if ($value instanceof Closure)
    {
        return ['class' => 'Closure'];
    }
    if ($value instanceof WP_Tax_Query)
    {
        return [
            'class' => get_class($value),
            'queries' => compat_plain($value->queries, $depth + 1),
            'relation' => $value->relation,
            'queried_terms' => compat_plain($value->queried_terms, $depth + 1),
        ];
    }
    if ($value instanceof WP_Query)
    {
        // A query inside a reported value (a hook's argument) is reported by its class alone; its state is the step's.
        return ['class' => get_class($value)];
    }
    if ($value instanceof ArrayObject)
    {
        // An ArrayAccess list or query: its entries, which get_object_vars() does not show.
        return ['class' => get_class($value), 'storage' => compat_plain($value->getArrayCopy(), $depth + 1)];
    }
    if (is_object($value))
    {
        return ['class' => get_class($value), 'props' => compat_plain(get_object_vars($value), $depth + 1)];
    }
    return $value;
}

/**
 * The `is_*` flags of a query, as WP_Query declares them (L208-L454).
 *
 * @return array<string, mixed>
 */
function compat_query_flags(WP_Query $q): array
{
    $flags = [];
    foreach (['is_single', 'is_preview', 'is_page', 'is_archive', 'is_date', 'is_year', 'is_month', 'is_day',
        'is_time', 'is_author', 'is_category', 'is_tag', 'is_tax', 'is_search', 'is_feed', 'is_comment_feed',
        'is_trackback', 'is_home', 'is_privacy_policy', 'is_404', 'is_embed', 'is_paged', 'is_admin',
        'is_attachment', 'is_singular', 'is_robots', 'is_favicon', 'is_sitemap', 'is_random', 'is_posts_page',
        'is_post_type_archive'] as $flag)
    {
        $flags[$flag] = $q->$flag;
    }
    return $flags;
}

/**
 * The properties of a fresh `new WP_Query()`, read in WP_Query's scope, as plain data in declaration order: the
 *  baseline a step's `props` differ from. The `defaults` scenario records them in full.
 *
 * @return array<string, mixed>
 */
function compat_query_fresh(): array
{
    static $fresh = null;
    if (null === $fresh)
    {
        $read = Closure::bind(static fn (WP_Query $q): array => get_object_vars($q), null, WP_Query::class);
        $fresh = compat_plain($read(new WP_Query()));
    }
    return $fresh;
}

/**
 * What `fill_query_vars( array() )` answers, as plain data in its order: the baseline a step's `query_vars` differ
 *  from. The `defaults` scenario records it in full.
 *
 * @return array<string, mixed>
 */
function compat_query_fill_defaults(): array
{
    static $defaults = null;
    if (null === $defaults)
    {
        $defaults = compat_plain((new WP_Query())->fill_query_vars(array()));
    }
    return $defaults;
}

/**
 * Records both baselines in full, so a replay can rebuild every step's full state from its diff.
 *
 * @return array<string, mixed>
 */
function compat_query_defaults(): array
{
    return ['props' => compat_query_fresh(), 'fill_query_vars' => compat_query_fill_defaults()];
}

/**
 * `query_vars` as a diff against the fill_query_vars() defaults ({@link compat_query_fill_defaults()}).
 *
 *  A value that is not an array is `{value}`. An array is up to five fields, each left out when empty:
 *  - `leading`: the keys, in order, that come before the defaults' block;
 *  - `changed`: default keys whose value differs (wherever they stand), with the value;
 *  - `added`: keys the defaults lack, with their value, in the array's order;
 *  - `removed`: default keys the array lacks;
 *  - `order`: the array's whole key order, only when the rebuild below would not give it.
 *  Rebuild: the `leading` keys, then the defaults' keys that are neither leading nor removed (in the defaults'
 *  order), then the `added` keys that are not leading (in `added`'s order); each key takes its value from `changed`
 *  or `added`, else the default. With `order`, the keys are put in that order instead.
 *
 * @return array<string, mixed>
 */
function compat_query_vars_diff($query_vars): array
{
    if (!is_array($query_vars))
    {
        return ['value' => compat_plain($query_vars)];
    }
    $defaults = compat_query_fill_defaults();
    $plain = compat_plain($query_vars);
    $changed = [];
    $added = [];
    foreach ($plain as $key => $value)
    {
        if (array_key_exists($key, $defaults))
        {
            if ($defaults[$key] !== $value)
            {
                $changed[$key] = $value;
            }
        }
        else
        {
            $added[$key] = $value;
        }
    }
    $removed = [];
    foreach ($defaults as $key => $value)
    {
        if (!array_key_exists($key, $plain))
        {
            $removed[] = $key;
        }
    }
    $keys = array_keys($plain);
    $leading = null;
    for ($i = 0; $i <= count($keys); $i++)
    {
        $lead = array_slice($keys, 0, $i);
        $order = $lead;
        foreach ($defaults as $key => $value)
        {
            if (!in_array($key, $lead, true) && !in_array($key, $removed, true))
            {
                $order[] = $key;
            }
        }
        foreach ($added as $key => $value)
        {
            if (!in_array($key, $lead, true))
            {
                $order[] = $key;
            }
        }
        if ($order === $keys)
        {
            $leading = $lead;
            break;
        }
    }
    $diff = [];
    foreach (['leading' => $leading ?? [], 'changed' => $changed, 'added' => $added, 'removed' => $removed] as $field => $value)
    {
        if ([] !== $value)
        {
            $diff[$field] = $value;
        }
    }
    if (null === $leading)
    {
        $diff['order'] = $keys;
    }
    return $diff;
}

/**
 * A query's properties as a diff from a fresh `new WP_Query()`, read in WP_Query's scope (so its private and
 *  protected ones too, on a subclass's object as well).
 *
 *  - `props`: each property other than `query_vars` whose value differs from the fresh query's
 *    ({@link compat_query_fresh()}), or which the fresh query lacks (a dynamic property), in the object's order;
 *  - `query_vars`: left out when it is the fresh query's `array()`, else {@link compat_query_vars_diff()};
 *  - `unset`: each declared property the object no longer holds (a fresh query holds them all).
 *  Rebuild: walk the fresh properties in order, skipping those in `unset`; `query_vars` from its diff (or `array()`
 *  when left out); any other from `props` when there, else the fresh value; then the `props` the fresh query lacks,
 *  in their order.
 *
 * @return array<string, mixed>
 */
function compat_query_diff(WP_Query $q): array
{
    $read = Closure::bind(static fn (WP_Query $q): array => get_object_vars($q), null, WP_Query::class);
    $vars = $read($q);
    $fresh = compat_query_fresh();
    $own = $q instanceof Compat_Query_Override ? ['compat_overrides', 'compat_calls'] : [];
    $props = [];
    $diff = [];
    foreach ($vars as $name => $value)
    {
        if (in_array($name, $own, true))
        {
            continue;
        }
        if ('query_vars' === $name)
        {
            if (!array_key_exists($name, $fresh) || $fresh[$name] !== compat_plain($value))
            {
                $diff['query_vars'] = compat_query_vars_diff($value);
            }
            continue;
        }
        $plain = compat_plain($value);
        if (!array_key_exists($name, $fresh) || $fresh[$name] !== $plain)
        {
            $props[$name] = $plain;
        }
    }
    $unset = [];
    foreach ($fresh as $name => $value)
    {
        if (!array_key_exists($name, $vars))
        {
            $unset[] = $name;
        }
    }
    return ['props' => $props] + $diff + ['unset' => $unset];
}

/**
 * A step's report of a query: its class, its properties as a diff from a fresh query ({@link compat_query_diff()}),
 *  the `hooks` the recorders saw, the overridden `calls` on a subclass, and the step's notices and PHP errors.
 *
 * @return array<string, mixed>
 */
function compat_query_state(WP_Query $q): array
{
    $state = ['class' => get_class($q)] + compat_query_diff($q) + ['hooks' => compat_plain($GLOBALS['compat_hooks'])];
    if ($q instanceof Compat_Query_Override)
    {
        $state['calls'] = $q->compat_calls;
    }
    return $state + compat_diagnostics();
}

/**
 * The methods that take the query variables by reference.
 *
 * @return list<string>
 */
function compat_query_by_reference(): array
{
    return ['parse_tax_query', 'parse_search', 'parse_search_order'];
}

/**
 * Calls one of WP_Query's methods on `$q`, the protected ones included, as a plain method call on both sides.
 *
 *  It calls the method through a closure bound to WP_Query, passing a local by reference to a method that takes
 *  the query variables by reference. A by-reference method answers `[ result, query_vars ]`, and any other its
 *  result. Under `SPEEDYSPEC_COMPAT_PORT` the class is the one the port declares, so the call reaches its native
 *  bodies; a method a {@link Compat_Query_Override} overrides runs the override, and its `parent::` call reaches the
 *  declared class's body, as PHP dispatches `$q->method()`.
 *
 * @return mixed
 */
function compat_query_call(WP_Query $q, string $method, array $args)
{
    $by_reference = in_array($method, compat_query_by_reference(), true);
    // The stock-object differential replays (the port's tests only): a native called on stock WordPress's object,
    // as phases 2 and 3 replayed, unless a Compat_Query_Override overrides the method.
    $overridden = $q instanceof Compat_Query_Override && array_key_exists($method, $q->compat_overrides);
    if (defined('SPEEDYSPEC_COMPAT_NATIVE_CALLS') && SPEEDYSPEC_COMPAT_NATIVE_CALLS && !$overridden)
    {
        $native = 'SpeedySpec\\WpQuery\\Native\\query_' . $method;
        if ($by_reference)
        {
            $query_vars = $args[0] ?? null;
            $set = static function &(...$value) use (&$query_vars)
            {
                if ($value)
                {
                    $query_vars = $value[0];
                }
                return $query_vars;
            };
            $result = $native($q, $query_vars, $set);
            return [$result, $query_vars];
        }
        return $native($q, ...$args);
    }
    $call = Closure::bind(
        static function (WP_Query $q, string $method, array $args, bool $by_reference)
        {
            if ($by_reference)
            {
                $query_vars = $args[0] ?? null;
                $result = $q->$method($query_vars);
                return [$result, $query_vars];
            }
            return $q->$method(...$args);
        },
        null,
        WP_Query::class
    );
    return $call($q, $method, $args, $by_reference);
}

/**
 * Sets properties of a query in WP_Query's scope (its private ones included).
 */
function compat_query_props(WP_Query $q, array $props): void
{
    $set = Closure::bind(
        static function (WP_Query $q, array $props): void
        {
            foreach ($props as $name => $value)
            {
                $q->$name = $value;
            }
        },
        null,
        WP_Query::class
    );
    $set($q, $props);
}

/**
 * The options a scenario may set, deleted when not given.
 *
 * @return list<string>
 */
function compat_query_option_names(): array
{
    return ['show_on_front', 'page_on_front', 'page_for_posts', 'wp_page_for_privacy_policy', 'permalink_structure'];
}

/**
 * Sets `show_on_front`, `page_on_front`, `page_for_posts`, `wp_page_for_privacy_policy` and `permalink_structure`
 *  to the values given (through update_option()), deletes those not given, and empties the options cache.
 */
function compat_query_options(array $options): void
{
    foreach (compat_query_option_names() as $name)
    {
        if (array_key_exists($name, $options))
        {
            update_option($name, $options[$name]);
        }
        else
        {
            delete_option($name);
        }
    }
    // Read back from the table, as on any later request: an option is then the string MySQL holds, so
    // parse_query()'s loose comparisons ('11' == 11) meet the values a site really has.
    wp_cache_delete('alloptions', 'options');
    wp_cache_delete('notoptions', 'options');
    foreach (compat_query_option_names() as $name)
    {
        wp_cache_delete($name, 'options');
    }
}

/**
 * The named hook helpers {@link compat_query_reset()} removes, and the hooks they may be on.
 *
 * @return array{0: list<string>, 1: list<string>}
 */
function compat_query_helper_hooks(): array
{
    return [
        ['parse_query', 'parse_tax_query', 'set_404', 'all', 'wp_search_stopwords', 'post_search_columns',
            'wp_query_search_exclusion_prefix', 'wp_parse_str', 'sanitize_key', 'wp_checkdate', 'sanitize_title',
            'gettext_with_context', 'gettext_with_context_default'],
        ['compat_action_record', 'compat_action_tax_include_children', 'compat_action_tax_not_in',
            'compat_action_set_paged', 'compat_filter_stopwords', 'compat_filter_stopwords_scalar',
            'compat_filter_search_columns', 'compat_filter_exclusion_prefix', 'compat_filter_parse_str',
            'compat_filter_sanitize_key', 'compat_filter_checkdate', 'compat_filter_sanitize_title',
            'compat_filter_gettext_stopwords', 'compat_throw'],
    ];
}

/**
 * Starts a scenario: deletes the options, empties `$_GET`, unsets the main query and the screen, logs out, clears
 *  the stopword locale and removes the helper hooks.
 */
function compat_query_reset(): void
{
    compat_query_options([]);
    $_GET = [];
    unset($GLOBALS['wp_the_query'], $GLOBALS['current_screen']);
    wp_set_current_user(0);
    unset($GLOBALS['compat_locale']);
    [$hooks, $callbacks] = compat_query_helper_hooks();
    foreach ($hooks as $hook)
    {
        foreach ($callbacks as $callback)
        {
            while (false !== ($priority = has_filter($hook, $callback)))
            {
                remove_filter($hook, $callback, $priority);
            }
        }
    }
    compat_reset_notices();
}

/**
 * Sets up a step's request: the options, `$_GET`, the main query, the admin screen and the current user.
 */
function compat_query_environment(WP_Query $q, array $options, bool $main, array $get, bool $admin, int $user): void
{
    compat_query_options($options);
    $_GET = $get;
    if ($main)
    {
        $GLOBALS['wp_the_query'] = $q;
    }
    else
    {
        unset($GLOBALS['wp_the_query']);
    }
    if ($admin)
    {
        $GLOBALS['current_screen'] = new Compat_Screen(true);
    }
    else
    {
        unset($GLOBALS['current_screen']);
    }
    wp_set_current_user($user);
    compat_reset_notices();
}

/**
 * Runs a call, answering `['returned' => plain value]`, or `['threw' => class, 'message' => ..]` when it throws, so
 *  the step still reports the state the query was left in.
 *
 * @return array<string, mixed>
 */
function compat_attempt(callable $call): array
{
    try
    {
        return ['returned' => compat_plain($call())];
    }
    catch (Throwable $e)
    {
        return ['threw' => get_class($e), 'message' => $e->getMessage()];
    }
}

/**
 * Parses a query on a new `WP_Query` (`parse_query()`), and reports the query's state. The query is kept as `q`.
 *
 * @param mixed $query
 *   What parse_query() is given (scenario markers become objects).
 * @return array<string, mixed>
 */
function compat_parse_query($query, $options = array(), $main = false, $get = array(), $admin = false, $user = 0): array
{
    $q = new WP_Query();
    SpeedySpecCompat::$vars['q'] = $q;
    compat_query_environment($q, $options, (bool) $main, $get, (bool) $admin, (int) $user);
    $query = compat_value($query);
    return compat_attempt(static fn () => compat_query_call($q, 'parse_query', [$query]))
        + ['state' => compat_query_state($q)];
}

/**
 * Parses a query, sets each of `$second_set` with `set()`, then parses again with no argument, reporting the state
 *  after each parse.
 *
 * @return array<string, mixed>
 */
function compat_parse_twice($first, $second_set): array
{
    $q = new WP_Query();
    compat_query_environment($q, [], false, [], false, 0);
    $first = compat_value($first);
    $after_first = compat_attempt(static fn () => compat_query_call($q, 'parse_query', [$first]))
        + ['state' => compat_query_state($q)];
    compat_reset_notices();
    $second = compat_attempt(static function () use ($q, $second_set)
    {
        foreach (compat_value($second_set) as $name => $value)
        {
            compat_query_call($q, 'set', [$name, $value]);
        }
        return compat_query_call($q, 'parse_query', []);
    });
    return ['first' => $after_first, 'second' => $second + ['state' => compat_query_state($q)]];
}

/**
 * Calls `fill_query_vars()`.
 *
 * @return array<string, mixed>
 */
function compat_fill_query_vars($qv): array
{
    compat_reset_notices();
    $q = new WP_Query();
    $qv = compat_value($qv);
    return compat_attempt(static fn () => compat_query_call($q, 'fill_query_vars', [$qv])) + compat_diagnostics();
}

/**
 * Sets a query's properties (`$dirty_props`, in WP_Query's scope), calls `init()`, and reports the state; then calls
 *  `parse_query()` with no argument and reports the state again (the `! isset( $this->query )` branch).
 *
 * @return array<string, mixed>
 */
function compat_init($dirty_props): array
{
    $q = new WP_Query();
    compat_query_environment($q, [], false, [], false, 0);
    compat_query_props($q, compat_value($dirty_props));
    $init = compat_attempt(static fn () => compat_query_call($q, 'init', [])) + ['state' => compat_query_state($q)];
    compat_reset_notices();
    $reparsed = compat_attempt(static fn () => compat_query_call($q, 'parse_query', []))
        + ['state' => compat_query_state($q)];
    return ['init' => $init, 'reparsed' => $reparsed];
}

/**
 * Parses `$query_args` (when not empty), then calls `set_404()`, and reports the flags before and the state after.
 *
 * @return array<string, mixed>
 */
function compat_set_404($query_args): array
{
    $q = new WP_Query();
    compat_query_environment($q, [], false, [], false, 0);
    $query_args = compat_value($query_args);
    if (!empty($query_args))
    {
        compat_query_call($q, 'parse_query', [$query_args]);
    }
    $before = compat_query_flags($q);
    $GLOBALS['compat_hooks'] = [];
    return compat_attempt(static fn () => compat_query_call($q, 'set_404', []))
        + ['before' => $before, 'state' => compat_query_state($q)];
}

/**
 * Calls `get()` on a query holding `$qv`.
 *
 * @return array<string, mixed>
 */
function compat_get($qv, $var, $default): array
{
    compat_reset_notices();
    $q = new WP_Query();
    $q->query_vars = compat_value($qv);
    $default = compat_value($default);
    return compat_attempt(static fn () => compat_query_call($q, 'get', [$var, $default])) + compat_diagnostics();
}

/**
 * Calls `set()` on a query holding `$qv`, and reports its query variables.
 *
 * @return array<string, mixed>
 */
function compat_set($qv, $var, $value): array
{
    compat_reset_notices();
    $q = new WP_Query();
    $q->query_vars = compat_value($qv);
    $value = compat_value($value);
    return compat_attempt(static fn () => compat_query_call($q, 'set', [$var, $value]))
        + ['query_vars' => compat_plain($q->query_vars)] + compat_diagnostics();
}

/**
 * Calls `parse_tax_query()` with `$qv` (by reference) on a new query, and reports `[ answer, changed query
 *  variables ]` and the state.
 *
 * @return array<string, mixed>
 */
function compat_parse_tax_query($qv): array
{
    $q = new WP_Query();
    compat_query_environment($q, [], false, [], false, 0);
    $qv = compat_value($qv);
    return compat_attempt(static fn () => compat_query_call($q, 'parse_tax_query', [$qv]))
        + ['state' => compat_query_state($q)];
}

/**
 * Applies the environment keys of a helper's `$props` (`compat_main`, `compat_get`, `compat_locale`), and answers the
 *  rest, the query's own properties.
 *
 * @return array<string, mixed>
 */
function compat_query_search_environment(WP_Query $q, array $props): array
{
    $_GET = $props['compat_get'] ?? [];
    if (!empty($props['compat_main']))
    {
        $GLOBALS['wp_the_query'] = $q;
    }
    else
    {
        unset($GLOBALS['wp_the_query']);
    }
    if (isset($props['compat_locale']))
    {
        $GLOBALS['compat_locale'] = $props['compat_locale'];
        if (false === has_filter('gettext_with_context', 'compat_filter_gettext_stopwords'))
        {
            add_filter('gettext_with_context', 'compat_filter_gettext_stopwords', 10, 4);
        }
    }
    unset($props['compat_get'], $props['compat_main'], $props['compat_locale']);
    return $props;
}

/**
 * Calls `parse_search()` with `$qv` (by reference) on a new query with `$props` set (in WP_Query's scope), and
 *  reports `[ SQL, changed query variables ]` and the state. `$props` may also hold `compat_main` (the query is the
 *  main query), `compat_get` (`$_GET`) and `compat_locale` (the stopwords are translated).
 *
 * @return array<string, mixed>
 */
function compat_parse_search($qv, $props = array()): array
{
    compat_reset_notices();
    $q = new WP_Query();
    $props = compat_query_search_environment($q, compat_value($props));
    compat_query_props($q, $props);
    $qv = compat_value($qv);
    return compat_attempt(static fn () => compat_query_call($q, 'parse_search', [$qv]))
        + ['state' => compat_query_state($q)];
}

/**
 * Calls `parse_search_terms()`.
 *
 * @return array<string, mixed>
 */
function compat_parse_search_terms($terms): array
{
    compat_reset_notices();
    $q = new WP_Query();
    $terms = compat_value($terms);
    return compat_attempt(static fn () => compat_query_call($q, 'parse_search_terms', [$terms]))
        + ['state' => compat_query_state($q)];
}

/**
 * Calls `get_search_stopwords()` twice (the second answer is the cached one), with the stopwords translated for
 *  `$locale` (when not empty) and the private `stopwords` preset (when given).
 *
 * @return array<string, mixed>
 */
function compat_search_stopwords($locale, $preset = null): array
{
    compat_reset_notices();
    $q = new WP_Query();
    compat_query_search_environment($q, '' === $locale ? [] : ['compat_locale' => $locale]);
    if (null !== $preset)
    {
        compat_query_props($q, ['stopwords' => compat_value($preset)]);
    }
    return compat_attempt(static fn () => [
        compat_query_call($q, 'get_search_stopwords', []),
        compat_query_call($q, 'get_search_stopwords', []),
    ]) + ['state' => compat_query_state($q)];
}

/**
 * Calls `parse_search_order()` with `$qv` (by reference), reporting `[ SQL, changed query variables ]`.
 *
 * @return array<string, mixed>
 */
function compat_parse_search_order($qv): array
{
    compat_reset_notices();
    $q = new WP_Query();
    $qv = compat_value($qv);
    return compat_attempt(static fn () => compat_query_call($q, 'parse_search_order', [$qv])) + compat_diagnostics();
}

/**
 * Calls `parse_orderby()` on a query holding `$qv`, whose `meta_query` is a real `WP_Meta_Query` of `$meta_query`
 *  after `get_sql()` (or `false`, as WP_Query declares it). Reports the meta query's clauses.
 *
 * @return array<string, mixed>
 */
function compat_parse_orderby($orderby, $meta_query, $qv): array
{
    compat_reset_notices();
    $q = new WP_Query();
    $q->query_vars = compat_value($qv);
    $clauses = null;
    if (false === $meta_query)
    {
        $q->meta_query = false;
    }
    else
    {
        $q->meta_query = new WP_Meta_Query(compat_value($meta_query));
        $q->meta_query->get_sql('post', $GLOBALS['wpdb']->posts, 'ID', $q);
        $clauses = $q->meta_query->get_clauses();
    }
    $orderby = compat_value($orderby);
    return compat_attempt(static fn () => compat_query_call($q, 'parse_orderby', [$orderby]))
        + ['clauses' => compat_plain($clauses)] + compat_diagnostics();
}

/**
 * Calls `parse_order()`.
 *
 * @return array<string, mixed>
 */
function compat_parse_order($order): array
{
    compat_reset_notices();
    $q = new WP_Query();
    $order = compat_value($order);
    return compat_attempt(static fn () => compat_query_call($q, 'parse_order', [$order])) + compat_diagnostics();
}

/**
 * Parses `$query` with `$options` (or takes the query kept as `q`, when `$query` is it), sets `$q->post` to post
 *  `$post_id` when given, then calls `get_queried_object()` and `get_queried_object_id()` (whose own call answers from
 *  the cache), and reports both and the state.
 *
 * @return array<string, mixed>
 */
function compat_queried_object($query, $options, $post_id = null): array
{
    if ($query instanceof WP_Query)
    {
        $q = $query;
        compat_query_options($options);
        compat_reset_notices();
    }
    else
    {
        $q = new WP_Query();
        compat_query_environment($q, $options, false, [], false, 0);
        compat_query_call($q, 'parse_query', [compat_value($query)]);
        compat_reset_notices();
    }
    SpeedySpecCompat::$vars['q'] = $q;
    if (null !== $post_id)
    {
        $q->post = get_post($post_id);
    }
    return compat_attempt(static fn () => [
        compat_query_call($q, 'get_queried_object', []),
        compat_query_call($q, 'get_queried_object_id', []),
    ]) + ['state' => compat_query_state($q)];
}

/**
 * PHP's own answers for the values the parser coerces, so Task 3 can check its Rust equivalents: `sort` (the sorted
 *  array), `array_unique`, `absint`, `intval`, `int_cast` (`(int)`), `is_scalar`, `empty`, `loose_equal` (`==`),
 *  `loose_not_equal` (`!=`) and `preg_replace_cat` (parse_query()'s `cat` pattern).
 *
 * @return array<string, mixed>
 */
function compat_php($function, $args): array
{
    compat_reset_notices();
    $args = compat_value($args);
    try
    {
        switch ($function)
        {
            case 'sort':
                $array = $args[0];
                $returned = sort($array);
                return ['returned' => $returned, 'array' => compat_plain($array)] + compat_diagnostics();
            case 'array_unique':
                $returned = array_unique($args[0]);
                break;
            case 'absint':
                $returned = absint($args[0]);
                break;
            case 'intval':
                $returned = intval($args[0]);
                break;
            case 'int_cast':
                $returned = (int) $args[0];
                break;
            case 'is_scalar':
                $returned = is_scalar($args[0]);
                break;
            case 'empty':
                $returned = empty($args[0]);
                break;
            case 'loose_equal':
                $returned = $args[0] == $args[1];
                break;
            case 'loose_not_equal':
                $returned = $args[0] != $args[1];
                break;
            case 'preg_replace_cat':
                $returned = preg_replace('|[^0-9,-]|', '', $args[0]);
                break;
            default:
                throw new LogicException("compat_php does not know $function");
        }
    }
    catch (TypeError $e)
    {
        return ['threw' => get_class($e), 'message' => $e->getMessage()] + compat_diagnostics();
    }
    return ['returned' => compat_plain($returned)] + compat_diagnostics();
}

/**
 * Calls `$function` (one of query.php's conditional tags or loop functions) with no `$wp_query`, as the
 *  conditionals tests do.
 *
 * @return array<string, mixed>
 */
function compat_without_query($function): array
{
    compat_reset_notices();
    unset($GLOBALS['wp_query']);
    return compat_attempt(static fn () => $function()) + compat_diagnostics();
}

/**
 * A query whose overridable methods are overridden, each only when `$compat_overrides` names it: an overridden call
 *  is recorded (method, arguments and the flags at the call) in `$compat_calls`, then answers what its entry says.
 */
class Compat_Query_Override extends WP_Query
{
    /** @var array<string, mixed> What each overridden method answers, by method. */
    public $compat_overrides = array();

    /** @var list<array<string, mixed>> The overridden calls, in order. */
    public $compat_calls = array();

    /**
     * Records an overridden call and answers whether `$method` is overridden.
     */
    private function compat_on(string $method, array $args): bool
    {
        if (!array_key_exists($method, $this->compat_overrides))
        {
            return false;
        }
        $this->compat_calls[] = ['method' => $method, 'args' => compat_plain($args), 'flags' => compat_query_flags($this)];
        return true;
    }

    /**
     * Answers the overriding value of a query variable the entry names, else the parent's.
     */
    public function get($query_var, $default_value = '')
    {
        if ($this->compat_on('get', [$query_var, $default_value])
            && is_array($this->compat_overrides['get'])
            && array_key_exists($query_var, $this->compat_overrides['get']))
        {
            return $this->compat_overrides['get'][$query_var];
        }
        return parent::get($query_var, $default_value);
    }

    /**
     * Fills the variables, then sets each the entry names.
     */
    public function fill_query_vars($query_vars)
    {
        $filled = parent::fill_query_vars($query_vars);
        if ($this->compat_on('fill_query_vars', [$query_vars]))
        {
            foreach ((array) $this->compat_overrides['fill_query_vars'] as $name => $value)
            {
                $filled[$name] = $value;
            }
        }
        return $filled;
    }

    /**
     * Sets each variable the entry names, then parses the taxonomy variables as the parent does.
     */
    public function parse_tax_query(&$query_vars)
    {
        if ($this->compat_on('parse_tax_query', [$query_vars]))
        {
            foreach ((array) $this->compat_overrides['parse_tax_query'] as $name => $value)
            {
                $query_vars[$name] = $value;
            }
        }
        parent::parse_tax_query($query_vars);
    }

    /**
     * Skips the parent when the entry is `skip`.
     */
    public function set_404()
    {
        if ($this->compat_on('set_404', []) && 'skip' === $this->compat_overrides['set_404'])
        {
            return;
        }
        parent::set_404();
    }

    /**
     * Initiates the query as the parent does, then sets each property the entry names.
     */
    public function init()
    {
        parent::init();
        if ($this->compat_on('init', []))
        {
            foreach ((array) $this->compat_overrides['init'] as $name => $value)
            {
                $this->$name = $value;
            }
        }
    }

    /**
     * Answers the entry.
     */
    public function is_main_query()
    {
        if ($this->compat_on('is_main_query', []))
        {
            return (bool) $this->compat_overrides['is_main_query'];
        }
        return parent::is_main_query();
    }

    /**
     * Answers the entry.
     */
    protected function get_search_stopwords()
    {
        if ($this->compat_on('get_search_stopwords', []))
        {
            return $this->compat_overrides['get_search_stopwords'];
        }
        return parent::get_search_stopwords();
    }

    /**
     * Answers the post the entry names, without setting `queried_object_id`.
     */
    public function get_queried_object()
    {
        if ($this->compat_on('get_queried_object', []))
        {
            return get_post($this->compat_overrides['get_queried_object']);
        }
        return parent::get_queried_object();
    }

    /**
     * Answers the entry.
     */
    protected function parse_search_terms($terms)
    {
        if ($this->compat_on('parse_search_terms', [$terms]))
        {
            return $this->compat_overrides['parse_search_terms'];
        }
        return parent::parse_search_terms($terms);
    }

    /**
     * Parses the query the entry gives in place of the one passed (an entry of null keeps it).
     */
    public function parse_query($query = '')
    {
        if ($this->compat_on('parse_query', [$query]) && null !== $this->compat_overrides['parse_query'])
        {
            $query = $this->compat_overrides['parse_query'];
        }
        parent::parse_query($query);
    }
}

/**
 * Calls `$method` on a {@link Compat_Query_Override} whose `$overrides` are set, recording each overridden call.
 *
 *  `$overrides` keys starting `__` are the request, not overrides: `__options`, `__main` (the query is the main
 *  query) and `__get` (`$_GET`). For `parse_query_vars` the first argument becomes `query_vars` and the method is
 *  called with none; for `get_queried_object` and `get_queried_object_id` the first argument is parsed first.
 *
 * @return array<string, mixed>
 */
function compat_query_subclass($overrides, $method, $args): array
{
    $q = new Compat_Query_Override();
    $overrides = compat_value($overrides);
    $args = compat_value($args);
    compat_query_environment(
        $q,
        $overrides['__options'] ?? [],
        !empty($overrides['__main']),
        $overrides['__get'] ?? [],
        false,
        0
    );
    unset($overrides['__options'], $overrides['__main'], $overrides['__get']);
    $q->compat_overrides = $overrides;
    if ('parse_query_vars' === $method)
    {
        $q->query_vars = $args[0] ?? [];
        $args = [];
    }
    elseif ('get_queried_object' === $method || 'get_queried_object_id' === $method)
    {
        compat_query_call($q, 'parse_query', [$args[0] ?? '']);
        $args = [];
    }
    return compat_attempt(static fn () => compat_query_call($q, $method, $args)) + ['state' => compat_query_state($q)];
}

/**
 * Records a hook's firing: the hook, and for a query argument its class and state at that moment as a diff from a
 *  fresh query ({@link compat_query_diff()}: the flags, `query`, `query_vars`, `tax_query` and the unset slots among
 *  them) (`parse_query`, `parse_tax_query` and `set_404`). Hooked on `all`, it records each hook's name only, leaving
 *  out the options API's own hooks.
 */
function compat_action_record(...$args)
{
    $hook = current_filter();
    // On `all`, the first argument is the name of the hook firing, which is also the current filter.
    if (isset($args[0]) && is_string($args[0]) && $args[0] === $hook)
    {
        // The options API's own hooks (get_option()'s and wpdb's `query`) are left out: they are the options port's
        // to replay, not WP_Query's.
        if (!preg_match('/^(?:pre_option(?:_.*)?|default_option_.*|option_.*|pre_wp_load_alloptions|'
            . 'wp_autoload_values_to_autoload|pre_cache_alloptions|alloptions|query)$/', $hook))
        {
            $GLOBALS['compat_hooks'][] = ['all' => $hook];
        }
        return $args[0];
    }
    $entry = ['hook' => $hook];
    foreach ($args as $arg)
    {
        if ($arg instanceof WP_Query)
        {
            $entry['class'] = get_class($arg);
            $entry['state'] = compat_query_diff($arg);
            break;
        }
    }
    $GLOBALS['compat_hooks'][] = $entry;
    return $args[0] ?? null;
}

/**
 * On `parse_tax_query`: turns off `include_children` in the first tax clause, as plugins commonly do.
 */
function compat_action_tax_include_children($q)
{
    compat_action_record($q);
    if (isset($q->tax_query->queries[0]) && is_array($q->tax_query->queries[0]))
    {
        $q->tax_query->queries[0]['include_children'] = false;
    }
}

/**
 * On `parse_tax_query`: makes the first tax clause `NOT IN`, which drops the flag parse_query() would set for it.
 */
function compat_action_tax_not_in($q)
{
    compat_action_record($q);
    if (isset($q->tax_query->queries[0]) && is_array($q->tax_query->queries[0]))
    {
        $q->tax_query->queries[0]['operator'] = 'NOT IN';
    }
}

/**
 * On `parse_tax_query`: sets `paged` to 3, which parse_query() then reads for `is_paged`.
 */
function compat_action_set_paged($q)
{
    compat_action_record($q);
    $q->query_vars['paged'] = 3;
}

/**
 * On `wp_search_stopwords`: drops `the` and adds `foo`.
 */
function compat_filter_stopwords($stopwords)
{
    $GLOBALS['compat_hooks'][] = ['hook' => 'wp_search_stopwords', 'stopwords' => $stopwords];
    $stopwords = array_values(array_diff($stopwords, ['the']));
    $stopwords[] = 'foo';
    return $stopwords;
}

/**
 * On `wp_search_stopwords`: answers a string rather than an array.
 */
function compat_filter_stopwords_scalar($stopwords)
{
    $GLOBALS['compat_hooks'][] = ['hook' => 'wp_search_stopwords', 'stopwords' => $stopwords];
    return 'the';
}

/**
 * On `post_search_columns`: records what the filter was given (the query as a diff from a fresh one) and
 *  answers `post_title` with an unsupported column.
 */
function compat_filter_search_columns($search_columns, $search, $q)
{
    $GLOBALS['compat_hooks'][] = [
        'hook' => 'post_search_columns',
        'search_columns' => $search_columns,
        'search' => $search,
        'class' => get_class($q),
        'state' => compat_query_diff($q),
    ];
    return ['post_title', 'post_bogus'];
}

/**
 * On `wp_query_search_exclusion_prefix`: answers `$GLOBALS['compat_exclusion_prefix']` (a step sets it).
 */
function compat_filter_exclusion_prefix($prefix)
{
    $GLOBALS['compat_hooks'][] = ['hook' => 'wp_query_search_exclusion_prefix', 'prefix' => $prefix];
    return $GLOBALS['compat_exclusion_prefix'] ?? $prefix;
}

/**
 * On `wp_parse_str`: adds `compat_parsed` and upper-cases nothing else.
 */
function compat_filter_parse_str($array)
{
    $GLOBALS['compat_hooks'][] = ['hook' => 'wp_parse_str', 'array' => $array];
    $array['compat_parsed'] = '1';
    return $array;
}

/**
 * On `sanitize_key`: prefixes the sanitized key with `x_`.
 */
function compat_filter_sanitize_key($sanitized_key, $key)
{
    $GLOBALS['compat_hooks'][] = ['hook' => 'sanitize_key', 'sanitized' => $sanitized_key, 'key' => compat_plain($key)];
    return 'x_' . $sanitized_key;
}

/**
 * On `wp_checkdate`: calls every date valid.
 */
function compat_filter_checkdate($checkdate, $source_date)
{
    $GLOBALS['compat_hooks'][] = ['hook' => 'wp_checkdate', 'checkdate' => $checkdate, 'date' => $source_date];
    return true;
}

/**
 * On `sanitize_title` (after sanitize_title_with_dashes()): prefixes the title with `t-`.
 */
function compat_filter_sanitize_title($title, $raw_title = '', $context = 'display')
{
    $GLOBALS['compat_hooks'][] = ['hook' => 'sanitize_title', 'title' => $title, 'context' => $context];
    return 't-' . $title;
}

/**
 * On `gettext_with_context`: translates the search stopwords for `$GLOBALS['compat_locale']` into a fixed list
 *  with an empty word, padding, a tab, upper case and a dotted capital I.
 */
function compat_filter_gettext_stopwords($translation, $text, $context, $domain)
{
    if ('Comma-separated list of search stopwords in your language' === $context && !empty($GLOBALS['compat_locale']))
    {
        return ",, für ,\tdie,DER,İ";
    }
    return $translation;
}

/**
 * Throws, so a step reports how the error leaves the method that ran the hook.
 */
function compat_throw(...$args)
{
    throw new RuntimeException('compat_throw on ' . current_filter());
}

/**
 * Prepares each scenario once the driver is loaded.
 */
function speedyspec_compat_area_setup(): void
{
    global $wpdb;
    SpeedySpecCompat::$report_globals = false;
    SpeedySpecCompat::$exact_bytes = true;
    // wpdb escapes the % of a LIKE value with a random string per request, which a step reports as a fixed one.
    SpeedySpecCompat::$placeholder = $wpdb->placeholder_escape();
    compat_query_reset();
}
