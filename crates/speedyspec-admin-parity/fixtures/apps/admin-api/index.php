<?php
/**
 * The admin API app the parity replay is served by: a WordPress stand-in for a PHP runtime worker with
 * `SPEEDYSPEC_APP_ROLE=admin-api`. Test data, never loaded by the runtime outside tests.
 *
 * WordPress itself does not run in the runtime yet, so this front controller gives the worker what its admin routes
 * call (WordPress's REST request and response classes, the REST crate's test copies, and a few functions), fires
 * `init` and `parse_request` (where the worker answers the gate), and dispatches a `/wp-json/` request through the
 * runtime's own `WP_REST_Server`.
 *
 * Authentication is not bound, so the stand-in is its test double: a replayed scenario with a `user` names one of the
 * recording site's seeded users in `X-Parity-User`, and the stand-in signs them in with their ID there and their
 * role's capabilities (see parity_user_can()). Without the header nobody is signed in.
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
/**
 * The signed-in user: `[ID, capabilities]` (null capabilities: every one), or null.
 *
 * @return array|null
 */
function parity_user() {
	static $users = array(
		// The recording site's seeded users (single site): their IDs and their roles' primitive capabilities.
		'administrator' => array( 1, null ),
		'editor'        => array( 2, array( 'read', 'level_0', 'moderate_comments', 'manage_categories', 'edit_posts', 'edit_others_posts', 'edit_published_posts', 'publish_posts', 'edit_pages', 'edit_others_pages', 'edit_published_pages', 'publish_pages', 'delete_posts', 'delete_others_posts', 'delete_published_posts', 'delete_pages', 'delete_others_pages', 'delete_published_pages', 'unfiltered_html', 'upload_files' ) ),
		'subscriber'    => array( 3, array( 'read', 'level_0' ) ),
	);
	$name = $_SERVER['HTTP_X_PARITY_USER'] ?? '';
	return is_string( $name ) && isset( $users[ $name ] ) ? $users[ $name ] : null;
}
function is_user_logged_in() {
	return null !== parity_user();
}
function get_current_user_id() {
	return parity_user()[0] ?? 0;
}
/**
 * WordPress's answer for the signed-in user: `exist` for anyone, the meta capabilities WordPress maps to nothing on
 * one's own user (`edit_user`, the application passwords'), and the role's capabilities; nothing for another user.
 *
 * @param int|object $user       The user.
 * @param string     $capability The capability.
 * @param mixed      ...$args    The object the capability is checked against.
 * @return bool
 */
