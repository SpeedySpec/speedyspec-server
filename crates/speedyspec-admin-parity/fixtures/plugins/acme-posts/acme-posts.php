<?php
/**
 * Plugin Name: Acme Posts (parity fixture)
 * Description: Test data for speedyspec-admin-parity: a Posts list bulk action whose handler redirects and one whose
 *              handler throws, a Media Library bulk action whose handler redirects, a recorder of
 *              `wp_media_attach_action`, a Posts answer builder for the screen `acme`, and a post lock set from the
 *              request (`X-Acme-Lock: <post id>:<user id>`, for the lock scenarios). Never loaded by the runtime
 *              outside tests.
 * Version:     1.0.0
 */

/**
 * Handles the `acme_flag` bulk action of the Posts list: redirects to the list with `acme=1`, and exits.
 *
 * Hooked to `handle_bulk_actions-edit-post`.
 *
 * @param string $sendback Where the list goes after the action.
 * @param string $action   The bulk action.
 * @param int[]  $post_ids The posts.
 * @return string Where to go.
 */
function acme_posts_bulk_redirect( $sendback, $action, $post_ids ) {
	if ( 'acme_flag' !== $action ) {
		return $sendback;
	}
	wp_safe_redirect( admin_url( 'edit.php?acme=1' ) );
	exit;
}
add_filter( 'handle_bulk_actions-edit-post', 'acme_posts_bulk_redirect', 10, 3 );

/**
 * Handles the `acme_throw` bulk action of the Posts list by throwing: the handler fails alone.
 *
 * Hooked to `handle_bulk_actions-edit-post`.
 *
 * @param string $sendback Where the list goes after the action.
 * @param string $action   The bulk action.
 * @param int[]  $post_ids The posts.
 * @return string Where to go.
 * @throws RuntimeException For `acme_throw`.
 */
function acme_posts_bulk_throw( $sendback, $action, $post_ids ) {
	if ( 'acme_throw' !== $action ) {
		return $sendback;
	}
	throw new RuntimeException( 'Acme refused the bulk action.' );
}
add_filter( 'handle_bulk_actions-edit-post', 'acme_posts_bulk_throw', 10, 3 );

/**
 * Handles the `acme_flag` bulk action of the Media Library: redirects to the library with `acme=1`, and exits.
 *
 * Hooked to `handle_bulk_actions-upload`.
 *
 * @param string $location Where the library goes after the action.
 * @param string $action   The bulk action.
 * @param int[]  $ids      The attachments.
 * @return string Where to go.
 */
function acme_posts_media_bulk_redirect( $location, $action, $ids ) {
	if ( 'acme_flag' !== $action ) {
		return $location;
	}
	wp_safe_redirect( admin_url( 'upload.php?acme=1' ) );
	exit;
}
add_filter( 'handle_bulk_actions-upload', 'acme_posts_media_bulk_redirect', 10, 3 );

/**
 * Records each attach and detach in the option `acme_media_attach`: `<action> <attachment id> <parent id>`.
 *
 * Hooked to `wp_media_attach_action`.
 *
 * @param string $action        `attach` or `detach`.
 * @param int    $attachment_id The attachment.
 * @param int    $parent_id     The post it is attached to (0 when detached).
 */
function acme_posts_media_attach_recorded( $action, $attachment_id, $parent_id ) {
	$log   = (array) get_option( 'acme_media_attach', array() );
	$log[] = $action . ' ' . (int) $attachment_id . ' ' . (int) $parent_id;
	update_option( 'acme_media_attach', $log );
}
add_action( 'wp_media_attach_action', 'acme_posts_media_attach_recorded', 10, 3 );

/**
 * Adds the answer builder of the screen `acme`.
 *
 * Hooked to `wp_admin_post_answer_builders`.
 *
 * @param callable[] $builders Screen => builder.
 * @return callable[]
 */
function acme_posts_answer_builders( $builders ) {
	$builders['acme'] = 'acme_posts_answer';
	return $builders;
}
add_filter( 'wp_admin_post_answer_builders', 'acme_posts_answer_builders' );

/**
 * The answer of the screen `acme`: the post saved and its title.
 *
 * @param array $args What was saved: `id` and `list`.
 * @return array
 */
function acme_posts_answer( $args ) {
	$post = get_post( (int) $args['id'] );
	return array(
		'acme'  => true,
		'id'    => (int) $args['id'],
		'title' => $post ? $post->post_title : null,
	);
}

/**
 * Locks the post `X-Acme-Lock` names to the user it names, now, as editing it does (`_edit_lock`).
 */
function acme_posts_lock_from_request() {
	$lock = $_SERVER['HTTP_X_ACME_LOCK'] ?? '';
	if ( ! is_string( $lock ) || ! preg_match( '/^(\d+):(\d+)$/', $lock, $parts ) ) {
		return;
	}
	update_post_meta( (int) $parts[1], '_edit_lock', time() . ':' . (int) $parts[2] );
}
acme_posts_lock_from_request();
