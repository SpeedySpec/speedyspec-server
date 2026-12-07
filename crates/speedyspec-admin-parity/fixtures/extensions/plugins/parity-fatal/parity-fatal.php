<?php
/**
 * Plugin Name: Parity Fatal (parity fixture)
 * Description: Test data for speedyspec-admin-parity. Its activation hook calls a function that does not exist, so
 *              activating it ends in a fatal error.
 * Version: 1.0
 */

/**
 * Fails: calls a function no one defines.
 */
function parity_fatal_activate() {
	parity_fatal_undefined_function();
}
register_activation_hook( __FILE__, 'parity_fatal_activate' );
