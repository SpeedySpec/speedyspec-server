<?php
/**
 * Plugin Name: Parity Recorder (parity fixture)
 * Description: Test data for speedyspec-admin-parity. On a request that carries `X-Parity-Request`, loads the plugins
 *              the scenario names, notes the watched hooks as they fire and the watched options as they change, and
 *              writes them to `<trace dir>/<request id>.json` when the request ends. Without the header it does
 *              nothing, except answer `?parity_nonce=<action>` for a signed-in user. Never loaded by the runtime
 *              outside tests.
 */

/**
 * The request's trace, or null when the request is not a parity request.
 *
 * @return array|null
 */
function parity_recorder_trace() {
	static $trace = false;
	if ( false !== $trace ) {
		return $trace;
	}
	$id = $_SERVER['HTTP_X_PARITY_REQUEST'] ?? '';
	if ( ! is_string( $id ) || ! preg_match( '/^[A-Za-z0-9_-]{1,64}$/', $id ) ) {
		$trace = null;
		return $trace;
	}
	$trace = array(
		'id'      => $id,
		'watch'   => parity_recorder_list( 'HTTP_X_PARITY_WATCH_HOOKS' ),
		'options' => parity_recorder_list( 'HTTP_X_PARITY_WATCH_OPTIONS' ),
	);
	return $trace;
}

/**
 * A comma-separated request header as a list.
 *
 * @param string $key The `$_SERVER` key.
 * @return string[]
 */
function parity_recorder_list( $key ) {
	$value = $_SERVER[ $key ] ?? '';
	return is_string( $value ) && '' !== $value ? array_values( array_filter( array_map( 'trim', explode( ',', $value ) ) ) ) : array();
}

/**
 * Where traces are written.
 *
 * @return string
 */
function parity_recorder_dir() {
	$dir = getenv( 'PARITY_TRACE_DIR' );
	if ( ! is_string( $dir ) || '' === $dir ) {
		$dir = $_SERVER['PARITY_TRACE_DIR'] ?? ( ABSPATH . '../parity-trace' );
	}
	return rtrim( $dir, '/' );
}

/**
 * The trace so far, shared by the callbacks.
 *
 * @return ParityRecorderLog
 */
function parity_recorder_log() {
	static $log = null;
	if ( null === $log ) {
		$log = new ParityRecorderLog();
	}
	return $log;
}

/**
 * What one request recorded.
 */
final class ParityRecorderLog {
	/** @var string[] Watched hooks, in the order they first fired. */
	public $hooks = array();
	/** @var string[] Watched option changes. */
	public $changes = array();
	/** @var string|null The page callback's output. */
	public $html = null;
	/** @var string The page hook whose callback is captured. */
	public $page_hook = '';
}

/**
 * Notes a watched hook the first time it fires.
 *
 * Hooked to `all`.
 */
function parity_recorder_all() {
	$trace = parity_recorder_trace();
	$hook  = current_filter();
	if ( in_array( $hook, $trace['watch'], true ) && ! in_array( $hook, parity_recorder_log()->hooks, true ) ) {
		parity_recorder_log()->hooks[] = $hook;
	}
}

/**
 * Notes a watched option set: `option <name> = <value as JSON>`.
 *
 * Hooked to `added_option` and `updated_option`.
 *
 * @param string $name The option.
 */
function parity_recorder_option_set( $name ) {
	if ( in_array( $name, parity_recorder_trace()['options'], true ) ) {
		parity_recorder_log()->changes[] = 'option ' . $name . ' = ' . wp_json_encode( get_option( $name ) );
	}
}

/**
 * Notes a watched option deleted: `option <name> deleted`.
 *
 * Hooked to `deleted_option`.
 *
 * @param string $name The option.
 */
function parity_recorder_option_deleted( $name ) {
	if ( in_array( $name, parity_recorder_trace()['options'], true ) ) {
		parity_recorder_log()->changes[] = 'option ' . $name . ' deleted';
	}
}

/**
 * Captures the page callback's output: buffers around the page hook's callbacks.
 *
 * Hooked to `current_screen`.
 */
