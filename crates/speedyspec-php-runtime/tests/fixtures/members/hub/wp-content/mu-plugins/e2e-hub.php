<?php
/**
 * Plugin Name: E2E Hub (front_members fixture)
 * Description: Test data for tests/front_members.rs, the hub's must-use plugin: the hub's own admin menu entry, and
 *              the test's fake authentication, which signs in the hub user a request's `e2e_user` cookie names (the
 *              way WordPress's logged-in cookie would, without a session). Never loaded outside tests.
 */

/**
 * The hub user the `e2e_user` cookie names, on `determine_current_user`.
 *
 * @param int|false $user_id The user decided so far.
 * @return int|false
 */
function e2e_hub_fake_authentication( $user_id ) {
	if ( $user_id ) {
		return $user_id;
	}
	$cookie = isset( $_SERVER['HTTP_COOKIE'] ) ? (string) $_SERVER['HTTP_COOKIE'] : '';
	if ( preg_match( '/(?:^|;\s*)e2e_user=([1-9][0-9]{0,8})(?:;|$)/', $cookie, $match ) ) {
		return (int) $match[1];
	}
	return $user_id;
}
add_filter( 'determine_current_user', 'e2e_hub_fake_authentication', 30 );

register_admin_page(
	'admin.php?page=e2e-hub-entry',
	array(
		'title'      => 'E2E Hub Entry',
		'capability' => 'read',
		'component'  => 'e2e/hub-entry',
		'module'     => 'e2e/hub-entry',
		'menu'       => array(
			'label'    => 'E2E Hub Entry',
			'position' => 90,
		),
	)
);
