<?php
// The Secrets API over Vault/OpenBao: one step per request, chosen by ?step=. No database: KV storage needs none.
require __DIR__ . '/../wordpress-stubs.php';
// An administrator, as far as the Secrets API asks: the stubs below without a database, a real user with one.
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
    // wp-settings.php fires muplugins_loaded before anything asks for the current user: the users area defines the
    // cookie constants there, which determine_current_user's wp_validate_auth_cookie() reads.
    do_action('muplugins_loaded');
    // The users area declares get_current_user_id() and current_user_can() natively when a database is set, so the
    // stubs above are skipped: the administrator is a real user, named by determine_current_user, as in secrets-app.
    $wpdb->query("CREATE TABLE IF NOT EXISTS {$wpdb->users} (ID bigint(20) unsigned NOT NULL auto_increment, user_login varchar(60) NOT NULL default '', user_pass varchar(255) NOT NULL default '', user_nicename varchar(50) NOT NULL default '', user_email varchar(100) NOT NULL default '', user_url varchar(100) NOT NULL default '', user_registered datetime NOT NULL default '0000-00-00 00:00:00', user_activation_key varchar(255) NOT NULL default '', user_status int(11) NOT NULL default '0', display_name varchar(250) NOT NULL default '', PRIMARY KEY (ID), KEY user_login_key (user_login), KEY user_nicename (user_nicename), KEY user_email (user_email)) DEFAULT CHARSET=utf8mb4 COLLATE=utf8mb4_unicode_520_ci");
    $wpdb->query("CREATE TABLE IF NOT EXISTS {$wpdb->usermeta} (umeta_id bigint(20) unsigned NOT NULL auto_increment, user_id bigint(20) unsigned NOT NULL default '0', meta_key varchar(255) default NULL, meta_value longtext, PRIMARY KEY (umeta_id), KEY user_id (user_id), KEY meta_key (meta_key(191))) DEFAULT CHARSET=utf8mb4 COLLATE=utf8mb4_unicode_520_ci");
    $wpdb->query("DELETE FROM {$wpdb->users}");
    $wpdb->query("DELETE FROM {$wpdb->usermeta}");
    $wpdb->insert($wpdb->users, array('ID' => 1, 'user_login' => 'guide', 'user_nicename' => 'guide',
        'user_email' => 'guide@example.org', 'user_registered' => '2026-01-01 00:00:00', 'display_name' => 'Guide'));
    $wpdb->insert($wpdb->usermeta, array('user_id' => 1, 'meta_key' => $wpdb->prefix . 'capabilities',
        'meta_value' => serialize(array('guide_admin' => true))));
    delete_option($wpdb->prefix . 'user_roles');
    add_role('guide_admin', 'Guide admin', array('manage_options' => true));

    /**
     * Names the fixture's administrator as the current user (`determine_current_user`).
     */
    function guide_determine_current_user($user_id)
    {
        return 1;
    }
    add_filter('determine_current_user', 'guide_determine_current_user');
    $GLOBALS['current_user'] = null;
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
