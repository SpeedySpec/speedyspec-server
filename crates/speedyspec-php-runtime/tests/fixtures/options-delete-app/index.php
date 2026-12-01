<?php
require __DIR__ . '/../wordpress-stubs.php';
global $wpdb;
$wpdb->set_prefix(getenv('TABLE_PREFIX'));
wp_cache_init();
$wpdb->query("CREATE TABLE IF NOT EXISTS {$wpdb->options} (option_id bigint(20) unsigned NOT NULL auto_increment, option_name varchar(191) NOT NULL default '', option_value longtext NOT NULL, autoload varchar(20) NOT NULL default 'yes', PRIMARY KEY (option_id), UNIQUE KEY option_name (option_name), KEY autoload (autoload)) DEFAULT CHARSET=utf8mb4 COLLATE=utf8mb4_unicode_520_ci");
$step = $_GET['step'] ?? '';
if (str_starts_with($step, 'seed')) {
    $wpdb->query("DELETE FROM {$wpdb->options}");
    // A real site always has autoloaded rows (siteurl, home…); without one wp_load_alloptions() falls back to every row.
    if ('seed-site' === $step) { add_option('siteurl', 'http://example.test', '', true); }
    echo var_export(add_option('probe_off', 'stale', '', false), true);
    return;
}
$out = [];
// A row an earlier request wrote.
$out[] = var_export(get_option('probe_off'), true) . '/' . var_export(delete_option('probe_off'), true) . '/' . var_export(get_option('probe_off'), true);
// A row this request wrote, read through a fresh cache.
update_option('probe_new', 'v', false);
wp_cache_init();
$out[] = var_export(get_option('probe_new'), true) . '/' . var_export(delete_option('probe_new'), true) . '/' . var_export(get_option('probe_new'), true);
echo implode('|', $out);
