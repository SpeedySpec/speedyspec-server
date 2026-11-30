<?php
abstract class WP_REST_Admin_Base_Settings_Controller extends WP_REST_Admin_Controller {
	public function __construct( string $page, ?string $rest_base = null ) {
		$this->rest_base = null === $rest_base ? "settings/{$page}" : $rest_base;
	}

	public function register_routes() {
		register_rest_route(
			$this->namespace,
			'/' . $this->rest_base,
			array(
				array( 'methods' => WP_REST_Server::READABLE ),
				array( 'methods' => WP_REST_Server::EDITABLE ),
			)
		);
	}
}
