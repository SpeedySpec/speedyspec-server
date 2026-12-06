<?php
/**
 * What the native areas declare when a worker has a database, for the hub's worker without one (test data): the
 * options in memory, the hub's two users and their capabilities, and the current user from `determine_current_user`
 * as `wp_get_current_user()` decides it. A worker without a database binds no members store, so every members route
 * answers 501.
 */

$e2e_options = array(
	'home'          => 'https://hub.test',
	'siteurl'       => 'https://hub.test',
	'blogname'      => 'E2E Hub',
	'date_format'   => 'Y-m-d',
	'time_format'   => 'H:i',
	'start_of_week' => '1',
);

/** The hub's users: login, e-mail, display name and capabilities. */
$e2e_users = array(
	1 => array( 'admin', 'admin@hub.test', 'Hub Admin', array( 'read', 'manage_options', 'delete_users' ) ),
	2 => array( 'eddie', 'eddie@hub.test', 'Eddie Editor', array( 'read' ) ),
);

$wpdb = new class() {
	public function check_connection( $allow_bail = true ) {
		return true;
	}
};

function get_option( $name, $default = false ) {
	return array_key_exists( $name, $GLOBALS['e2e_options'] ) ? $GLOBALS['e2e_options'][ $name ] : $default;
}
function add_option( $name, $value = '', $deprecated = '', $autoload = null ) {
	if ( array_key_exists( $name, $GLOBALS['e2e_options'] ) ) {
		return false;
	}
	$GLOBALS['e2e_options'][ $name ] = $value;
	return true;
}
function update_option( $name, $value, $autoload = null ) {
	$GLOBALS['e2e_options'][ $name ] = $value;
	return true;
}
function delete_option( $name ) {
	$found = array_key_exists( $name, $GLOBALS['e2e_options'] );
	unset( $GLOBALS['e2e_options'][ $name ] );
	return $found;
}
function get_userdata( $user_id ) {
	$user = $GLOBALS['e2e_users'][ (int) $user_id ] ?? null;
	if ( null === $user ) {
		return false;
	}
	return (object) array(
		'ID'           => (int) $user_id,
		'user_login'   => $user[0],
		'user_email'   => $user[1],
		'display_name' => $user[2],
	);
}
function wp_get_current_user() {
	static $current = null;
	if ( null === $current ) {
		$id      = (int) apply_filters( 'determine_current_user', false );
		$current = get_userdata( $id ) ?: (object) array( 'ID' => 0 );
	}
	return $current;
}
function get_current_user_id() {
	return (int) wp_get_current_user()->ID;
}
function is_user_logged_in() {
	return 0 !== get_current_user_id();
}
function user_can( $user, $capability, ...$args ) {
	$id = is_object( $user ) ? (int) $user->ID : (int) $user;
	return in_array( $capability, $GLOBALS['e2e_users'][ $id ][3] ?? array(), true );
}
function current_user_can( $capability, ...$args ) {
	return user_can( get_current_user_id(), $capability );
}
function is_super_admin( $user_id = false ) {
	return user_can( false === $user_id ? get_current_user_id() : $user_id, 'delete_users' );
}
