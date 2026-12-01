<?php

declare(strict_types=1);

/**
 * Sets up the query-loop scenarios the same way on both sides, and is the base the query-functions area's setup
 *  loads: WordPress's own `WP_Query` with its loop, comment loop, postdata, conditionals and magic methods; the
 *  `query.php` functions; `WP`, `WP_Rewrite` and the link and template functions a request reaches.
 *
 *  It loads `compat/query-run/setup.php` as its base (defining `SPEEDYSPEC_COMPAT_QUERY_RUN_SHARED` first, so that
 *  file leaves speedyspec_compat_area_setup() to this one): the files, the tables, phase 3's seed, the clock, the
 *  statement log, the notice recorders and the compact encoding are that area's, unchanged. Beside them it loads
 *  `post-template.php` (is_page_template(), get_the_content()), `link-template.php`, `general-template.php`,
 *  `feed.php` (get_default_feed()), `class-wp-rewrite.php`, `rewrite.php`, `class-wp.php` with
 *  `class-wp-matchesmapregex.php`, `comment-template.php` (pings_open(), which WP::send_headers() asks),
 *  `author-template.php` (get_the_author()) and `category-template.php` (a `%category%` permalink), and defines
 *  default-constants.php's time constants and l10n.php's locale switches (no-ops) when they are missing.
 *  Under `SPEEDYSPEC_COMPAT_PORT` it skips what the query area declares: `class-wp-query.php` and `query.php` are not
 *  loaded once `WP_Query` and `have_posts()` exist (the base's guards), and the hooks default-filters.php L490 and
 *  L499-L500 register are the area's to register. `WP` and `WP_Rewrite` are WordPress's on both sides.
 *
 *  Randomness. wp_rand() is declared here, before pluggable.php loads, as a fixed sequence (a 31-bit linear
 *  congruential generator, `state = (state * 1103515245 + 12345) mod 2^31`, answering `min + state mod (max - min + 1)`,
 *  with WordPress's defaults 0 and 4294967295); the port binds the same sequence at its `Random` port. Each step starts
 *  it again at seed 20261201 (a step's `seed` gives another) and seeds `mt_srand()` with the same number, so PHP's
 *  shuffle() agrees on both sides. The protocol a native `Random` binding follows: the state is
 *  `$GLOBALS['compat_rand_state']`, set by compat_rand_reset() at three points (each scenario's
 *  speedyspec_compat_area_setup(), the start of each compat_loop() step and of each compat_fn() step, with the step's
 *  `seed`); each wp_rand() call advances it once. `shuffle()` stays PHP's (its MT19937 under `mt_srand()`), unless the
 *  binding reproduces `php_mt_rand_range()` exactly. MySQL's unseeded `ORDER BY RAND()` (the random-content pool's
 *  `ORDER BY RAND() LIMIT 1000`, an `orderby` `rand` query) is run as `ORDER BY RAND(20261201)` by a `query` filter
 *  after the statement log, so the log keeps RC2's bytes and the order is MySQL's seeded one.
 *
 *  The seed is phase 3's (compat/query-run/setup.php's docblock) plus:
 *  - posts 80-84 (`post`, published), whose content holds `<!--nextpage-->` in each form generate_postdata() splits:
 *    80 four plain pages; 81 a leading `<!--nextpage-->`; 82 the newline forms; 83 the block delimiters around a
 *    `<!--nextpage-->` with newlines; 84 a block-delimited leading `<!--nextpage-->` and a trailing one; 80, 82 and 84
 *    by author 1, 81 and 83 by author 3; 80 dated 1980-09-09 06:30:00;
 *  - `_wp_old_slug` `old-five` and `_wp_old_date` `2025-11-05` on post 5, `_wp_old_slug` `old-six` and
 *    `_wp_old_date` `2025-11-06` on post 6;
 *  - page 32 `privacy-policy` (author 1), the `wp_page_for_privacy_policy` option;
 *  - the `randomable` post type `quote` (public, has_archive, rewrite slug `quotes`), posts 90-95: 90-93 published,
 *    94 a draft, 95 published with a password; `MAX(ID)` is 95, above 50, unless a step's `max_id` caches another;
 *  - `sticky_posts` empty (a scenario's `options` set them);
 *  - the options a request reads: `home` and `siteurl` `http://example.org`, `permalink_structure` empty (a scenario's
 *    compat_permalinks() step sets one), `blog_charset` `UTF-8`, `html_type` `text/html`, `blogname`, `page_on_front`
 *    0, `page_for_posts` 0, `rewrite_rules` empty.
 *  Taxonomies and post types are registered again once `$wp_rewrite` and `$wp` exist, so their permastructs and query
 *  vars are WordPress's.
 *
 *  Each compat_loop() step runs its calls and reports, after each, through {@link compat_loop_report()}: the answer,
 *  the cursor (`current_post`, `in_the_loop`, `before_loop`, the post, `post_count` and the comment loop's), the true
 *  flags, the globals (decision 6's: `post`, `id`, `authordata`, `currentday`, `currentmonth`, `page`, `pages`,
 *  `multipage`, `more`, `numpages`, `comment`, and which query `wp_query` and `wp_the_query` hold), the hooks the
 *  recorders saw (with the cursor of each query a hook was given), the statements with `num_queries`, the overridden
 *  calls, and the notices. Values are compact: a `WP_Post` is `"WP_Post:<id>"`, a `WP_User` `"WP_User:<id>"`, a
 *  `WP_Comment` `"WP_Comment:<id>"`, a `WP_Term` `"WP_Term:<id>"`, a query `"q"` (the step's), `"main"` (the request's
 *  `$wp_the_query`) or `"other:<class>"`, an unset global `"{unset}"`.
 *
 *  Hooks the scenarios add are the named functions below, never closures.
 */

if (!function_exists('wp_rand'))
{
    /**
     * The fixed sequence every random number of the scenarios comes from (the docblock's generator): pluggable.php's
     *  wp_rand() is not loaded.
     */
    function wp_rand($min = null, $max = null)
    {
        $min = null === $min ? 0 : (int) $min;
        $max = null === $max ? 4294967295 : (int) $max;
        if ($max < $min)
        {
            [$min, $max] = [$max, $min];
        }
        $state = ($GLOBALS['compat_rand_state'] ?? 20261201);
        $state = ($state * 1103515245 + 12345) % 2147483648;
        $GLOBALS['compat_rand_state'] = $state;
        return $min + $state % ($max - $min + 1);
    }
}

/**
 * Starts the random sequence and PHP's Mersenne Twister again at `$seed`.
 */
function compat_rand_reset(int $seed = 20261201): void
{
    $GLOBALS['compat_rand_state'] = $seed;
    mt_srand($seed);
}

if (!defined('SPEEDYSPEC_COMPAT_QUERY_RUN_SHARED'))
{
    define('SPEEDYSPEC_COMPAT_QUERY_RUN_SHARED', true);
}
require_once __DIR__ . '/../query-run/setup.php';

if (!function_exists('get_locale'))
{
    /** The site locale: l10n.php is not loaded. */
    function get_locale()
    {
        return 'en_US';
    }
}
if (!function_exists('switch_to_locale'))
{
    /** Switches nothing: l10n.php is not loaded (WP_Rewrite::get_random_base() asks). */
    function switch_to_locale($locale)
    {
        return false;
    }
}
if (!function_exists('restore_previous_locale'))
{
    /** Restores nothing: l10n.php is not loaded. */
    function restore_previous_locale()
    {
        return false;
    }
}
if (!function_exists('is_rtl'))
{
    /** Left to right: l10n.php is not loaded. */
    function is_rtl()
    {
        return false;
    }
}

// default-constants.php's wp_initial_constants() times, which WordPress defines before any of these files load.
foreach (['MINUTE_IN_SECONDS' => 60, 'HOUR_IN_SECONDS' => 3600, 'DAY_IN_SECONDS' => 86400,
    'WEEK_IN_SECONDS' => 604800, 'MONTH_IN_SECONDS' => 2592000, 'YEAR_IN_SECONDS' => 31536000] as $speedyspec_name => $speedyspec_value)
{
    if (!defined($speedyspec_name))
    {
        define($speedyspec_name, $speedyspec_value);
    }
}

