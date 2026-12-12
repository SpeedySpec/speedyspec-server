<?php
/**
 * Plugin Name: Acme Terms (parity fixture)
 * Description: Test data for speedyspec-admin-parity: a taxonomy with no admin screens (`acme_hidden`) and a
 *              hierarchical one with capabilities of its own (`acme_genre`), a Categories list bulk action whose
 *              handler redirects and one whose handler throws, a `redirect_term_location` filter, the Genres'
 *              messages, a terms answer builder for the screen `acme`, and the tag search's two filters, switched by
 *              the request (`X-Acme-Terms-Search: min0` or `filtered`). Never loaded by the runtime outside tests.
 * Version:     1.0.0
 */

/**
 * Registers `acme_hidden` (no admin screens) and `acme_genre` (hierarchical; managed, edited and deleted with
 * `manage_options`, assigned with `edit_posts`), both for posts.
 *
 * Hooked to `init`.
 */
function acme_terms_register() {
	register_taxonomy(
		'acme_hidden',
		'post',
		array(
			'label'   => 'Hidden',
			'public'  => false,
			'show_ui' => false,
		)
	);
	register_taxonomy(
		'acme_genre',
		'post',
		array(
			'labels'       => array(
				'name'          => 'Genres',
				'singular_name' => 'Genre',
				'not_found'     => 'No genres found.',
			),
			'public'       => true,
			'show_ui'      => true,
			'hierarchical' => true,
			'capabilities' => array(
				'manage_terms' => 'manage_options',
				'edit_terms'   => 'manage_options',
				'delete_terms' => 'manage_options',
				'assign_terms' => 'edit_posts',
			),
		)
	);
}
add_action( 'init', 'acme_terms_register' );

/**
 * Handles the `acme_redirect` bulk action of the Categories list: redirects to the list with `acme=1`, and exits.
 *
 * Hooked to `handle_bulk_actions-edit-category`.
 *
 * @param string|false $sendback Where the list goes after the action.
 * @param string       $action   The bulk action.
 * @param int[]        $term_ids The terms.
 * @return string|false Where to go.
 */
function acme_terms_bulk_redirect( $sendback, $action, $term_ids ) {
	if ( 'acme_redirect' !== $action ) {
		return $sendback;
	}
	wp_safe_redirect( admin_url( 'edit-tags.php?taxonomy=category&acme=1' ) );
	exit;
}
add_filter( 'handle_bulk_actions-edit-category', 'acme_terms_bulk_redirect', 10, 3 );

/**
 * Handles the `acme_throw` bulk action of the Categories list by throwing: the handler fails alone.
 *
 * Hooked to `handle_bulk_actions-edit-category`.
 *
 * @param string|false $sendback Where the list goes after the action.
 * @param string       $action   The bulk action.
 * @param int[]        $term_ids The terms.
 * @return string|false Where to go.
 * @throws RuntimeException For `acme_throw`.
 */
function acme_terms_bulk_throws( $sendback, $action, $term_ids ) {
	if ( 'acme_throw' !== $action ) {
		return $sendback;
	}
	throw new RuntimeException( 'Acme refused the bulk action.' );
}
add_filter( 'handle_bulk_actions-edit-category', 'acme_terms_bulk_throws', 10, 3 );

/**
 * Adds `acme=<taxonomy>` to where a term screen redirects.
 *
 * Hooked to `redirect_term_location`.
 *
 * @param string      $location Where to go.
 * @param WP_Taxonomy $tax      The taxonomy.
 * @return string
 */
function acme_terms_location( $location, $tax ) {
	return add_query_arg( 'acme', $tax->name, $location );
}
add_filter( 'redirect_term_location', 'acme_terms_location', 10, 2 );

/**
 * The Genres' messages, by number.
 *
 * Hooked to `term_updated_messages`.
 *
 * @param array[] $messages Taxonomy => messages.
 * @return array[]
 */
function acme_terms_messages( $messages ) {
	$messages['acme_genre'] = array(
		0 => '',
		1 => 'Genre added.',
		2 => 'Genre deleted.',
		3 => 'Genre updated.',
		4 => 'Genre not added.',
		5 => 'Genre not updated.',
		6 => 'Genres deleted.',
	);
	return $messages;
}
add_filter( 'term_updated_messages', 'acme_terms_messages' );

/**
 * Adds the answer builder of the screen `acme`.
 *
 * Hooked to `wp_admin_term_answer_builders`.
 *
 * @param callable[] $builders Screen => builder.
 * @return callable[]
 */
function acme_terms_builder( $builders ) {
	$builders['acme'] = 'acme_terms_answer';
	return $builders;
}
add_filter( 'wp_admin_term_answer_builders', 'acme_terms_builder' );

/**
 * The answer of the screen `acme`: the term written and its name.
 *
 * @param array $args What was written: `id`, `taxonomy`, `write`.
 * @return array
 */
function acme_terms_answer( $args ) {
	$term = get_term( (int) $args['id'], (string) $args['taxonomy'] );
	return array(
		'acme'  => true,
		'id'    => (int) $args['id'],
		'write' => (string) $args['write'],
		'name'  => $term instanceof WP_Term ? $term->name : null,
	);
}

/**
 * The search switch the request names in `X-Acme-Terms-Search`, '' when none.
 *
 * @return string
 */
function acme_terms_search_switch() {
	$switch = $_SERVER['HTTP_X_ACME_TERMS_SEARCH'] ?? '';
	return is_string( $switch ) ? $switch : '';
}

/**
 * Turns the tag search off (0 characters) when the request says `min0`.
 *
 * Hooked to `term_search_min_chars`.
 *
 * @param int         $characters The fewest characters searched.
 * @param WP_Taxonomy $tax        The taxonomy.
 * @param string      $search     What is searched.
 * @return int
 */
function acme_terms_min_chars( $characters, $tax, $search ) {
	return 'min0' === acme_terms_search_switch() ? 0 : $characters;
}
add_filter( 'term_search_min_chars', 'acme_terms_min_chars', 10, 3 );

/**
 * Adds `Acme <search> (<taxonomy>)` to the tag search's names when the request says `filtered`.
 *
 * Hooked to `ajax_term_search_results`.
 *
 * @param string[]    $results The names found.
 * @param WP_Taxonomy $tax     The taxonomy.
 * @param string      $search  What is searched.
 * @return string[]
 */
function acme_terms_results( $results, $tax, $search ) {
	if ( 'filtered' !== acme_terms_search_switch() ) {
		return $results;
	}
	$results[] = 'Acme ' . $search . ' (' . $tax->name . ')';
	return $results;
}
add_filter( 'ajax_term_search_results', 'acme_terms_results', 10, 3 );
