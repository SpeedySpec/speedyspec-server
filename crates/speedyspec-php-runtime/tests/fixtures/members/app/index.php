<?php
/**
 * The release both installations run in `tests/front_members.rs`: the hub's workers and every connected
 * installation's workers (the front starts a member's workers from the hub's release, in the member's own site
 * directory). Test data, never loaded by the runtime outside tests.
 *
 * WordPress itself does not run in the runtime, so this front controller stands in for the part of it a REST request
 * goes through: WordPress's REST request and response classes (the REST crate's test copies), the few functions the
 * admin routes call that no native area declares, `$wpdb`'s table prefix from `TABLE_PREFIX` (as `wp-settings.php`
 * sets it from `wp-config.php`), the must-use plugins of the site directory's `wp-content`, `init`, `parse_request`
 * with the `rest_route` WordPress parses from the path, and the request through the runtime's own `WP_REST_Server`.
 *
 * `admin_menu` fires before the request is dispatched, as the classic menu would have fired it: the router then reads
 * the menu as built (the registered pages, pruned by capability), instead of loading WordPress's menu files, which
 * this release does not have.
 *
 * With a database the native areas declare WordPress's option, user and capability functions, so the stand-ins below
 * are skipped; without one they answer for the hub's two test users, and the members routes answer 501.
 */

$e2e_wordpress = __DIR__ . '/../../../../../speedyspec-rest-php/tests/wordpress/';
foreach ( array( 'class-wp-error.php', 'class-wp-http-response.php', 'class-wp-rest-response.php', 'class-wp-rest-request.php' ) as $e2e_file ) {
	require_once $e2e_wordpress . $e2e_file;
}
require_once __DIR__ . '/../../wordpress-stubs.php';

/** The site's home URL, from its `home` option. */
function e2e_home() {
	return rtrim( (string) get_option( 'home', 'https://hub.test' ), '/' );
}

if ( ! function_exists( 'absint' ) ) {
	function absint( $maybeint ) {
		return abs( (int) $maybeint );
	}
}
if ( ! function_exists( 'wp_is_json_media_type' ) ) {
	function wp_is_json_media_type( $media_type ) {
		return 'application/json' === $media_type;
	}
}
if ( ! function_exists( 'is_wp_error' ) ) {
	function is_wp_error( $thing ) {
		return $thing instanceof WP_Error;
	}
}
if ( ! function_exists( 'get_locale' ) ) {
	function get_locale() {
		return 'en_US';
	}
}
if ( ! function_exists( 'determine_locale' ) ) {
	function determine_locale() {
		return 'en_US';
	}
}
if ( ! function_exists( 'get_user_locale' ) ) {
	function get_user_locale( $user = 0 ) {
		return 'en_US';
	}
}
if ( ! function_exists( 'is_rtl' ) ) {
	function is_rtl() {
		return false;
	}
}
if ( ! function_exists( 'wp_timezone_string' ) ) {
	function wp_timezone_string() {
		return 'UTC';
	}
}
if ( ! function_exists( 'wp_generate_uuid4' ) ) {
	function wp_generate_uuid4() {
		$bytes    = random_bytes( 16 );
		$bytes[6] = chr( ord( $bytes[6] ) & 0x0f | 0x40 );
		$bytes[8] = chr( ord( $bytes[8] ) & 0x3f | 0x80 );
		return vsprintf( '%s%s-%s-%s-%s-%s%s%s', str_split( bin2hex( $bytes ), 4 ) );
	}
}
if ( ! function_exists( 'wp_strip_all_tags' ) ) {
	function wp_strip_all_tags( $text ) {
		return trim( strip_tags( (string) $text ) );
	}
}
if ( ! function_exists( 'wp_kses_post' ) ) {
	function wp_kses_post( $html ) {
		return $html;
	}
}
if ( ! function_exists( 'wp_parse_url' ) ) {
	function wp_parse_url( $url, $component = -1 ) {
		return parse_url( $url, $component );
	}
}
if ( ! function_exists( 'home_url' ) ) {
	function home_url( $path = '' ) {
		return e2e_home() . '/' . ltrim( (string) $path, '/' );
	}
}
if ( ! function_exists( 'site_url' ) ) {
	function site_url( $path = '' ) {
		return rtrim( (string) get_option( 'siteurl', e2e_home() ), '/' ) . '/' . ltrim( (string) $path, '/' );
	}
}
if ( ! function_exists( 'admin_url' ) ) {
	function admin_url( $path = '' ) {
		return site_url( 'wp-admin/' . ltrim( (string) $path, '/' ) );
	}
}
if ( ! function_exists( 'rest_url' ) ) {
	function rest_url( $path = '' ) {
		return e2e_home() . '/wp-json/' . ltrim( (string) $path, '/' );
	}
}
if ( ! function_exists( 'content_url' ) ) {
	function content_url( $path = '' ) {
		return e2e_home() . '/wp-content/' . ltrim( (string) $path, '/' );
	}
}
if ( ! function_exists( 'plugins_url' ) ) {
	function plugins_url( $path = '', $plugin = '' ) {
		return content_url( 'plugins/' . ltrim( (string) $path, '/' ) );
	}
}
if ( ! function_exists( 'get_theme_root' ) ) {
	function get_theme_root( $stylesheet_or_template = '' ) {
		return WP_CONTENT_DIR . '/themes';
	}
}
// Where WordPress keeps language files: none here, so every text domain has no translations.
if ( ! defined( 'WP_LANG_DIR' ) ) {
	define( 'WP_LANG_DIR', WP_CONTENT_DIR . '/languages' );
}
// WP_Textdomain_Registry with nothing registered: no domain has a languages directory.
$wp_textdomain_registry = new class() {
	public function get( $domain, $locale ) {
		return false;
	}
};