require_once ABSPATH . WPINC . '/post-template.php';
require_once ABSPATH . WPINC . '/link-template.php';
require_once ABSPATH . WPINC . '/general-template.php';
require_once ABSPATH . WPINC . '/feed.php';
// pings_open(), which WP::send_headers() asks of a singular request.
require_once ABSPATH . WPINC . '/comment-template.php';
// get_the_category(), which a `%category%` permalink asks.
require_once ABSPATH . WPINC . '/category-template.php';
// get_the_author(), which thePost.php's loop asks.
require_once ABSPATH . WPINC . '/author-template.php';
require_once ABSPATH . WPINC . '/class-wp-rewrite.php';
require_once ABSPATH . WPINC . '/rewrite.php';
require_once ABSPATH . WPINC . '/class-wp.php';
require_once ABSPATH . WPINC . '/class-wp-matchesmapregex.php';

/**
 * A seeded post row of this area (compat_run_post_row()'s defaults), dated `$date` when given.
 *
 * @return array<string, int|string>
 */
function compat_base_post_row(int $id, string $type, string $status, int $author, array $more = []): array
{
    return compat_run_post_row($id, $type, $status, $author, 0, $more);
}

/**
 * The rows, meta and options the docblock lists beyond phase 3's seed, inserted with explicit IDs.
 */
function compat_base_seed(): void
{
    global $wpdb;
    $wpdb->suppress_errors(true);
    foreach ([
        80 => [1, 'Page 0<!--nextpage-->Page 1<!--nextpage-->Page 2<!--nextpage-->Page 3'],
        81 => [3, '<!--nextpage-->Page 1<!--nextpage-->Page 2<!--nextpage-->Page 3'],
        82 => [1, "Page 0\n<!--nextpage-->\nPage 1\nhas a line break\n<!--nextpage-->Page 2<!--nextpage-->\n\nPage 3"],
        83 => [3, "<!-- wp:paragraph -->\n<p>A</p>\n<!-- /wp:paragraph -->\n\n<!-- wp:nextpage -->\n<!--nextpage-->\n"
            . "<!-- /wp:nextpage -->\n\n<!-- wp:paragraph -->\n<p>B</p>\n<!-- /wp:paragraph -->"],
        84 => [1, "<!-- wp:nextpage --><!--nextpage--><!-- /wp:nextpage -->Lead\n<!--nextpage-->"],
    ] as $id => [$author, $content])
    {
        $more = ['post_content' => $content];
        if (80 === $id)
        {
            $more += ['post_date' => '1980-09-09 06:30:00', 'post_date_gmt' => '1980-09-09 06:30:00'];
        }
        $wpdb->insert('wp_posts', compat_base_post_row($id, 'post', 'publish', $author, $more));
    }
    $wpdb->insert('wp_posts', compat_base_post_row(32, 'page', 'publish', 1, [
        'post_name' => 'privacy-policy', 'post_title' => 'Privacy Policy',
    ]));
    foreach ([90 => 'publish', 91 => 'publish', 92 => 'publish', 93 => 'publish', 94 => 'draft', 95 => 'publish'] as $id => $status)
    {
        $wpdb->insert('wp_posts', compat_base_post_row($id, 'quote', $status, 1, [
            'post_name' => "quote-$id", 'post_title' => "Quote $id", 'post_password' => 95 === $id ? 'secret' : '',
        ]));
    }
    foreach ([
        [5, '_wp_old_slug', 'old-five'], [5, '_wp_old_date', '2025-11-05'],
        [6, '_wp_old_slug', 'old-six'], [6, '_wp_old_date', '2025-11-06'],
    ] as [$post, $key, $value])
    {
        $wpdb->insert('wp_postmeta', ['post_id' => $post, 'meta_key' => $key, 'meta_value' => $value]);
    }
    foreach (array_merge(range(80, 84)) as $id)
    {
        $wpdb->insert('wp_term_relationships', ['object_id' => $id, 'term_taxonomy_id' => 1]);
    }
    $wpdb->query("UPDATE wp_term_taxonomy SET count = count + 5 WHERE term_taxonomy_id = 1");
    // No sticky posts unless a scenario sets them, as the PHPUnit suites run.
    $wpdb->query("UPDATE wp_options SET option_value = 'a:0:{}' WHERE option_name = 'sticky_posts'");
    foreach ([
        'home' => 'http://example.org',
        'siteurl' => 'http://example.org',
        'permalink_structure' => '',
        'blog_charset' => 'UTF-8',
        'html_type' => 'text/html',
        'blogname' => 'Compat',
        'page_on_front' => '0',
        'page_for_posts' => '0',
        'wp_page_for_privacy_policy' => '32',
        'rewrite_rules' => '',
        'category_base' => '',
        'tag_base' => '',
    ] as $name => $value)
    {
        $wpdb->insert('wp_options', ['option_name' => $name, 'option_value' => $value, 'autoload' => 'on']);
    }
    $wpdb->suppress_errors(false);
    wp_cache_flush();
}

compat_base_seed();

// The request's environment, as the PHPUnit bootstrap sets it.
$_SERVER['SERVER_PROTOCOL'] = 'HTTP/1.1';
$_SERVER['HTTP_HOST'] = 'example.org';
$_SERVER['SERVER_NAME'] = 'example.org';
$_SERVER['REQUEST_METHOD'] = 'GET';
$_SERVER['REMOTE_ADDR'] = '127.0.0.1';
$_SERVER['PHP_SELF'] = '/index.php';
$_SERVER['REQUEST_URI'] = '/';
unset($_SERVER['HTTPS'], $_SERVER['PATH_INFO']);
$GLOBALS['PHP_SELF'] = '/index.php';

$GLOBALS['wp_rewrite'] = new WP_Rewrite();
$GLOBALS['wp'] = new WP();
/**
 * Registers the seed's taxonomies and post types (and the query vars rest-api.php and the sitemaps add on `init`,
 *  which this area does not load), as the base does but with `$wp_rewrite` and `$wp` in place, so their permastructs,
 *  rewrite slugs and query vars are WordPress's. compat_permalinks() runs it again once a permalink structure is set,
 *  as the suites call create_initial_taxonomies() after set_permalink_structure(): a taxonomy's or post type's
 *  permastruct is only added under pretty permalinks.
 */
function compat_base_register(): void
{
    create_initial_taxonomies();
    register_taxonomy('testtax', ['post', 'attachment'], ['public' => true]);
    register_taxonomy('wptests_tax', ['post', 'book'], [
        'hierarchical' => true,
        'query_var' => 'wptests_tax',
        'rewrite' => ['hierarchical' => true],
        'public' => true,
    ]);
    register_taxonomy('noqv', 'post', ['public' => true, 'query_var' => false]);
    create_initial_post_types();
    register_post_type('book', ['public' => true, 'has_archive' => true, 'rewrite' => false, 'exclude_from_search' => false]);
    register_post_type('wptests_pt', ['public' => true, 'rewrite' => false, 'exclude_from_search' => true]);
    register_post_type('quote', [
        'public' => true, 'has_archive' => true, 'randomable' => true, 'rewrite' => ['slug' => 'quotes'],
        'exclude_from_search' => false,
    ]);
    foreach (['rest_route', 'sitemap', 'sitemap-subtype'] as $var)
    {
        $GLOBALS['wp']->add_query_var($var);
    }
}

compat_base_register();
if (!SPEEDYSPEC_COMPAT_PORT)
{
    // default-filters.php L490 and L499-L500: the query area registers them under the port.
    add_action('template_redirect', 'wp_old_slug_redirect');
    add_action('wp_after_insert_post', 'wp_random_content_flush_rewrite_rules_for_post', 10, 4);
    add_action('after_delete_post', 'wp_random_content_flush_rewrite_rules_for_post', 10, 2);
}
// The rest of default-filters.php a request reaches.
add_filter('option_wp_random_base', '_wp_filter_taxonomy_base');
add_filter('option_category_base', '_wp_filter_taxonomy_base');
add_filter('option_tag_base', '_wp_filter_taxonomy_base');
add_action('wp_loaded', 'compat_hook_noop');
do_action('wp_loaded');
add_filter('query', 'compat_base_seed_rand', PHP_INT_MAX);

