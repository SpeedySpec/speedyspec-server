<?php
/**
 * The admin API app the content parity replay is served by: a WordPress stand-in for a PHP runtime worker with
 * `SPEEDYSPEC_APP_ROLE=admin-api` and a database (`DB_*`), the content recording site's MySQL restored to its seed
 * (`fixtures/recording/content/replay.sh`). Test data, never loaded by the runtime outside tests.
 *
 * With a database the runtime's native areas serve posts, users, capabilities, options and hooks over the same rows
 * stock WordPress recorded against. WordPress itself does not run in the runtime yet, so this front controller gives
 * the worker what its routes still call in PHP and no native area declares:
 *
 * - WordPress's REST request and response classes (the REST crate's test copies), the runtime tests' WordPress stubs
 *   (`wordpress-stubs.php`) and `../admin-api/wordpress.php` (query arguments, redirect validation, `wp_sprintf()`,
 *   no translations);
 * - the site's URLs from its own `siteurl` option, and `mysql2date()`, `wp_redirect()` and `wp_safe_redirect()` as
 *   the reference commit has them (dates in UTC, the recording site's timezone, with no localized names);
 * - the scenario's user signed in: `X-Parity-User` names a seeded login (`administrator` is `admin`), signed in with
 *   `wp_set_current_user()`, so its capabilities are the native ones from its role. Authentication is not bound, so
 *   no cookie or nonce is checked.
 *
 * It loads the same recorder as the recording site (`../../mu-plugins/parity-recorder.php`): the watched hooks as they
 * fire, the watched options as they change and the watched tables' rows before and after the request, written to
 * `PARITY_TRACE_DIR`, and the scenario's fixture plugins (`../../plugins`). Then it dispatches the `/wp-json/`
 * request through the runtime's own `WP_REST_Server`.
 */

$parity_crates = __DIR__ . '/../../../../';
foreach ( array( 'class-wp-error.php', 'class-wp-http-response.php', 'class-wp-rest-response.php', 'class-wp-rest-request.php' ) as $parity_file ) {
	require_once $parity_crates . 'speedyspec-rest-php/tests/wordpress/' . $parity_file;
}
require_once $parity_crates . 'speedyspec-php-runtime/tests/fixtures/wordpress-stubs.php';
require_once __DIR__ . '/../admin-api/wordpress.php';
require_once __DIR__ . '/wordpress.php';
/**
 * A WordPress file's source without the functions already declared, as a prepared release holds it: a line
 * `function <name>(` through the next line that is `}` alone is dropped when `<name>` is declared.
 *
 * @param string $source The file's source.
 * @return string
 */
function parity_without_declared( $source ) {
	$lines = preg_split( '/(?<=\n)/', $source );
	$kept  = array();
	$skip  = false;
	foreach ( $lines as $line ) {
		if ( ! $skip && preg_match( '/^function &?([A-Za-z0-9_]+)\(/', $line, $match ) && function_exists( $match[1] ) ) {
			$skip = true;
		}
		if ( ! $skip ) {
			$kept[] = $line;
		} elseif ( '}' === rtrim( $line ) ) {
			$skip = false;
		}
	}
	return implode( '', $kept );
}

/**
 * Loads a WordPress file from the recording site's `src/` (`PARITY_WORDPRESS`, which replay.sh passes) as a prepared
 * release holds it: a file of functions without the ones already declared (the runtime's native areas declare them,
 * and the release preparations strip them, e.g. speedyspec-wp-taxonomy-php's `strip_ported()`: a line
 * `function <name>(` through the next line that is `}` alone); a class file only when the class is not declared; a file
 * that guards each declaration itself (`cache-compat.php`) as it is.
 *
 * @param string $file  The file under `wp-includes/`.
 * @param string $class The class the file declares, '' for a file of functions, or 'guarded' for a guarded file.
 */
function parity_load_wordpress_file( $file, $class = '' ) {
	$root = getenv( 'PARITY_WORDPRESS' );
	if ( ! is_string( $root ) || '' === $root ) {
		return;
	}
	$path = $root . '/wp-includes/' . $file;
	if ( 'guarded' === $class ) {
		require_once $path;
		return;
	}
	if ( '' !== $class ) {
		if ( ! class_exists( $class, false ) ) {
			require_once $path;
		}
		return;
	}
	$prepared = parity_without_declared( (string) file_get_contents( $path ) );
	$copy     = sys_get_temp_dir() . '/parity-' . md5( $path . $prepared ) . '-' . basename( $file );
	if ( ! is_file( $copy ) ) {
		file_put_contents( $copy, $prepared );
	}
	require_once $copy;
}

// The classes the native posts area builds its objects with, and the term functions the posts area's unported
// Taxonomy adapter calls by name (a prepared release keeps them: only the registry is native).
parity_load_wordpress_file( 'class-wp-post.php', 'WP_Post' );
parity_load_wordpress_file( 'class-wp-post-type.php', 'WP_Post_Type' );
parity_load_wordpress_file( 'class-wp-term.php', 'WP_Term' );
parity_load_wordpress_file( 'class-wp-term-query.php', 'WP_Term_Query' );
parity_load_wordpress_file( 'class-wp-list-util.php', 'WP_List_Util' );
parity_load_wordpress_file( 'cache-compat.php', 'guarded' );
parity_load_wordpress_file( 'taxonomy.php' );
parity_load_wordpress_file( 'category-template.php' );

