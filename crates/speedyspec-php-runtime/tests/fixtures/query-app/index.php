<?php
// The query area in a worker: WordPress's meta and date query classes and get_meta_sql() are declared natively.
require __DIR__ . '/../wordpress-stubs.php';
global $wpdb;
$wpdb->set_prefix(getenv('TABLE_PREFIX'));
wp_cache_init();

echo json_encode(array(
    'declared' => class_exists('WP_Meta_Query') && class_exists('WP_Date_Query') && function_exists('get_meta_sql'),
    'sql' => get_meta_sql(array(array('key' => 'a', 'value' => '1')), 'post', $wpdb->posts, 'ID'),
));
