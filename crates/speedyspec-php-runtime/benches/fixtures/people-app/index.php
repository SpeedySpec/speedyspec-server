<?php
/**
 * The People benches' admin API app: a WordPress stand-in for a php-runtime worker with `SPEEDYSPEC_APP_ROLE=admin-api`
 * AND database credentials (`DB_*`), so the users area (users, passwords, metadata) and the posts area are the
 * runtime's own, over the same MySQL data the stock site reads. Test data, never loaded by the runtime outside benches.
 *
 * WordPress itself does not boot in the runtime yet, so this front controller gives the worker the few WordPress
 * functions its People routes call that no area declares, signs in the user `X-Parity-User` names (only
 * `administrator`, user 1 of the recording site's seed) through `determine_current_user`, as a sign-in callback
 * would, and dispatches a `/wp-json/` request through the runtime's own `WP_REST_Server`.
 */

$bench_wordpress = __DIR__ . '/../../../../speedyspec-rest-php/tests/wordpress/';
foreach ( array( 'class-wp-error.php', 'class-wp-http-response.php', 'class-wp-rest-response.php', 'class-wp-rest-request.php' ) as $bench_file ) {
	require_once $bench_wordpress . $bench_file;
}
require __DIR__ . '/../../../tests/fixtures/wordpress-stubs.php';

function absint( $maybeint ) {
	return abs( (int) $maybeint );
}
function wp_is_json_media_type( $media_type ) {
	return 'application/json' === $media_type;
}
function is_wp_error( $thing ) {
	return $thing instanceof WP_Error;
}
function home_url( $path = '' ) {
	return 'http://localhost' . $path;
}
function site_url( $path = '' ) {
	return 'http://localhost' . $path;
}
function admin_url( $path = '', $scheme = 'admin' ) {
	return 'http://localhost/wp-admin/' . ltrim( (string) $path, '/' );
}
function get_locale() {
	return 'en_US';
}
function determine_locale() {
	return 'en_US';
}
function get_user_locale( $user = 0 ) {
	return 'en_US';
}
function wp_parse_url( $url, $component = -1 ) {
	return parse_url( $url, $component );
}

// WordPress's query argument and redirect functions at the reference commit, which the People routes build their
// redirects and list links with where the runtime has no native one: the parity stand-in's copies (each guarded by
// function_exists()), taken from between its two markers rather than copied again. Its other functions sign in its own
// way and would clash with the users area's natives.
$bench_standin = (string) file_get_contents( __DIR__ . '/../../../../speedyspec-admin-parity/fixtures/apps/admin-api/index.php' );
$bench_from    = strpos( $bench_standin, "// WordPress's query argument functions" );
$bench_to      = strpos( $bench_standin, 'function get_theme_root(' );
if ( false === $bench_from || false === $bench_to ) {
	throw new Error( 'The parity stand-in no longer marks its WordPress copies.' );
}
eval( substr( $bench_standin, $bench_from, $bench_to - $bench_from ) );

// What `wp_delete_post()` (the privacy `delete` action) calls that no area declares yet. WordPress's own files at the
// pin, from the stock site's tree (`SPEEDYSPEC_BENCH_WORDPRESS`, its `src/`): `WP_Post`, and comment.php and
// revision.php, which no area declares. Loaded for privacy requests only, so the users routes do not pay for them.
// Without them the privacy delete fails, and the bench skips it.
$bench_wordpress_src = getenv( 'SPEEDYSPEC_BENCH_WORDPRESS' );
$bench_privacy       = false !== strpos( (string) ( $_SERVER['REQUEST_URI'] ?? '' ), '/privacy/' );
if ( $bench_privacy && is_string( $bench_wordpress_src ) && '' !== $bench_wordpress_src ) {
	foreach ( array( 'class-wp-post.php', 'comment.php', 'revision.php' ) as $bench_file ) {
		require_once rtrim( $bench_wordpress_src, '/' ) . '/wp-includes/' . $bench_file;
	}
}
// taxonomy.php's wp_delete_object_term_relationships() at the pin (taxonomy.php itself would clash with the taxonomy
// area's natives). A privacy request has no terms, so its loop runs over nothing.
if ( ! function_exists( 'wp_delete_object_term_relationships' ) ) {
	function wp_delete_object_term_relationships( $object_id, $taxonomies ) {
		$object_id = (int) $object_id;

		if ( ! is_array( $taxonomies ) ) {
			$taxonomies = array( $taxonomies );
		}

		foreach ( (array) $taxonomies as $taxonomy ) {
			$term_ids = wp_get_object_terms( $object_id, $taxonomy, array( 'fields' => 'ids' ) );
			if ( ! is_array( $term_ids ) ) {
				// Skip return value in the case of an error or the 'wp_get_object_terms' filter returning an invalid value.
				continue;
			}
			$term_ids = array_map( 'intval', $term_ids );
			wp_remove_object_terms( $object_id, $term_ids, $taxonomy );
		}
	}
}
// No locale switcher: the rewrite API's random base (flushed when a post is deleted) switches to the site's locale.
function switch_to_locale( $locale ) {
	return false;
}
function restore_previous_locale() {
	return false;
}
function get_site_locale() {
	return 'en_US';
}

