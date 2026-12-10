<?php
/**
 * Plugin Name: Acme Comments (parity fixture)
 * Description: Test data for speedyspec-admin-parity: bulk actions of the Comments list and of the Links list whose
 *              handlers redirect, throw or refuse with a `WP_Error`, a comment answer builder for the screen `acme`,
 *              and a `comment_edit_redirect` filter. Never loaded by the runtime outside tests.
 * Version:     1.0.0
 */

/**
 * Handles the `acme_redirect` bulk action of the Comments list: redirects to the list with `acme=1`, and exits.
 *
 * Hooked to `handle_bulk_actions-edit-comments`.
 *
 * @param string|false $sendback    Where the list goes after the action.
 * @param string       $action      The bulk action.
 * @param int[]        $comment_ids The comments.
 * @return string|false Where to go.
 */
function acme_comments_bulk_redirect( $sendback, $action, $comment_ids ) {
	if ( 'acme_redirect' !== $action ) {
		return $sendback;
	}
	wp_safe_redirect( admin_url( 'edit-comments.php?acme=1' ) );
	exit;
}
add_filter( 'handle_bulk_actions-edit-comments', 'acme_comments_bulk_redirect', 10, 3 );

/**
 * Handles the `acme_throw` bulk action of the Comments list by throwing: the handler fails alone.
 *
 * Hooked to `handle_bulk_actions-edit-comments`.
 *
 * @param string|false $sendback    Where the list goes after the action.
 * @param string       $action      The bulk action.
 * @param int[]        $comment_ids The comments.
 * @return string|false Where to go.
 * @throws RuntimeException For `acme_throw`.
 */
function acme_comments_bulk_throws( $sendback, $action, $comment_ids ) {
	if ( 'acme_throw' !== $action ) {
		return $sendback;
	}
	throw new RuntimeException( 'Acme refused the bulk action.' );
}
add_filter( 'handle_bulk_actions-edit-comments', 'acme_comments_bulk_throws', 10, 3 );

/**
 * Refuses the `acme_error` bulk action of the Comments list with a `WP_Error`.
 *
 * Hooked to `handle_bulk_actions-edit-comments`.
 *
 * @param string|false $sendback    Where the list goes after the action.
 * @param string       $action      The bulk action.
 * @param int[]        $comment_ids The comments.
 * @return string|false|WP_Error Where to go, or the refusal.
 */
function acme_comments_bulk_error( $sendback, $action, $comment_ids ) {
	if ( 'acme_error' !== $action ) {
		return $sendback;
	}
	return new WP_Error( 'acme_refused', 'Acme <b>refused</b> the comments.', array( 'status' => 409 ) );
}
add_filter( 'handle_bulk_actions-edit-comments', 'acme_comments_bulk_error', 10, 3 );

/**
 * Adds the answer builder of the screen `acme`.
 *
 * Hooked to `wp_admin_comment_answer_builders`.
 *
 * @param callable[] $builders Screen => builder.
 * @return callable[]
 */
function acme_comments_builder( $builders ) {
	$builders['acme'] = 'acme_comments_answer';
	return $builders;
}
add_filter( 'wp_admin_comment_answer_builders', 'acme_comments_builder' );

/**
 * The answer of the screen `acme`: what was done, and the comment's status now.
 *
 * @param array $args What was done: `id`, `postId`, `changed`, `action`, `list`, `parentId`, `referer`.
 * @return array
 */
function acme_comments_answer( $args ) {
	$status = wp_get_comment_status( (int) $args['id'] );
	return array(
		'acme'     => true,
		'id'       => (int) $args['id'],
		'postId'   => (int) $args['postId'],
		'changed'  => (bool) $args['changed'],
		'action'   => (string) $args['action'],
		'parentId' => (int) $args['parentId'],
		'status'   => is_string( $status ) ? $status : null,
	);
}

/**
 * Adds `acme=1` to where the Edit Comment page goes after a save.
 *
 * Hooked to `comment_edit_redirect`.
 *
 * @param string $location   Where to go.
 * @param int    $comment_id The comment.
 * @return string
 */
function acme_comments_edit_redirect( $location, $comment_id ) {
	return add_query_arg( 'acme', (string) $comment_id, $location );
}
add_filter( 'comment_edit_redirect', 'acme_comments_edit_redirect', 10, 2 );

/**
 * Handles the `acme_redirect` bulk action of the Links list: redirects to the list with `acme=1`, and exits.
 *
 * Hooked to `handle_bulk_actions-link-manager`.
 *
 * @param string   $location Where the list goes after the action.
 * @param string   $action   The bulk action.
 * @param string[] $link_ids The links.
 * @return string Where to go.
 */
function acme_comments_links_bulk_redirect( $location, $action, $link_ids ) {
	if ( 'acme_redirect' !== $action ) {
		return $location;
	}
	wp_safe_redirect( admin_url( 'link-manager.php?acme=1' ) );
	exit;
}
add_filter( 'handle_bulk_actions-link-manager', 'acme_comments_links_bulk_redirect', 10, 3 );

/**
 * Handles the `acme_throw` bulk action of the Links list by throwing: the handler fails alone.
 *
 * Hooked to `handle_bulk_actions-link-manager`.
 *
 * @param string   $location Where the list goes after the action.
 * @param string   $action   The bulk action.
 * @param string[] $link_ids The links.
 * @return string Where to go.
 * @throws RuntimeException For `acme_throw`.
 */
function acme_comments_links_bulk_throws( $location, $action, $link_ids ) {
	if ( 'acme_throw' !== $action ) {
		return $location;
	}
	throw new RuntimeException( 'Acme refused the links.' );
}
add_filter( 'handle_bulk_actions-link-manager', 'acme_comments_links_bulk_throws', 10, 3 );

/**
 * Refuses the `acme_error` bulk action of the Links list with a `WP_Error`.
 *
 * Hooked to `handle_bulk_actions-link-manager`.
 *
 * @param string   $location Where the list goes after the action.
 * @param string   $action   The bulk action.
 * @param string[] $link_ids The links.
 * @return string|WP_Error Where to go, or the refusal.
 */
function acme_comments_links_bulk_error( $location, $action, $link_ids ) {
	if ( 'acme_error' !== $action ) {
		return $location;
	}
	return new WP_Error( 'acme_refused', 'Acme <b>refused</b> the links.', array( 'status' => 409 ) );
}
add_filter( 'handle_bulk_actions-link-manager', 'acme_comments_links_bulk_error', 10, 3 );
