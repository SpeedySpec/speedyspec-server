<?php
/**
 * Plugin Name: Acme People (parity fixture)
 * Description: Test data for speedyspec-admin-parity: a Users bulk action whose handler redirects, a `check_passwords`
 *              and a `user_profile_update_errors` callback, one personal data exporter and one eraser, a color
 *              scheme, and on a network no editing of other users without `manage_network_users`. Never loaded by the
 *              runtime outside tests.
 * Version:     1.0.0
 */

/**
 * Handles the `acme_flag` bulk action of the Users list: flags each user and redirects to the list with the count.
 *
 * Hooked to `handle_bulk_actions-users`.
 *
 * @param string $redirect_to Where the list goes after the action.
 * @param string $action      The bulk action.
 * @param int[]  $user_ids    The users.
 * @return string Where to go.
 */
function acme_people_bulk_flag( $redirect_to, $action, $user_ids ) {
	if ( 'acme_flag' !== $action ) {
		return $redirect_to;
	}
	foreach ( $user_ids as $user_id ) {
		update_user_meta( (int) $user_id, 'acme_flagged', '1' );
	}
	wp_safe_redirect( add_query_arg( 'acme_flagged', count( $user_ids ), $redirect_to ) );
	exit;
}
add_filter( 'handle_bulk_actions-users', 'acme_people_bulk_flag', 10, 3 );

/**
 * Notes that the passwords were checked: stores the count of checks on the user being saved.
 *
 * Hooked to `check_passwords`.
 *
 * @param string $user_login The user's login.
 */
function acme_people_check_passwords( $user_login ) {
	$GLOBALS['acme_people_checked'] = (string) $user_login;
}
add_action( 'check_passwords', 'acme_people_check_passwords' );

/**
 * Refuses a first name of `Forbidden` on the Add User, Profile and Edit User forms.
 *
 * Hooked to `user_profile_update_errors`.
 *
 * @param WP_Error $errors The form's errors.
 * @param bool     $update Whether an existing user is saved.
 * @param stdClass $user   The user's fields.
 */
function acme_people_profile_errors( $errors, $update, $user ) {
	if ( isset( $user->first_name ) && 'Forbidden' === $user->first_name ) {
		$errors->add( 'acme_first_name', '<strong>Error:</strong> Acme refuses that first name.', array( 'form-field' => 'first_name' ) );
	}
}
add_action( 'user_profile_update_errors', 'acme_people_profile_errors', 10, 3 );

/**
 * Registers the Acme exporter.
 *
 * Hooked to `wp_privacy_personal_data_exporters`.
 *
 * @param array $exporters The exporters.
 * @return array The exporters.
 */
function acme_people_exporters( $exporters ) {
	$exporters['acme-people'] = array(
		'exporter_friendly_name' => 'Acme Data',
		'callback'               => 'acme_people_export',
	);
	return $exporters;
}
add_filter( 'wp_privacy_personal_data_exporters', 'acme_people_exporters' );

/**
 * Exports one item for the requester, in one page.
 *
 * @param string $email_address The requester's email address.
 * @param int    $page          The page, from 1.
 * @return array The page.
 */
function acme_people_export( $email_address, $page = 1 ) {
	return array(
		'data' => array(
			array(
				'group_id'    => 'acme',
				'group_label' => 'Acme',
				'item_id'     => 'acme-1',
				'data'        => array(
					array(
						'name'  => 'Email',
						'value' => $email_address,
					),
				),
			),
		),
		'done' => true,
	);
}

/**
 * Registers the Acme eraser.
 *
 * Hooked to `wp_privacy_personal_data_erasers`.
 *
 * @param array $erasers The erasers.
 * @return array The erasers.
 */
function acme_people_erasers( $erasers ) {
	$erasers['acme-people'] = array(
		'eraser_friendly_name' => 'Acme Data',
		'callback'             => 'acme_people_erase',
	);
	return $erasers;
}
add_filter( 'wp_privacy_personal_data_erasers', 'acme_people_erasers' );

/**
 * Erases the requester's Acme data in one page: one item removed, one retained.
 *
 * @param string $email_address The requester's email address.
 * @param int    $page          The page, from 1.
 * @return array The page.
 */
function acme_people_erase( $email_address, $page = 1 ) {
	return array(
		'items_removed'  => true,
		'items_retained' => true,
		'messages'       => array( 'Acme kept one <em>invoice</em>.' ),
		'done'           => true,
	);
}

/**
 * Registers the Acme color scheme, before `admin_init`, so the color scheme route accepts it.
 *
 * Hooked to `init`.
 */
function acme_people_color_scheme() {
	if ( function_exists( 'wp_admin_css_color' ) ) {
		wp_admin_css_color( 'acme', 'Acme', 'https://example.com/acme/colors.css', array( '#101010', '#202020', '#303030', '#404040' ) );
	}
}
add_action( 'init', 'acme_people_color_scheme' );

// On a network, a site administrator may not edit other users (only a network administrator may).
add_filter( 'enable_edit_any_user_configuration', '__return_false' );
