<?php
/**
 * The admin API app the parity replay is served by: a WordPress stand-in for a PHP runtime worker with
 * `SPEEDYSPEC_APP_ROLE=admin-api`. Test data, never loaded by the runtime outside tests.
 *
 * WordPress itself does not run in the runtime yet, so this front controller gives the worker what its admin routes
 * call (WordPress's REST request and response classes, the REST crate's test copies, and a few functions), fires
 * `init` and `parse_request` (where the worker answers the gate), and dispatches a `/wp-json/` request through the
 * runtime's own `WP_REST_Server`. Nothing signs a user in: Authentication is not bound.
 */

$parity_wordpress = __DIR__ . '/../../../../speedyspec-rest-php/tests/wordpress/';
foreach ( array( 'class-wp-error.php', 'class-wp-http-response.php', 'class-wp-rest-response.php', 'class-wp-rest-request.php' ) as $parity_file ) {
	require_once $parity_wordpress . $parity_file;
}

function absint( $maybeint ) {
	return abs( (int) $maybeint );
}
function wp_is_json_media_type( $media_type ) {
	return 'application/json' === $media_type;
}
function is_user_logged_in() {
	return false;
}
function get_current_user_id() {
	return 0;
}
function is_wp_error( $thing ) {
	return $thing instanceof WP_Error;
}
function get_option( $name, $default = false ) {
	$options = array(
		'siteurl' => 'http://localhost',
		'home'    => 'http://localhost',
	);
	return $options[ $name ] ?? $default;
}
function home_url( $path = '' ) {
	return 'http://localhost' . $path;
}
// Where WordPress keeps language files and themes: none here, so every text domain has no translations.
define( 'WP_LANG_DIR', __DIR__ . '/languages' );
function determine_locale() {
	return 'en_US';
}
function get_user_locale( $user = 0 ) {
	return 'en_US';
}
function wp_parse_url( $url, $component = -1 ) {
	return parse_url( $url, $component );
}
function site_url( $path = '' ) {
	return 'http://localhost' . $path;
}
function content_url( $path = '' ) {
	return 'http://localhost/wp-content' . $path;
}
function plugins_url( $path = '', $plugin = '' ) {
	return 'http://localhost/wp-content/plugins' . $path;
}
function get_theme_root( $stylesheet_or_template = '' ) {
	return __DIR__ . '/themes';
}
// WP_Textdomain_Registry with nothing registered: no domain has a languages directory.
$wp_textdomain_registry = new class() {
	public function get( $domain, $locale ) {
		return false;
	}
};
$wpdb = new class() {
	public function check_connection( $allow_bail = true ) {
		return true;
	}
};

do_action( 'init' );
$wp = new stdClass();
do_action( 'parse_request', $wp );

$parity_path = (string) parse_url( $_SERVER['REQUEST_URI'] ?? '/', PHP_URL_PATH );
if ( 0 !== strpos( $parity_path, '/wp-json/' ) ) {
	http_response_code( 404 );
	header( 'Content-Type: text/plain' );
	echo 'Not a REST request.';
	exit;
}

$parity_request = new WP_REST_Request( $_SERVER['REQUEST_METHOD'], substr( $parity_path, strlen( '/wp-json' ) ) );
$parity_request->set_query_params( $_GET );
$parity_headers = array();
foreach ( $_SERVER as $parity_key => $parity_value ) {
	if ( 0 === strpos( $parity_key, 'HTTP_' ) ) {
		$parity_headers[ strtolower( substr( $parity_key, 5 ) ) ] = $parity_value;
	}
}
if ( isset( $_SERVER['CONTENT_TYPE'] ) ) {
	$parity_headers['content_type'] = $_SERVER['CONTENT_TYPE'];
}
$parity_request->set_headers( $parity_headers );
$parity_body = (string) file_get_contents( 'php://input' );
$parity_request->set_body( $parity_body );
if ( '' !== $parity_body && wp_is_json_media_type( strtolower( trim( explode( ';', $_SERVER['CONTENT_TYPE'] ?? '' )[0] ) ) ) ) {
	$parity_request->set_body_params( (array) json_decode( $parity_body, true ) );
} else {
	$parity_request->set_body_params( $_POST );
}

$parity_server   = new WP_REST_Server();
$parity_response = $parity_server->dispatch( $parity_request );
http_response_code( $parity_response->get_status() );
header( 'Content-Type: application/json; charset=UTF-8' );
foreach ( $parity_response->get_headers() as $parity_key => $parity_value ) {
	header( $parity_key . ': ' . $parity_value );
}
if ( 204 !== $parity_response->get_status() ) {
	echo json_encode( $parity_response->get_data() );
}