/**
 * On `query`, after the statement log: runs every unseeded `ORDER BY RAND()` (the random-content pool's
 *  `ORDER BY RAND() LIMIT 1000`, an `orderby` `rand` query) as MySQL's seeded `RAND(20261201)`, so the order is the
 *  same on every run (the log keeps RC2's bytes).
 */
function compat_base_seed_rand($sql)
{
    return is_string($sql) ? str_replace('ORDER BY RAND()', 'ORDER BY RAND(20261201)', $sql) : $sql;
}

/**
 * Starts a step's statement log (compat_statement_log() on `query` at `PHP_INT_MAX`), with compat_base_seed_rand()
 *  moved after it, so the log sees each statement as WordPress wrote it.
 */
function compat_base_log_start(): void
{
    add_filter('query', 'compat_statement_log', PHP_INT_MAX);
    remove_filter('query', 'compat_base_seed_rand', PHP_INT_MAX);
    add_filter('query', 'compat_base_seed_rand', PHP_INT_MAX);
}

/**
 * Ends a step's statement log.
 */
function compat_base_log_stop(): void
{
    compat_statement_finish();
    remove_filter('query', 'compat_statement_log', PHP_INT_MAX);
}

/**
 * Sets the permalink structure (and, with `$options`, options the rewrite rules read: `wp_random_base`,
 *  `category_base`, `show_on_front`, ..), registers the seed's taxonomies and post types again
 *  (compat_base_register()) and the endpoints given, and regenerates the rewrite rules, as
 *  WP_UnitTestCase::set_permalink_structure(), create_initial_taxonomies() and flush_rewrite_rules() do. Reports the structure and the number of
 *  rules.
 *
 * @return array<string, mixed>
 */
function compat_permalinks($structure, $options = array(), $endpoints = array()): array
{
    global $wp_rewrite;
    compat_run_options(compat_base_value($options));
    $wp_rewrite->init();
    $wp_rewrite->set_permalink_structure($structure);
    compat_base_register();
    foreach ($endpoints as $endpoint)
    {
        add_rewrite_endpoint(...$endpoint);
    }
    $wp_rewrite->flush_rules();
    wp_cache_delete('alloptions', 'options');
    $rules = get_option('rewrite_rules');
    return ['structure' => $wp_rewrite->permalink_structure, 'rules' => is_array($rules) ? count($rules) : $rules];
}

/**
 * The exception a captured redirect throws in place of the `exit` after wp_redirect(), as the PHPUnit suites'
 *  `wp_redirect` filter does.
 */
final class Compat_Redirect extends RuntimeException
{
}

/**
 * On `wp_redirect` (priority 10): keeps the location and status, then throws {@link Compat_Redirect}, so the request
 *  ends where WordPress would `exit`.
 */
function compat_filter_wp_redirect($location, $status)
{
    $GLOBALS['compat_redirect'] = ['location' => $location, 'status' => $status];
    throw new Compat_Redirect('redirect');
}

/**
 * On `wp_redirect` (priority 10): keeps the location and status, and answers `false`, so no redirect is sent and the
 *  request goes on (the suites' prevent_redirects()).
 */
function compat_filter_wp_redirect_prevent($location, $status)
{
    $GLOBALS['compat_redirect'] = ['location' => $location, 'status' => $status];
    return false;
}

/**
 * On `old_slug_redirect_url`: keeps the URL and answers `false` (the old-slug suites' filter).
 */
function compat_filter_old_slug_url_capture($url)
{
    $GLOBALS['compat_redirect'] = ['old_slug_url' => $url];
    return false;
}

/** On `old_slug_redirect_url`/`old_slug_redirect_post_id`: answers `0`. */
function compat_filter_zero($value)
{
    return 0;
}

/** On a filter: answers `''`. */
function compat_filter_empty($value)
{
    return '';
}

/** On a filter: answers `false`. */
function compat_filter_false($value)
{
    return false;
}

/** On a filter: answers `true`. */
function compat_filter_true($value)
{
    return true;
}

/** On a filter: answers `null`. */
function compat_filter_null($value)
{
    return null;
}

/** On a filter: answers `1`. */
function compat_filter_one($value)
{
    return 1;
}

/** On a filter: answers `'0'`. */
function compat_filter_zero_string($value)
{
    return '0';
}

/** On `old_slug_redirect_post_id`: answers post 7. */
function compat_filter_post_seven($value)
{
    return 7;
}

/**
 * The scenario JSON's markers as PHP values, beyond compat_value()'s: `{"compat_post": id}` the post (get_post()),
 *  `{"compat_fake_post": fields}` a `WP_Post` made from the fields (never stored), `{"compat_user": id}` the user,
 *  `{"compat_term": id}` the term, `{"compat_query": "q"|"main"}` the step's query or `$wp_the_query`,
 *  `{"compat_permalink": id}` the post's permalink, `{"compat_preview_link": id}` its preview link,
 *  `{"compat_home": path}` home_url( path ), `{"compat_stringable": text}` and `{"compat_object": fields}` as
 *  compat_value() makes them.
 *
 * @return mixed
 */
function compat_base_value($value)
{
    if (!is_array($value))
    {
        return $value;
    }
    if (1 === count($value))
    {
        $key = array_key_first($value);
        $inner = $value[$key];
        switch ($key)
        {
            case 'compat_post':
                return get_post($inner);
            case 'compat_fake_post':
                return new WP_Post((object) compat_base_value($inner));
            case 'compat_user':
                return get_userdata($inner);
            case 'compat_term':
                return get_term($inner);
            case 'compat_query':
                return 'main' === $inner ? ($GLOBALS['wp_the_query'] ?? null) : (SpeedySpecCompat::$vars['q'] ?? null);
            case 'compat_permalink':
                return get_permalink($inner);
            case 'compat_preview_link':
                return get_preview_post_link($inner);
            case 'compat_attachment_link':
                return get_attachment_link($inner);
            case 'compat_home':
                return home_url($inner);
            case 'compat_object':
            case 'compat_stringable':
                return compat_value($value);
        }
    }
    $out = [];
    foreach ($value as $key => $item)
    {
        $out[$key] = compat_base_value($item);
    }
    return $out;
}

/**
 * Which query an object is: `"q"` (the step's), `"main"` (`$wp_the_query`), `"other:<class>"`, or the value as
 *  compat_base_plain() reports it when it is not a query.
 *
 * @return mixed
 */
function compat_base_which($value)
{
    if (!$value instanceof WP_Query)
    {
        return compat_base_plain($value);
    }
    $q = SpeedySpecCompat::$vars['q'] ?? null;
    if ($value === $q)
    {
        return 'q';
    }
    if ($value === ($GLOBALS['wp_the_query'] ?? null))
    {
        return 'main';
    }
    return 'other:' . get_class($value);
}

/**
 * A value as compact plain data: a `WP_Post`, `WP_User`, `WP_Comment` or `WP_Term` as `"<class>:<id>"`, a
 *  `WP_Post_Type` as `"WP_Post_Type:<name>"`, a query as
 *  {@link compat_base_which()}, a list of posts as compat_run_posts() reports it, arrays item by item; anything else
 *  as compat_plain().
 *
 * @return mixed
 */
function compat_base_plain($value, int $depth = 0)
{
    if ($value instanceof WP_Post)
    {
        return 'WP_Post:' . $value->ID;
    }
    if ($value instanceof WP_User)
    {
        return 'WP_User:' . $value->ID;
    }
    if ($value instanceof WP_Comment)
    {
        return 'WP_Comment:' . $value->comment_ID;
    }
    if ($value instanceof WP_Term)
    {
        return 'WP_Term:' . $value->term_id;
    }
    if ($value instanceof WP_Post_Type)
    {
        return 'WP_Post_Type:' . $value->name;
    }
    if ($value instanceof WP_Query)
    {
        return compat_base_which($value);
    }
    if (is_array($value) && $depth < 8)
    {
        if ([] !== $value && array_is_list($value))
        {
            $posts = compat_run_posts($value);
            if (is_string($posts))
            {
                return $posts;
            }
        }
        $out = [];
        foreach ($value as $key => $item)
        {
            $out[$key] = compat_base_plain($item, $depth + 1);
        }
        return $out;
    }
    return compat_plain($value, $depth);
}

