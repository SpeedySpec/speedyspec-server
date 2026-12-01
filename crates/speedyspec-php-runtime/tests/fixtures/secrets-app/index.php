<?php
require __DIR__ . '/../wordpress-stubs.php';
// An administrator, as far as the Secrets API asks (capabilities.php is not loaded).
if (!class_exists('WP_Error', false)) {
    class WP_Error { public function __construct(public $code = '', public $message = '') {} }
}
if (!function_exists('get_current_user_id')) { function get_current_user_id() { return 1; } }
if (!function_exists('current_user_can')) {
    function current_user_can($cap) { return in_array('manage_options', apply_filters('map_meta_cap', [$cap], $cap, 1, []), true); }
}
global $wpdb;
$wpdb->set_prefix(getenv('TABLE_PREFIX'));
wp_cache_init();
$wpdb->query("CREATE TABLE IF NOT EXISTS {$wpdb->options} (option_id bigint(20) unsigned NOT NULL auto_increment, option_name varchar(191) NOT NULL default '', option_value longtext NOT NULL, autoload varchar(20) NOT NULL default 'yes', PRIMARY KEY (option_id), UNIQUE KEY option_name (option_name), KEY autoload (autoload)) DEFAULT CHARSET=utf8mb4 COLLATE=utf8mb4_unicode_520_ci");
use function SpeedySpec\Secrets\{delete_secret, get_secret, import_option, set_secret};
$reveal = static fn ($s) => $s instanceof WP_Error ? "{$s->code}: {$s->message}" : (null === $s ? 'null' : $s->reveal());
// A real site always has autoloaded rows; without one wp_load_alloptions() falls back to every row, and a deleted
// non-autoloaded row stays readable for the rest of the request, as in WordPress.
add_option('siteurl', 'http://example.test', '', true);
// A previous run's rows were sealed under that run's key: delete never opens them, and set then starts fresh in
// the same request.
delete_secret('e2e.key');
delete_secret('legacy.smtp');
update_option('legacy_smtp', 'smtp-plaintext');
$set = set_secret('e2e.key', 'e2e-plaintext');
$row = $wpdb->get_row("SELECT option_value, autoload FROM {$wpdb->options} WHERE option_name = '_speedyspec_secret_e2e.key'");
$imported = import_option('legacy_smtp', 'legacy.smtp');
echo implode('|', [
    true === $set ? 'set' : var_export($set, true),
    $row && !str_contains($row->option_value, 'plaintext') ? 'sealed' : 'leaked',
    $row ? $row->autoload : 'no row',
    $reveal(get_secret('e2e.key')),
    true === $imported && false === get_option('legacy_smtp') ? 'imported' : var_export($imported, true),
    $reveal(get_secret('legacy.smtp')),
]);
