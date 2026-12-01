<?php

declare(strict_types=1);

/**
 * Sets up the query-run scenarios the same way on both sides: WordPress's own `WP_Query` and every function
 *  `get_posts()`, `set_found_posts()`, `generate_cache_key()` and `query()` reach, the same tables and seed, and the
 *  report each step makes.
 *
 *  `SPEEDYSPEC_COMPAT_WP_ROOT` is the release to load from and `SPEEDYSPEC_COMPAT_PORT` whether the native port is
 *  loaded. Both sides load stock `class-wp-query.php`, `query.php`, `post.php`, `class-wp-post*.php`,
 *  `post-formats.php`, the taxonomy files and `class-wp-tax-query.php`, `comment.php`, `class-wp-comment*.php`,
 *  `nav-menu.php`, `user.php`, `pluggable.php`, `capabilities.php`, `class-wp-user.php`, `class-wp-roles.php`,
 *  `class-wp-role.php`, `formatting.php`, `functions.php`, `meta.php`, `class-wp-date-query.php` and `media.php`
 *  (get_taxonomies_for_attachments()); the port's side skips the hooks, the object cache and `wpdb` (they are
 *  native), as the query-parse area's setup does. Each step reaches `WP_Query`'s methods through
 *  {@link compat_query_call()}, a plain method call on both sides: stock WordPress's class when recording, the class
 *  the port declares when replaying.
 *
 *  The file is self-contained rather than requiring `compat/query-parse/setup.php`: that file seeds, registers and
 *  declares `speedyspec_compat_area_setup()` at load, so it cannot be required beside another area's setup. The
 *  helpers both areas share (compat_plain(), compat_query_fresh(), compat_query_fill_defaults(),
 *  compat_query_vars_diff(), compat_query_flags(), compat_value() and the notice recorders) are the query-parse
 *  area's, unchanged, so a replay can share its readers.
 *
 *  This file is in turn the base of the query-loop and query-functions areas' setups: they define
 *  `SPEEDYSPEC_COMPAT_QUERY_RUN_SHARED` and require it, so it leaves speedyspec_compat_area_setup() to them (they call
 *  compat_run_prepare()). `class-wp-query.php` and `query.php` are loaded only when `WP_Query` and `have_posts()` are
 *  not declared yet, so a port that declares them keeps its own; `post.php` must not still declare `get_posts()`
 *  when the port does (the prepared release strips the four `get_posts()`-family functions).
 *
 *  Both need MySQL, through `SPEEDYSPEC_TEST_MYSQL_URL`, on a database of the area's own (`<database>_query_run`):
 *  the seed empties every table it creates.
 *
 *  Time. One cached base time, `2026-01-01 00:00:00` UTC ({@link compat_run_base()}, 1767225600, computed once from
 *  the calendar, never from the clock). Every scenario freezes PHP's clock at the base plus one day (1767312000), and
 *  a step that must invalidate a `last_changed` salt moves the frozen clock on by whole minutes (`microtime()` is
 *  frozen too, so a salt changes only when the clock does). Rows are dated from the base, one minute apart:
 *  {@link compat_run_minute()}.
 *
 *  The seed, by fixed ID (Task 3's `tests/support/site.rs` mirrors these):
 *
 *  - Users: 1 `admin` (administrator), 2 `editor` (editor), 3 `author` (author), 4 `subscriber` (subscriber),
 *    5 `contrib` (contributor).
 *  - Posts (`post_name` `post-<id>` unless named; `post_date` = base + compat_run_minute(id) minutes, GMT the same):
 *    - 1-12 published `post`s, odd ids by author 1 and even ids by author 3; `menu_order` id % 3; comment counts
 *      1:8, 2:2, 3:3, 4:4, 5:5, 6:1, the rest 0; `post_password` 7:`secret`, 8:`burrito`;
 *    - 20 `draft` (author 3), 21 `pending` (author 1), 22 `private` (author 3), 23 `future` (author 1, dated
 *      2026-06-01 00:00:00), 24 `trash` (author 3), 25 `auto-draft` (author 3);
 *    - 26 status `compat_protected` (registered `protected`, not public; author 3), 27 `compat_private` (registered
 *      `private`; author 1), 28 `unregistered` (not registered; author 3);
 *    - pages 30 `about` and 31 `team` (child of 30), by author 1;
 *    - attachments 40 `photo` (parent 0, `image/jpeg`, status `inherit`, file `2026/01/some-image1.png`) and 41 `doc`
 *      (parent 1, `application/pdf`, `inherit`, file `2026/01/some-image2.pdf`), titled `bar foo`;
 *    - CPTs: `book` 50-52 (`exclude_from_search` false, has_archive) and `wptests_pt` 53 (`exclude_from_search`
 *      true);
 *    - `nav_menu_item` 60, a `post_type` item for page 30;
 *    - posts 70-74 for `post_name__in`/`title`/`search`, with search-column content in `post_title`,
 *      `post_excerpt` and `post_content` (see compat_run_seed()), dated before every other row (minutes 0-4), so
 *      none is on the default first page.
 *  - Sticky posts: `sticky_posts = [3, 11, 74]`.
 *  - Terms (`term_taxonomy_id` = `term_id`): 1 `uncategorized` and 5 `cat-a` (category); 6 `tag-a` (post_tag);
 *    7 `tax-slug2` (`testtax`, on posts and attachments); 8 `parent` and 9 `child` (`wptests_tax`, 9 under 8);
 *    10 `noqv-term` (`noqv`). Relationships: 1: cat-a, tag-a, parent; 2: cat-a, child; 3: tag-a; 4: cat-a, tag-a;
 *    5: child; 6: parent, tag-a; 7-12 and 70-74: uncategorized; 40: tax-slug2. Term meta: 5 `color` `red`,
 *    6 `color` `blue`.
 *  - Post meta: 1 `color` `00ff00`, 2 `color` `ff0000`, 3 `wp_test_suite` `56802`; `_wp_attached_file` on 40 and 41;
 *    the menu item meta on 60.
 *  - Comments (dated base + 2000 + id minutes): 1-8 on post 1 (approved); 9 unapproved on post 1; 10 of type
 *    `note` and 11 of type `reaction` on post 2 (approved); 12-14 on page 30 (approved). Comment meta on 1 and 2.
 *  - Options: `posts_per_page = 5`, `posts_per_rss = 4`, `comments_per_page = 3`, `show_on_front = posts`, the
 *    roles, `sticky_posts`.
 *
 *  Each step reports, through {@link compat_query_run()}: `request`, `statements` (every statement the `query` filter
 *  saw, with its answer, and `num_queries` as a delta), `hooks` (the recorders of the `hooks-*` scenarios),
 *  `snapshots` (what the always-hooked recorder kept), `result`, `state` (a diff from a fresh query and from the run
 *  baseline), `cache`, `lazy`, `preview_date_is_now` and the step's `notices` and `php_errors`. The `defaults`
 *  scenario records every baseline in full.
 *
 *  The corpus is kept compact (the driver reports every array as key/value pairs, so structure is costly):
 *  - a list of `WP_Post`s (or `WP_Comment`s) is `"WP_Post:<id>,<id>"`, one object `"WP_Post:<id>"`;
 *  - an ID list from the cache or the lazy loader is `"int:<id>,.."` or `"str:<id>,.."` (the entries' PHP type);
 *  - a statement's cache-priming rows are a count and an md5 over the rows sorted by their full JSON encoding
 *    (compat_run_rows_md5()), so MySQL's order among rows tying on `ORDER BY` never reaches the digest;
 *  - `leading` and `removed` of a query_vars diff are comma-separated key lists;
 *  - a value equal to one reported elsewhere in the step is a reference string `"=<where>"`: `"=request"`,
 *    `"=state.query_vars"`, `"=state.props.posts"`, `"=snapshots.request_at_pre_query"`, `"=args.0"` (a hook's
 *    answer equal to its first argument), `"=this"`/`"=other"` (a query argument holding what the step's previous
 *    hook entry reported for it);
 *  - an unseeded `RAND()` step (`unstable`) reports its IDs sorted, in the result, the state, the cache, the lazy
 *    loader and the statements' ID lists, with `"order": "unstable"`.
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
    throw new RuntimeException('the query-run compatibility scenarios need MySQL: set SPEEDYSPEC_TEST_MYSQL_URL');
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

// As wp-settings.php does: PHP's own zone is UTC whatever the process's TZ, so no answer depends on the machine.
date_default_timezone_set('UTC');

/**
 * Translates nothing (l10n.php is not loaded), but runs the filters `translate()` runs, so a scenario can see a
 *  notice's text pass through `gettext` (compat_filter_gettext_global()).
 */
function __($text, $domain = 'default')
{
    $translation = apply_filters('gettext', $text, $text, $domain);
    return apply_filters("gettext_{$domain}", $translation, $text, $domain);
}

/**
 * Translates nothing, but runs the filters `translate_with_gettext_context()` runs.
 */
function _x($text, $context, $domain = 'default')
{
    $translation = apply_filters('gettext_with_context', $text, $text, $context, $domain);
    return apply_filters("gettext_with_context_{$domain}", $translation, $text, $context, $domain);
}

/**
 * Translates nothing, choosing the plural form as l10n.php's own does for English.
 */
