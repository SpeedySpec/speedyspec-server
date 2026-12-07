<?php
/**
 * Plugin Name: Parity Redirect (parity fixture)
 * Description: Test data for speedyspec-admin-parity. Its activation hook redirects to the General Settings screen
 *              and exits, as a plugin's welcome screen does.
 * Version: 1.0
 */

/**
 * Redirects to General Settings.
 */
function parity_redirect_activate() {
	wp_safe_redirect( admin_url( 'options-general.php?parity=welcome' ) );
	exit;
}
register_activation_hook( __FILE__, 'parity_redirect_activate' );
