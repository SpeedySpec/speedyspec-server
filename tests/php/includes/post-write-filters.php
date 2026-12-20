<?php

declare(strict_types=1);

/**
 * What WordPress's install and default-filters.php give that the post writers (`wp_insert_post()` and the rest) read
 *  or run, for a bootstrap that writes posts: the default comment, ping and category options, and default-filters.php's
 *  callbacks in its order (the key, term name, mime type, GUID and title sanitizers, kses on `init` and `set_current_user`,
 *  `wp_check_post_hierarchy_for_loops`, the posts and comments `last_changed` actions, the future-post check, the
 *  revision savers, `_publish_post_hook`, `_transition_post_status`, `_update_term_count_on_transition_post_status`,
 *  `wp_check_for_changed_slugs` and `wp_check_for_changed_dates`, `delete_get_calendar_cache`,
 *  `__clear_multi_author_cache`, the front-page and privacy-page resets, and on multisite `wp_switch_roles_and_user`),
 *  with kses filtering as on `init` with no user logged in.
 *
 *  Shared by posts-write-bootstrap.php and query-bootstrap.php.
 */

// The options the install sets that the writers read: new posts open to comments and pings, and category 1 as the
// default category.
update_option('default_comment_status', 'open');
update_option('default_ping_status', 'open');
update_option('default_category', 1);

foreach (['pre_post_type', 'pre_post_status', 'pre_post_comment_status', 'pre_post_ping_status'] as $speedyspec_filter)
{
    add_filter($speedyspec_filter, 'sanitize_key');
}
// The term name saves (wp_set_post_tags() and the other term wrappers make terms by name).
add_filter('pre_term_name', 'sanitize_text_field');
add_filter('pre_term_name', 'wp_filter_kses');
add_filter('pre_term_name', '_wp_specialchars', 30);
foreach (['wp_strip_all_tags', 'sanitize_url', 'wp_filter_kses'] as $speedyspec_callback)
{
    add_filter('pre_post_guid', $speedyspec_callback);
}
add_filter('pre_post_mime_type', 'sanitize_mime_type');
add_filter('post_mime_type', 'sanitize_mime_type');
add_action('added_post_meta', 'wp_cache_set_posts_last_changed');
add_action('updated_post_meta', 'wp_cache_set_posts_last_changed');
add_action('deleted_post_meta', 'wp_cache_set_posts_last_changed');
add_action('added_comment_meta', 'wp_cache_set_comments_last_changed');
add_action('updated_comment_meta', 'wp_cache_set_comments_last_changed');
add_action('deleted_comment_meta', 'wp_cache_set_comments_last_changed');
add_filter('wp_insert_post_parent', 'wp_check_post_hierarchy_for_loops', 10, 2);
add_filter('title_save_pre', 'trim');
add_action('publish_future_post', 'check_and_publish_future_post', 10, 1);
add_action('wp_after_insert_post', 'wp_save_post_revision_on_insert', 9, 3);
add_action('post_updated', 'wp_save_post_revision', 10, 1);
add_action('publish_post', '_publish_post_hook', 5, 1);
add_action('transition_post_status', '_transition_post_status', 5, 3);
add_action('transition_post_status', '_update_term_count_on_transition_post_status', 10, 3);
add_action('post_updated', 'wp_check_for_changed_slugs', 12, 3);
add_action('attachment_updated', 'wp_check_for_changed_slugs', 12, 3);
add_action('post_updated', 'wp_check_for_changed_dates', 12, 3);
add_action('attachment_updated', 'wp_check_for_changed_dates', 12, 3);
add_action('save_post', 'delete_get_calendar_cache');
add_action('delete_post', 'delete_get_calendar_cache');
add_action('transition_post_status', '__clear_multi_author_cache');
add_action('before_delete_post', '_reset_front_page_settings_for_post');
add_action('before_delete_post', '_reset_privacy_policy_page_for_post');
add_action('wp_trash_post', '_reset_front_page_settings_for_post');
// kses filters with the HTML API, not the legacy parser.
add_filter('wp_kses_force_legacy_parser', '__return_false');
add_action('init', 'kses_init');
add_action('set_current_user', 'kses_init');
if (is_multisite())
{
    add_action('switch_blog', 'wp_switch_roles_and_user', 1, 2);
}
// As on `init`: no user is logged in, so kses filters what the writers save.
kses_init();