/**
 * Named values as one compact line: `name=<json>` joined by spaces, each value as JSON (slashes unescaped, invalid
 *  UTF-8 substituted; the seed's text is ASCII).
 *
 * @param array<string, mixed> $values
 */
function compat_base_line(array $values): string
{
    $out = [];
    foreach ($values as $name => $value)
    {
        $out[] = $name . '=' . json_encode($value, JSON_UNESCAPED_SLASHES | JSON_PRESERVE_ZERO_FRACTION | JSON_INVALID_UTF8_SUBSTITUTE);
    }
    return implode(' ', $out);
}

/**
 * The globals decision 6 lists, as compact plain data (`"{unset}"` for one that is not set), in one line
 *  (compat_base_line()).
 */
function compat_base_globals(): string
{
    $out = [];
    foreach (['post', 'id', 'authordata', 'currentday', 'currentmonth', 'page', 'pages', 'multipage', 'more',
        'numpages', 'comment'] as $name)
    {
        $out[$name] = array_key_exists($name, $GLOBALS) ? compat_base_plain($GLOBALS[$name]) : '{unset}';
    }
    foreach (['wp_query', 'wp_the_query'] as $name)
    {
        $out[$name] = array_key_exists($name, $GLOBALS) ? compat_base_which($GLOBALS[$name]) : '{unset}';
    }
    return compat_base_line($out);
}

/**
 * A query's loop state, read in WP_Query's scope, in one line (compat_base_line()): the post and comment cursors,
 *  the counts, and the flags that are not false as a comma-separated list (one that is neither true nor false as
 *  `flag=<json>`).
 */
function compat_base_cursor(WP_Query $q): string
{
    $read = Closure::bind(static fn (WP_Query $q): array => get_object_vars($q), null, WP_Query::class);
    $vars = $read($q);
    $get = static fn (string $name) => array_key_exists($name, $vars) ? compat_base_plain($vars[$name]) : '{unset}';
    $flags = [];
    foreach (compat_query_flags($q) as $flag => $value)
    {
        if (true === $value)
        {
            $flags[] = $flag;
        }
        elseif (false !== $value)
        {
            $flags[] = $flag . '=' . json_encode(compat_plain($value));
        }
    }
    return compat_base_line([
        'current_post' => $get('current_post'),
        'in_the_loop' => $get('in_the_loop'),
        'before_loop' => $get('before_loop'),
        'post' => $get('post'),
        'post_count' => $get('post_count'),
        'current_comment' => $get('current_comment'),
        'comment' => $get('comment'),
        'comment_count' => $get('comment_count'),
        'flags' => implode(',', $flags),
    ]);
}

/**
 * A query's state as a diff from a fresh query (compat_run_state(), query-run's), or `"=previous"` when it is what
 *  the scenario last reported for the same query (compat_base_which() names it): a hook given `$this` and every
 *  call report carry it, so a property written outside the cursor is seen too.
 *
 * @return mixed
 */
function compat_base_state(WP_Query $q)
{
    $which = compat_base_which($q);
    $state = compat_run_state($q);
    $previous = $GLOBALS['compat_base_last_state'][$which] ?? null;
    $GLOBALS['compat_base_last_state'][$which] = $state;
    return $previous === $state ? '=previous' : $state;
}

/**
 * The hook recorder of the loop's hooks (priority `PHP_INT_MIN`): the hook and its arguments, a query as
 *  {@link compat_base_which()} with its cursor and its state (compat_base_state()). It answers its first argument
 *  unchanged.
 */
function compat_base_hook(...$args)
{
    $entry = ['hook' => current_filter(), 'args' => []];
    foreach ($args as $arg)
    {
        $entry['args'][] = $arg instanceof WP_Query
            ? ['query' => compat_base_which($arg), 'cursor' => compat_base_cursor($arg), 'state' => compat_base_state($arg)]
            : compat_base_plain($arg);
    }
    $GLOBALS['compat_hooks'][] = $entry;
    return $args[0] ?? null;
}

/**
 * The hooks a step records unless it names its own: the loop's actions and filters.
 *
 * @return list<string>
 */
function compat_base_default_hooks(): array
{
    return ['loop_start', 'loop_end', 'loop_no_results', 'the_post', 'comment_loop_start', 'content_pagination'];
}

/**
 * Hooks the recorder on each hook named, or removes it.
 *
 * @param list<string> $hooks
 */
function compat_base_record_hooks(array $hooks, bool $add): void
{
    foreach ($hooks as $hook)
    {
        if ($add)
        {
            add_filter($hook, 'compat_base_hook', PHP_INT_MIN, 4);
        }
        else
        {
            remove_filter($hook, 'compat_base_hook', PHP_INT_MIN);
        }
    }
}

/**
 * Requests `$url` as WP_UnitTestCase::go_to() does (the globals it clears, `$_GET`, `REQUEST_URI`, the object cache
 *  flushed, a new `$wp_the_query` and `$wp_query`, a new `WP` keeping the query vars, `$wp->main()`), then, unless
 *  `$opts['template_redirect']` is false, fires `template_redirect`. A {@link Compat_Redirect} thrown on the way ends
 *  the request there, as `exit` would. `$opts`: `method` (`REQUEST_METHOD`, `GET` by default; null unsets it),
 *  `path_info` (`PATH_INFO`), `get` (`$_GET` beyond the URL's), `flush` (false keeps the object cache), `slash`
 *  (the superglobals slashed as wp_magic_quotes() does, compat_base_slash_superglobals()).
 *
 * @return array<string, mixed> Where the request ended: `ended` (`main`, `template_redirect` or `redirect`).
 */
function compat_base_go_to($url, array $opts = []): array
{
    $_GET = [];
    $_POST = [];
    foreach (['query_string', 'id', 'postdata', 'authordata', 'day', 'currentmonth', 'page', 'pages', 'multipage',
        'more', 'numpages', 'pagenow', 'current_screen'] as $v)
    {
        unset($GLOBALS[$v]);
    }
    $parts = parse_url($url);
    if (isset($parts['scheme']))
    {
        $req = $parts['path'] ?? '';
        if (isset($parts['query']))
        {
            $req .= '?' . $parts['query'];
            parse_str($parts['query'], $_GET);
        }
    }
    else
    {
        $req = $url;
    }
    $parts['query'] ??= '';
    $_GET = array_merge($_GET, $opts['get'] ?? []);
    $_SERVER['REQUEST_URI'] = $req;
    unset($_SERVER['PATH_INFO']);
    if (isset($opts['path_info']))
    {
        $_SERVER['PATH_INFO'] = $opts['path_info'];
    }
    if (array_key_exists('method', $opts) && null === $opts['method'])
    {
        unset($_SERVER['REQUEST_METHOD']);
    }
    else
    {
        $_SERVER['REQUEST_METHOD'] = $opts['method'] ?? 'GET';
    }
    if ($opts['flush'] ?? true)
    {
        wp_cache_flush();
    }
    if (!empty($opts['slash']))
    {
        add_filter('do_parse_request', 'compat_base_slash_superglobals');
    }
    unset($GLOBALS['wp_query'], $GLOBALS['wp_the_query']);
    $GLOBALS['wp_the_query'] = new WP_Query();
    $GLOBALS['wp_query'] = $GLOBALS['wp_the_query'];
    $public = $GLOBALS['wp']->public_query_vars;
    $private = $GLOBALS['wp']->private_query_vars;
    $GLOBALS['wp'] = new WP();
    $GLOBALS['wp']->public_query_vars = $public;
    $GLOBALS['wp']->private_query_vars = $private;
    foreach (get_taxonomies([], 'objects') as $t)
    {
        if ($t->public && !empty($t->query_var))
        {
            $GLOBALS['wp']->set_query_var($t->query_var, '');
        }
    }
    try
    {
        $GLOBALS['wp']->main($parts['query']);
        if (false === ($opts['template_redirect'] ?? true))
        {
            return ['ended' => 'main'];
        }
        do_action('template_redirect');
        return ['ended' => 'template_redirect'];
    }
    catch (Compat_Redirect $e)
    {
        return ['ended' => 'redirect'];
    }
    finally
    {
        remove_filter('do_parse_request', 'compat_base_slash_superglobals');
    }
}

