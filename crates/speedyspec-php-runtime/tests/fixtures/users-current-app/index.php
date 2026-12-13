<?php
// The current user in a worker is native: get_current_user_id() and current_user_can() reach the area's natives through
// determine_current_user, and the operation API's Caller checks capabilities through the IdentityProxy the runtime hands
// it, which reaches the users area's NativeIdentity, or a PHP Identity bound at its key.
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
// wp-settings.php fires muplugins_loaded before anything asks for the current user: the users area defines the
// cookie constants there, which determine_current_user's wp_validate_auth_cookie() reads.
do_action('muplugins_loaded');
$wpdb->query("DELETE FROM {$wpdb->users}");
$wpdb->query("DELETE FROM {$wpdb->usermeta}");
$wpdb->insert($wpdb->users, array('ID' => 1, 'user_login' => 'guide', 'user_nicename' => 'guide',
    'user_email' => 'guide@example.org', 'user_registered' => '2026-01-01 00:00:00', 'display_name' => 'Guide'));
$wpdb->insert($wpdb->usermeta, array('user_id' => 1, 'meta_key' => $wpdb->prefix . 'capabilities',
    'meta_value' => serialize(array('guide_admin' => true))));
delete_option($wpdb->prefix . 'user_roles');
add_role('guide_admin', 'Guide admin', array('manage_options' => true));


/**
 * Answers the fixture's user (`determine_current_user`), as a sign-in callback would.
 */
function guide_determine_current_user($user_id)
{
    return 1;
}
add_filter('determine_current_user', 'guide_determine_current_user');
$GLOBALS['current_user'] = null;

$state = array(
    'id' => get_current_user_id() === 1,
    'can' => current_user_can('manage_options'),
    'identity' => (new \SpeedySpec\Operation\Caller(1, 'internal'))->can('manage_options'),
    'anonymous' => (new \SpeedySpec\Operation\Caller(null, 'internal'))->can('manage_options') === false,
);

/**
 * A PHP Identity bound at the users key: the proxy reaches it for the rest of the request.
 */
final class Guide_Identity implements \SpeedySpec\WpUsers\Identity
{
    public function can($user, $capability, $args)
    {
        return 'guide_bound_cap' === $capability;
    }
}
\SpeedySpec\Container\Container::getInstance()->bind('SpeedySpec\\WpUsers\\Identity', fn () => new Guide_Identity(), true);
$state['rebound'] = (new \SpeedySpec\Operation\Caller(1, 'internal'))->can('guide_bound_cap');

echo json_encode($state);
