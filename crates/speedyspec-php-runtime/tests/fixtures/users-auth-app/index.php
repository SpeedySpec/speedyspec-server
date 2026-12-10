<?php
// Sessions and sign-in in a worker, across requests: wp_signon(), wp_logout(), the determine_current_user callbacks,
// the session functions and the admin API's POST ss-admin-api/v1/session are the users and admin areas' own, over the
// users tables, the keys the Secrets API seals in the options storage, and the password area's hashes.
//
// One step per request (`?step=`); every answer is JSON holding ids, booleans, codes and statuses, never a cookie,
// token, password or hash, except `session`'s `token`, which the test sends back as the admin would and never prints.
// - `seed`: fresh users tables, `home` and `siteurl`, and the users `guide_signer` and `guide_spammer` (marked spam;
//   multisite only), each with the fixture's password;
// - `signon` (POST, `&login=`, `&wrong=1` for another password): wp_signon(); WordPress's cookies are sent as PHP sends
//   them; the answer also counts `wp_login` and `wp_login_failed`;
// - `whoami`: get_current_user_id() for the request's cookies or bearer (`&admin=1`: in the blog admin, as
//   wp-admin/admin.php defines WP_BLOG_ADMIN; `&rest=1`: a REST request, and what rest_authentication_errors answers);
// - `logout`: wp_logout() for the request's cookies;
// - `session` (POST): the admin API's sign-in, through WP_REST_Server, with the fixture's user and password;
// - `destroy_all`: wp_destroy_all_sessions() for the fixture's user.
//
// `&ms=1` boots a network: is_multisite() is true, the users table has ms-functions.php's `spam` column, and
// is_user_spammy() is RC2's.
//
// Two switches in the worker's environment: `GUIDE_BARE_BOOT` boots as the admin API's roles do, never firing
// `muplugins_loaded` (wp-settings.php never runs there); `GUIDE_NO_IS_WP_ERROR` leaves load.php's is_wp_error()
// undeclared.
if (!empty($_GET['ms'])) {
    function is_multisite() { return true; }
}
require __DIR__ . '/../wordpress-stubs.php';
require_once __DIR__ . '/../../../../speedyspec-rest-php/tests/wordpress/class-wp-error.php';

/** The fixture users' password: a test value, never answered. */
const GUIDE_PASSWORD = 'guide-fixture-passphrase-7';
/** The site's address: `home` and `siteurl`, so COOKIEHASH is md5() of it. */
const GUIDE_SITE = 'http://example.test';

// l10n.php's get_locale() with no locale set: the native sanitize_user() (remove_accents()) reads it.
if (!function_exists('get_locale')) {
    function get_locale() { return 'en_US'; }
}
// link-template.php's URL functions over the fixture's address (no scheme switching: the site is http).
if (!function_exists('home_url')) {
    function home_url($path = '', $scheme = null) { return GUIDE_SITE . '/' . ltrim($path, '/'); }
}
if (!function_exists('site_url')) {
    function site_url($path = '', $scheme = null) { return GUIDE_SITE . '/' . ltrim($path, '/'); }
}
if (!function_exists('admin_url')) {
    function admin_url($path = '', $scheme = 'admin') { return GUIDE_SITE . '/wp-admin/' . ltrim($path, '/'); }
}
// load.php's is_wp_error(), RC2's.
if (!getenv('GUIDE_NO_IS_WP_ERROR') && !function_exists('is_wp_error')) {
    function is_wp_error($thing) {
        $is_wp_error = ($thing instanceof WP_Error);
        if ($is_wp_error) {
            do_action('is_wp_error_instance', $thing);
        }
        return $is_wp_error;
    }
}
// functions.php's absint(), RC2's.
if (!function_exists('absint')) {
    function absint($maybeint) { return abs((int) $maybeint); }
}
// pluggable.php's wp_validate_redirect(), reduced to what the admin's sign-in asks of it here: an http(s) address on
// the site's host (or a relative one) as it is, anything else the fallback.
if (!function_exists('wp_validate_redirect')) {
    function wp_validate_redirect($location, $fallback_url = '') {
        $location = trim($location, " \t\n\r\0\x08\x0B");
        if (str_starts_with($location, '//')) {
            $location = 'http:' . $location;
        }
        $lp = parse_url($location);
        if (!$lp || (isset($lp['scheme']) && !in_array($lp['scheme'], array('http', 'https'), true))) {
            return $fallback_url;
        }
        if (!isset($lp['host'])) {
            return $location;
        }
        $wpp = parse_url(home_url());
        $allowed_hosts = (array) apply_filters('allowed_redirect_hosts', array($wpp['host']), $lp['host']);
        return in_array(strtolower($lp['host']), $allowed_hosts, true) ? $location : $fallback_url;
    }
}
// load.php's is_ssl() for a plain http request.
if (!function_exists('is_ssl')) {
    function is_ssl() { return false; }
}
// load.php's is_blog_admin() and is_network_admin(), RC2's, without a current screen.
if (!function_exists('is_blog_admin')) {
    function is_blog_admin() { return defined('WP_BLOG_ADMIN') ? WP_BLOG_ADMIN : false; }
}
if (!function_exists('is_network_admin')) {
    function is_network_admin() { return defined('WP_NETWORK_ADMIN') ? WP_NETWORK_ADMIN : false; }
}
// ms-functions.php's is_user_spammy(), RC2's, declared only on a network.
if (is_multisite() && !function_exists('is_user_spammy')) {
    function is_user_spammy($user = null) {
        if (!($user instanceof WP_User)) {
            if ($user) {
                $user = get_user_by('login', $user);
            } else {
                $user = wp_get_current_user();
            }
        }
        return $user && isset($user->spam) && '1' == $user->spam;
    }
}