/**
 * On `do_parse_request`: slashes `$_GET` and `REQUEST_URI` as wp_magic_quotes() does (go_to() sets them unslashed).
 */
function compat_base_slash_superglobals($parse)
{
    $_GET = add_magic_quotes($_GET);
    $_SERVER['REQUEST_URI'] = addslashes($_SERVER['REQUEST_URI']);
    return $parse;
}

/**
 * A query whose overridable methods (the override seam's: every `$this->…` call RC2 makes in the loop, postdata and
 *  conditionals) are overridden, each only when `$compat_overrides` names it: the call is recorded (method and
 *  arguments) in `$compat_calls`, then, unless its entry is `["answer", value]`, runs the parent's method.
 */
class Compat_Loop_Override extends WP_Query
{
    /** @var array<string, mixed> What each overridden method does, by method. */
    public $compat_overrides = array();

    /** @var list<array<string, mixed>> The overridden calls, in order. */
    public $compat_calls = array();

    /**
     * Records an overridden call; answers `[true, answer]` when the entry gives the answer, `[false]` otherwise.
     *
     * @return array{0: bool, 1?: mixed}
     */
    private function compat_on(string $method, array $args): array
    {
        if (!array_key_exists($method, $this->compat_overrides))
        {
            return [false];
        }
        $this->compat_calls[] = ['method' => $method, 'args' => compat_base_plain($args)];
        $entry = $this->compat_overrides[$method];
        if (is_array($entry) && 2 === count($entry) && 'answer' === ($entry[0] ?? null))
        {
            return [true, compat_base_value($entry[1])];
        }
        return [false];
    }

    public function next_post()
    {
        $on = $this->compat_on(__FUNCTION__, []);
        return $on[0] ? $on[1] : parent::next_post();
    }

    public function setup_postdata($post)
    {
        $on = $this->compat_on(__FUNCTION__, [$post]);
        return $on[0] ? $on[1] : parent::setup_postdata($post);
    }

    public function generate_postdata($post)
    {
        $on = $this->compat_on(__FUNCTION__, [$post]);
        return $on[0] ? $on[1] : parent::generate_postdata($post);
    }

    public function get($query_var, $default_value = '')
    {
        $on = $this->compat_on(__FUNCTION__, [$query_var, $default_value]);
        return $on[0] ? $on[1] : parent::get($query_var, $default_value);
    }

    public function set($query_var, $value)
    {
        $on = $this->compat_on(__FUNCTION__, [$query_var, $value]);
        if (!$on[0])
        {
            parent::set($query_var, $value);
        }
    }

    public function get_queried_object()
    {
        $on = $this->compat_on(__FUNCTION__, []);
        return $on[0] ? $on[1] : parent::get_queried_object();
    }

    public function get_queried_object_id()
    {
        $on = $this->compat_on(__FUNCTION__, []);
        return $on[0] ? $on[1] : parent::get_queried_object_id();
    }

    public function is_page($page = '')
    {
        $on = $this->compat_on(__FUNCTION__, [$page]);
        return $on[0] ? $on[1] : parent::is_page($page);
    }

    public function is_single($post = '')
    {
        $on = $this->compat_on(__FUNCTION__, [$post]);
        return $on[0] ? $on[1] : parent::is_single($post);
    }

    public function is_feed($feeds = '')
    {
        $on = $this->compat_on(__FUNCTION__, [$feeds]);
        return $on[0] ? $on[1] : parent::is_feed($feeds);
    }

    public function is_home()
    {
        $on = $this->compat_on(__FUNCTION__, []);
        return $on[0] ? $on[1] : parent::is_home();
    }

    public function is_random(): bool
    {
        $on = $this->compat_on(__FUNCTION__, []);
        return $on[0] ? (bool) $on[1] : parent::is_random();
    }

    public function is_main_query()
    {
        $on = $this->compat_on(__FUNCTION__, []);
        return $on[0] ? $on[1] : parent::is_main_query();
    }

    public function is_tax($taxonomy = '', $term = '')
    {
        $on = $this->compat_on(__FUNCTION__, [$taxonomy, $term]);
        return $on[0] ? $on[1] : parent::is_tax($taxonomy, $term);
    }

    public function is_search()
    {
        $on = $this->compat_on(__FUNCTION__, []);
        return $on[0] ? $on[1] : parent::is_search();
    }

    public function query($query)
    {
        $on = $this->compat_on(__FUNCTION__, [$query]);
        return $on[0] ? $on[1] : parent::query($query);
    }

    public function rewind_posts()
    {
        $on = $this->compat_on(__FUNCTION__, []);
        if (!$on[0])
        {
            parent::rewind_posts();
        }
    }

    public function rewind_comments()
    {
        $on = $this->compat_on(__FUNCTION__, []);
        if (!$on[0])
        {
            parent::rewind_comments();
        }
    }

    public function next_comment()
    {
        $on = $this->compat_on(__FUNCTION__, []);
        return $on[0] ? $on[1] : parent::next_comment();
    }
}

/**
 * A new query of the class `$opts` names: a {@link Compat_Loop_Override} with `$opts['override']`'s overrides, or a
 *  `WP_Query`; built with `new <class>( $args )` when `$opts['construct']` is set, else `new <class>()` then
 *  `->query( $args )` unless `$args` is null.
 */
function compat_base_new_query($args, array $opts): WP_Query
{
    $override = $opts['override'] ?? null;
    if (null !== $override)
    {
        if (!empty($opts['construct']))
        {
            // The overrides must be in place before the constructor calls query(): set on a prototype first.
            $q = (new ReflectionClass(Compat_Loop_Override::class))->newInstanceWithoutConstructor();
            $q->compat_overrides = $override;
            $q->__construct($args);
            return $q;
        }
        $q = new Compat_Loop_Override();
        $q->compat_overrides = $override;
    }
    elseif (!empty($opts['construct']))
    {
        return new WP_Query($args);
    }
    else
    {
        $q = new WP_Query();
    }
    if (null !== $args)
    {
        $q->query($args);
    }
    return $q;
}

/**
 * Runs one call of a compat_loop() step: `[op, args]`, where `op` is
 *  - `<method>`: `$q-><method>( ...args )` on the step's query, `main.<method>` on `$wp_the_query`, `wp_query.<method>`
 *    on `$wp_query`;
 *  - `fn:<function>`: the function;
 *  - `get:<prop>`, `isset:<prop>`, `unset:<prop>`, `set:<prop>`: the property of the step's query from outside its
 *    class (the magic methods for the ones it does not expose); `set_main:<prop>` the same on `$wp_the_query`;
 *  - `global:<name>`: sets the global to `args[0]`; `unset_global:<name>`: unsets it;
 *  - `new`: a new query (`args[0]` its query, `args[1]` the options compat_base_new_query() reads), which becomes the
 *    step's query; `as_global`: the step's query becomes `$wp_query` (`args[0]` true: and `$wp_the_query`);
 *  - `go_to`: a request for `args[0]` (compat_base_go_to(), `args[1]` its options);
 *  - `bound:<method>`: the step's query's method called in WP_Query's scope (a private one, as reflection would);
 *  - `if_have_posts_the_post`: `if ( have_posts() ) { the_post(); }`, answering whether it ran;
 *  - `loop`: `while ( $q->have_posts() ) { $q->the_post(); }`, answering how many times the body ran;
 *  - `comment_loop`: the same with have_comments() and the_comment().
 *
 * @return mixed
 */
