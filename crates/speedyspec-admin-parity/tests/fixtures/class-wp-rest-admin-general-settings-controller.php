<?php
class WP_REST_Admin_General_Settings_Controller extends WP_REST_Admin_Base_Settings_Controller {
	public function __construct() {
		parent::__construct( 'general' );
	}

	public function register_routes() {
		parent::register_routes();
		register_rest_route(
			$this->namespace,
			'/' . $this->rest_base . '/preview',
			array( array( 'methods' => WP_REST_Server::READABLE ) )
		);
	}
}