// As wp-settings.php sets them up.
global $wpdb;
$wpdb->set_prefix( 'wp_' );
wp_cache_init();
$wp_rewrite = new WP_Rewrite();

define( 'WP_LANG_DIR', __DIR__ . '/languages' );
define( 'PARITY_PLUGIN_DIR', __DIR__ . '/../../plugins' );

// The extensions replay (`PARITY_WP_CONTENT_DIR` names the site's `wp-content`): the plugin directories and what the
// plugin routes call back into (`extensions.php`). Unset (the content replay), nothing of it is loaded.
if ( is_string( getenv( 'PARITY_WP_CONTENT_DIR' ) ) && '' !== getenv( 'PARITY_WP_CONTENT_DIR' ) ) {
	require_once __DIR__ . '/extensions.php';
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
if ( ! function_exists( 'wp_json_encode' ) ) {
	function wp_json_encode( $value, $flags = 0, $depth = 512 ) {
		return json_encode( $value, $flags, $depth );
	}
}
if ( ! function_exists( 'wp_parse_url' ) ) {
	function wp_parse_url( $url, $component = -1 ) {
		return parse_url( $url, $component );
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
if ( ! function_exists( 'get_locale' ) ) {
	function get_locale() {
		return 'en_US';
	}
}
if ( ! function_exists( 'home_url' ) ) {
	function home_url( $path = '' ) {
		return rtrim( (string) get_option( 'home' ), '/' ) . '/' . ltrim( (string) $path, '/' );
	}
}
if ( ! function_exists( 'site_url' ) ) {
	function site_url( $path = '' ) {
		return rtrim( (string) get_option( 'siteurl' ), '/' ) . '/' . ltrim( (string) $path, '/' );
	}
}
if ( ! function_exists( 'admin_url' ) ) {
	function admin_url( $path = '', $scheme = 'admin' ) {
		return site_url( 'wp-admin/' ) . ltrim( (string) $path, '/' );
	}
}
if ( ! function_exists( 'self_admin_url' ) ) {
	function self_admin_url( $path = '', $scheme = 'admin' ) {
		return admin_url( $path, $scheme );
	}
}
// mysql2date() at the reference commit (functions.php), over a wp_date() for a UTC site with no localized names.
if ( ! function_exists( 'mysql2date' ) ) {
	function mysql2date( $format, $date, $translate = true ) {
		if ( empty( $date ) ) {
			return false;
		}

		$datetime = date_create( $date, new DateTimeZone( 'UTC' ) );

		if ( false === $datetime ) {
			return false;
		}

		// Returns a sum of timestamp with timezone offset. Ideally should never be used.
		if ( 'G' === $format || 'U' === $format ) {
			return $datetime->getTimestamp() + $datetime->getOffset();
		}

		if ( $translate ) {
			return wp_date( $format, $datetime->getTimestamp() );
		}

		return $datetime->format( $format );
	}
}
if ( ! function_exists( 'wp_date' ) ) {
	function wp_date( $format, $timestamp = null, $timezone = null ) {
		return gmdate( $format, null === $timestamp ? time() : (int) $timestamp );
	}
}
// wp_redirect() and wp_safe_redirect() at the reference commit (pluggable.php), without the `X-Redirect-By` filter.
if ( ! function_exists( 'wp_redirect' ) ) {
	function wp_redirect( $location, $status = 302, $x_redirect_by = 'WordPress' ) {
		$location = apply_filters( 'wp_redirect', $location, $status );
		$status   = apply_filters( 'wp_redirect_status', $status, $location );

		if ( ! $location ) {
			return false;
		}

		$location = wp_sanitize_redirect( $location );
		if ( ! headers_sent() ) {
			header( "Location: $location", true, $status );
		}

		return true;
	}
}
if ( ! function_exists( 'wp_safe_redirect' ) ) {
	function wp_safe_redirect( $location, $status = 302, $x_redirect_by = 'WordPress' ) {
		$location = wp_validate_redirect( $location, apply_filters( 'wp_safe_redirect_fallback', admin_url(), $status ) );

		return wp_redirect( $location, $status, $x_redirect_by );
	}
}

// The scenario's user: the seeded login `X-Parity-User` names (`administrator` is the site's `admin`).
$parity_login = $_SERVER['HTTP_X_PARITY_USER'] ?? '';
if ( is_string( $parity_login ) && '' !== $parity_login ) {
	$parity_user = get_user_by( 'login', 'administrator' === $parity_login ? 'admin' : $parity_login );
	if ( $parity_user ) {
		wp_set_current_user( $parity_user->ID );
	}
}
unset( $parity_login, $parity_user );

// The core post types, statuses and taxonomies, registered on `init` as default-filters.php hooks them.
foreach ( array( 'create_initial_post_types', 'create_initial_taxonomies' ) as $parity_registrar ) {
	if ( function_exists( $parity_registrar ) ) {
		add_action( 'init', $parity_registrar, 0 );
	}
}
unset( $parity_registrar );

// The recorder and the scenario's plugins, as the recording site's mu-plugin loads them.
require_once __DIR__ . '/../../mu-plugins/parity-recorder.php';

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
	$parity_request->set_file_params( $_FILES );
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