function _n($single, $plural, $number, $domain = 'default')
{
    return 1 === (int) $number ? $single : $plural;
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
 * Escapes nothing beyond `esc_html()`: l10n.php is not loaded.
 */
function esc_html__($text, $domain = 'default')
{
    return esc_html($text);
}

/**
 * The cached base time every date of the scenarios is counted from: 2026-01-01 00:00:00 UTC, from the calendar
 *  (never from the clock), computed once.
 */
function compat_run_base(): int
{
    static $base = null;
    if (null === $base)
    {
        $base = gmmktime(0, 0, 0, 1, 1, 2026);
    }
    return $base;
}

/**
 * The frozen clock every scenario starts at: the base time plus one day.
 */
function compat_run_clock(): int
{
    return compat_run_base() + 86400;
}

/**
 * The minute after the base time a seeded post is dated at: 70-74 first (minutes 0-4), then every other ID in
 *  order (id + 10), so no two rows share a date and 70-74 are the oldest posts.
 */
function compat_run_minute(int $id): int
{
    return $id >= 70 && $id <= 74 ? $id - 70 : $id + 10;
}

/**
 * A MySQL datetime `$minutes` after the base time.
 */
function compat_run_date(int $minutes): string
{
    return gmdate('Y-m-d H:i:s', compat_run_base() + 60 * $minutes);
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
 * Records a `_deprecated_argument()` notice (hooked on `deprecated_argument_run`).
 */
function compat_record_deprecated_argument($function_name, $message, $version)
{
    $GLOBALS['compat_notices'][] = array(
        'deprecated_argument' => $function_name,
        'message' => $message,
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
require_once ABSPATH . WPINC . '/class-wp-date-query.php';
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
require_once ABSPATH . WPINC . '/post-formats.php';
// wp_is_post_revision(), which the post meta functions ask.
require_once ABSPATH . WPINC . '/revision.php';
require_once ABSPATH . WPINC . '/class-wp-term.php';
require_once ABSPATH . WPINC . '/class-wp-taxonomy.php';
require_once ABSPATH . WPINC . '/class-wp-term-query.php';
require_once ABSPATH . WPINC . '/class-wp-tax-query.php';
require_once ABSPATH . WPINC . '/taxonomy.php';
require_once ABSPATH . WPINC . '/category.php';
require_once ABSPATH . WPINC . '/class-wp-comment.php';
require_once ABSPATH . WPINC . '/class-wp-comment-query.php';
require_once ABSPATH . WPINC . '/comment.php';
require_once ABSPATH . WPINC . '/nav-menu.php';
// media.php registers its shortcodes at load.
require_once ABSPATH . WPINC . '/shortcodes.php';
require_once ABSPATH . WPINC . '/media.php';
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
require_once ABSPATH . WPINC . '/deprecated.php';
if (!SPEEDYSPEC_COMPAT_PORT)
{
    require_once ABSPATH . WPINC . '/class-wp-object-cache.php';
    require_once ABSPATH . WPINC . '/cache.php';
    require_once ABSPATH . WPINC . '/class-wpdb.php';
    $GLOBALS['wpdb'] = new wpdb(DB_USER, DB_PASSWORD, DB_NAME, DB_HOST);
}
// wp_cache_get_salted() and friends, as wp-settings.php loads them.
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
function compat_run_tables(): array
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
 * Every seeded post ID, in order: what the cache report checks the `post_parent:N` keys of.
 *
 * @return list<int>
 */
function compat_run_post_ids(): array
{
    return array_merge(range(1, 12), range(20, 28), [30, 31, 40, 41, 50, 51, 52, 53, 60], range(70, 74));
}

/**
 * A seeded post row: the type, status, author and parent, with the rest defaulted from the ID.
 *
 * @return array<string, int|string>
 */
function compat_run_post_row(int $id, string $type, string $status, int $author, int $parent, array $more = []): array
{
    $date = compat_run_date(compat_run_minute($id));
    return array_merge([
        'ID' => $id,
        'post_author' => $author,
        'post_date' => $date,
        'post_date_gmt' => $date,
        'post_content' => "Content $id",
        'post_title' => "Title $id",
        'post_excerpt' => '',
        'post_status' => $status,
        'post_name' => "post-$id",
        'to_ping' => '',
        'pinged' => '',
        'post_modified' => $date,
        'post_modified_gmt' => $date,
        'post_content_filtered' => '',
        'post_parent' => $parent,
        'guid' => "http://example.org/?p=$id",
        'post_type' => $type,
    ], $more);
}

/**
 * The seeded posts' rows, in ID order.
 *
 * @return list<array<string, int|string>>
 */
function compat_run_post_rows(): array
{
    $rows = [];
    $comment_counts = [1 => 8, 2 => 2, 3 => 3, 4 => 4, 5 => 5, 6 => 1];
    $passwords = [7 => 'secret', 8 => 'burrito'];
    foreach (range(1, 12) as $id)
    {
        $rows[] = compat_run_post_row($id, 'post', 'publish', 1 === $id % 2 ? 1 : 3, 0, [
            'menu_order' => $id % 3,
            'comment_count' => $comment_counts[$id] ?? 0,
            'post_password' => $passwords[$id] ?? '',
        ]);
    }
    foreach ([
        20 => ['draft', 3], 21 => ['pending', 1], 22 => ['private', 3], 23 => ['future', 1], 24 => ['trash', 3],
        25 => ['auto-draft', 3], 26 => ['compat_protected', 3], 27 => ['compat_private', 1], 28 => ['unregistered', 3],
    ] as $id => [$status, $author])
    {
        $more = 23 === $id ? ['post_date' => '2026-06-01 00:00:00', 'post_date_gmt' => '2026-06-01 00:00:00'] : [];
        $rows[] = compat_run_post_row($id, 'post', $status, $author, 0, $more);
    }
    $rows[] = compat_run_post_row(30, 'page', 'publish', 1, 0, ['post_name' => 'about', 'post_title' => 'About', 'comment_count' => 3]);
    $rows[] = compat_run_post_row(31, 'page', 'publish', 1, 30, ['post_name' => 'team', 'post_title' => 'Team']);
    $rows[] = compat_run_post_row(40, 'attachment', 'inherit', 1, 0, [
        'post_name' => 'photo', 'post_title' => 'bar foo', 'post_content' => 'foo bar', 'post_mime_type' => 'image/jpeg',
    ]);
    $rows[] = compat_run_post_row(41, 'attachment', 'inherit', 1, 1, [
        'post_name' => 'doc', 'post_title' => 'bar foo', 'post_content' => 'foo bar',
        'post_mime_type' => 'application/pdf',
    ]);
    foreach ([50, 51, 52] as $id)
    {
        $rows[] = compat_run_post_row($id, 'book', 'publish', 1, 0, ['post_name' => "book-$id", 'post_title' => "Book $id"]);
    }
    $rows[] = compat_run_post_row(53, 'wptests_pt', 'publish', 1, 0, ['post_name' => 'pt-53']);
    $rows[] = compat_run_post_row(60, 'nav_menu_item', 'publish', 1, 0, ['post_name' => 'menu-60', 'post_title' => '']);
    foreach ([
        70 => ['This post has foo', 'This post has foo but also bar', ''],
        71 => ['About', 'This post has only bar', 'This post has bar and baz'],
        72 => ['0', 'This post has only foo-bar -HYPHENATION_TEST', 'this post contains zeroes'],
        73 => ['Beta 1', 'This post has only foo - bar #OCTOTHORPE_TEST', 'This post has only foo'],
        74 => ['1', '1 about', 'this post contains no zeroes'],
    ] as $id => [$title, $content, $excerpt])
    {
        $rows[] = compat_run_post_row($id, 'post', 'publish', 3, 0, [
            'post_name' => "name-$id", 'post_title' => $title, 'post_content' => $content, 'post_excerpt' => $excerpt,
        ]);
    }
    return $rows;
}

/**
 * The roles the seed stores, with WordPress's default capabilities for posts and pages (schema.php's
 *  populate_roles()).
 *
 * @return array<string, array{name: string, capabilities: array<string, bool>}>
 */
function compat_run_roles(): array
{
    $author = ['upload_files', 'edit_posts', 'edit_published_posts', 'publish_posts', 'read', 'delete_posts',
        'delete_published_posts'];
    $editor = array_merge($author, ['moderate_comments', 'manage_categories', 'manage_links', 'unfiltered_html',
        'edit_others_posts', 'edit_pages', 'edit_others_pages', 'edit_published_pages', 'publish_pages',
        'delete_pages', 'delete_others_pages', 'delete_published_pages', 'delete_others_posts', 'delete_private_posts',
        'edit_private_posts', 'read_private_posts', 'delete_private_pages', 'edit_private_pages',
        'read_private_pages']);
    $administrator = array_merge($editor, ['switch_themes', 'edit_themes', 'activate_plugins', 'edit_plugins',
        'edit_users', 'edit_files', 'manage_options', 'import', 'list_users', 'delete_users', 'create_users']);
    $caps = static fn (array $names): array => array_fill_keys($names, true);
    return [
        'administrator' => ['name' => 'Administrator', 'capabilities' => $caps($administrator)],
        'editor' => ['name' => 'Editor', 'capabilities' => $caps($editor)],
        'author' => ['name' => 'Author', 'capabilities' => $caps($author)],
        'contributor' => ['name' => 'Contributor', 'capabilities' => $caps(['edit_posts', 'read', 'delete_posts'])],
        'subscriber' => ['name' => 'Subscriber', 'capabilities' => $caps(['read'])],
    ];
}

/**
 * Creates the tables if needed, empties them, and seeds the rows the docblock lists, all with explicit IDs.
 */
function compat_run_seed(): void
{
    global $wpdb;
    $wpdb->suppress_errors(true);
    foreach (compat_run_tables() as $table => $create)
    {
        $wpdb->query($create);
        $wpdb->query("TRUNCATE TABLE $table");
    }
    foreach (compat_run_post_rows() as $row)
    {
        $wpdb->insert('wp_posts', $row);
    }
    foreach ([
        1 => ['admin', 'administrator'],
        2 => ['editor', 'editor'],
        3 => ['author', 'author'],
        4 => ['subscriber', 'subscriber'],
        5 => ['contrib', 'contributor'],
    ] as $id => [$login, $role])
    {
        $wpdb->insert('wp_users', [
            'ID' => $id, 'user_login' => $login, 'user_pass' => '', 'user_nicename' => $login,
            'user_email' => "$login@example.org", 'user_registered' => compat_run_date(0),
            'display_name' => ucfirst($login),
        ]);
        $wpdb->insert('wp_usermeta', [
            'user_id' => $id, 'meta_key' => 'wp_capabilities', 'meta_value' => serialize([$role => true]),
        ]);
    }
    foreach ([
        'wp_user_roles' => serialize(compat_run_roles()),
        'posts_per_page' => '5',
        'posts_per_rss' => '4',
        'comments_per_page' => '3',
        'show_on_front' => 'posts',
        'sticky_posts' => serialize([3, 11, 74]),
    ] as $name => $value)
    {
        $wpdb->insert('wp_options', ['option_name' => $name, 'option_value' => $value, 'autoload' => 'on']);
    }
    $relationships = [
        1 => [5, 6, 8], 2 => [5, 9], 3 => [6], 4 => [5, 6], 5 => [9], 6 => [8, 6], 40 => [7],
    ];
    foreach (array_merge(range(7, 12), range(70, 74)) as $id)
    {
        $relationships[$id] = [1];
    }
    $counts = [];
    foreach ($relationships as $object => $terms)
    {
        foreach ($terms as $term)
        {
            $wpdb->insert('wp_term_relationships', ['object_id' => $object, 'term_taxonomy_id' => $term]);
            $counts[$term] = ($counts[$term] ?? 0) + 1;
        }
    }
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
            'parent' => $parent, 'count' => $counts[$id] ?? 0,
        ]);
    }
    foreach ([[5, 'color', 'red'], [6, 'color', 'blue']] as [$term, $key, $value])
    {
        $wpdb->insert('wp_termmeta', ['term_id' => $term, 'meta_key' => $key, 'meta_value' => $value]);
    }
    foreach ([
        [1, 'color', '00ff00'], [2, 'color', 'ff0000'], [3, 'wp_test_suite', '56802'],
        [40, '_wp_attached_file', '2026/01/some-image1.png'], [41, '_wp_attached_file', '2026/01/some-image2.pdf'],
        [60, '_menu_item_type', 'post_type'], [60, '_menu_item_object', 'page'], [60, '_menu_item_object_id', '30'],
        [60, '_menu_item_menu_item_parent', '0'],
    ] as [$post, $key, $value])
    {
        $wpdb->insert('wp_postmeta', ['post_id' => $post, 'meta_key' => $key, 'meta_value' => $value]);
    }
    $comments = [];
    foreach (range(1, 8) as $id)
    {
        $comments[$id] = [1, '1', 'comment'];
    }
    $comments[9] = [1, '0', 'comment'];
    $comments[10] = [2, '1', 'note'];
    $comments[11] = [2, '1', 'reaction'];
    foreach ([12, 13, 14] as $id)
    {
        $comments[$id] = [30, '1', 'comment'];
    }
    foreach ($comments as $id => [$post, $approved, $type])
    {
        $date = compat_run_date(2000 + $id);
        $wpdb->insert('wp_comments', [
            'comment_ID' => $id, 'comment_post_ID' => $post, 'comment_author' => "Commenter $id",
            'comment_author_email' => "c$id@example.org", 'comment_date' => $date, 'comment_date_gmt' => $date,
            'comment_content' => "Comment $id", 'comment_approved' => $approved, 'comment_type' => $type,
        ]);
    }
    foreach ([[1, 'rating', '5'], [2, 'rating', '3']] as [$comment, $key, $value])
    {
        $wpdb->insert('wp_commentmeta', ['comment_id' => $comment, 'meta_key' => $key, 'meta_value' => $value]);
    }
    $wpdb->suppress_errors(false);
    compat_run_analyze(array_keys(compat_run_tables()));
}

/**
 * Recomputes the InnoDB statistics of `$tables` (`ANALYZE TABLE`), so the optimizer plans the next statements from the
 *  rows just seeded on both sides. A TRUNCATE leaves the persistent statistics of an empty table until InnoDB's
 *  background recalculation catches up, and a statement planned before that reads rows in another order where the
 *  SQL has no ORDER BY (the random-content sample's `ID IN ( … ) GROUP BY ID` scans PRIMARY by ID instead of
 *  `type_status_date` by date), which then decides what shuffle() picks.
 *
 * @param list<string> $tables
 */
function compat_run_analyze(array $tables): void
{
    global $wpdb;
    // One table per statement: the port's wpdb parses `ANALYZE TABLE <name>` but not a list.
    foreach ($tables as $table)
    {
        $wpdb->query("ANALYZE TABLE $table");
    }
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
compat_run_seed();

// Before `init`, as wp-settings.php orders it, so the core taxonomies are registered without $wp_rewrite.
create_initial_taxonomies();
foreach ([
    'category' => ['slug' => 'category', 'with_front' => true, 'hierarchical' => true, 'ep_mask' => 512],
    'post_tag' => ['slug' => 'tag', 'with_front' => true, 'hierarchical' => false, 'ep_mask' => 1024],
    'post_format' => ['slug' => 'type', 'with_front' => true, 'hierarchical' => false, 'ep_mask' => 0],
] as $speedyspec_taxonomy => $speedyspec_rewrite)
{
    $GLOBALS['wp_taxonomies'][$speedyspec_taxonomy]->rewrite = $speedyspec_rewrite;
}
register_taxonomy('testtax', ['post', 'attachment'], ['public' => true]);
register_taxonomy('wptests_tax', ['post', 'book'], [
    'hierarchical' => true,
    'query_var' => 'wptests_tax',
    'rewrite' => ['hierarchical' => true],
    'public' => true,
]);
register_taxonomy('noqv', 'post', ['public' => true, 'query_var' => false]);

do_action('init');
// default-filters.php's filters that the functions get_posts() reaches depend on.
add_filter('sanitize_title', 'sanitize_title_with_dashes', 10, 3);
add_action('added_post_meta', 'wp_cache_set_posts_last_changed');
add_action('updated_post_meta', 'wp_cache_set_posts_last_changed');
add_action('deleted_post_meta', 'wp_cache_set_posts_last_changed');
add_action('added_term_meta', 'wp_cache_set_terms_last_changed');
add_action('updated_term_meta', 'wp_cache_set_terms_last_changed');
add_action('deleted_term_meta', 'wp_cache_set_terms_last_changed');
create_initial_post_types();
register_post_type('book', ['public' => true, 'has_archive' => true, 'rewrite' => false, 'exclude_from_search' => false]);
register_post_type('wptests_pt', ['public' => true, 'rewrite' => false, 'exclude_from_search' => true]);
register_post_status('compat_protected', ['protected' => true, 'public' => false, 'label' => 'Compat protected']);
register_post_status('compat_private', ['private' => true, 'public' => false, 'label' => 'Compat private']);
add_action('doing_it_wrong_run', 'compat_record_notice', 10, 3);
add_action('deprecated_function_run', 'compat_record_deprecated', 10, 3);
add_action('deprecated_argument_run', 'compat_record_deprecated_argument', 10, 3);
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
 * An object with `__toString()`, for the odd values a query var or a clause piece may hold.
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
 *  a {@link Compat_Stringable}, `{"compat_array_object": entries}` an `ArrayObject`, anywhere in an array (the
 *  query-parse area's).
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
 * A value as plain data the driver can report (the query-parse area's, plus posts and comments as class and ID): an
 *  object becomes its class and properties (a `WP_Tax_Query` its class, `queries`, `relation` and `queried_terms`; a
 *  `WP_Post` or `WP_Comment` `"<class>:<ID>"`; a query its class; an `ArrayObject` its class and entries), never its object ID, and wpdb's placeholder escape
 *  in a string becomes `{placeholder}`.
 *
 * @return mixed
 */
function compat_plain($value, int $depth = 0)
{
    if (is_string($value))
    {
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
    if ($value instanceof WP_Post)
    {
        return get_class($value) . ':' . $value->ID;
    }
    if ($value instanceof WP_Comment)
    {
        return get_class($value) . ':' . $value->comment_ID;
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
 * The properties of a fresh `new WP_Query()`, read in WP_Query's scope, as plain data in declaration order.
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
 * What `fill_query_vars( array() )` answers, as plain data in its order.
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
 * The run baseline a step's `query_vars` differ from: fill_query_vars()'s defaults with the values parse_query()
 *  and get_posts() leave in them for an empty home query (the integer vars 0, `fields` `all`), then the keys
 *  `get_posts()` itself adds for that query on the seeded site, in the order it adds them (L1985-L2077 and
 *  L2475-L2480).
 *
 * @return array<string, mixed>
 */
function compat_run_vars_baseline(): array
{
    $filled = array_merge(compat_query_fill_defaults(), [
        'p' => 0, 'attachment_id' => 0, 'page_id' => 0, 'day' => 0, 'monthnum' => 0, 'year' => 0, 'w' => 0,
        'paged' => 0, 'fields' => 'all',
    ]);
    return $filled + [
        'ignore_sticky_posts' => false,
        'suppress_filters' => false,
        'cache_results' => true,
        'update_post_term_cache' => true,
        'update_menu_item_cache' => false,
        'lazy_load_term_meta' => true,
        'update_post_meta_cache' => true,
        'post_type' => '',
        'posts_per_page' => 5,
        'nopaging' => false,
        'comments_per_page' => '3',
        'no_found_rows' => false,
        'order' => 'DESC',
    ];
}

/**
 * `query_vars` as a diff against `$defaults` (the query-parse area's rule; the run baseline by default).
 *
 *  A value that is not an array is `{value}`. An array is up to five fields, each left out when empty: `leading`
 *  (the keys, in order, before the defaults' block), `changed` (default keys whose value differs), `added` (keys the
 *  defaults lack, in the array's order), `removed` (default keys the array lacks) and `order` (the whole key order,
 *  only when the rebuild would not give it). `leading` and `removed` are one comma-separated string when every key
 *  is a non-empty string without a comma ({@link compat_run_key_list()}), else the list. Rebuild: the `leading` keys, then the defaults' keys that are neither
 *  leading nor removed (in the defaults' order), then the `added` keys that are not leading; each takes its value
 *  from `changed` or `added`, else the default. With `order`, the keys are put in that order instead.
 *
 * @return array<string, mixed>
 */
function compat_query_vars_diff($query_vars, ?array $defaults = null): array
{
    if (!is_array($query_vars))
    {
        return ['value' => compat_plain($query_vars)];
    }
    $defaults ??= compat_run_vars_baseline();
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
            $diff[$field] = ('leading' === $field || 'removed' === $field) ? compat_run_key_list($value) : $value;
        }
    }
    if (null === $leading)
    {
        $diff['order'] = $keys;
    }
    return $diff;
}

/**
 * A list of keys as one comma-separated string when every key is a string without a comma (the common case), else
 *  the list itself.
 *
 * @return string|list<int|string>
 */
function compat_run_key_list(array $keys)
{
    foreach ($keys as $key)
    {
        if (!is_string($key) || str_contains($key, ',') || '' === $key)
        {
            return compat_plain($keys);
        }
    }
    return compat_plain(implode(',', $keys));
}

/**
 * The posts a query holds, as plain data: a list (keys 0..n-1) of `WP_Post`s (or of `WP_Comment`s) as
 *  `"<class>:<id>,<id>,.."` (the IDs in order); otherwise each entry by itself, a `WP_Post` as `"WP_Post:<ID>"`, an
 *  `id=>parent` row as its class and properties, an ID as itself; anything else through compat_plain().
 *
 * @return mixed
 */
function compat_run_posts($posts)
{
    if (!is_array($posts))
    {
        return compat_plain($posts);
    }
    if ([] !== $posts && array_is_list($posts))
    {
        foreach (['WP_Post' => 'ID', 'WP_Comment' => 'comment_ID'] as $class => $id)
        {
            $ids = [];
            foreach ($posts as $post)
            {
                if (!is_object($post) || get_class($post) !== $class)
                {
                    $ids = null;
                    break;
                }
                $ids[] = $post->$id;
            }
            if (null !== $ids)
            {
                return $class . ':' . implode(',', $ids);
            }
        }
    }
    $out = [];
    foreach ($posts as $key => $post)
    {
        if ($post instanceof stdClass && property_exists($post, 'ID'))
        {
            $out[$key] = ['class' => 'stdClass', 'props' => compat_plain(get_object_vars($post))];
        }
        else
        {
            $out[$key] = compat_plain($post);
        }
    }
    return $out;
}

/**
 * A query's state as a diff from a fresh query, read in WP_Query's scope: the run's properties (`posts`, `post`,
 *  `post_count`, `found_posts`, `max_num_pages`, `comments`, `comment_count`, every `is_*` flag, `request`,
 *  `query_cache_key`, `query_vars_changed` and `query_vars_hash`) that differ from a fresh query's, `query_vars` as
 *  a diff from the run baseline, and the run's properties the object no longer holds (`unset`).
 *
 * @return array<string, mixed>
 */
function compat_run_state(WP_Query $q): array
{
    $read = Closure::bind(static fn (WP_Query $q): array => get_object_vars($q), null, WP_Query::class);
    $vars = $read($q);
    $fresh = compat_query_fresh();
    $names = array_merge(['posts', 'post', 'post_count', 'found_posts', 'max_num_pages', 'comments', 'comment_count',
        'request', 'query_cache_key', 'query_vars_changed', 'query_vars_hash'], array_keys(compat_query_flags($q)));
    $props = [];
    $unset = [];
    foreach ($names as $name)
    {
        if (!array_key_exists($name, $vars))
        {
            $unset[] = $name;
            continue;
        }
        $value = 'posts' === $name || 'comments' === $name ? compat_run_posts($vars[$name]) : compat_plain($vars[$name]);
        if (!array_key_exists($name, $fresh) || $fresh[$name] !== $value)
        {
            $props[$name] = $value;
        }
    }
    $state = ['class' => get_class($q), 'props' => $props];
    if (array_key_exists('query_vars', $vars))
    {
        $state['query_vars'] = compat_query_vars_diff($vars['query_vars']);
    }
    else
    {
        $unset[] = 'query_vars';
    }
    if ($q instanceof Compat_Query_Override)
    {
        $state['calls'] = $q->compat_calls;
    }
    return $state + ['unset' => implode(',', $unset)];
}

/**
 * What a hook given `$this` saw of the query: the flags that differ from a fresh query's, `query_vars` as a diff,
 *  and `request`, `posts`, `found_posts` and `max_num_pages` as they were when the hook fired.
 *
 * @return array<string, mixed>
 */
function compat_run_this(WP_Query $q): array
{
    $fresh = compat_query_fresh();
    $flags = [];
    foreach (compat_query_flags($q) as $flag => $value)
    {
        if ($fresh[$flag] !== $value)
        {
            $flags[$flag] = $value;
        }
    }
    $read = Closure::bind(static fn (WP_Query $q): array => get_object_vars($q), null, WP_Query::class);
    $vars = $read($q);
    return [
        'flags' => $flags,
        'query_vars' => compat_query_vars_diff($vars['query_vars'] ?? null),
        'request' => array_key_exists('request', $vars) ? compat_plain($vars['request']) : ['unset' => true],
        'posts' => array_key_exists('posts', $vars) ? compat_run_posts($vars['posts']) : ['unset' => true],
        'found_posts' => $vars['found_posts'] ?? null,
        'max_num_pages' => $vars['max_num_pages'] ?? null,
    ];
}

/**
 * A hook argument as plain data: the step's query as `{"query": "this"}` with what it holds then
 *  ({@link compat_run_this()}), another query as `{"query": "other"}` with the same (the sticky posts' nested
 *  query), posts and rows as compat_run_posts() reports them.
 *
 * @return mixed
 */
function compat_run_argument($value)
{
    if ($value instanceof WP_Query)
    {
        return ['query' => $value === compat_run_query() ? 'this' : 'other', 'class' => get_class($value)]
            + compat_run_this($value);
    }
    if (is_array($value))
    {
        return compat_run_posts($value);
    }
    if ($value instanceof stdClass && property_exists($value, 'ID'))
    {
        return compat_run_posts([$value])[0];
    }
    return compat_plain($value);
}

/**
 * A property of a query read in WP_Query's scope (its private ones included), or `$default` when unset.
 *
 * @return mixed
 */
function compat_run_prop(WP_Query $q, string $name, $default = null)
{
    $read = Closure::bind(static fn (WP_Query $q): array => get_object_vars($q), null, WP_Query::class);
    $vars = $read($q);
    return array_key_exists($name, $vars) ? $vars[$name] : $default;
}

/**
 * The query the running step is about (null between steps).
 */
function compat_run_query(): ?WP_Query
{
    return $GLOBALS['compat_run_query'] ?? null;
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
 * Calls one of WP_Query's methods on `$q`, as the query-parse area's does: a plain method call on both sides,
 *  through a closure bound to WP_Query (so protected ones too). Under `SPEEDYSPEC_COMPAT_PORT` the class is the one
 *  the port declares; a method a {@link Compat_Query_Override} overrides runs the override, as PHP dispatches
 *  `$q->method()`.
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
 * The options get_posts() reads, read once before a step's log begins so the step records the query's statements,
 *  not the options API's.
 *
 * @return list<string>
 */
function compat_run_option_names(): array
{
    return ['posts_per_page', 'posts_per_rss', 'comments_per_page', 'show_on_front', 'page_on_front',
        'page_for_posts', 'sticky_posts', 'gmt_offset', 'timezone_string'];
}

/**
 * Sets each option given (through update_option(), or delete_option() for a null value), then empties the options
 *  cache so they are read back as MySQL holds them.
 */
function compat_run_options(array $options): void
{
    foreach ($options as $name => $value)
    {
        if (null === $value)
        {
            delete_option($name);
        }
        else
        {
            update_option($name, $value);
        }
    }
    if ([] !== $options)
    {
        wp_cache_delete('alloptions', 'options');
        wp_cache_delete('notoptions', 'options');
        foreach (array_keys($options) as $name)
        {
            wp_cache_delete($name, 'options');
        }
    }
}

/**
 * The hooks a `hooks-*` scenario records (39): the 37 get_posts() and set_found_posts() fire, in RC2's order, then
 *  `get_meta_sql` and `wp_cache_set_last_changed`, which calls it makes fire.
 *
 * @return list<string>
 */
function compat_run_hook_names(): array
{
    return ['pre_get_posts', 'wp_allow_query_attachment_by_filename', 'posts_search', 'posts_search_orderby',
        'posts_where', 'posts_join', 'comment_feed_join', 'comment_feed_where', 'comment_feed_groupby',
        'comment_feed_orderby', 'comment_feed_limits', 'posts_where_paged', 'posts_groupby', 'posts_join_paged',
        'posts_orderby', 'posts_distinct', 'post_limits', 'posts_fields', 'posts_clauses', 'posts_selection',
        'posts_where_request', 'posts_groupby_request', 'posts_join_request', 'posts_orderby_request',
        'posts_distinct_request', 'posts_fields_request', 'post_limits_request', 'posts_clauses_request',
        'posts_request', 'posts_pre_query', 'split_the_query', 'posts_request_ids', 'posts_results', 'the_preview',
        'the_posts', 'found_posts_query', 'found_posts', 'get_meta_sql', 'wp_cache_set_last_changed'];
}

/**
 * The hooks the snapshot recorder is on in every scenario, with its priority on each.
 *
 * @return list<array{0: string, 1: int, 2: string}>
 */
function compat_run_snapshot_hooks(): array
{
    return [
        ['posts_search', PHP_INT_MAX, 'compat_snapshot_record'],
        ['posts_where', PHP_INT_MAX, 'compat_snapshot_record'],
        ['posts_join', PHP_INT_MAX, 'compat_snapshot_record'],
        ['posts_groupby', PHP_INT_MAX, 'compat_snapshot_record'],
        ['posts_orderby', PHP_INT_MAX, 'compat_snapshot_record'],
        ['posts_pre_query', PHP_INT_MIN, 'compat_snapshot_pre_query'],
        ['posts_pre_query', PHP_INT_MAX, 'compat_snapshot_cache_input'],
    ];
}

/**
 * The snapshot recorder (priority `PHP_INT_MAX`, so it sees the piece as the WHERE steps and every callback built
 *  it): on `posts_search`, `posts_where`, `posts_join`, `posts_groupby` and `posts_orderby` of the step's own query it
 *  keeps the first argument, and at `posts_where` also the query_vars diff. It answers its argument unchanged.
 */
function compat_snapshot_record($piece, $q = null)
{
    if ($q instanceof WP_Query && $q === compat_run_query())
    {
        $name = substr(current_filter(), strlen('posts_'));
        $GLOBALS['compat_snapshots'][$name] = compat_plain($piece);
        if ('where' === $name)
        {
            $GLOBALS['compat_snapshots']['query_vars_at_where'] = compat_query_vars_diff($q->query_vars);
        }
    }
    return $piece;
}

/**
 * The snapshot recorder on `posts_pre_query` (priority `PHP_INT_MIN`, before any callback): keeps `$q->request`,
 *  which `posts_request` has already filtered. It answers its argument unchanged.
 */
function compat_snapshot_pre_query($posts, $q = null)
{
    if ($q instanceof WP_Query && $q === compat_run_query())
    {
        $GLOBALS['compat_snapshots']['request_at_pre_query'] = compat_plain($q->request ?? null);
        $GLOBALS['compat_request_at_pre_query'] = $q->request ?? null;
    }
    return $posts;
}

/**
 * The snapshot recorder on `posts_pre_query` (priority `PHP_INT_MAX`, after every callback): keeps what
 *  generate_cache_key() would be given (L3287-L3288), `$args` (`$q->query_vars` now) and `$sql` (`$q->request` with
 *  the selected fields replaced by `wp_posts.*`), for {@link compat_run_cache_input()} to report when the key is
 *  generated. It answers its argument unchanged.
 */
function compat_snapshot_cache_input($posts, $q = null)
{
    if ($q instanceof WP_Query && $q === compat_run_query())
    {
        $GLOBALS['compat_cache_input'] = ['args' => $q->query_vars, 'request' => $q->request ?? null];
    }
    return $posts;
}

/**
 * Keeps the last `posts_fields_request` and `posts_clauses_request` answer for the step's query (priority
 *  `PHP_INT_MAX`), the `$fields` generate_cache_key()'s SQL is built from. Hooked only when the scenario hooks one of
 *  the fields filters, so the other scenarios stay unhooked there.
 */
function compat_snapshot_fields($value, $q = null)
{
    if ($q instanceof WP_Query && $q === compat_run_query())
    {
        if ('posts_clauses_request' === current_filter())
        {
            $GLOBALS['compat_fields'] = ((array) $value)['fields'] ?? '';
        }
        else
        {
            $GLOBALS['compat_fields'] = $value;
        }
    }
    return $value;
}

/**
 * The `$fields` get_posts() selected (L2079-L2094, or the last fields filter's answer).
 */
function compat_run_fields(array $query_vars)
{
    global $wpdb;
    if (array_key_exists('compat_fields', $GLOBALS))
    {
        return $GLOBALS['compat_fields'];
    }
    switch ($query_vars['fields'] ?? '')
    {
        case 'ids':
            return "{$wpdb->posts}.ID";
        case 'id=>parent':
            return "{$wpdb->posts}.ID, {$wpdb->posts}.post_parent";
        default:
            return "{$wpdb->posts}.*";
    }
}

/**
 * The `( $args, $sql )` generate_cache_key() was given, when the step generated a key
 *  ({@link compat_run_generated()}); null otherwise.
 *
 * @return array<string, mixed>|null
 */
function compat_run_cache_input(bool $generated): ?array
{
    global $wpdb;
    $input = $GLOBALS['compat_cache_input'] ?? null;
    if (!$generated || null === $input)
    {
        return null;
    }
    $fields = compat_run_fields(is_array($input['args']) ? $input['args'] : []);
    $sql = is_string($input['request']) && is_string($fields)
        ? str_replace($fields, "{$wpdb->posts}.*", $input['request'])
        : null;
    return ['args' => compat_query_vars_diff($input['args']), 'sql' => compat_plain($sql)];
}

/**
 * Whether the step's get_posts() called generate_cache_key(), by RC2's own condition (L3256-L3287), evaluated from
 *  what the recorder saw rather than from `query_cache_key` (which init() never resets, so a reused query that
 *  generates the same key leaves it unchanged):
 *  - the run reached `posts_pre_query` (the snapshot recorder kept the vars and request after its last callback);
 *  - `$query_vars['cache_results']` is truthy then;
 *  - `$fields` (compat_run_fields()) is one of `wp_posts.*`, `wp_posts.ID, wp_posts.post_parent`, `wp_posts.ID`;
 *  - `$orderby` (with its `ORDER BY ` prefix) holds no ` RAND(` once upper-cased. It is read from `$old_request`, the
 *    request before `posts_request` (the request at `posts_pre_query` when `posts_request` has no scenario callback,
 *    else what a recorder at `PHP_INT_MIN` on `posts_request` kept): the line before the last of its
 *    `"\n\t\t\t\t\t "`-separated lines (L3217-L3223).
 *  Nothing here reads or writes the query beyond what the recorders kept, so `$q` is unchanged, and both sides
 *  derive it the same way.
 */
function compat_run_generated(): bool
{
    global $wpdb;
    $input = $GLOBALS['compat_cache_input'] ?? null;
    if (null === $input || !is_array($input['args']) || empty($input['args']['cache_results']))
    {
        return false;
    }
    $fields = compat_run_fields($input['args']);
    $cacheable = ["{$wpdb->posts}.*", "{$wpdb->posts}.ID, {$wpdb->posts}.post_parent", "{$wpdb->posts}.ID"];
    if (!in_array($fields, $cacheable, true))
    {
        return false;
    }
    $old_request = $GLOBALS['compat_old_request'] ?? ($GLOBALS['compat_request_at_pre_query'] ?? null);
    if (!is_string($old_request))
    {
        return false;
    }
    $lines = explode("\n\t\t\t\t\t ", $old_request);
    $orderby = count($lines) >= 2 ? $lines[count($lines) - 2] : '';
    return !str_contains(strtoupper($orderby), ' RAND(');
}

/**
 * Keeps the request before `posts_request` filters it (`$old_request`), for compat_run_generated(): hooked at
 *  `PHP_INT_MIN` on `posts_request` only when the scenario hooks `posts_request`. It answers its argument unchanged.
 */
function compat_snapshot_old_request($request, $q = null)
{
    if ($q instanceof WP_Query && $q === compat_run_query())
    {
        $GLOBALS['compat_old_request'] = $request;
    }
    return $request;
}

/**
 * Logs a statement on the `query` filter: finishes the one before (its answer is still in `$wpdb->last_result`,
 *  since wpdb flushes after the filter), then opens this one. It answers the statement unchanged.
 */
function compat_statement_log($sql)
{
    compat_statement_finish();
    $GLOBALS['compat_statements_open'] = $sql;
    if (is_string($sql))
    {
        $GLOBALS['compat_raw_statements'][] = $sql;
    }
    return $sql;
}

/**
 * Closes the open statement with its answer, read from `$wpdb` (the answer's keys sit beside `sql`):
 *  - a write (`INSERT`, `UPDATE`, `DELETE`, `REPLACE` and the schema statements): `{"affected": rows}`;
 *  - full post rows (`ID` and `post_title` among the columns): `{"posts": "<ID>,<ID>,.."}`, the rows being the
 *    seed's;
 *  - one column (get_col(), get_var(), `FOUND_ROWS()`): `{"ids": "<v>,<v>,.."}` when every value is a string of
 *    digits, else `{"col": [value, ...]}`;
 *  - `id=>parent` rows (`ID` and `post_parent` only): `{"columns": "ID,post_parent", "rows": "<ID>:<parent>,.."}`;
 *  - any other rows (the meta, term and user caches' priming): `{"columns": "<a>,<b>,..", "count": n, "md5": ..}`,
 *    the rows being the seed's; the md5 is over the rows in a canonical order ({@link compat_run_rows_md5()}).
 */
function compat_statement_finish(): void
{
    global $wpdb;
    if (!array_key_exists('compat_statements_open', $GLOBALS))
    {
        return;
    }
    $sql = $GLOBALS['compat_statements_open'];
    unset($GLOBALS['compat_statements_open']);
    $entry = ['sql' => compat_plain($sql)];
    if (!empty($GLOBALS['compat_unstable']) && is_string($entry['sql']))
    {
        // An unseeded RAND() order reaches the ID lists later statements are built from (the cache priming's
        // `IN (3,1,2)`): their IDs are reported sorted.
        $entry['sql'] = preg_replace_callback(
            '/IN \\(([0-9]+(?:, ?[0-9]+)*)\\)/',
            static function (array $m): string
            {
                $separator = str_contains($m[1], ', ') ? ', ' : ',';
                $ids = explode(',', str_replace(' ', '', $m[1]));
                sort($ids, SORT_NUMERIC);
                return 'IN (' . implode($separator, $ids) . ')';
            },
            $entry['sql']
        );
    }
    if (is_string($sql) && preg_match('/^\s*(create|alter|truncate|drop|insert|delete|update|replace)\s/i', $sql))
    {
        $entry += ['affected' => $wpdb->rows_affected];
    }
    else
    {
        $rows = is_array($wpdb->last_result) ? $wpdb->last_result : [];
        $columns = [] === $rows ? [] : array_keys(get_object_vars($rows[0]));
        $unstable = !empty($GLOBALS['compat_unstable']) && is_string($sql) && str_contains(strtoupper($sql), 'RAND(');
        if (in_array('ID', $columns, true) && in_array('post_title', $columns, true))
        {
            $ids = array_map(static fn ($row) => $row->ID, $rows);
            $entry += ['posts' => implode(',', $unstable ? compat_run_sorted($ids) : $ids)];
        }
        elseif (1 === count($columns))
        {
            $column = $columns[0];
            $values = array_map(static fn ($row) => compat_plain($row->$column), $rows);
            $values = $unstable ? compat_run_sorted($values) : $values;
            $digits = [] !== $values && [] === array_filter($values, static fn ($v) => !is_string($v) || !ctype_digit($v));
            $entry += $digits ? ['ids' => implode(',', $values)] : ['col' => $values];
        }
        else
        {
            $values = array_map(static fn ($row) => array_values(compat_plain(get_object_vars($row))), $rows);
            if ($unstable)
            {
                usort($values, static fn ($a, $b) => strcmp(json_encode($a), json_encode($b)));
            }
            $entry += ['ID', 'post_parent'] === $columns
                ? ['columns' => 'ID,post_parent', 'rows' => implode(',', array_map(static fn ($r) => implode(':', $r), $values))]
                : ['columns' => implode(',', $columns), 'count' => count($values), 'md5' => compat_run_rows_md5($values)];
        }
        if ($unstable)
        {
            $entry['order'] = 'unstable';
        }
    }
    $GLOBALS['compat_statements'][] = $entry;
}

/**
 * A list of IDs as `"int:<id>,<id>"` (every entry an int), `"str:<id>,<id>"` (every entry a string of digits), or as
 *  compat_plain() reports it otherwise.
 *
 * @return mixed
 */
function compat_run_id_list($ids)
{
    if (is_array($ids) && array_is_list($ids))
    {
        if ([] === array_filter($ids, static fn ($id) => !is_int($id)))
        {
            return 'int:' . implode(',', $ids);
        }
        if ([] === array_filter($ids, static fn ($id) => !is_string($id) || !ctype_digit($id)))
        {
            return 'str:' . implode(',', $ids);
        }
    }
    return compat_plain($ids);
}

/**
 * The digest of priming rows, independent of the order MySQL returned them in (rows tying on `ORDER BY t.name`
 *  come back in either order): each row's values encoded as `json_encode()` does by default (strings as MySQL sent
 *  them; `/` escaped as `\/` and non-ASCII as `\uXXXX`; invalid UTF-8 substituted), the encoded rows sorted by
 *  byte order (`strcmp`), joined by `\n`, then md5.
 */
function compat_run_rows_md5(array $rows): string
{
    $encoded = array_map(static fn ($row) => json_encode($row, JSON_INVALID_UTF8_SUBSTITUTE), $rows);
    usort($encoded, 'strcmp');
    return md5(implode("\n", $encoded));
}

/**
 * The values sorted, for an unseeded `RAND()` order: what the step returns is a set (a `"<class>:<ids>"` list has its
 *  IDs sorted).
 *
 * @return list<mixed>
 */
function compat_run_sorted($values)
{
    if (is_string($values) && preg_match('/^([A-Za-z_]+):([0-9,]*)$/', $values, $m))
    {
        $ids = explode(',', $m[2]);
        sort($ids, SORT_NUMERIC);
        return $m[1] . ':' . implode(',', $ids);
    }
    if (!is_array($values))
    {
        return $values;
    }
    $values = array_values($values);
    sort($values);
    return $values;
}

/**
 * The hook recorder of the `hooks-*` scenarios (priority `PHP_INT_MIN`): the hook and its arguments as passed (the
 *  step's query as {@link compat_run_this()}); for a hook given another query (the sticky posts' nested
 *  get_posts()), the hook's name and `"query": "other"` only. It answers its argument unchanged.
 */
function compat_hook_in(...$args)
{
    foreach ($args as $arg)
    {
        if ($arg instanceof WP_Query && $arg !== compat_run_query())
        {
            // Another query's run (the sticky posts' nested get_posts()): its name only.
            $GLOBALS['compat_hooks'][] = ['hook' => current_filter(), 'query' => 'other'];
            $GLOBALS['compat_hook_open'][] = null;
            return $args[0] ?? null;
        }
    }
    $entry = ['hook' => current_filter(), 'args' => array_map('compat_run_hook_argument', $args)];
    $GLOBALS['compat_hooks'][] = $entry;
    $index = count($GLOBALS['compat_hooks']) - 1;
    $GLOBALS['compat_hook_open'][] = $index;
    $GLOBALS['compat_hook_given'][$index] = compat_run_argument($args[0] ?? null);
    return $args[0] ?? null;
}

/**
 * The hook recorder of the `hooks-*` scenarios (priority `PHP_INT_MAX`): what the callbacks answered, kept on the
 *  entry {@link compat_hook_in()} opened. It answers its argument unchanged.
 */
function compat_hook_out(...$args)
{
    $index = array_pop($GLOBALS['compat_hook_open']);
    if (null !== $index && 'other' !== ($GLOBALS['compat_hooks'][$index]['query'] ?? null))
    {
        $first = $args[0] ?? null;
        // The answer, unless it is the argument the callbacks were given (then `{"same": "args.0"}`).
        $GLOBALS['compat_hooks'][$index]['returned'] = $first instanceof WP_Query
            ? compat_run_hook_argument($first)
            : (compat_run_argument($first) === ($GLOBALS['compat_hook_given'][$index] ?? null)
                ? '=args.0'
                : compat_run_argument($first));
    }
    return $args[0] ?? null;
}

/**
 * A hook argument as the hook recorders report it: as {@link compat_run_argument()}, except that a query's fields
 *  (`flags`, `query_vars`, `request`, `posts`, `found_posts`, `max_num_pages`) equal to what the step's previous
 *  report of that query (`this` or `other`) held are left out and named in `same` (they change at few of the 39
 *  hooks, and repeating them at each would bloat the corpus).
 *
 * @return mixed
 */
function compat_run_hook_argument($value)
{
    $plain = compat_run_argument($value);
    if ($value instanceof WP_Query)
    {
        $which = $plain['query'];
        $previous = $GLOBALS['compat_hook_vars'][$which] ?? [];
        $same = [];
        foreach (['flags', 'query_vars', 'request', 'posts', 'found_posts', 'max_num_pages'] as $field)
        {
            $now = $plain[$field];
            if (array_key_exists($field, $previous) && $previous[$field] === $now)
            {
                unset($plain[$field]);
                $same[] = $field;
            }
            $previous[$field] = $now;
        }
        $GLOBALS['compat_hook_vars'][$which] = $previous;
        if (6 === count($same))
        {
            return '=' . $which;
        }
        if ([] !== $same)
        {
            $plain['same'] = implode(',', $same);
        }
    }
    return $plain;
}

/**
 * The hooks a step's `record_hooks` names: all 39 for `true`, else the list given.
 *
 * @return list<string>
 */
function compat_run_recorded_hooks($record): array
{
    return true === $record ? compat_run_hook_names() : array_values((array) $record);
}

/**
 * Hooks the recorders of a `hooks-*` scenario on the hooks `record_hooks` names.
 */
function compat_run_add_hook_recorders($record): void
{
    foreach (compat_run_recorded_hooks($record) as $hook)
    {
        add_filter($hook, 'compat_hook_in', PHP_INT_MIN, 6);
        add_filter($hook, 'compat_hook_out', PHP_INT_MAX, 6);
    }
}

/**
 * Removes the recorders of a `hooks-*` scenario.
 */
function compat_run_remove_hook_recorders($record): void
{
    foreach (compat_run_recorded_hooks($record) as $hook)
    {
        remove_filter($hook, 'compat_hook_in', PHP_INT_MIN);
        remove_filter($hook, 'compat_hook_out', PHP_INT_MAX);
    }
}

/**
 * The salt of a cached value, symbolically: the groups whose `last_changed` (read with wp_cache_get(), so none is
 *  set) it is, joined as the salt is (`"posts"`, `"posts:terms"`, `"comment:posts"`, `"comment"`), or `"stale"`
 *  when it matches none.
 *
 * @param list<list<string>> $candidates
 * @return mixed
 */
function compat_run_salt($salt, array $candidates)
{
    foreach ($candidates as $groups)
    {
        $parts = [];
        foreach ($groups as $group)
        {
            $parts[] = wp_cache_get('last_changed', $group);
        }
        if (!in_array(false, $parts, true) && $salt === implode(':', $parts))
        {
            return implode(':', $groups);
        }
    }
    return 'stale';
}

/**
 * The query's cache key: `query_cache_key`, or the key an answering generate_cache_key() override gave.
 */
function compat_run_cache_key(WP_Query $q): string
{
    if ($q instanceof Compat_Query_Override && null !== $q->compat_cache_key)
    {
        return (string) $q->compat_cache_key;
    }
    return (string) compat_run_prop($q, 'query_cache_key', '');
}

/**
 * What the object cache holds after the step: the `post-queries` entry at `$q->query_cache_key`, each
 *  `comment-queries` `comment_feed:<md5>` entry of a comment statement the scenario ran (keyed by the md5 of the
 *  statement as reported, so the per-request placeholder does not reach the key), the `posts` group's
 *  `post_parent:N` keys present (`"<N>:<value as var_export()>,.."`), and the `outcome`.
 *
 * @return array<string, mixed>
 */
function compat_run_cache(WP_Query $q, bool $generated, bool $existed, bool $selected): array
{
    $key = compat_run_cache_key($q);
    $post_queries = null;
    if ('' !== $key)
    {
        $entry = wp_cache_get($key, 'post-queries');
        if (is_array($entry) && isset($entry['data']) && is_array($entry['data']))
        {
            $data = $entry['data'];
            $posts = $data['posts'] ?? null;
            if (is_array($posts) && !empty($GLOBALS['compat_unstable']))
            {
                $posts = compat_run_sorted($posts);
            }
            $post_queries = [
                'posts' => compat_run_id_list($posts),
                'found_posts' => $data['found_posts'] ?? null,
                'max_num_pages' => $data['max_num_pages'] ?? null,
                'salt' => compat_run_salt($entry['salt'] ?? null, [['posts'], ['posts', 'terms']]),
            ];
        }
        elseif (false !== $entry)
        {
            $post_queries = ['value' => compat_plain($entry)];
        }
    }
    $comment_queries = [];
    foreach (array_unique($GLOBALS['compat_raw_statements']) as $sql)
    {
        if (!str_starts_with($sql, 'SELECT ') || !str_contains($sql, 'comment_ID FROM '))
        {
            continue;
        }
        $entry = wp_cache_get('comment_feed:' . md5($sql), 'comment-queries');
        if (false === $entry)
        {
            continue;
        }
        $comment_queries[] = [
            'key' => 'comment_feed:' . md5(compat_plain($sql)),
            'ids' => compat_run_id_list(is_array($entry) ? ($entry['data'] ?? null) : $entry),
            'salt' => compat_run_salt(is_array($entry) ? ($entry['salt'] ?? null) : null, [['comment', 'posts'], ['comment']]),
        ];
    }
    $post_parents = [];
    foreach (compat_run_post_ids() as $id)
    {
        $parent = wp_cache_get('post_parent:' . $id, 'posts');
        if (false !== $parent)
        {
            $post_parents[] = $id . ':' . (is_scalar($parent) ? var_export($parent, true) : get_debug_type($parent));
        }
    }
    return [
        'post_queries' => $post_queries,
        'comment_queries' => $comment_queries,
        'post_parents' => implode(',', $post_parents),
        'outcome' => !$generated ? 'skip' : ($existed && !$selected ? 'hit' : 'miss'),
    ];
}

/**
 * Hooks a scenario's callbacks: each `[hook, callback, priority = 10, accepted_args = 2]`.
 *
 * @param list<array{0: string, 1: string, 2?: int, 3?: int}> $filters
 */
function compat_run_add_filters(array $filters): void
{
    foreach ($filters as $filter)
    {
        add_filter($filter[0], $filter[1], $filter[2] ?? 10, $filter[3] ?? 2);
    }
}

/**
 * Removes a scenario's callbacks.
 *
 * @param list<array{0: string, 1: string, 2?: int, 3?: int}> $filters
 */
function compat_run_remove_filters(array $filters): void
{
    foreach ($filters as $filter)
    {
        remove_filter($filter[0], $filter[1], $filter[2] ?? 10);
    }
}

/**
 * Whether any scenario callback is on a hook that changes the selected fields (or on `all`).
 *
 * @param list<array{0: string, 1: string, 2?: int, 3?: int}> $filters
 */
function compat_run_hooks_fields(array $filters): bool
{
    foreach ($filters as $filter)
    {
        if (in_array($filter[0], ['posts_fields', 'posts_clauses', 'posts_fields_request', 'posts_clauses_request', 'all'], true))
        {
            return true;
        }
    }
    return false;
}

/**
 * Runs one query and reports it.
 *
 *  `$args` is the query (scenario markers become objects). `$opts`:
 *  - `method`: `query` (the default: `$q->query( $args )`) or `get_posts` (the query and its vars set as query()
 *    sets them, then `$q->get_posts()`), through {@link compat_query_call()};
 *  - `reuse`: run on the query an earlier step kept (as `q`) rather than a new one;
 *  - `override`: a {@link Compat_Query_Override} with these overrides rather than a `WP_Query`;
 *  - `options`: options set before the step (a null value deletes one);
 *  - `user`: the user logged in (0 by default); `admin`: `is_admin()`; `main`: the query is `$wp_the_query`;
 *    `global`: the query is `$wp_query`;
 *  - `filters`: callbacks hooked for the step, each `[hook, callback, priority, accepted_args]`, removed after it;
 *  - `record_hooks`: the `hooks-*` recorders, on all 39 hooks (`true`) or on the hooks listed;
 *  - `unstable`: the order is an unseeded `RAND()`'s, so ids are reported sorted with `"order": "unstable"`;
 *  - `ext_object_cache`: `wp_using_ext_object_cache( true )` for the step;
 *  - `exclude_from_search`: every post type's `exclude_from_search` set to this for the step;
 *  - `preview`: report `preview_date_is_now`;
 *  - `then`: calls run after the query inside the step, each `[function, args]`, whose answers are reported.
 *
 * @return array<string, mixed>
 */
function compat_query_run($args, $opts = array()): array
{
    global $wpdb, $wp_post_types;
    $opts = compat_value($opts);
    $args = compat_value($args);
    if (!empty($opts['reuse']) && (SpeedySpecCompat::$vars['q'] ?? null) instanceof WP_Query)
    {
        $q = SpeedySpecCompat::$vars['q'];
    }
    elseif (isset($opts['override']))
    {
        $q = new Compat_Query_Override();
        $q->compat_overrides = $opts['override'];
    }
    else
    {
        $q = new WP_Query();
    }
    SpeedySpecCompat::$vars['q'] = $q;
    compat_run_options($opts['options'] ?? []);
    wp_set_current_user((int) ($opts['user'] ?? 0));
    if (!empty($opts['admin']))
    {
        $GLOBALS['current_screen'] = new Compat_Screen(true);
    }
    else
    {
        unset($GLOBALS['current_screen']);
    }
    if (!empty($opts['main']))
    {
        $GLOBALS['wp_the_query'] = $q;
    }
    else
    {
        unset($GLOBALS['wp_the_query']);
    }
    if (!empty($opts['global']))
    {
        $GLOBALS['wp_query'] = $q;
    }
    else
    {
        unset($GLOBALS['wp_query']);
    }
    $excluded = null;
    if (array_key_exists('exclude_from_search', $opts))
    {
        $excluded = [];
        foreach ($wp_post_types as $name => $type)
        {
            $excluded[$name] = $type->exclude_from_search;
            $type->exclude_from_search = (bool) $opts['exclude_from_search'];
        }
    }
    if (!empty($opts['ext_object_cache']))
    {
        wp_using_ext_object_cache(true);
    }
    // The options get_posts() reads, so the log holds the query's statements rather than the options API's.
    foreach (compat_run_option_names() as $name)
    {
        get_option($name);
    }
    $filters = $opts['filters'] ?? [];
    compat_run_add_filters($filters);
    if ([] !== array_filter($filters, static fn ($filter) => 'posts_request' === $filter[0]))
    {
        add_filter('posts_request', 'compat_snapshot_old_request', PHP_INT_MIN, 2);
    }
    if (compat_run_hooks_fields($filters))
    {
        add_filter('posts_fields_request', 'compat_snapshot_fields', PHP_INT_MAX, 2);
        add_filter('posts_clauses_request', 'compat_snapshot_fields', PHP_INT_MAX, 2);
    }
    if (!empty($opts['record_hooks']))
    {
        compat_run_add_hook_recorders($opts['record_hooks']);
    }
    $GLOBALS['compat_unstable'] = !empty($opts['unstable']);
    $GLOBALS['compat_run_query'] = $q;
    $GLOBALS['compat_snapshots'] = [];
    $GLOBALS['compat_hooks'] = [];
    $GLOBALS['compat_hook_open'] = [];
    $GLOBALS['compat_hook_vars'] = [];
    $GLOBALS['compat_hook_given'] = [];
    unset($GLOBALS['compat_cache_input'], $GLOBALS['compat_fields'], $GLOBALS['compat_old_request'],
        $GLOBALS['compat_request_at_pre_query']);
    $GLOBALS['compat_statements'] = [];
    $key_before = compat_run_cache_key($q);
    $existed = '' !== $key_before && false !== wp_cache_get($key_before, 'post-queries');
    $queries_before = $wpdb->num_queries;
    compat_reset_notices();
    add_filter('query', 'compat_statement_log', PHP_INT_MAX);

    $attempt = compat_attempt_raw(static function () use ($q, $args, $opts)
    {
        if ('get_posts' === ($opts['method'] ?? 'query'))
        {
            $q->query = wp_parse_args($args);
            $q->query_vars = $q->query;
            return compat_query_call($q, 'get_posts', []);
        }
        return compat_query_call($q, 'query', [$args]);
    });
    $then = [];
    foreach ($opts['then'] ?? [] as [$function, $then_args])
    {
        $then[] = compat_attempt(static fn () => $function(...compat_value($then_args)));
    }

    compat_statement_finish();
    remove_filter('query', 'compat_statement_log', PHP_INT_MAX);
    $queries = $wpdb->num_queries - $queries_before;
    unset($GLOBALS['compat_run_query']);
    if (!empty($opts['record_hooks']))
    {
        compat_run_remove_hook_recorders($opts['record_hooks']);
    }
    remove_filter('posts_request', 'compat_snapshot_old_request', PHP_INT_MIN);
    remove_filter('posts_fields_request', 'compat_snapshot_fields', PHP_INT_MAX);
    remove_filter('posts_clauses_request', 'compat_snapshot_fields', PHP_INT_MAX);
    compat_run_remove_filters($filters);
    if (!empty($opts['ext_object_cache']))
    {
        wp_using_ext_object_cache(false);
    }
    if (null !== $excluded)
    {
        foreach ($excluded as $name => $value)
        {
            $wp_post_types[$name]->exclude_from_search = $value;
        }
    }

    // The step generated a key when RC2's condition held (compat_run_generated()); it hit when the key was in the cache
    // before the step (seen by an earlier step and still held) and no posts SELECT (the request or the split ID
    // request, both `WHERE 1=1`) ran.
    $key_after = compat_run_cache_key($q);
    $generated = compat_run_generated() && '' !== $key_after;
    if ($generated)
    {
        $existed = in_array($key_after, $GLOBALS['compat_seen_keys'], true)
            && false !== wp_cache_get($key_after, 'post-queries');
    }
    $selected = false;
    foreach ($GLOBALS['compat_statements'] as $statement)
    {
        if (is_string($statement['sql']) && str_contains($statement['sql'], "FROM {$wpdb->posts}")
            && str_contains($statement['sql'], 'WHERE 1=1'))
        {
            $selected = true;
        }
    }
    if ('' !== $key_after)
    {
        $GLOBALS['compat_seen_keys'][] = $key_after;
    }
    if (array_key_exists('returned', $attempt))
    {
        $attempt['result'] = $attempt['returned'];
        unset($attempt['returned']);
        $attempt['result'] = compat_run_posts($attempt['result']);
        if (is_array($attempt['result']) || is_string($attempt['result']))
        {
            if (!empty($opts['unstable']))
            {
                $attempt['result'] = compat_run_sorted($attempt['result']);
            }
        }
    }
    $state = compat_run_state($q);
    if (!empty($opts['unstable']) && isset($state['props']['posts']))
    {
        $state['props']['posts'] = compat_run_sorted($state['props']['posts']);
        unset($state['props']['post']);
        $state['order'] = 'unstable';
    }
    $read = Closure::bind(static fn (WP_Query $q): array => get_object_vars($q), null, WP_Query::class);
    $vars = $read($q);
    $fields = $vars['query_vars']['fields'] ?? null;
    $lazy = null;
    if (!array_key_exists('threw', $attempt) && !in_array($fields, ['ids', 'id=>parent'], true)
        && !empty($vars['query_vars']['lazy_load_term_meta']))
    {
        $lazy = [];
        foreach (is_array($vars['posts'] ?? null) ? $vars['posts'] : [] as $post)
        {
            $lazy[] = is_object($post) ? ($post->ID ?? null) : $post;
        }
        if (!empty($opts['unstable']))
        {
            $lazy = compat_run_sorted($lazy);
        }
        $lazy = compat_run_id_list($lazy);
    }
    // Values the snapshots share with the state are given as `{"same": "<where>"}` rather than repeated.
    $snapshots = $GLOBALS['compat_snapshots'] + ['cache_key_input' => compat_run_cache_input($generated)];
    $state_vars = $state['query_vars'] ?? null;
    if (array_key_exists('query_vars_at_where', $snapshots) && $snapshots['query_vars_at_where'] === $state_vars)
    {
        $snapshots['query_vars_at_where'] = '=state.query_vars';
    }
    if (is_array($snapshots['cache_key_input']))
    {
        if ($snapshots['cache_key_input']['args'] === $state_vars)
        {
            $snapshots['cache_key_input']['args'] = '=state.query_vars';
        }
        if (array_key_exists('request_at_pre_query', $snapshots)
            && $snapshots['cache_key_input']['sql'] === $snapshots['request_at_pre_query'])
        {
            $snapshots['cache_key_input']['sql'] = '=snapshots.request_at_pre_query';
        }
    }
    $request = array_key_exists('request', $vars) ? compat_plain($vars['request']) : ['unset' => true];
    if (array_key_exists('request_at_pre_query', $snapshots) && $snapshots['request_at_pre_query'] === $request)
    {
        $snapshots['request_at_pre_query'] = '=request';
    }
    if (array_key_exists('request', $state['props']) && $state['props']['request'] === $request)
    {
        $state['props']['request'] = '=request';
    }
    if (array_key_exists('result', $attempt) && array_key_exists('posts', $state['props'])
        && $attempt['result'] === $state['props']['posts'] && [] !== $attempt['result'])
    {
        $attempt['result'] = '=state.props.posts';
    }
    $report = [
        'request' => $request,
        'statements' => $GLOBALS['compat_statements'],
        'num_queries' => $queries,
        'hooks' => $GLOBALS['compat_hooks'],
        'snapshots' => $snapshots,
    ] + $attempt + [
        'state' => $state,
        'cache' => compat_run_cache($q, $generated, $existed, $selected),
        'lazy' => $lazy,
    ];
    if (!empty($opts['preview']))
    {
        $first = is_array($vars['posts'] ?? null) ? reset($vars['posts']) : false;
        $report['preview_date_is_now'] = is_object($first) && isset($first->post_date)
            ? $first->post_date === current_time('mysql')
            : null;
    }
    if ([] !== $then)
    {
        $report['then'] = $then;
    }
    return $report + compat_diagnostics();
}

/**
 * Runs a call, answering `['returned' => value]` (the value itself, not yet plain data), or `['threw' => class,
 *  'message' => ..]` when it throws.
 *
 * @return array<string, mixed>
 */
function compat_attempt_raw(callable $call): array
{
    try
    {
        return ['returned' => $call()];
    }
    catch (Throwable $e)
    {
        return ['threw' => get_class($e), 'message' => $e->getMessage()];
    }
}

/**
 * Runs a call, answering `['returned' => plain value]`, or `['threw' => class, 'message' => ..]` when it throws.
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
 * Calls one of the deprecated lazy-load methods on a new query and reports its answer and the notice it raises.
 *
 * @return array<string, mixed>
 */
function compat_query_deprecated($method, $args): array
{
    $q = new WP_Query();
    compat_reset_notices();
    return compat_attempt(static fn () => compat_query_call($q, $method, compat_value($args))) + compat_diagnostics();
}

/**
 * Changes the site between two queries of a scenario, as WordPress's own APIs do, and reports what the change
 *  answered and the statements it ran:
 *  - `posts_last_changed`, `terms_last_changed`, `comments_last_changed`: the `wp_cache_set_*_last_changed()`;
 *  - `update_post_meta`, `add_post_meta`, `delete_post_meta` (`[post, key, value]`);
 *  - `set_object_terms` (`[post, terms, taxonomy, append]`), `remove_object_terms` (`[post, terms, taxonomy]`);
 *  - `insert_term` (`[name, taxonomy, args]`), `delete_term` (`[term, taxonomy]`);
 *  - `update_post` (`[post, fields]`: the row updated, then clean_post_cache() and
 *    wp_cache_set_posts_last_changed(), what wp_update_post() ends with);
 *  - `delete_post` (`[post]`: the row and its meta deleted, then the same);
 *  - `insert_comment` (`[comment_ID, post]`: an approved comment row, then clean_comment_cache());
 *  - `delete_comment` (`[comment_ID]`: the row deleted, then clean_comment_cache());
 *  - `sticky` (`[ids]`: update_option( 'sticky_posts' )).
 *
 * @return array<string, mixed>
 */
function compat_mutate($op, $args = array()): array
{
    global $wpdb;
    compat_reset_notices();
    $args = compat_value($args);
    $GLOBALS['compat_statements'] = [];
    add_filter('query', 'compat_statement_log', PHP_INT_MAX);
    $attempt = compat_attempt(static function () use ($wpdb, $op, $args)
    {
        switch ($op)
        {
            case 'posts_last_changed':
                return wp_cache_set_posts_last_changed();
            case 'terms_last_changed':
                return wp_cache_set_terms_last_changed();
            case 'comments_last_changed':
                return wp_cache_set_comments_last_changed();
            case 'update_post_meta':
                return update_post_meta(...$args);
            case 'add_post_meta':
                return add_post_meta(...$args);
            case 'delete_post_meta':
                return delete_post_meta(...$args);
            case 'set_object_terms':
                return wp_set_object_terms(...$args);
            case 'remove_object_terms':
                return wp_remove_object_terms(...$args);
            case 'insert_term':
                return wp_insert_term(...$args);
            case 'delete_term':
                return wp_delete_term(...$args);
            case 'update_post':
                $wpdb->update($wpdb->posts, $args[1], ['ID' => $args[0]]);
                clean_post_cache($args[0]);
                wp_cache_set_posts_last_changed();
                return true;
            case 'delete_post':
                $post = get_post($args[0]);
                $wpdb->delete($wpdb->postmeta, ['post_id' => $args[0]]);
                $wpdb->delete($wpdb->posts, ['ID' => $args[0]]);
                if ($post)
                {
                    clean_post_cache($post);
                }
                wp_cache_set_posts_last_changed();
                return true;
            case 'insert_comment':
                $date = compat_run_date(3000 + (int) $args[0]);
                $wpdb->insert($wpdb->comments, [
                    'comment_ID' => $args[0], 'comment_post_ID' => $args[1], 'comment_author' => 'New',
                    'comment_date' => $date, 'comment_date_gmt' => $date, 'comment_content' => 'New comment',
                    'comment_approved' => '1', 'comment_type' => 'comment',
                ]);
                clean_comment_cache($args[0]);
                return true;
            case 'delete_comment':
                $wpdb->delete($wpdb->comments, ['comment_ID' => $args[0]]);
                clean_comment_cache($args[0]);
                return true;
            case 'sticky':
                return update_option('sticky_posts', $args[0]);
            default:
                throw new LogicException("compat_mutate does not know $op");
        }
    });
    compat_statement_finish();
    remove_filter('query', 'compat_statement_log', PHP_INT_MAX);
    return $attempt + ['statements' => $GLOBALS['compat_statements']] + compat_diagnostics();
}

/**
 * Reads term or comment meta after a query (the lazy loaders' trigger) and reports the answer and the statements it
 *  ran: `[type, id, key]` through get_metadata().
 *
 * @return array<string, mixed>
 */
function compat_read_meta($type, $id, $key = ''): array
{
    compat_reset_notices();
    $GLOBALS['compat_statements'] = [];
    add_filter('query', 'compat_statement_log', PHP_INT_MAX);
    $attempt = compat_attempt(static fn () => get_metadata($type, $id, $key, '' !== $key));
    compat_statement_finish();
    remove_filter('query', 'compat_statement_log', PHP_INT_MAX);
    return $attempt + ['statements' => $GLOBALS['compat_statements']] + compat_diagnostics();
}

/**
 * Records the baselines in full, so a replay can rebuild every step's full state from its diff.
 *
 * @return array<string, mixed>
 */
function compat_run_defaults(): array
{
    return [
        'props' => compat_query_fresh(),
        'fill_query_vars' => compat_query_fill_defaults(),
        'run_query_vars' => compat_run_vars_baseline(),
        'base' => compat_run_base(),
        'clock' => compat_run_clock(),
        'post_ids' => compat_run_post_ids(),
        'hooks' => compat_run_hook_names(),
    ];
}

/**
 * A query whose overridable methods are overridden, each only when `$compat_overrides` names it: an overridden call
 *  is recorded (method, arguments, and the flags at the call) in `$compat_calls`, then, unless its entry is
 *  `["answer", value]`, runs the parent's method. `set_found_posts()` is declared private here, as WP_Query's is: PHP
 *  never dispatches WP_Query's own call to it, and it throws if it is ever called.
 */
class Compat_Query_Override extends WP_Query
{
    /** @var array<string, mixed> What each overridden method does, by method. */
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
        $this->compat_calls[] = ['method' => $method, 'args' => compat_plain($args), 'flags' => array_keys(array_filter(compat_query_flags($this)))];
        return true;
    }

    /**
     * Whether the entry for `$method` gives its answer.
     */
    private function compat_answers(string $method): bool
    {
        $entry = $this->compat_overrides[$method] ?? null;
        return is_array($entry) && 2 === count($entry) && 'answer' === ($entry[0] ?? null);
    }

    public function parse_search(&$query_vars)
    {
        if ($this->compat_on('parse_search', [$query_vars]) && $this->compat_answers('parse_search'))
        {
            return $this->compat_overrides['parse_search'][1];
        }
        return parent::parse_search($query_vars);
    }

    protected function parse_search_order(&$query_vars)
    {
        if ($this->compat_on('parse_search_order', [$query_vars]) && $this->compat_answers('parse_search_order'))
        {
            return $this->compat_overrides['parse_search_order'][1];
        }
        return parent::parse_search_order($query_vars);
    }

    protected function parse_orderby($orderby)
    {
        if ($this->compat_on('parse_orderby', [$orderby]) && $this->compat_answers('parse_orderby'))
        {
            return $this->compat_overrides['parse_orderby'][1];
        }
        return parent::parse_orderby($orderby);
    }

    protected function parse_order($order)
    {
        if ($this->compat_on('parse_order', [$order]) && $this->compat_answers('parse_order'))
        {
            return $this->compat_overrides['parse_order'][1];
        }
        return parent::parse_order($order);
    }

    public function set($query_var, $value)
    {
        $this->compat_on('set', [$query_var, $value]);
        parent::set($query_var, $value);
    }

    /** @var string|null The key an answering generate_cache_key() override gave (query_cache_key stays unset then). */
    public $compat_cache_key = null;

    protected function generate_cache_key(array $args, $sql)
    {
        if ($this->compat_on('generate_cache_key', [$args, $sql]) && $this->compat_answers('generate_cache_key'))
        {
            return $this->compat_cache_key = $this->compat_overrides['generate_cache_key'][1];
        }
        return parent::generate_cache_key($args, $sql);
    }

    public function fill_query_vars($query_vars)
    {
        $filled = parent::fill_query_vars($query_vars);
        if ($this->compat_on('fill_query_vars', [$query_vars]) && is_array($this->compat_overrides['fill_query_vars']))
        {
            foreach ($this->compat_overrides['fill_query_vars'] as $name => $value)
            {
                $filled[$name] = $value;
            }
        }
        return $filled;
    }

    public function parse_tax_query(&$query_vars)
    {
        if ($this->compat_on('parse_tax_query', [$query_vars]) && is_array($this->compat_overrides['parse_tax_query']))
        {
            foreach ($this->compat_overrides['parse_tax_query'] as $name => $value)
            {
                $query_vars[$name] = $value;
            }
        }
        parent::parse_tax_query($query_vars);
    }

    public function parse_query($query = '')
    {
        if ($this->compat_on('parse_query', [$query]) && null !== $this->compat_overrides['parse_query'])
        {
            $query = $this->compat_overrides['parse_query'];
        }
        parent::parse_query($query);
    }

    public function init()
    {
        $this->compat_on('init', []);
        parent::init();
    }

    public function get_posts()
    {
        if ($this->compat_on('get_posts', []) && $this->compat_answers('get_posts'))
        {
            return $this->compat_overrides['get_posts'][1];
        }
        return parent::get_posts();
    }

    /**
     * Never called: WP_Query's own call reaches WP_Query's private method, not this one.
     */
    private function set_found_posts($query_vars, $limits)
    {
        $this->compat_calls[] = ['method' => 'set_found_posts'];
        throw new LogicException('Compat_Query_Override::set_found_posts() must never be called');
    }
}

/*
 * The callbacks scenarios hook (named functions, never closures). Each answers as its name says.
 */

/** On an action: does nothing (so the hook has a callback). */
function compat_hook_noop(...$args)
{
    return $args[0] ?? null;
}

/** On `posts_where` (or any `*where*` filter): appends a condition on the author. */
function compat_filter_where_append($where)
{
    global $wpdb;
    return $where . " AND {$wpdb->posts}.post_author IN (1, 3)";
}

/** On `posts_where`: sets `posts_per_page` to 2 on the query it is given, which changes `LIMIT`. */
function compat_filter_where_set_ppp($where, $q)
{
    $q->query_vars['posts_per_page'] = 2;
    return $where;
}

/** On `posts_join`: joins the post meta. */
function compat_filter_join_meta($join)
{
    global $wpdb;
    return $join . " LEFT JOIN {$wpdb->postmeta} AS compat_pm ON ( {$wpdb->posts}.ID = compat_pm.post_id AND compat_pm.meta_key = 'color' )";
}

/** On `posts_groupby`: groups by ID. */
function compat_filter_groupby_id($groupby)
{
    global $wpdb;
    return "{$wpdb->posts}.ID";
}

/** On `posts_orderby`: orders by title. */
function compat_filter_orderby_title($orderby)
{
    global $wpdb;
    return "{$wpdb->posts}.post_title ASC";
}

/** On `posts_distinct`: `DISTINCT`. */
function compat_filter_distinct($distinct)
{
    return 'DISTINCT';
}

/** On `post_limits`: `LIMIT 0, 2`. */
function compat_filter_limits_two($limits)
{
    return 'LIMIT 0, 2';
}

/** On `posts_fields`: adds a constant column. */
function compat_filter_fields_extra($fields)
{
    return $fields . ', 1 AS test_post_fields';
}

/** On `posts_clauses`: adds a constant column to `fields`. */
function compat_filter_clauses_extra($clauses)
{
    $clauses['fields'] .= ', 2 AS test_post_clauses';
    return $clauses;
}

/** On `posts_fields`: selects ID and title only, which makes the query uncacheable. */
function compat_filter_fields_replace($fields)
{
    global $wpdb;
    return "{$wpdb->posts}.ID, {$wpdb->posts}.post_title";
}

/** On `posts_fields_request`: selects every column again. */
function compat_filter_fields_all($fields)
{
    global $wpdb;
    return "{$wpdb->posts}.*";
}

/** On `posts_clauses`/`posts_clauses_request`: answers an empty array. */
function compat_filter_clauses_empty($clauses)
{
    return [];
}

/** On `posts_clauses`: answers a string. */
function compat_filter_clauses_string($clauses)
{
    return 'x';
}

/** On `posts_clauses`: answers the clauses as an object. */
function compat_filter_clauses_object($clauses)
{
    return (object) $clauses;
}

/** On `posts_clauses`: answers only `where` and `fields`. */
function compat_filter_clauses_missing($clauses)
{
    return ['where' => $clauses['where'], 'fields' => $clauses['fields']];
}

/** On `posts_clauses`: makes `where` an array (interpolated as `Array`). */
function compat_filter_clauses_array_where($clauses)
{
    $clauses['where'] = [' AND 1=1'];
    return $clauses;
}

/** On `posts_clauses`: makes `limits` a Stringable object. */
function compat_filter_clauses_stringable_limits($clauses)
{
    $clauses['limits'] = new Compat_Stringable('LIMIT 0, 3');
    return $clauses;
}

/** On `posts_where_request`: makes `where` an array. */
function compat_filter_where_array($where)
{
    return [$where];
}

/** On `posts_request`: appends a space. */
function compat_filter_request_space($request)
{
    return $request . ' ';
}

/** On `posts_request_ids`: appends a space. */
function compat_filter_request_ids_space($request)
{
    return $request . ' ';
}

/** On `posts_pre_query`: answers null (WordPress runs the query). */
function compat_filter_pre_query_null($posts)
{
    return null;
}

/** On `posts_pre_query`: answers an empty array. */
function compat_filter_pre_query_empty($posts)
{
    return [];
}

/** On `posts_pre_query`: answers ids 3, 1 and 2. */
function compat_filter_pre_query_ids($posts)
{
    return [3, 1, 2];
}

/** On `posts_pre_query`: answers posts 2 and 1 as objects. */
function compat_filter_pre_query_objects($posts)
{
    return [get_post(2), get_post(1)];
}

/** On `posts_pre_query`: answers rows of ID and parent (live `stdClass` objects). */
function compat_filter_pre_query_rows($posts)
{
    $one = new stdClass();
    $one->ID = '31';
    $one->post_parent = '30';
    $two = new stdClass();
    $two->ID = '30';
    $two->post_parent = '0';
    return [$one, $two];
}

/** On `posts_pre_query`: answers the rows of {@link compat_filter_pre_query_rows()} in an `ArrayObject`. */
function compat_filter_pre_query_array_object($posts)
{
    return new ArrayObject(compat_filter_pre_query_rows($posts));
}

/**
 * On `posts_results`: answers the posts in an `ArrayObject`, except to the sticky posts' nested `get_posts()` (which
 *  ignores sticky posts), so the outer query's sticky loop meets the object.
 */
function compat_filter_posts_array_object($posts, $q)
{
    return $q->get('ignore_sticky_posts') ? $posts : new ArrayObject($posts);
}

/** On `posts_pre_query`: answers ids no post has, so `get_post()` gives null for each. */
function compat_filter_pre_query_missing($posts)
{
    return [999, 998];
}

/** On `posts_pre_query`: answers the string `x`. */
function compat_filter_pre_query_x($posts)
{
    return 'x';
}

/** On `posts_pre_query`: answers ids and sets `found_posts` and `max_num_pages` on the query. */
function compat_filter_pre_query_found($posts, $q)
{
    $q->found_posts = 9;
    $q->max_num_pages = 4;
    return [1, 2];
}

/** On `split_the_query`: always splits. */
function compat_filter_split_true($split)
{
    return true;
}

/** On `split_the_query`: never splits. */
function compat_filter_split_false($split)
{
    return false;
}

/** On `found_posts_query`: counts seven rows. */
function compat_filter_found_posts_query($sql)
{
    return 'SELECT 7';
}

/** On `found_posts_query`: counts minus five rows. */
function compat_filter_found_posts_query_negative($sql)
{
    return 'SELECT -5';
}

/** On `found_posts`: answers -3. */
function compat_filter_found_posts_negative($found)
{
    return -3;
}

/** On `found_posts`: answers the string `'4'`. */
function compat_filter_found_posts_string($found)
{
    return '4';
}

/** On `found_posts`: answers 2.7. */
function compat_filter_found_posts_float($found)
{
    return 2.7;
}

/** On `posts_results`/`the_posts`: reverses the posts. */
function compat_filter_posts_reverse($posts)
{
    return is_array($posts) ? array_reverse($posts) : $posts;
}

/** On `the_posts`: keeps the first post only. */
function compat_filter_posts_first($posts)
{
    return is_array($posts) ? array_slice($posts, 0, 1) : $posts;
}

/** On `posts_results`: replaces the posts by post 1. */
function compat_filter_posts_replace($posts)
{
    return [get_post(1)];
}

/** On `posts_search`: answers a fixed condition. */
function compat_filter_search_fixed($search)
{
    return ' AND 1=1';
}

/** On `posts_search_orderby`: orders by title. */
function compat_filter_search_orderby($orderby)
{
    global $wpdb;
    return "{$wpdb->posts}.post_title DESC";
}

/** On `wp_query_search_exclusion_prefix`: `#`. */
function compat_filter_exclusion_prefix_hash($prefix)
{
    return '#';
}

/** On `post_search_columns`: `post_content` only. */
function compat_filter_search_columns_content($columns)
{
    return ['post_content'];
}

/** On `post_search_columns`: `post_title` with an unsupported column. */
function compat_filter_search_columns_bogus($columns)
{
    return ['post_title', 'post_bogus'];
}

/** On `post_search_columns`: only an unsupported column. */
function compat_filter_search_columns_only_bogus($columns)
{
    return ['post_bogus'];
}

/** On `post_search_columns`: changes `posts_per_page` through the aliased query vars of the query. */
function compat_filter_search_columns_alias($columns, $search, $q)
{
    $q->query_vars['posts_per_page'] = 1;
    return $columns;
}

/** On `comment_feed_join`: appends a join on the comment meta. */
function compat_filter_comment_feed_join($join)
{
    global $wpdb;
    return $join . " LEFT JOIN {$wpdb->commentmeta} AS compat_cm ON ( {$wpdb->comments}.comment_ID = compat_cm.comment_id )";
}

/** On `comment_feed_where`: appends a condition on the comment ID. */
function compat_filter_comment_feed_where($where)
{
    global $wpdb;
    return $where . " AND {$wpdb->comments}.comment_ID > 1";
}

/** On `comment_feed_groupby`: groups by comment ID. */
function compat_filter_comment_feed_groupby($groupby)
{
    global $wpdb;
    return "{$wpdb->comments}.comment_ID";
}

/** On `comment_feed_orderby`: orders by comment ID. */
function compat_filter_comment_feed_orderby($orderby)
{
    return 'comment_ID ASC';
}

/** On `comment_feed_limits`: `LIMIT 2`. */
function compat_filter_comment_feed_limits($limits)
{
    return 'LIMIT 2';
}

/** On `comment_feed_orderby`/`comment_feed_limits`: answers an empty string. */
function compat_filter_empty_string($value)
{
    return '';
}

/** On `the_preview`: answers post 1 in place of the preview. */
function compat_filter_the_preview($post)
{
    return 1;
}

/** On `pre_get_posts`: unsets `posts_per_page` and `fields` (fill_query_vars() refills `fields`), sets `post_type`, and marks the vars changed. */
function compat_action_pre_get_posts_change($q)
{
    unset($q->query_vars['posts_per_page'], $q->query_vars['fields'], $q->query_vars['m']);
    $q->query_vars['post_type'] = 'page';
    // A private property, set as a plugin with a bound closure or reflection would.
    compat_query_props($q, ['query_vars_changed' => false]);
}

/** On `pre_get_posts`: empties `s` (the search then runs nothing). */
function compat_action_pre_get_posts_empty_s($q)
{
    $q->query_vars['s'] = '';
}

/** On `parse_query`: sets `ignore_sticky_posts`. */
function compat_action_ignore_sticky($q)
{
    $q->set('ignore_sticky_posts', true);
}

/** On `parse_query`: excludes the sticky post 11. */
function compat_action_not_in_sticky($q)
{
    $q->set('post__not_in', [11]);
}

/** On `pre_option_sticky_posts`: answers the string `'11'` as the only sticky post. */
function compat_filter_sticky_string($value)
{
    return ['11'];
}

/** On `pre_option_sticky_posts`: answers a string, not an array. */
function compat_filter_sticky_scalar($value)
{
    return '3';
}

/**
 * A reader of the global query, on a hook not given `$this` (`posts_selection`, `option_sticky_posts`,
 *  `sanitize_title`, `wp_allow_query_attachment_by_filename`): records what `$GLOBALS['wp_query']` holds and writes
 *  `query_vars['compat_mark']` on it. It answers its first argument unchanged.
 */
function compat_global_mark($value = null)
{
    $query = $GLOBALS['wp_query'] ?? null;
    $hook = current_filter();
    $GLOBALS['compat_hooks'][] = [
        'hook' => $hook,
        'global' => $query instanceof WP_Query ? compat_run_this($query) : null,
    ];
    if ($query instanceof WP_Query)
    {
        $query->query_vars['compat_mark'] = $hook;
    }
    return $value;
}

/**
 * On `gettext`: reads the global query as compat_global_mark() does, and marks the translation, so the notice it
 *  reaches shows that it passed through `__()`.
 */
function compat_filter_gettext_global($translation)
{
    return 'translated: ' . compat_global_mark($translation);
}

/**
 * On `all`: records each hook's name while the step's query runs, leaving out the options API's and wpdb's own.
 */
function compat_hook_all(...$args)
{
    $hook = $args[0] ?? null;
    if (is_string($hook) && null !== compat_run_query()
        && !preg_match('/^(?:pre_option(?:_.*)?|default_option_.*|option_.*|pre_wp_load_alloptions|'
            . 'wp_autoload_values_to_autoload|pre_cache_alloptions|alloptions|query)$/', $hook))
    {
        $GLOBALS['compat_hooks'][] = ['all' => $hook];
    }
    return $hook;
}

/**
 * Prepares each scenario once the driver is loaded: one scenario's state never reaches the next (a fresh request
 *  reseeds; the object cache is flushed), and the snapshot recorder is hooked. The query-loop and query-functions
 *  areas, which load this file as their base (they define `SPEEDYSPEC_COMPAT_QUERY_RUN_SHARED` first), call it from
 *  their own speedyspec_compat_area_setup().
 */
function compat_run_prepare(): void
{
    global $wpdb;
    if (($GLOBALS['speedyspec_compat_clock'] ?? null) !== compat_run_clock())
    {
        throw new LogicException('every query-run scenario freezes the clock at ' . compat_run_clock());
    }
    SpeedySpecCompat::$report_globals = false;
    SpeedySpecCompat::$exact_bytes = true;
    // wpdb escapes the % of a LIKE value with a random string per request, which a step reports as a fixed one.
    SpeedySpecCompat::$placeholder = $wpdb->placeholder_escape();
    wp_cache_flush();
    wp_using_ext_object_cache(false);
    $GLOBALS['compat_seen_keys'] = [];
    $GLOBALS['compat_raw_statements'] = [];
    $GLOBALS['compat_statements'] = [];
    $GLOBALS['compat_hooks'] = [];
    $GLOBALS['compat_snapshots'] = [];
    unset($GLOBALS['wp_the_query'], $GLOBALS['wp_query'], $GLOBALS['current_screen']);
    wp_set_current_user(0);
    foreach (compat_run_snapshot_hooks() as [$hook, $priority, $callback])
    {
        add_filter($hook, $callback, $priority, 2);
    }
    compat_reset_notices();
}

if (!defined('SPEEDYSPEC_COMPAT_QUERY_RUN_SHARED'))
{
    /**
     * Prepares each query-run scenario: {@link compat_run_prepare()}.
     */
    function speedyspec_compat_area_setup(): void
    {
        compat_run_prepare();
    }
}
