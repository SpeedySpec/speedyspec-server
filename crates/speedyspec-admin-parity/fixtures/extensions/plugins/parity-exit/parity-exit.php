<?php
/**
 * Plugin Name: Parity Exit (parity fixture)
 * Description: Test data for speedyspec-admin-parity. Its activation hook prints a line and exits.
 * Version: 1.0
 */

/**
 * Prints and exits.
 */
function parity_exit_activate() {
	echo 'Parity exit says goodbye.';
	exit;
}
register_activation_hook( __FILE__, 'parity_exit_activate' );