if ( isset( $GLOBALS['wpdb'] ) && is_object( $GLOBALS['wpdb'] ) ) {
	// The native wpdb: wp-settings.php's wp_set_wpdb_vars() sets wp-config.php's $table_prefix.
	$wpdb->set_prefix( (string) getenv( 'TABLE_PREFIX' ) );
	wp_cache_init();
	// The users area's writes run after plugins_loaded, as a request has them; no mail is ever sent.
	function e2e_keep_mail( $answer ) {
		return true;
	}
	add_filter( 'pre_wp_mail', 'e2e_keep_mail' );
} else {
	require __DIR__ . '/no-database.php';
}

foreach ( glob( WP_CONTENT_DIR . '/mu-plugins/*.php' ) ?: array() as $e2e_file ) {
	include_once $e2e_file;
}
unset( $e2e_file );
do_action( 'muplugins_loaded' );
do_action( 'plugins_loaded' );
do_action( 'init' );

// WP::parse_request(): the REST route from the path under /wp-json/, or the rest_route query var.
$e2e_path  = (string) parse_url( $_SERVER['REQUEST_URI'] ?? '/', PHP_URL_PATH );
$e2e_route = null;
if ( isset( $_GET['rest_route'] ) && is_string( $_GET['rest_route'] ) ) {
	$e2e_route = $_GET['rest_route'];
} elseif ( 0 === strpos( $e2e_path, '/wp-json/' ) ) {
	$e2e_route = substr( $e2e_path, strlen( '/wp-json' ) );
}
$wp             = new stdClass();
$wp->query_vars = null === $e2e_route ? array() : array( 'rest_route' => $e2e_route );
do_action( 'parse_request', $wp );

if ( null === $e2e_route ) {
	http_response_code( 404 );
	header( 'Content-Type: text/plain' );
	echo 'Not a REST request.';
	exit;
}

// The classic menu, as wp_admin_load_classic_menu() fires it.
do_action( 'admin_menu', '' );

$e2e_request = new WP_REST_Request( $_SERVER['REQUEST_METHOD'] ?? 'GET', $e2e_route );
$e2e_query   = $_GET;
unset( $e2e_query['rest_route'] );
$e2e_request->set_query_params( $e2e_query );
$e2e_headers = array();
foreach ( $_SERVER as $e2e_key => $e2e_value ) {
	if ( 0 === strpos( $e2e_key, 'HTTP_' ) ) {
		$e2e_headers[ strtolower( substr( $e2e_key, 5 ) ) ] = $e2e_value;
	}
}
if ( isset( $_SERVER['CONTENT_TYPE'] ) ) {
	$e2e_headers['content_type'] = $_SERVER['CONTENT_TYPE'];
}
$e2e_request->set_headers( $e2e_headers );
$e2e_body = (string) file_get_contents( 'php://input' );
$e2e_request->set_body( $e2e_body );
if ( '' !== $e2e_body && wp_is_json_media_type( strtolower( trim( explode( ';', $_SERVER['CONTENT_TYPE'] ?? '' )[0] ) ) ) ) {
	$e2e_request->set_body_params( (array) json_decode( $e2e_body, true ) );
} else {
	$e2e_request->set_body_params( $_POST );
}

$e2e_server   = new WP_REST_Server();
$e2e_response = $e2e_server->dispatch( $e2e_request );
http_response_code( $e2e_response->get_status() );
header( 'Content-Type: application/json; charset=UTF-8' );
foreach ( $e2e_response->get_headers() as $e2e_key => $e2e_value ) {
	header( $e2e_key . ': ' . $e2e_value );
}
if ( 204 !== $e2e_response->get_status() ) {
	echo json_encode( $e2e_response->get_data() );
}
