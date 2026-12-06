<?php
/**
 * Plugin Name: Parity API Args (parity fixture)
 * Description: Test data for speedyspec-admin-parity. Loaded by a scenario's `plugins`, it sends the arguments the
 *              `plugins_api_args` and `themes_api_args` filters see as the `X-Parity-Api-Args` header (JSON: the
 *              action and the arguments), so a scenario records what a directory request asks WordPress.org. Never
 *              loaded by the runtime outside tests.
 */

/**
 * Sends the arguments as a header, unchanged.
 *
 * @param object $args   The request's arguments.
 * @param string $action The directory action.
 * @return object
 */
function parity_api_args( $args, $action ) {
	if ( ! headers_sent() ) {
		header( 'X-Parity-Api-Args: ' . wp_json_encode( array( $action, $args ) ) );
	}
	return $args;
}
add_filter( 'plugins_api_args', 'parity_api_args', PHP_INT_MAX, 2 );
add_filter( 'themes_api_args', 'parity_api_args', PHP_INT_MAX, 2 );