function compat_base_call(string $op, array $args)
{
    $q = SpeedySpecCompat::$vars['q'] ?? null;
    if (str_starts_with($op, 'fn:'))
    {
        return substr($op, 3)(...$args);
    }
    if (str_starts_with($op, 'main.'))
    {
        return $GLOBALS['wp_the_query']->{substr($op, 5)}(...$args);
    }
    if (str_starts_with($op, 'wp_query.'))
    {
        return $GLOBALS['wp_query']->{substr($op, 9)}(...$args);
    }
    if (str_starts_with($op, 'get:'))
    {
        return $q->{substr($op, 4)};
    }
    if (str_starts_with($op, 'isset:'))
    {
        return isset($q->{substr($op, 6)});
    }
    if (str_starts_with($op, 'unset:'))
    {
        unset($q->{substr($op, 6)});
        return null;
    }
    if (str_starts_with($op, 'set:'))
    {
        $q->{substr($op, 4)} = $args[0] ?? null;
        return null;
    }
    if (str_starts_with($op, 'set_main:'))
    {
        $GLOBALS['wp_the_query']->{substr($op, 9)} = $args[0] ?? null;
        return null;
    }
    if (str_starts_with($op, 'set_var:'))
    {
        $GLOBALS['wp_query']->query_vars[substr($op, 8)] = $args[0] ?? null;
        return null;
    }
    if (str_starts_with($op, 'global:'))
    {
        $GLOBALS[substr($op, 7)] = $args[0] ?? null;
        return null;
    }
    if (str_starts_with($op, 'unset_global:'))
    {
        unset($GLOBALS[substr($op, 13)]);
        return null;
    }
    if (str_starts_with($op, 'bound:'))
    {
        $call = Closure::bind(static fn (WP_Query $q, string $method, array $args) => $q->$method(...$args), null, WP_Query::class);
        return $call($q, substr($op, 6), $args);
    }
    switch ($op)
    {
        case 'if_have_posts_the_post':
            if (have_posts())
            {
                the_post();
                return true;
            }
            return false;
        case 'new':
            $q = compat_base_new_query($args[0] ?? null, $args[1] ?? []);
            SpeedySpecCompat::$vars['q'] = $q;
            return 'q';
        case 'as_global':
            $GLOBALS['wp_query'] = $q;
            if (!empty($args[0]))
            {
                $GLOBALS['wp_the_query'] = $q;
            }
            return null;
        case 'go_to':
            return compat_base_go_to($args[0], $args[1] ?? []);
        case 'loop':
            $n = 0;
            while ($q->have_posts() && $n < 100)
            {
                $q->the_post();
                $n++;
            }
            return $n;
        case 'comment_loop':
            $n = 0;
            while ($q->have_comments() && $n < 100)
            {
                $q->the_comment();
                $n++;
            }
            return $n;
    }
    return $q->$op(...$args);
}

/**
 * What a call did, as the docblock lists: the answer (or what it threw), the cursor and state (compat_base_state())
 *  of the step's query and, when it is another, of `$wp_the_query`, the globals, the hooks, the statements and `num_queries`, the overridden calls,
 *  the notices.
 *
 * @return array<string, mixed>
 */
function compat_loop_report(string $op, array $attempt, int $queries): array
{
    $q = SpeedySpecCompat::$vars['q'] ?? null;
    $report = ['call' => $op] + $attempt;
    $report['cursor'] = $q instanceof WP_Query ? compat_base_cursor($q) : null;
    $report['state'] = $q instanceof WP_Query ? compat_base_state($q) : null;
    $main = $GLOBALS['wp_the_query'] ?? null;
    if ($main instanceof WP_Query && $main !== $q)
    {
        $report['main_cursor'] = compat_base_cursor($main);
        $report['main_state'] = compat_base_state($main);
    }
    $report['globals'] = compat_base_globals();
    $report['hooks'] = $GLOBALS['compat_hooks'];
    $report['statements'] = $GLOBALS['compat_statements'];
    $report['num_queries'] = $queries;
    if ($q instanceof Compat_Loop_Override)
    {
        $report['calls'] = $q->compat_calls;
        $q->compat_calls = [];
    }
    return $report + compat_diagnostics();
}

/**
 * Runs a sequence of loop calls and reports each.
 *
 *  `$args` is the query the step starts from (null: none, or the query an earlier step kept with `reuse`). `$opts`:
 *  - `reuse`: go on with the query an earlier step kept;
 *  - `override`, `construct`: as compat_base_new_query() reads them;
 *  - `main` (default true) and `global` (default true): the query becomes `$wp_the_query` and `$wp_query`;
 *  - `props`: properties set on the query after it ran (scenario markers become objects), as a plugin would;
 *  - `options`, `user`, `filters`: as compat_query_run() reads them (the filters stay hooked for the whole step);
 *  - `record`: the hooks recorded (compat_base_default_hooks() by default);
 *  - `flush`: the object cache flushed first (a step's priming then runs again);
 *  - `seed`: the random sequence's seed (20261201 by default).
 *
 *  `$calls` is a list of `[op, args]` (compat_base_call()); the step reports the query it ran (`query`: the request
 *  and the posts) and `calls`, one report per call (compat_loop_report()).
 *
 * @return array<string, mixed>
 */
function compat_loop($args, $calls = array(), $opts = array()): array
{
    global $wpdb;
    $opts = compat_base_value($opts);
    compat_rand_reset((int) ($opts['seed'] ?? 20261201));
    if (!empty($opts['flush']))
    {
        wp_cache_flush();
    }
    compat_run_options($opts['options'] ?? []);
    if (array_key_exists('user', $opts))
    {
        wp_set_current_user((int) $opts['user']);
    }
    $filters = $opts['filters'] ?? [];
    compat_run_add_filters($filters);
    $record = $opts['record'] ?? compat_base_default_hooks();
    $GLOBALS['compat_hooks'] = [];
    $GLOBALS['compat_statements'] = [];
    compat_reset_notices();
    $setup = null;
    if (empty($opts['reuse']) && null !== $args)
    {
        $setup = compat_attempt_raw(static function () use ($args, $opts)
        {
            $q = compat_base_new_query(compat_base_value($args), $opts);
            SpeedySpecCompat::$vars['q'] = $q;
            return $q;
        });
    }
    $q = SpeedySpecCompat::$vars['q'] ?? null;
    $report = [];
    if (null !== $setup)
    {
        $report['query'] = array_key_exists('threw', $setup) ? $setup : [
            'request' => $q instanceof WP_Query ? compat_plain(compat_run_prop($q, 'request')) : null,
            'posts' => $q instanceof WP_Query ? compat_run_posts(compat_run_prop($q, 'posts')) : null,
        ] + compat_diagnostics();
        if ($q instanceof WP_Query)
        {
            if ($opts['main'] ?? true)
            {
                $GLOBALS['wp_the_query'] = $q;
            }
            if ($opts['global'] ?? true)
            {
                $GLOBALS['wp_query'] = $q;
            }
            foreach ($opts['props'] ?? [] as $name => $value)
            {
                $q->$name = $value;
            }
            if ($q instanceof Compat_Loop_Override)
            {
                $report['query']['calls'] = $q->compat_calls;
                $q->compat_calls = [];
            }
        }
    }
    compat_base_record_hooks($record, true);
    $report['calls'] = [];
    foreach ($calls as $call)
    {
        $op = (string) $call[0];
        $call_args = compat_base_value($call[1] ?? []);
        $GLOBALS['compat_hooks'] = [];
        $GLOBALS['compat_statements'] = [];
        compat_reset_notices();
        $before = $wpdb->num_queries;
        compat_base_log_start();
        $attempt = compat_attempt_raw(static fn () => compat_base_call($op, $call_args));
        compat_base_log_stop();
        if (array_key_exists('returned', $attempt))
        {
            $attempt = ['answer' => compat_base_plain($attempt['returned'])];
        }
        $report['calls'][] = compat_loop_report($op, $attempt, $wpdb->num_queries - $before);
    }
    compat_base_record_hooks($record, false);
    compat_run_remove_filters($filters);
    return $report;
}

/**
 * A post row for compat_change()'s `insert_post`: the query-loop area's defaults, then `$fields` (`ID` required;
 *  `post_date` 2016-12-04 00:00:00 by default, as the random suite's create_post()).
 *
 * @return array<string, int|string>
 */
function compat_base_post_fields(array $fields): array
{
    $id = (int) $fields['ID'];
    $date = $fields['post_date'] ?? '2016-12-04 00:00:00';
    return array_merge(compat_base_post_row($id, $fields['post_type'] ?? 'post', $fields['post_status'] ?? 'publish',
        (int) ($fields['post_author'] ?? 1), [
            'post_date' => $date, 'post_date_gmt' => $date, 'post_modified' => $date, 'post_modified_gmt' => $date,
        ]), array_diff_key($fields, ['terms' => true, 'meta' => true]));
}