global $wpdb;
// wp-settings.php's wp_set_wpdb_vars() does this with wp-config.php's $table_prefix.
$wpdb->set_prefix(getenv('TABLE_PREFIX'));
wp_cache_init();

$step = $_GET['step'] ?? '';
if ('seed' === $step) {
    $spam = is_multisite() ? ", spam tinyint(2) NOT NULL default '0', deleted tinyint(2) NOT NULL default '0'" : '';
    $wpdb->query("CREATE TABLE IF NOT EXISTS {$wpdb->options} (option_id bigint(20) unsigned NOT NULL auto_increment, option_name varchar(191) NOT NULL default '', option_value longtext NOT NULL, autoload varchar(20) NOT NULL default 'yes', PRIMARY KEY (option_id), UNIQUE KEY option_name (option_name), KEY autoload (autoload)) DEFAULT CHARSET=utf8mb4 COLLATE=utf8mb4_unicode_520_ci");
    $wpdb->query("DROP TABLE IF EXISTS {$wpdb->users}");
    $wpdb->query("CREATE TABLE {$wpdb->users} (ID bigint(20) unsigned NOT NULL auto_increment, user_login varchar(60) NOT NULL default '', user_pass varchar(255) NOT NULL default '', user_nicename varchar(50) NOT NULL default '', user_email varchar(100) NOT NULL default '', user_url varchar(100) NOT NULL default '', user_registered datetime NOT NULL default '0000-00-00 00:00:00', user_activation_key varchar(255) NOT NULL default '', user_status int(11) NOT NULL default '0', display_name varchar(250) NOT NULL default ''{$spam}, PRIMARY KEY (ID), KEY user_login_key (user_login), KEY user_nicename (user_nicename), KEY user_email (user_email)) DEFAULT CHARSET=utf8mb4 COLLATE=utf8mb4_unicode_520_ci");
    $wpdb->query("CREATE TABLE IF NOT EXISTS {$wpdb->usermeta} (umeta_id bigint(20) unsigned NOT NULL auto_increment, user_id bigint(20) unsigned NOT NULL default '0', meta_key varchar(255) default NULL, meta_value longtext, PRIMARY KEY (umeta_id), KEY user_id (user_id), KEY meta_key (meta_key(191))) DEFAULT CHARSET=utf8mb4 COLLATE=utf8mb4_unicode_520_ci");
    $wpdb->query("DELETE FROM {$wpdb->usermeta}");
    // A fresh start: the previous run's sealed keys go, so this run's cookies are made with this run's keys.
    $wpdb->query("DELETE FROM {$wpdb->options} WHERE option_name LIKE '\\_speedyspec\\_secret\\_%'");
    delete_option('home');
    delete_option('siteurl');
    // A real site always has autoloaded rows; without one wp_load_alloptions() falls back to every row.
    add_option('siteurl', GUIDE_SITE, '', true);
    add_option('home', GUIDE_SITE, '', true);
    delete_option($wpdb->prefix . 'user_roles');
    add_role('subscriber', 'Subscriber', array('read' => true));
    update_option('default_role', 'subscriber');
}

