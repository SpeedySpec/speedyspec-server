<?php

declare(strict_types=1);

/**
 * Loads what WordPress's post-writing tests need.
 *
 *  Everything the post-reading tests' bootstrap loads (posts-bootstrap.php), with the factory making posts through
 *  the native `wp_insert_post()` and `wp_update_post()` (`SPEEDYSPEC_FACTORY_POSTS_INSERT`, see includes/factory.php),
 *  and default-filters.php's callbacks that the writers
 *  run or pass their values through, in its order, as compat/posts-write/setup.php registers them
 *  (includes/post-write-filters.php, which the query tests' bootstrap shares): the key, mime
 *  type, GUID and title sanitizers, kses (`kses_init` on `init` and `set_current_user`),
 *  `wp_check_post_hierarchy_for_loops`, the posts and comments `last_changed` actions, the future-post check, the
 *  revision savers, `_publish_post_hook`, `_transition_post_status`, `_update_term_count_on_transition_post_status`,
 *  `wp_check_for_changed_slugs` and `wp_check_for_changed_dates`, `delete_get_calendar_cache`,
 *  `__clear_multi_author_cache`, the front-page and privacy-page resets, and on multisite `wp_switch_roles_and_user`.
 *
 *  Beside them, what WordPress's install and bootstrap give that the writers read: the default comment, ping and
 *  category options, kses through the HTML API (default-filters.php's `wp_kses_force_legacy_parser`),
 *  `WP_POST_REVISIONS`, deprecated.php, the comment classes, wp-admin's post.php (`edit_post()`), and the test
 *  utilities `rand_str()` and `get_locale()`.
 *
 *  Users, terms and comments stay rows (`SPEEDYSPEC_FACTORY_ROWS`). Every post writer is the native one: insert,
 *  update, the transitions and set_post_type(), and delete, trash, untrash, publish, future posts, sticky posts,
 *  pings and auto-drafts; the bootstrap refuses to run otherwise. The option functions are native too, as the
 *  runtime runs them beside the writers (the harness strips option.php for this suite). The attachment and
 *  revision functions behind their ports (`wp_delete_attachment()`, `wp_delete_post_revision()`) are WordPress's own.
 */

define('SPEEDYSPEC_FACTORY_POSTS_INSERT', true);
require __DIR__ . '/posts-bootstrap.php';
// The point of the suite: the writers under test are the native ones (the area's facade over its natives), not a
// PHP copy left in the release.
$speedyspec_writers = [
    'wp_insert_post',
    'wp_update_post',
    'wp_transition_post_status',
    'set_post_type',
    'wp_delete_post',
    'wp_trash_post',
    'wp_untrash_post',
    'wp_publish_post',
    'check_and_publish_future_post',
    'stick_post',
    'unstick_post',
    'add_ping',
    'wp_delete_auto_drafts',
];
foreach ($speedyspec_writers as $speedyspec_writer)
{
    if (str_starts_with((string) (new ReflectionFunction($speedyspec_writer))->getFileName(), ABSPATH))
    {
        throw new RuntimeException("$speedyspec_writer() is not the native one.");
    }
}
// __clear_multi_author_cache(), which runs on every transition; the comment classes wp_delete_post() reads comments
// with; deprecated.php (`_truncate_post_slug()`); wp-admin's `edit_post()`.
require_once ABSPATH . WPINC . '/author-template.php';
require_once ABSPATH . WPINC . '/class-wp-comment.php';
require_once ABSPATH . WPINC . '/class-wp-comment-query.php';
require_once ABSPATH . WPINC . '/deprecated.php';
require_once ABSPATH . 'wp-admin/includes/post.php';
// The post thumbnail tests: post-thumbnail-template.php's template tags, theme.php's current_theme_supports() (the
// theme port wp_insert_post() asks before it sets a thumbnail), and block-template-utils.php's header area, which
// wp_get_loading_optimization_attributes() reads.
require_once ABSPATH . WPINC . '/theme.php';
require_once ABSPATH . WPINC . '/post-thumbnail-template.php';
if (!defined('WP_TEMPLATE_PART_AREA_HEADER')) {
    define('WP_TEMPLATE_PART_AREA_HEADER', 'header');
}
// The tests' default theme (tests/phpunit/data/themedir1/default/functions.php) supports post thumbnails.
add_theme_support('post-thumbnails');
// default-filters.php's post thumbnail hooks: the `wp-post-image` class and the `the_post_thumbnail` context.
add_action('begin_fetch_post_thumbnail_html', '_wp_post_thumbnail_class_filter_add');
add_action('end_fetch_post_thumbnail_html', '_wp_post_thumbnail_class_filter_remove');
add_action('begin_fetch_post_thumbnail_html', '_wp_post_thumbnail_context_filter_add');
add_action('end_fetch_post_thumbnail_html', '_wp_post_thumbnail_context_filter_remove');
// default-constants.php's wp_functionality_constants(): revisions are kept.
if (!defined('WP_POST_REVISIONS'))
{
    define('WP_POST_REVISIONS', true);
}

/**
 * Answers the site's locale as l10n.php's does with no locale set (`remove_accents()` reads it); l10n.php is not
 *  loaded.
 */
function get_locale()
{
    return 'en_US';
}

/**
 * Makes a random string, as WordPress's tests/phpunit/includes/utils.php does.
 */
function rand_str($length = 32)
{
    return substr(md5(uniqid((string) rand())), 0, $length);
}

require __DIR__ . '/includes/post-write-filters.php';
// The install's ten posts a page, which WP_Query reads (query/lazyLoadTermMeta.php queries three posts).
update_option('posts_per_page', 10);
// create_initial_taxonomies()'s post_format taxonomy, as WordPress's test case registers it after `init` (its
// tear_down() re-runs create_initial_taxonomies()), with its `type` rewrite base; and default-filters.php's five
// post format callbacks, which call the native post-formats.php functions by name.
register_taxonomy(
    'post_format',
    'post',
    [
        'public'            => true,
        'hierarchical'      => false,
        'labels'            => ['name' => 'Formats', 'singular_name' => 'Format'],
        'query_var'         => true,
        'rewrite'           => ['slug' => apply_filters('post_format_rewrite_base', 'type')],
        'show_ui'           => false,
        '_builtin'          => true,
        'show_in_nav_menus' => false,
    ]
);
// Each test starts from the bootstrap's taxonomies (speedyspec_doubles_snapshot()), post_format now among them.
$GLOBALS['speedyspec_taxonomies'] = array_map(static fn ($taxonomy) => clone $taxonomy, $GLOBALS['wp_taxonomies']);
add_filter('request', '_post_format_request');
add_filter('term_link', '_post_format_link', 10, 3);
add_filter('get_post_format', '_post_format_get_term');
add_filter('get_terms', '_post_format_get_terms', 10, 3);
add_filter('wp_get_object_terms', '_post_format_wp_get_object_terms');
