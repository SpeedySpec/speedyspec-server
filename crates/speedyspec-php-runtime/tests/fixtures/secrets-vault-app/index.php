<?php
// The Secrets API over Vault/OpenBao: one step per request, chosen by ?step=. No database: KV storage needs none.
require __DIR__ . '/../wordpress-stubs.php';
// An administrator, as far as the Secrets API asks (capabilities.php is not loaded).
if (!class_exists('WP_Error', false)) {
    class WP_Error { public function __construct(public $code = '', public $message = '') {} }
}
if (!function_exists('get_current_user_id')) { function get_current_user_id() { return 1; } }
// On a single site WordPress counts administrators as super admins.
if (!function_exists('is_super_admin')) { function is_super_admin($user_id = false) { return true; } }
if (!function_exists('current_user_can')) {
    function current_user_can($cap) { return in_array('manage_options', apply_filters('map_meta_cap', [$cap], $cap, 1, []), true); }
}
// With a database (the options storage), the options table and an autoloaded row, as a real site has.
if (getenv('DB_NAME')) {
    global $wpdb;
    $wpdb->set_prefix(getenv('TABLE_PREFIX'));
    wp_cache_init();
    $wpdb->query("CREATE TABLE IF NOT EXISTS {$wpdb->options} (option_id bigint(20) unsigned NOT NULL auto_increment, option_name varchar(191) NOT NULL default '', option_value longtext NOT NULL, autoload varchar(20) NOT NULL default 'yes', PRIMARY KEY (option_id), UNIQUE KEY option_name (option_name), KEY autoload (autoload)) DEFAULT CHARSET=utf8mb4 COLLATE=utf8mb4_unicode_520_ci");
    add_option('siteurl', 'http://example.test', '', true);
}
use function SpeedySpec\Secrets\{delete_secret, get_secret, rotate_master_key, set_secret};
$answer = static function ($v) {
    if ($v instanceof WP_Error) { return "error:{$v->code}"; }
    if (null === $v) { return 'null'; }
    if (true === $v) { return 'true'; }
    if (false === $v) { return 'false'; }
    if (is_array($v)) { return implode(',', array_map(static fn ($k) => "$k=$v[$k]", array_keys($v))); }
    return $v->reveal();
};
parse_str($_SERVER['QUERY_STRING'] ?? '', $query);
$name = $query['name'] ?? 'vault.e2e';
echo match ($query['step'] ?? '') {
    'set' => $answer(set_secret($name, $query['value'] ?? 'vault-plaintext')),
    'get' => $answer(get_secret($name)),
    'delete' => $answer(delete_secret($name)),
    'rotate' => $answer(rotate_master_key()),
    default => 'unknown step',
};