// wp-settings.php fires muplugins_loaded once the must-use plugins are in: the users area defines the cookie
// constants there. A bare boot never fires it: the area defined them as the request started.
if (!getenv('GUIDE_BARE_BOOT')) {
    do_action('muplugins_loaded');
}
// Sign-ins run after plugins_loaded, as a request has them.
$GLOBALS['wp_actions']['plugins_loaded'] = 1;
// Nothing is sent: a named pre_wp_mail filter keeps every mail.
function guide_keep_mail($answer) { return true; }
add_filter('pre_wp_mail', 'guide_keep_mail');

/** The id of the fixture user `$login`, or 0. */
function guide_user_id($login) {
    $user = get_user_by('login', $login);
    return $user ? (int) $user->ID : 0;
}

/** WordPress's answer as the fixture reports it: a user's id, or the error's code. */
function guide_outcome($user) {
    if ($user instanceof WP_Error) {
        return array('id' => 0, 'code' => $user->get_error_code());
    }
    return array('id' => $user instanceof WP_User ? (int) $user->ID : -1, 'code' => null);
}

$state = array();
switch ($step) {
    case 'seed':
        $state['signer'] = wp_create_user('guide_signer', GUIDE_PASSWORD, 'signer@example.org');
        if (is_multisite()) {
            $spammer = wp_create_user('guide_spammer', GUIDE_PASSWORD, 'spammer@example.org');
            $wpdb->update($wpdb->users, array('spam' => 1), array('ID' => $spammer));
            clean_user_cache($spammer);
            $state['spammer'] = $spammer;
        }
        $state['native'] = (new ReflectionFunction('wp_signon'))->getFileName() === 'speedyspec://wp-users-auth';
        // The cookies' names (not their values): `wordpress_{COOKIEHASH}` and `wordpress_logged_in_{COOKIEHASH}`.
        $state['auth'] = AUTH_COOKIE;
        $state['logged_in'] = LOGGED_IN_COOKIE;
        break;
    case 'signon':
        $user = wp_signon(array(
            'user_login' => (string) ($_GET['login'] ?? ''),
            'user_password' => empty($_GET['wrong']) ? GUIDE_PASSWORD : 'not-' . GUIDE_PASSWORD,
            'remember' => false,
        ), false);
        $state = guide_outcome($user);
        $state['wp_login'] = did_action('wp_login');
        $state['wp_login_failed'] = did_action('wp_login_failed');
        break;
    case 'whoami':
        if (!empty($_GET['admin'])) {
            define('WP_BLOG_ADMIN', true);
        }
        if (!empty($_GET['rest'])) {
            define('REST_REQUEST', true);
        }
        $state['id'] = get_current_user_id();
        if (!empty($_GET['rest'])) {
            $errors = apply_filters('rest_authentication_errors', null);
            $state['errors'] = $errors instanceof WP_Error
                ? array($errors->get_error_code(), $errors->get_error_data()['status'] ?? null)
                : $errors;
        }
        break;
    case 'logout':
        $state['before'] = get_current_user_id();
        wp_logout();
        $state['after'] = get_current_user_id();
        break;
    case 'session':
        $wordpress = __DIR__ . '/../../../../speedyspec-rest-php/tests/wordpress/';
        require_once $wordpress . 'class-wp-http-response.php';
        require_once $wordpress . 'class-wp-rest-response.php';
        require_once $wordpress . 'class-wp-rest-request.php';
        if (!function_exists('wp_is_json_media_type')) {
            function wp_is_json_media_type($media_type) { return 'application/json' === $media_type; }
        }
        do_action('init');
        $server = new WP_REST_Server();
        $request = new WP_REST_Request('POST', '/ss-admin-api/v1/session');
        $request->set_body_params(array('username' => 'guide_signer', 'password' => GUIDE_PASSWORD));
        $response = $server->dispatch($request);
        $data = $response->get_data();
        $state = array(
            'status' => $response->get_status(),
            'code' => is_array($data) ? ($data['code'] ?? null) : null,
            'message' => is_array($data) ? ($data['message'] ?? null) : null,
            'user' => is_array($data) ? ($data['user']['id'] ?? null) : null,
            'token' => is_array($data) ? ($data['token'] ?? null) : null,
        );
        break;
    case 'destroy_all':
        wp_set_current_user(guide_user_id('guide_signer'));
        wp_destroy_all_sessions();
        $state['sessions'] = count(wp_get_all_sessions());
        break;
}
echo json_encode($state);
