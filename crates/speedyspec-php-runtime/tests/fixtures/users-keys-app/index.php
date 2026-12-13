<?php
// The keys and nonces in a worker: wp_salt(), wp_create_nonce(), wp_verify_nonce() and check_ajax_referer() are the
// users area's, declared from speedyspec://wp-users-keys, with the keys sealed by the Secrets API in the options
// storage. Three steps, each a request:
// - `?step=first` (after deleting the previous run's keys) answers this request's nonce, the md5 of wp_salt( 'nonce' )
//   and the fnv1a64 of each of its 64-character halves (the leak check's fingerprints; never a key);
// - `?step=second&n=…&s=…` answers what the test asserts, each a boolean;
// - `?step=ajax` calls check_ajax_referer( 'x' ) with no nonce, outside an Ajax request: RC2's `die( '-1' )`.
// Nothing echoes before a step's answer, so the ajax step's body is exactly `-1`.
require __DIR__ . '/../wordpress-stubs.php';
global $wpdb;
// wp-settings.php's wp_set_wpdb_vars() does this with wp-config.php's $table_prefix.
$wpdb->set_prefix(getenv('TABLE_PREFIX'));
wp_cache_init();
$wpdb->query("CREATE TABLE IF NOT EXISTS {$wpdb->options} (option_id bigint(20) unsigned NOT NULL auto_increment, option_name varchar(191) NOT NULL default '', option_value longtext NOT NULL, autoload varchar(20) NOT NULL default 'yes', PRIMARY KEY (option_id), UNIQUE KEY option_name (option_name), KEY autoload (autoload)) DEFAULT CHARSET=utf8mb4 COLLATE=utf8mb4_unicode_520_ci");
$wpdb->query("CREATE TABLE IF NOT EXISTS {$wpdb->users} (ID bigint(20) unsigned NOT NULL auto_increment, user_login varchar(60) NOT NULL default '', user_pass varchar(255) NOT NULL default '', user_nicename varchar(50) NOT NULL default '', user_email varchar(100) NOT NULL default '', user_url varchar(100) NOT NULL default '', user_registered datetime NOT NULL default '0000-00-00 00:00:00', user_activation_key varchar(255) NOT NULL default '', user_status int(11) NOT NULL default '0', display_name varchar(250) NOT NULL default '', PRIMARY KEY (ID), KEY user_login_key (user_login), KEY user_nicename (user_nicename), KEY user_email (user_email)) DEFAULT CHARSET=utf8mb4 COLLATE=utf8mb4_unicode_520_ci");
$wpdb->query("CREATE TABLE IF NOT EXISTS {$wpdb->usermeta} (umeta_id bigint(20) unsigned NOT NULL auto_increment, user_id bigint(20) unsigned NOT NULL default '0', meta_key varchar(255) default NULL, meta_value longtext, PRIMARY KEY (umeta_id), KEY user_id (user_id), KEY meta_key (meta_key(191))) DEFAULT CHARSET=utf8mb4 COLLATE=utf8mb4_unicode_520_ci");
// wp-settings.php fires muplugins_loaded before anything asks for the current user: the users area defines the
// cookie constants there, which determine_current_user's wp_validate_auth_cookie() reads.
do_action('muplugins_loaded');

$step = $_GET['step'] ?? '';
if ('first' === $step) {
    // A fresh start: the previous run's sealed keys and any WordPress key row go, so this request generates the keys.
    $wpdb->query("DELETE FROM {$wpdb->options} WHERE option_name LIKE '\\_speedyspec\\_secret\\_speedyspec.salt.%'");
    $wpdb->query("DELETE FROM {$wpdb->options} WHERE option_name = 'nonce_key' OR option_name = 'nonce_salt'");
    // A real site always has autoloaded rows; without one wp_load_alloptions() falls back to every row.
    add_option('siteurl', 'http://example.test', '', true);
}

$salt = wp_salt('nonce');
if ('first' === $step) {
    echo json_encode(array(
        'n' => wp_create_nonce('guide'),
        's' => md5($salt),
        'halves' => array(hash('fnv1a64', substr($salt, 0, 64)), hash('fnv1a64', substr($salt, 64))),
    ));
} elseif ('second' === $step) {
    $nonce = (string) ($_GET['n'] ?? '');
    echo json_encode(array(
        'native' => (new ReflectionFunction('wp_salt'))->getFileName() === 'speedyspec://wp-users-keys',
        'stable' => md5($salt) === ($_GET['s'] ?? '') && 128 === strlen($salt),
        'no_option' => false === get_option('nonce_key'),
        'nonce' => 1 === wp_verify_nonce($nonce, 'guide'),
        'halves' => array(hash('fnv1a64', substr($salt, 0, 64)), hash('fnv1a64', substr($salt, 64))),
    ));
} elseif ('ajax' === $step) {
    check_ajax_referer('x');
    echo 'continued';
}