function user_can( $user, $capability, ...$args ) {
	$who = parity_user();
	$id  = is_object( $user ) ? (int) $user->ID : (int) $user;
	if ( null === $who || $id !== $who[0] ) {
		return false;
	}
	if ( null === $who[1] || 'exist' === $capability ) {
		return true;
	}
	$own = array( 'edit_user', 'list_app_passwords', 'read_app_password', 'create_app_password', 'edit_app_password', 'delete_app_passwords', 'delete_app_password' );
	if ( in_array( $capability, $own, true ) && isset( $args[0] ) && (int) $args[0] === $who[0] ) {
		return true;
	}
	return in_array( $capability, $who[1], true );
}
function current_user_can( $capability, ...$args ) {
	return user_can( get_current_user_id(), $capability, ...$args );
}
function is_multisite() {
	return false;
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
function admin_url( $path = '', $scheme = 'admin' ) {
	return 'http://localhost/wp-admin/' . ltrim( (string) $path, '/' );
}
// WordPress's query argument functions at the reference commit (functions.php, formatting.php), which the admin
// routes build their redirects with, where the runtime has no native one.
if ( ! function_exists( 'add_query_arg' ) ) {
	function add_query_arg( ...$args ) {
		if ( is_array( $args[0] ) ) {
			if ( count( $args ) < 2 || false === $args[1] ) {
				$uri = $_SERVER['REQUEST_URI'];
			} else {
				$uri = $args[1];
			}
		} else {
			if ( count( $args ) < 3 || false === $args[2] ) {
				$uri = $_SERVER['REQUEST_URI'];
			} else {
				$uri = $args[2];
			}
		}

		$frag = strstr( $uri, '#' );
		if ( $frag ) {
			$uri = substr( $uri, 0, -strlen( $frag ) );
		} else {
			$frag = '';
		}

		if ( 0 === stripos( $uri, 'http://' ) ) {
			$protocol = 'http://';
			$uri      = substr( $uri, 7 );
		} elseif ( 0 === stripos( $uri, 'https://' ) ) {
			$protocol = 'https://';
			$uri      = substr( $uri, 8 );
		} else {
			$protocol = '';
		}

		if ( str_contains( $uri, '?' ) ) {
			list( $base, $query ) = explode( '?', $uri, 2 );
			$base                .= '?';
		} elseif ( $protocol || ! str_contains( $uri, '=' ) ) {
			$base  = $uri . '?';
			$query = '';
		} else {
			$base  = '';
			$query = $uri;
		}

		wp_parse_str( $query, $qs );
		$qs = urlencode_deep( $qs ); // This re-URL-encodes things that were already in the query string.
		if ( is_array( $args[0] ) ) {
			foreach ( $args[0] as $k => $v ) {
				$qs[ $k ] = $v;
			}
		} else {
			$qs[ $args[0] ] = $args[1];
		}

		foreach ( $qs as $k => $v ) {
			if ( false === $v ) {
				unset( $qs[ $k ] );
			}
		}

		$ret = build_query( $qs );
		$ret = trim( $ret, '?' );
		$ret = preg_replace( '#=(&|$)#', '$1', $ret );
		$ret = $protocol . $base . $ret . $frag;
		$ret = rtrim( $ret, '?' );
		$ret = str_replace( '?#', '#', $ret );
		return $ret;
	}
}
if ( ! function_exists( 'remove_query_arg' ) ) {
	function remove_query_arg( $key, $query = false ) {
		if ( is_array( $key ) ) { // Removing multiple keys.
			foreach ( $key as $k ) {
				$query = add_query_arg( $k, false, $query );
			}
			return $query;
		}
		return add_query_arg( $key, false, $query );
	}
}
if ( ! function_exists( 'build_query' ) ) {
	function build_query( $data ) {
		return _http_build_query( $data, null, '&', '', false );
	}
}
if ( ! function_exists( '_http_build_query' ) ) {
	function _http_build_query( $data, $prefix = null, $sep = null, $key = '', $urlencode = true ) {
		$ret = array();

		foreach ( (array) $data as $k => $v ) {
			if ( $urlencode ) {
				$k = urlencode( $k );
			}

			if ( is_int( $k ) && null !== $prefix ) {
				$k = $prefix . $k;
			}

			if ( ! empty( $key ) ) {
				$k = $key . '%5B' . $k . '%5D';
			}

			if ( null === $v ) {
				continue;
			} elseif ( false === $v ) {
				$v = '0';
			}

			if ( is_array( $v ) || is_object( $v ) ) {
				array_push( $ret, _http_build_query( $v, '', $sep, $k, $urlencode ) );
			} elseif ( $urlencode ) {
				array_push( $ret, $k . '=' . urlencode( $v ) );
			} else {
				array_push( $ret, $k . '=' . $v );
			}
		}

		if ( null === $sep ) {
			$sep = ini_get( 'arg_separator.output' );
		}

		return implode( $sep, $ret );
	}
}
if ( ! function_exists( 'urlencode_deep' ) ) {
	function urlencode_deep( $value ) {
		return map_deep( $value, 'urlencode' );
	}
}
if ( ! function_exists( 'map_deep' ) ) {
	function map_deep( $value, $callback ) {
		if ( is_array( $value ) ) {
			foreach ( $value as $index => $item ) {
				$value[ $index ] = map_deep( $item, $callback );
			}
		} elseif ( is_object( $value ) ) {
			$object_vars = get_object_vars( $value );
			foreach ( $object_vars as $property_name => $property_value ) {
				$value->$property_name = map_deep( $property_value, $callback );
			}
		} else {
			$value = call_user_func( $callback, $value );
		}

		return $value;
	}
}
if ( ! function_exists( 'wp_parse_str' ) ) {
	function wp_parse_str( $input_string, &$result ) {
		parse_str( (string) $input_string, $result );

		/**
		 * Filters the array of variables derived from a parsed string.
		 *
		 * @since 2.2.1
		 *
		 * @param array $result The array populated with variables.
		 */
		$result = apply_filters( 'wp_parse_str', $result );
	}
}

// WordPress's redirect validation at the reference commit (pluggable.php and the functions it calls), which the admin
// routes' redirect targets go through, where the runtime has no native one.
if ( ! function_exists( 'wp_validate_redirect' ) ) {
	function wp_validate_redirect( $location, $fallback_url = '' ) {
		$location = wp_sanitize_redirect( trim( $location, " \t\n\r\0\x08\x0B" ) );
		// Browsers will assume 'http' is your protocol, and will obey a redirect to a URL starting with '//'.
		if ( str_starts_with( $location, '//' ) ) {
			$location = 'http:' . $location;
		}

		/*
		 * In PHP 5 parse_url() may fail if the URL query part contains 'http://'.
		 * See https://bugs.php.net/bug.php?id=38143
		 */
		$cut  = strpos( $location, '?' );
		$test = $cut ? substr( $location, 0, $cut ) : $location;

		$lp = parse_url( $test );

		// Give up if malformed URL.
		if ( false === $lp ) {
			return $fallback_url;
		}

		// Allow only 'http' and 'https' schemes. No 'data:', etc.
		if ( isset( $lp['scheme'] ) && ! ( 'http' === $lp['scheme'] || 'https' === $lp['scheme'] ) ) {
			return $fallback_url;
		}

		if ( ! isset( $lp['host'] ) && ! empty( $lp['path'] ) && '/' !== $lp['path'][0] ) {
			$path = '';
			if ( ! empty( $_SERVER['REQUEST_URI'] ) ) {
				$path = dirname( parse_url( 'http://placeholder' . $_SERVER['REQUEST_URI'], PHP_URL_PATH ) . '?' );
				$path = wp_normalize_path( $path );
			}
			$location = '/' . ltrim( $path . '/', '/' ) . $location;
		}

		/*
		 * Reject if certain components are set but host is not.
		 * This catches URLs like https:host.com for which parse_url() does not set the host field.
		 */
		if ( ! isset( $lp['host'] ) && ( isset( $lp['scheme'] ) || isset( $lp['user'] ) || isset( $lp['pass'] ) || isset( $lp['port'] ) ) ) {
			return $fallback_url;
		}

		// Reject malformed components parse_url() can return on odd inputs.
		foreach ( array( 'user', 'pass', 'host' ) as $component ) {
			if ( isset( $lp[ $component ] ) && strpbrk( $lp[ $component ], ':/?#@' ) ) {
				return $fallback_url;
			}
		}

		$wpp = parse_url( home_url() );

		/**
		 * Filters the list of allowed hosts to redirect to.
		 *
		 * @since 2.3.0
		 *
		 * @param string[] $hosts An array of allowed host names.
		 * @param string   $host  The host name of the redirect destination; empty string if not set.
		 */
		$allowed_hosts = (array) apply_filters( 'allowed_redirect_hosts', array( $wpp['host'] ), $lp['host'] ?? '' );

		if ( isset( $lp['host'] ) && ( ! in_array( $lp['host'], $allowed_hosts, true ) && strtolower( $wpp['host'] ) !== $lp['host'] ) ) {
			$location = $fallback_url;
		}

		return $location;
	}
}
if ( ! function_exists( 'wp_sanitize_redirect' ) ) {
	function wp_sanitize_redirect( $location ) {
		// Encode spaces.
		$location = str_replace( ' ', '%20', $location );

		$regex    = '/
		(
			(?: [\xC2-\xDF][\x80-\xBF]        # double-byte sequences   110xxxxx 10xxxxxx
			|   \xE0[\xA0-\xBF][\x80-\xBF]    # triple-byte sequences   1110xxxx 10xxxxxx * 2
			|   [\xE1-\xEC][\x80-\xBF]{2}
			|   \xED[\x80-\x9F][\x80-\xBF]
			|   [\xEE-\xEF][\x80-\xBF]{2}
			|   \xF0[\x90-\xBF][\x80-\xBF]{2} # four-byte sequences   11110xxx 10xxxxxx * 3
			|   [\xF1-\xF3][\x80-\xBF]{3}
			|   \xF4[\x80-\x8F][\x80-\xBF]{2}
		){1,40}                              # ...one or more times
		)/x';
		$location = preg_replace_callback( $regex, '_wp_sanitize_utf8_in_redirect', $location );
		$location = preg_replace( '|[^a-z0-9-~+_.?#=&;,/:%!*\[\]()@]|i', '', $location );
		$location = wp_kses_no_null( $location );

		// Remove %0D and %0A from location.
		$strip = array( '%0d', '%0a', '%0D', '%0A' );
		return _deep_replace( $strip, $location );
	}
}
if ( ! function_exists( '_wp_sanitize_utf8_in_redirect' ) ) {
	function _wp_sanitize_utf8_in_redirect( $matches ) {
		return urlencode( $matches[0] );
	}
}
if ( ! function_exists( 'wp_normalize_path' ) ) {
	function wp_normalize_path( $path ): string {
		$path = (string) $path;

		static $cache = array();
		if ( isset( $cache[ $path ] ) ) {
			return $cache[ $path ];
		}

		$original_path = $path;
		$wrapper       = '';

		if ( wp_is_stream( $path ) ) {
			list( $wrapper, $path ) = explode( '://', $path, 2 );

			$wrapper .= '://';
		}

		// Standardize all paths to use '/'.
		$path = str_replace( '\\', '/', $path );

		// Replace multiple slashes down to a singular, allowing for network shares having two slashes.
		$path = (string) preg_replace( '|(?<=.)/+|', '/', $path );

		// Windows paths should uppercase the drive letter.
		if ( ':' === substr( $path, 1, 1 ) ) {
			$path = ucfirst( $path );
		}

		$cache[ $original_path ] = $wrapper . $path;
		return $cache[ $original_path ];
	}
}
if ( ! function_exists( 'wp_is_stream' ) ) {
	function wp_is_stream( $path ) {
		$scheme_separator = strpos( $path, '://' );

		if ( false === $scheme_separator ) {
			// $path isn't a stream.
			return false;
		}

		$stream = substr( $path, 0, $scheme_separator );

		return in_array( $stream, stream_get_wrappers(), true );
	}
}
if ( ! function_exists( '_deep_replace' ) ) {
	function _deep_replace( $search, $subject ) {
		$subject = (string) $subject;

		$count = 1;
		while ( $count ) {
			$subject = str_replace( $search, '', $subject, $count );
		}

		return $subject;
	}
}
if ( ! function_exists( 'wp_kses_no_null' ) ) {
	function wp_kses_no_null( $content, $options = null ) {
		if ( ! isset( $options['slash_zero'] ) ) {
			$options = array( 'slash_zero' => 'remove' );
		}

		$content = preg_replace( '/[\x00-\x08\x0B\x0C\x0E-\x1F]/', '', $content );
		if ( 'remove' === $options['slash_zero'] ) {
			$content = preg_replace( '/\\\\+0+/', '', $content );
		}

		return $content;
	}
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

// No translations are loaded: every domain answers as WordPress's NOOP_Translations does, for the runtime's native
// gettext functions (`_n()`, `_x()`) to read.
if ( ! function_exists( 'get_translations_for_domain' ) ) {
	final class Parity_Noop_Translations {
		public function translate( $singular, $context = null ) {
			return $singular;
		}
		public function translate_plural( $singular, $plural, $count, $context = null ) {
			return 1 === (int) $count ? $singular : $plural;
		}
	}
	function get_translations_for_domain( $domain ) {
		static $noop = null;
		$noop ??= new Parity_Noop_Translations();
		return $noop;
	}
}
// wp_sprintf() and its list directive, copied from wp-includes/formatting.php at the reference pin, for the settings
// routes' enum refusals ("x is not one of a, b, and c.").
if ( ! function_exists( 'wp_sprintf' ) ) {
	function wp_sprintf( $pattern, ...$args ) {
		$len       = strlen( $pattern );
		$start     = 0;
		$result    = '';
		$arg_index = 0;

		while ( $len > $start ) {
			if ( strlen( $pattern ) - 1 === $start ) {
				$result .= substr( $pattern, -1 );
				break;
			}

			if ( '%%' === substr( $pattern, $start, 2 ) ) {
				$start  += 2;
				$result .= '%';
				continue;
			}

			$end = strpos( $pattern, '%', $start + 1 );
			if ( false === $end ) {
				$end = $len;
			}
			$fragment = substr( $pattern, $start, $end - $start );

			if ( '%' === $pattern[ $start ] ) {
				if ( preg_match( '/^%(\d+)\$/', $fragment, $matches ) ) {
					$index    = $matches[1] - 1;
					$arg      = $args[ $index ] ?? '';
					$fragment = str_replace( "%{$matches[1]}$", '%', $fragment );
				} else {
					$arg = $args[ $arg_index ] ?? '';
					++$arg_index;
				}

				$_fragment = apply_filters( 'wp_sprintf', $fragment, $arg );

				if ( $_fragment !== $fragment ) {
					$fragment = $_fragment;
				} else {
					$fragment = sprintf( $fragment, (string) $arg );
				}
			}

			$result .= $fragment;
			$start   = $end;
		}

		return $result;
	}
	function wp_sprintf_l( $pattern, $args ) {
		if ( ! str_starts_with( $pattern, '%l' ) ) {
			return $pattern;
		}

		if ( empty( $args ) ) {
			return '';
		}

		$l = apply_filters(
			'wp_sprintf_l',
			array(
				'between'          => sprintf( __( '%1$s, %2$s' ), '', '' ),
				'between_last_two' => sprintf( __( '%1$s, and %2$s' ), '', '' ),
				'between_only_two' => sprintf( __( '%1$s and %2$s' ), '', '' ),
			)
		);

		$args   = (array) $args;
		$result = array_shift( $args );
		if ( 1 === count( $args ) ) {
			$result .= $l['between_only_two'] . array_shift( $args );
		}

		$i = count( $args );
		while ( $i ) {
			$arg = array_shift( $args );
			--$i;
			if ( 0 === $i ) {
				$result .= $l['between_last_two'] . $arg;
			} else {
				$result .= $l['between'] . $arg;
			}
		}

		return $result . substr( $pattern, 2 );
	}
	add_filter( 'wp_sprintf', 'wp_sprintf_l', 10, 2 );
}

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