/**
 * Changes the site between steps, as WordPress's own APIs end (the rows written directly with explicit IDs, then
 *  the caches cleaned), and reports the answer and the notices:
 *  - `insert_post` (`[fields, fire]`: the row, `terms` (`[taxonomy => [term_id, ..]]`) and `meta` (`[key => value]`),
 *    then clean_post_cache() and wp_cache_set_posts_last_changed(); `fire` fires `wp_after_insert_post` with the post,
 *    `false` and null, as wp_insert_post() does);
 *  - `insert_posts` (`[list of fields, fire]`): `insert_post` for each;
 *  - `update_post` (`[id, fields, fire]`: the row updated, the old slug kept in `_wp_old_slug` when `post_name`
 *    changes (wp_check_for_changed_slugs()) and the old date in `_wp_old_date` when the day of `post_date` changes
 *    (wp_check_for_changed_dates()), the caches cleaned; `fire` fires `wp_after_insert_post` with the post,
 *    `true` and the post before);
 *  - `delete_post` (`[id, fire]`: the row and its meta and relationships deleted, the caches cleaned; `fire` fires
 *    `after_delete_post` with the ID and the post);
 *  - `insert_term` (`[id, name, slug, taxonomy, parent]`), `set_object_terms` (`[post, terms, taxonomy]`);
 *  - `register_post_type` (`[name, args]`), `unregister_post_type` (`[name]`), `register_taxonomy`
 *    (`[name, types, args]`), `make_randomable` (`[name, bool]`: the registered type's `randomable`);
 *  - `add_rewrite_rule` (`[regex, query, after]`), `flush` (flush_rewrite_rules());
 *  - `filter` (`[hook, callback, priority, accepted_args]`, kept for the rest of the scenario), `unfilter`;
 *  - `options` (`[name => value]`, a null value deletes one);
 *  - `cache_set`, `cache_add`, `cache_delete` (`[key, value, group, expire]`);
 *  - `random_base` (`[base]`: WP_Rewrite::set_random_base()), `compat_sitemap_rewrites` (WP_Sitemaps::register_rewrites()'s
 *    tags and rules);
 *  - `mutate` (`[op, args]`): compat_mutate()'s, or compat_base_mutate()'s for an op named `compat_*`.
 *
 * @return array<string, mixed>
 */
function compat_change($op, $args = array()): array
{
    global $wpdb, $wp_post_types;
    compat_reset_notices();
    $args = compat_base_value($args);
    $attempt = compat_attempt(static function () use ($wpdb, $wp_post_types, $op, $args)
    {
        switch ($op)
        {
            case 'insert_posts':
                $ids = [];
                foreach ($args[0] as $fields)
                {
                    $ids[] = compat_change('insert_post', [$fields, $args[1] ?? false])['returned'] ?? null;
                }
                return $ids;
            case 'insert_post':
                $fields = $args[0];
                $row = compat_base_post_fields($fields);
                $wpdb->insert('wp_posts', $row);
                foreach ($fields['terms'] ?? [] as $taxonomy => $terms)
                {
                    foreach ($terms as $term)
                    {
                        $wpdb->insert('wp_term_relationships', ['object_id' => $row['ID'], 'term_taxonomy_id' => $term]);
                        $wpdb->query($wpdb->prepare('UPDATE wp_term_taxonomy SET count = count + 1 WHERE term_taxonomy_id = %d', $term));
                        clean_term_cache($term, $taxonomy);
                    }
                }
                foreach ($fields['meta'] ?? [] as $key => $value)
                {
                    $wpdb->insert('wp_postmeta', ['post_id' => $row['ID'], 'meta_key' => $key, 'meta_value' => $value]);
                }
                clean_post_cache($row['ID']);
                wp_cache_set_posts_last_changed();
                if (!empty($args[1]))
                {
                    do_action('wp_after_insert_post', $row['ID'], get_post($row['ID']), false, null);
                }
                return $row['ID'];
            case 'update_post':
                [$id, $fields] = $args;
                $before = get_post($id);
                $wpdb->update('wp_posts', $fields, ['ID' => $id]);
                if (isset($fields['post_name']) && $before && $before->post_name !== $fields['post_name'])
                {
                    $wpdb->insert('wp_postmeta', ['post_id' => $id, 'meta_key' => '_wp_old_slug', 'meta_value' => $before->post_name]);
                }
                if (isset($fields['post_date']) && $before
                    && gmdate('Y-m-d', strtotime($before->post_date)) !== gmdate('Y-m-d', strtotime($fields['post_date'])))
                {
                    $wpdb->insert('wp_postmeta', [
                        'post_id' => $id, 'meta_key' => '_wp_old_date',
                        'meta_value' => gmdate('Y-m-d', strtotime($before->post_date)),
                    ]);
                }
                clean_post_cache($id);
                wp_cache_set_posts_last_changed();
                if (!empty($args[2]))
                {
                    do_action('wp_after_insert_post', $id, get_post($id), true, $before);
                }
                return $id;
            case 'delete_post':
                $id = $args[0];
                $post = get_post($id);
                $wpdb->delete('wp_posts', ['ID' => $id]);
                $wpdb->delete('wp_postmeta', ['post_id' => $id]);
                $wpdb->delete('wp_term_relationships', ['object_id' => $id]);
                clean_post_cache($id);
                wp_cache_set_posts_last_changed();
                if (!empty($args[1]))
                {
                    do_action('after_delete_post', $id, $post);
                }
                return $id;
            case 'insert_term':
                [$id, $name, $slug, $taxonomy] = $args;
                $wpdb->insert('wp_terms', ['term_id' => $id, 'name' => $name, 'slug' => $slug]);
                $wpdb->insert('wp_term_taxonomy', [
                    'term_taxonomy_id' => $id, 'term_id' => $id, 'taxonomy' => $taxonomy, 'description' => '',
                    'parent' => (int) ($args[4] ?? 0), 'count' => 0,
                ]);
                clean_term_cache($id, $taxonomy);
                delete_option("{$taxonomy}_children");
                return $id;
            case 'set_object_terms':
                return compat_plain(wp_set_object_terms(...$args));
            case 'register_post_type':
                register_post_type($args[0], $args[1] ?? []);
                return $args[0];
            case 'unregister_post_type':
                return compat_plain(unregister_post_type($args[0]));
            case 'register_taxonomy':
                register_taxonomy($args[0], $args[1], $args[2] ?? []);
                return $args[0];
            case 'make_randomable':
                $wp_post_types[$args[0]]->randomable = (bool) $args[1];
                return $args[0];
            case 'add_rewrite_rule':
                add_rewrite_rule($args[0], $args[1], $args[2] ?? 'bottom');
                return null;
            case 'flush':
                flush_rewrite_rules($args[0] ?? true);
                $rules = get_option('rewrite_rules');
                return is_array($rules) ? count($rules) : $rules;
            case 'filter':
                add_filter($args[0], $args[1], $args[2] ?? 10, $args[3] ?? 1);
                return null;
            case 'unfilter':
                return remove_filter($args[0], $args[1], $args[2] ?? 10);
            case 'options':
                compat_run_options($args[0]);
                return null;
            case 'cache_set':
                return wp_cache_set($args[0], $args[1], $args[2], $args[3] ?? 0);
            case 'cache_add':
                return wp_cache_add($args[0], $args[1], $args[2], $args[3] ?? 0);
            case 'cache_delete':
                return wp_cache_delete($args[0], $args[1]);
            case 'mutate':
                return str_starts_with($args[0], 'compat_')
                    ? compat_base_mutate($args[0], $args[1] ?? [])
                    : compat_mutate($args[0], $args[1] ?? []);
            case 'random_base':
                $GLOBALS['wp_rewrite']->set_random_base($args[0]);
                return $GLOBALS['wp_rewrite']->get_random_base();
            case 'compat_sitemap_rewrites':
                // WP_Sitemaps::register_rewrites(), which the sitemaps this area does not load add on `init`.
                add_rewrite_tag('%sitemap%', '([^?]+)');
                add_rewrite_tag('%sitemap-subtype%', '([^?]+)');
                add_rewrite_rule('^wp-sitemap\\.xml$', 'index.php?sitemap=index', 'top');
                add_rewrite_rule('^wp-sitemap-([a-z]+?)-([a-z\\d_-]+?)-(\\d+?)\\.xml$',
                    'index.php?sitemap=$matches[1]&sitemap-subtype=$matches[2]&paged=$matches[3]', 'top');
                add_rewrite_rule('^wp-sitemap-([a-z]+?)-(\\d+?)\\.xml$', 'index.php?sitemap=$matches[1]&paged=$matches[2]', 'top');
                return null;
        }
        throw new LogicException("unknown change $op");
    });
    return $attempt + compat_diagnostics();
}

