<?php
// User writes in a worker are native: wp_insert_user(), wp_create_user(), wp_update_user(), wp_set_password() and
// username_exists() are the users area's, declared from speedyspec://wp-users-write, over the users tables, the native
// wpdb and the password area's wp_hash_password(); wp-admin's wp_delete_user() isn't declared on a front-end request.
require __DIR__ . '/../wordpress-stubs.php';
// class-wp-error.php's WP_Error, which wp-settings.php loads in a real request: the error a write answers.
if (!class_exists('WP_Error', false)) {
    class WP_Error {
        public $errors = array();
        public $error_data = array();
        public function __construct($code = '', $message = '', $data = '') {
            if ('' !== $code) { $this->add($code, $message, $data); }
        }
        public function add($code, $message, $data = '') {
            $this->errors[$code][] = $message;
            if (!empty($data)) { $this->error_data[$code] = $data; }
        }
        public function get_error_code() { $codes = array_keys($this->errors); return $codes[0] ?? ''; }
        public function has_errors() { return !empty($this->errors); }
    }
}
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
// wp-settings.php fires muplugins_loaded before anything asks for the current user: the users area defines the
// cookie constants there, which determine_current_user's wp_validate_auth_cookie() reads.
do_action('muplugins_loaded');
$wpdb->query("DELETE FROM {$wpdb->users}");
$wpdb->query("DELETE FROM {$wpdb->usermeta}");
delete_option($wpdb->prefix . 'user_roles');
add_role('administrator', 'Administrator', array('manage_options' => true, 'read' => true));
add_role('subscriber', 'Subscriber', array('read' => true));
update_option('default_role', 'subscriber');
$wpdb->insert($wpdb->users, array('ID' => 1, 'user_login' => 'admin', 'user_nicename' => 'admin',
    'user_email' => 'admin@example.org', 'user_registered' => '2026-01-01 00:00:00', 'display_name' => 'admin'));
$wpdb->insert($wpdb->usermeta, array('user_id' => 1, 'meta_key' => $wpdb->prefix . 'capabilities',
    'meta_value' => serialize(array('administrator' => true))));
// Writes run after plugins_loaded, as a request has them.
$GLOBALS['wp_actions']['plugins_loaded'] = 1;
// Nothing is sent: a named pre_wp_mail filter keeps every mail.
function guide_keep_mail($answer) { return true; }
add_filter('pre_wp_mail', 'guide_keep_mail');

$state = array('native' => (new ReflectionFunction('wp_insert_user'))->getFileName() === 'speedyspec://wp-users-write');
$id = wp_create_user('guide_writer', 'a-long-passphrase', 'writer@example.org');
$state['insert'] = is_int($id) && username_exists('guide_writer') === $id
    && wp_check_password('a-long-passphrase', get_userdata($id)->user_pass, $id);
$state['update'] = is_int($id) && wp_update_user(array('ID' => $id, 'display_name' => 'Writer')) === $id
    && get_userdata($id)->display_name === 'Writer';
if (is_int($id)) {
    wp_set_password('another-passphrase', $id);
}
$hash = is_int($id) ? get_userdata($id)->user_pass : '';
$state['password'] = is_int($id) && wp_check_password('another-passphrase', $hash, $id)
    && !wp_check_password('a-long-passphrase', $hash, $id);
$error = wp_insert_user(array('user_login' => ''));
$state['errors'] = $error instanceof WP_Error && $error->get_error_code() === 'empty_user_login';
$state['admin_only'] = function_exists('wp_delete_user') === false;

echo json_encode($state);
