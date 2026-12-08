<?php
/**
 * The admin API app's front controller in the end-to-end tests. Test data, never loaded outside them.
 *
 * It runs the parity crate's WordPress stand-in (speedyspec-admin-parity/fixtures/apps/admin-api), after the two
 * things a WordPress REST request has that the stand-in leaves out, because the stand-in calls
 * WP_REST_Server::dispatch() directly where WordPress runs serve_request():
 *
 * - rest_api_loaded() defines REST_REQUEST, so authenticators that act only on API requests (the bearer
 *   authenticator, as WordPress's application passwords) take part.
 * - serve_request() asks rest_authentication_errors before it dispatches, once the current user is known
 *   (determine_current_user, as _wp_get_current_user() applies it), and answers a WP_Error from it.
 *
 * Nothing signs a user in: Authentication is not bound, so a request is signed out, and a bearer is refused.
 */

define( 'REST_REQUEST', true );

/**
 * The i18n port's uncommon paths call WordPress's get_translations_for_domain(), which no port declares yet; a domain
 * with nothing loaded answers as WordPress's NOOP_Translations does (as speedyspec-php-runtime's test stubs do).
 *
 * @param string $domain Text domain.
 * @return object Translations that answer the text itself.
 */
function get_translations_for_domain( $domain ) {
	return new Live_E2E_Noop_Translations();
}

/**
 * WordPress's NOOP_Translations, as far as translate() and translate_plural() go.
 */
class Live_E2E_Noop_Translations {
	/**
	 * @param string      $singular Text.
	 * @param string|null $context  Context.
	 * @return string The text.
	 */
	public function translate( $singular, $context = null ) {
		return $singular;
	}

	/**
	 * @param string      $singular Singular text.
	 * @param string      $plural   Plural text.
	 * @param int         $count    Count.
	 * @param string|null $context  Context.
	 * @return string The singular or plural text.
	 */
	public function translate_plural( $singular, $plural, $count, $context = null ) {
		return 1 === (int) $count ? $singular : $plural;
	}
}

/**
 * WordPress's WP_Http, as far as the status WP_REST_Request::parse_json_params() names for a body that is not JSON
 * (a live frame that is not JSON is such a body: frames are relayed as application/json).
 */
class WP_Http {
	const BAD_REQUEST = 400;
}

/**
 * WP_REST_Server::serve_request()'s authentication step: answers rest_authentication_errors' WP_Error as the REST
 * server's error response, and ends the request.
 */
function live_e2e_check_authentication() {
	apply_filters( 'determine_current_user', false );
	$errors = apply_filters( 'rest_authentication_errors', null );
	if ( ! is_wp_error( $errors ) ) {
		return;
	}
	$data = $errors->get_error_data();
	http_response_code( is_array( $data ) && isset( $data['status'] ) ? (int) $data['status'] : 500 );
	header( 'Content-Type: application/json; charset=UTF-8' );
	echo json_encode(
		array(
			'code'    => $errors->get_error_code(),
			'message' => $errors->get_error_message(),
			'data'    => $data,
		)
	);
	exit;
}
add_action( 'parse_request', 'live_e2e_check_authentication' );

require __DIR__ . '/../../../speedyspec-admin-parity/fixtures/apps/admin-api/index.php';