/**
 * The site changes compat_change()'s `mutate` makes beyond compat_mutate()'s:
 *  - `compat_users` (`[[id, login, role], ..]`): users with those logins and roles;
 *  - `compat_user_named` (`[id, nickname|nicename, value]`): user `id` (an author) with that nickname or nicename;
 *  - `compat_delete_meta_by_key` (`[key]`): delete_post_meta_by_key();
 *  - `compat_register_status` (`[name]`): a public post status;
 *  - `compat_age_pool`, `compat_lock_pool`: the main query's random-content pool made stale (its `expires` one second
 *    ago), or its lock taken, at the key RC2 computes;
 *  - `compat_unpublish_quotes`: quotes 90-93 made drafts.
 *
 * @return mixed
 */
function compat_base_mutate(string $op, array $args)
{
    global $wpdb;
    switch ($op)
    {
        case 'compat_users':
            foreach ($args as [$id, $login, $role])
            {
                $wpdb->insert('wp_users', [
                    'ID' => $id, 'user_login' => $login, 'user_pass' => '', 'user_nicename' => $login,
                    'user_email' => "$login@example.org", 'user_registered' => compat_run_date(0), 'display_name' => $login,
                ]);
                $wpdb->insert('wp_usermeta', ['user_id' => $id, 'meta_key' => 'wp_capabilities', 'meta_value' => serialize([$role => true])]);
                clean_user_cache($id);
            }
            return count($args);
        case 'compat_user_named':
            [$id, $kind, $value] = $args;
            $nicename = 'nicename' === $kind ? sanitize_title($value) : "user-$id";
            $wpdb->insert('wp_users', [
                'ID' => $id, 'user_login' => "user-$id", 'user_pass' => '', 'user_nicename' => $nicename,
                'user_email' => "user-$id@example.org", 'user_registered' => compat_run_date(0), 'display_name' => "User $id",
            ]);
            $wpdb->insert('wp_usermeta', ['user_id' => $id, 'meta_key' => 'wp_capabilities', 'meta_value' => serialize(['author' => true])]);
            $wpdb->insert('wp_usermeta', ['user_id' => $id, 'meta_key' => 'nickname', 'meta_value' => 'nickname' === $kind ? $value : "user-$id"]);
            clean_user_cache($id);
            return $id;
        case 'compat_delete_meta_by_key':
            return delete_post_meta_by_key($args[0]);
        case 'compat_register_status':
            register_post_status($args[0], ['public' => true]);
            return $args[0];
        case 'compat_age_pool':
        case 'compat_lock_pool':
            $main = $GLOBALS['wp_the_query'];
            $request = $wpdb->remove_placeholder_escape((string) $main->request);
            $clause = _wp_random_content_sample_clause((array) $main->get('random_sample_ids'));
            $key = 'pool:' . md5(str_replace($clause, '', $request));
            if ('compat_lock_pool' === $op)
            {
                return wp_cache_add($key . ':lock', 1, 'random-content', MINUTE_IN_SECONDS);
            }
            $pool = wp_cache_get($key, 'random-content');
            if (!is_array($pool))
            {
                return false;
            }
            $pool['expires'] = time() - 1;
            return wp_cache_set($key, $pool, 'random-content', HOUR_IN_SECONDS);
        case 'compat_unpublish_quotes':
            $wpdb->query("UPDATE wp_posts SET post_status = 'draft' WHERE ID IN (90, 91, 92, 93)");
            foreach ([90, 91, 92, 93] as $id)
            {
                clean_post_cache($id);
            }
            return 4;
    }
    throw new LogicException("unknown mutation $op");
}

/** On `posts_fields` (thePost.php's filter): for `fields` `custom`, selects `ID` and `post_author` only. */
function compat_loop_fields_custom($fields, $query)
{
    global $wpdb;
    if ('custom' === $query->get('fields'))
    {
        $fields = "$wpdb->posts.ID,$wpdb->posts.post_author";
    }
    return $fields;
}

/** On `the_post` (setupPostdata.php's action): records `$GLOBALS['pages']` as the action sees it. */
function compat_loop_the_post_pages($post, $query = null)
{
    $GLOBALS['compat_hooks'][] = ['hook' => 'the_post', 'pages' => compat_base_plain($GLOBALS['pages'] ?? '{unset}')];
}

/** On `content_pagination`: answers a string (PHP's count() then throws). */
function compat_loop_pagination_string($pages, $post)
{
    return 'one page';
}

/** On `content_pagination`: answers another list of three pages. */
function compat_loop_pagination_array($pages, $post)
{
    return ['a', 'b', 'c'];
}

/** On `content_pagination`: answers an object (PHP's count() then throws). */
function compat_loop_pagination_object($pages, $post)
{
    return (object) ['a' => 1];
}

/** On `content_pagination`: answers an empty list. */
function compat_loop_pagination_empty($pages, $post)
{
    return [];
}

/** On `content_pagination`: answers an integer (PHP's count() then throws). */
function compat_loop_pagination_int($pages, $post)
{
    return 3;
}

/** On `the_posts` (post/query.php's filter): appends a clone of the first post and gives every post custom data. */
function compat_loop_the_posts_clone($posts)
{
    $posts[] = clone $posts[0];
    foreach ($posts as $key => $post)
    {
        $posts[$key]->custom_data = [$post->ID, 'custom data'];
    }
    return $posts;
}

/** On `posts_pre_query`: answers `[12345]`. */
function compat_loop_pre_query_12345($posts)
{
    return [12345];
}

/** On `the_posts`: answers post 7 alone. */
function compat_loop_the_posts_post_7($posts)
{
    return [get_post(7)];
}

/** On `default_feed`: answers `atom`. */
function compat_loop_default_feed_atom($feed)
{
    return 'atom';
}

/**
 * On a loop hook given `$this`: records which query `$GLOBALS['wp_query']` is beside the one the hook was given.
 */
function compat_loop_global_reader($value = null, $query = null)
{
    $given = $value instanceof WP_Query ? $value : $query;
    $GLOBALS['compat_hooks'][] = [
        'hook' => current_filter(),
        'global' => array_key_exists('wp_query', $GLOBALS) ? compat_base_which($GLOBALS['wp_query']) : '{unset}',
        'given' => $given instanceof WP_Query ? compat_base_which($given) : null,
    ];
    return $value;
}

/**
 * Prepares each scenario once the driver is loaded: the query-run area's preparation (compat_run_prepare()), then
 *  wp-settings.php L680-L690's two globals, a fresh `WP`, the loop's globals cleared, the random sequence started.
 */
function speedyspec_compat_area_setup(): void
{
    compat_run_prepare();
    // The loop's globals and the recorders' memory: a scenario is a fresh request, but nothing here relies on it.
    foreach (['post', 'id', 'authordata', 'currentday', 'currentmonth', 'page', 'pages', 'multipage', 'more',
        'numpages', 'comment', 'compat_redirect', 'compat_last_redirect', 'compat_fn_old_sql',
        'compat_fn_previous_wp_query', 'compat_base_last_state'] as $name)
    {
        unset($GLOBALS[$name]);
    }
    $GLOBALS['wp_the_query'] = new WP_Query();
    $GLOBALS['wp_query'] = $GLOBALS['wp_the_query'];
    SpeedySpecCompat::$vars = [];
    compat_rand_reset();
}
