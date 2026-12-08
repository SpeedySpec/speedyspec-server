<?php
/**
 * Plugin Name: Parity No Caps (parity fixture)
 * Description: Test data for speedyspec-admin-parity. Loaded by a scenario's `plugins`, it leaves the signed-in user
 *              only `read`, as a subscriber has, so the extension routes' capability refusals can be recorded with the
 *              recording site's one test administrator. Never loaded by the runtime outside tests.
 */

/**
 * Keeps `read` and `exist` only.
 *
 * @param bool[] $allcaps The user's capabilities.
 * @return bool[]
 */
function parity_no_caps( $allcaps ) {
	return array_intersect_key( $allcaps, array_flip( array( 'read', 'exist', 'level_0' ) ) );
}
add_filter( 'user_has_cap', 'parity_no_caps', PHP_INT_MAX );
