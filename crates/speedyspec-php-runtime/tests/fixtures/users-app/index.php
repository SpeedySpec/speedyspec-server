<?php
// The users area in a worker: WP_Roles, WP_Role and map_meta_cap() are declared natively, roles are stored in the
// role option, and the area has added default-filters.php's user_has_cap filters.
require __DIR__ . '/../wordpress-stubs.php';
global $wpdb;
// wp-settings.php's wp_set_wpdb_vars() does this with wp-config.php's $table_prefix.
$wpdb->set_prefix(getenv('TABLE_PREFIX'));
wp_cache_init();
$wpdb->query("CREATE TABLE IF NOT EXISTS {$wpdb->options} (option_id bigint(20) unsigned NOT NULL auto_increment, option_name varchar(191) NOT NULL default '', option_value longtext NOT NULL, autoload varchar(20) NOT NULL default 'yes', PRIMARY KEY (option_id), UNIQUE KEY option_name (option_name), KEY autoload (autoload)) DEFAULT CHARSET=utf8mb4 COLLATE=utf8mb4_unicode_520_ci");
delete_option($wpdb->prefix . 'user_roles');
add_role('guide_admin', 'Guide admin', array('manage_options'));

echo json_encode(array(
    'declared' => class_exists('WP_Roles') && class_exists('WP_Role') && function_exists('map_meta_cap'),
    'role_cap' => get_role('guide_admin')->has_cap('manage_options'),
    'stored' => array_keys(get_option($wpdb->prefix . 'user_roles')),
    'customize' => map_meta_cap('customize', 1),
    'grants' => has_filter('user_has_cap', 'wp_maybe_grant_site_health_caps'),
));
