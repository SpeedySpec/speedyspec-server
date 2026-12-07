<?php
/**
 * Plugin Name: Parity Bulk (parity fixture)
 * Description: Test data for speedyspec-admin-parity. Adds the Plugins list bulk action `parity_flag`, whose handler
 *              redirects to the list with `parity_flagged=<count>` and exits.
 * Version: 1.0
 */

/**
 * Adds the bulk action.
 *
 * @param array $actions The list's bulk actions.
 * @return array
 */
function parity_bulk_actions( $actions ) {
	$actions['parity_flag'] = 'Flag';
	return $actions;
}
add_filter( 'bulk_actions-plugins', 'parity_bulk_actions' );

/**
 * Redirects with the count of plugins flagged, and exits.
 *
 * @param string $sendback The list's address.
 * @param string $action   The bulk action.
 * @param array  $plugins  The plugin files.
 * @return string
 */
function parity_bulk_handle( $sendback, $action, $plugins ) {
	if ( 'parity_flag' !== $action ) {
		return $sendback;
	}
	wp_safe_redirect( add_query_arg( 'parity_flagged', count( $plugins ), $sendback ) );
	exit;
}
add_filter( 'handle_bulk_actions-plugins', 'parity_bulk_handle', 10, 3 );