function parity_recorder_screen() {
	global $page_hook;
	if ( empty( $page_hook ) ) {
		return;
	}
	parity_recorder_log()->page_hook = $page_hook;
	add_action( $page_hook, 'parity_recorder_page_start', PHP_INT_MIN );
	add_action( $page_hook, 'parity_recorder_page_end', PHP_INT_MAX );
}

/**
 * Starts the page callback's buffer.
 */
function parity_recorder_page_start() {
	ob_start();
}

/**
 * Ends the page callback's buffer and prints it on.
 */
function parity_recorder_page_end() {
	$html                      = ob_get_clean();
	parity_recorder_log()->html = $html;
	echo $html; // phpcs:ignore WordPress.Security.EscapeOutput.OutputNotEscaped -- the page's own output.
}

/**
 * Writes the trace.
 */
function parity_recorder_write() {
	$trace = parity_recorder_trace();
	$log   = parity_recorder_log();
	$out   = array(
		'hooks'      => $log->hooks,
		'db_changes' => $log->changes,
	);
	if ( null !== $log->html ) {
		$out['screen'] = array(
			'body'    => $log->html,
			'scripts' => array_values( function_exists( 'wp_scripts' ) ? wp_scripts()->queue : array() ),
			'styles'  => array_values( function_exists( 'wp_styles' ) ? wp_styles()->queue : array() ),
		);
	}
	$dir = parity_recorder_dir();
	if ( is_dir( $dir ) ) {
		file_put_contents( $dir . '/' . $trace['id'] . '.json', json_encode( $out ) );
	}
}

/**
 * Answers `?parity_nonce=<action>` with a nonce for the signed-in user.
 *
 * Hooked to `init`.
 */
function parity_recorder_nonce() {
	if ( ! isset( $_GET['parity_nonce'] ) || ! is_user_logged_in() ) {
		return;
	}
	header( 'Content-Type: text/plain' );
	echo wp_create_nonce( sanitize_text_field( wp_unslash( $_GET['parity_nonce'] ) ) ); // phpcs:ignore WordPress.Security.EscapeOutput.OutputNotEscaped -- a nonce.
	exit;
}
add_action( 'init', 'parity_recorder_nonce' );

/**
 * Puts the scenario's options in their starting state (`X-Parity-Setup`: a JSON list of `[name, value]` pairs, a
 * null value deleting the option), before anything is watched.
 */
function parity_recorder_setup() {
	// Read as mu-plugins load, before wp_magic_quotes() slashes $_SERVER.
	$setup = json_decode( $_SERVER['HTTP_X_PARITY_SETUP'] ?? '', true );
	if ( ! is_array( $setup ) ) {
		return;
	}
	foreach ( $setup as $pair ) {
		if ( ! is_array( $pair ) || 2 !== count( $pair ) || ! is_string( $pair[0] ) ) {
			continue;
		}
		if ( null === $pair[1] ) {
			delete_option( $pair[0] );
		} else {
			update_option( $pair[0], $pair[1] );
		}
	}
}

if ( null !== parity_recorder_trace() ) {
	parity_recorder_setup();
	add_action( 'all', 'parity_recorder_all' );
	add_action( 'added_option', 'parity_recorder_option_set' );
	add_action( 'updated_option', 'parity_recorder_option_set' );
	add_action( 'deleted_option', 'parity_recorder_option_deleted' );
	add_action( 'current_screen', 'parity_recorder_screen' );
	// The recording site sends no mail: wp_mail() answers sent, after its `wp_mail` filter (which a scenario may watch).
	add_filter( 'pre_wp_mail', '__return_true' );
	// It stands in for a site served over HTTPS, where application passwords are available.
	add_filter( 'wp_is_application_passwords_available', '__return_true' );
	register_shutdown_function( 'parity_recorder_write' );

	$parity_plugin_dir = defined( 'PARITY_PLUGIN_DIR' ) ? PARITY_PLUGIN_DIR : WP_PLUGIN_DIR;
	foreach ( parity_recorder_list( 'HTTP_X_PARITY_PLUGINS' ) as $parity_plugin ) {
		if ( preg_match( '/^[a-z0-9-]+$/', $parity_plugin ) ) {
			include_once $parity_plugin_dir . '/' . $parity_plugin . '/' . $parity_plugin . '.php';
		}
	}
	unset( $parity_plugin, $parity_plugin_dir );
}
