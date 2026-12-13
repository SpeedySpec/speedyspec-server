<?php
// get_posts() in a worker, on an empty posts table: the answer is array(), and the query that ran is the native
// WP_Query (a posts_request filter sees it; get_posts() suppresses filters unless told not to).
require __DIR__ . '/../wordpress-stubs.php';
global $wpdb;
$wpdb->set_prefix(getenv('TABLE_PREFIX'));
wp_cache_init();
$wpdb->query("CREATE TABLE IF NOT EXISTS {$wpdb->options} (option_id bigint(20) unsigned NOT NULL auto_increment, option_name varchar(191) NOT NULL default '', option_value longtext NOT NULL, autoload varchar(20) NOT NULL default 'yes', PRIMARY KEY (option_id), UNIQUE KEY option_name (option_name), KEY autoload (autoload)) DEFAULT CHARSET=utf8mb4 COLLATE=utf8mb4_unicode_520_ci");
$wpdb->query("CREATE TABLE IF NOT EXISTS {$wpdb->posts} (ID bigint(20) unsigned NOT NULL auto_increment, post_author bigint(20) unsigned NOT NULL default '0', post_date datetime NOT NULL default '0000-00-00 00:00:00', post_date_gmt datetime NOT NULL default '0000-00-00 00:00:00', post_content longtext NOT NULL, post_title text NOT NULL, post_excerpt text NOT NULL, post_status varchar(20) NOT NULL default 'publish', comment_status varchar(20) NOT NULL default 'open', ping_status varchar(20) NOT NULL default 'open', post_password varchar(255) NOT NULL default '', post_name varchar(200) NOT NULL default '', to_ping text NOT NULL, pinged text NOT NULL, post_modified datetime NOT NULL default '0000-00-00 00:00:00', post_modified_gmt datetime NOT NULL default '0000-00-00 00:00:00', post_content_filtered longtext NOT NULL, post_parent bigint(20) unsigned NOT NULL default '0', guid varchar(255) NOT NULL default '', menu_order int(11) NOT NULL default '0', post_type varchar(20) NOT NULL default 'post', post_mime_type varchar(100) NOT NULL default '', comment_count bigint(20) NOT NULL default '0', PRIMARY KEY (ID)) DEFAULT CHARSET=utf8mb4 COLLATE=utf8mb4_unicode_520_ci");
// wp-settings.php fires muplugins_loaded before anything asks for the current user: the users area defines the
// cookie constants there, which determine_current_user's wp_validate_auth_cookie() reads.
do_action('muplugins_loaded');
$wpdb->query("TRUNCATE TABLE {$wpdb->posts}");

$seen = array();
add_filter('posts_request', function ($request, $query) use (&$seen) {
    $seen[] = array(
        get_class($query),
        (new ReflectionClass($query))->getFileName(),
        $query === $GLOBALS['wp_the_query'],
        false !== strpos($request, "FROM {$GLOBALS['wpdb']->posts}"),
    );
    return $request;
}, 10, 2);
$posts = get_posts(array('suppress_filters' => false));

echo json_encode(array(
    'posts' => $posts,
    'seen' => $seen,
    'native' => (new ReflectionFunction('get_posts'))->getFileName(),
));
