<?php
// User queries in a worker are native: WP_User_Query, get_users() and count_users() are the users area's, declared from
// speedyspec://wp-users-query, over the users tables, the native wpdb and the query area's WP_Meta_Query.
require __DIR__ . '/../wordpress-stubs.php';
// l10n.php's get_locale() with no locale set: the native sanitize_user() (remove_accents()) reads it, as WordPress's own.
if (!function_exists('get_locale')) {
    function get_locale() { return 'en_US'; }
}
global $wpdb;
// wp-settings.php's wp_set_wpdb_vars() does this with wp-config.php's $table_prefix.
$wpdb->set_prefix(getenv('TABLE_PREFIX'));
wp_cache_init();
$wpdb->query("CREATE TABLE IF NOT EXISTS {$wpdb->options} (option_id bigint(20) unsigned NOT NULL auto_increment, option_name varchar(191) NOT NULL default '', option_value longtext NOT NULL, autoload varchar(20) NOT NULL default 'yes', PRIMARY KEY (option_id), UNIQUE KEY option_name (option_name), KEY autoload (autoload)) DEFAULT CHARSET=utf8mb4 COLLATE=utf8mb4_unicode_520_ci");
$wpdb->query("CREATE TABLE IF NOT EXISTS {$wpdb->users} (ID bigint(20) unsigned NOT NULL auto_increment, user_login varchar(60) NOT NULL default '', user_pass varchar(255) NOT NULL default '', user_nicename varchar(50) NOT NULL default '', user_email varchar(100) NOT NULL default '', user_url varchar(100) NOT NULL default '', user_registered datetime NOT NULL default '0000-00-00 00:00:00', user_activation_key varchar(255) NOT NULL default '', user_status int(11) NOT NULL default '0', display_name varchar(250) NOT NULL default '', PRIMARY KEY (ID), KEY user_login_key (user_login), KEY user_nicename (user_nicename), KEY user_email (user_email)) DEFAULT CHARSET=utf8mb4 COLLATE=utf8mb4_unicode_520_ci");
$wpdb->query("CREATE TABLE IF NOT EXISTS {$wpdb->usermeta} (umeta_id bigint(20) unsigned NOT NULL auto_increment, user_id bigint(20) unsigned NOT NULL default '0', meta_key varchar(255) default NULL, meta_value longtext, PRIMARY KEY (umeta_id), KEY user_id (user_id), KEY meta_key (meta_key(191))) DEFAULT CHARSET=utf8mb4 COLLATE=utf8mb4_unicode_520_ci");
$wpdb->query("DELETE FROM {$wpdb->users}");
$wpdb->query("DELETE FROM {$wpdb->usermeta}");
delete_option($wpdb->prefix . 'user_roles');
add_role('administrator', 'Administrator', array('manage_options' => true, 'read' => true));
add_role('subscriber', 'Subscriber', array('read' => true));
foreach (array(1 => array('admin', 'administrator'), 2 => array('blue', 'subscriber'), 3 => array('green', 'subscriber'))
    as $id => [$login, $role]) {
    $wpdb->insert($wpdb->users, array('ID' => $id, 'user_login' => $login, 'user_nicename' => $login,
        'user_email' => "$login@example.org", 'user_registered' => '2026-01-01 00:00:00', 'display_name' => $login));
    $wpdb->insert($wpdb->usermeta, array('user_id' => $id, 'meta_key' => $wpdb->prefix . 'capabilities',
        'meta_value' => serialize(array($role => true))));
}
$wpdb->insert($wpdb->usermeta, array('user_id' => 2, 'meta_key' => 'team', 'meta_value' => 'blue'));
// User queries run after plugins_loaded (WP_User_Query::query()'s notice), as a request has it.
$GLOBALS['wp_actions']['plugins_loaded'] = 1;

$found = get_users(array('role' => 'subscriber', 'meta_key' => 'team', 'meta_value' => 'blue'));
$state = array(
    'native' => (new ReflectionClass('WP_User_Query'))->isInternal() === false
        && (new ReflectionFunction('get_users'))->getFileName() === 'speedyspec://wp-users-query',
    'query' => 1 === count($found) && $found[0] instanceof WP_User && 2 === $found[0]->ID,
    'total' => (new WP_User_Query(array('number' => 1)))->get_total() === 3,
    'counts' => count_users()['total_users'] === 3 && count_users('memory')['avail_roles']['subscriber'] === 2,
);

echo json_encode($state);