/**
 * The seeded administrator (user 1) when the request names it, as a sign-in callback answers.
 *
 * @param int|false $user_id The user found so far.
 * @return int|false
 */
function bench_determine_current_user( $user_id ) {
	return 'administrator' === ( $_SERVER['HTTP_X_PARITY_USER'] ?? '' ) ? 1 : $user_id;
}
add_filter( 'determine_current_user', 'bench_determine_current_user' );

global $wpdb;
// wp-settings.php's wp_set_wpdb_vars() does this with wp-config.php's $table_prefix.
$wpdb->set_prefix( getenv( 'TABLE_PREFIX' ) ?: 'wp_' );
wp_cache_init();
// The schemes wp-admin registers (register_admin_color_schemes()), by slug.
$GLOBALS['_wp_admin_css_colors'] = array(
	'fresh'  => (object) array( 'name' => 'Default' ),
	'light'  => (object) array( 'name' => 'Light' ),
	'modern' => (object) array( 'name' => 'Modern' ),
);

// wp-settings.php's rewrite object, which the taxonomies registered on `init` add their tags to.
$GLOBALS['wp_rewrite'] = new WP_Rewrite();
do_action( 'init' );
$wp = new stdClass();
do_action( 'parse_request', $wp );

$bench_path = (string) parse_url( $_SERVER['REQUEST_URI'] ?? '/', PHP_URL_PATH );
if ( 0 !== strpos( $bench_path, '/wp-json/' ) ) {
	http_response_code( 404 );
	header( 'Content-Type: text/plain' );
	echo 'Not a REST request.';
	exit;
}

$bench_request = new WP_REST_Request( $_SERVER['REQUEST_METHOD'], substr( $bench_path, strlen( '/wp-json' ) ) );
$bench_request->set_query_params( $_GET );
$bench_headers = array();
foreach ( $_SERVER as $bench_key => $bench_value ) {
	if ( 0 === strpos( $bench_key, 'HTTP_' ) ) {
		$bench_headers[ strtolower( substr( $bench_key, 5 ) ) ] = $bench_value;
	}
}
if ( isset( $_SERVER['CONTENT_TYPE'] ) ) {
	$bench_headers['content_type'] = $_SERVER['CONTENT_TYPE'];
}
$bench_request->set_headers( $bench_headers );
$bench_body = (string) file_get_contents( 'php://input' );
$bench_request->set_body( $bench_body );
if ( '' !== $bench_body && wp_is_json_media_type( strtolower( trim( explode( ';', $_SERVER['CONTENT_TYPE'] ?? '' )[0] ) ) ) ) {
	$bench_request->set_body_params( (array) json_decode( $bench_body, true ) );
}

$bench_server   = new WP_REST_Server();
$bench_response = $bench_server->dispatch( $bench_request );
http_response_code( $bench_response->get_status() );
header( 'Content-Type: application/json; charset=UTF-8' );
foreach ( $bench_response->get_headers() as $bench_key => $bench_value ) {
	header( $bench_key . ': ' . $bench_value );
}
if ( 204 !== $bench_response->get_status() ) {
	echo json_encode( $bench_response->get_data() );
}
