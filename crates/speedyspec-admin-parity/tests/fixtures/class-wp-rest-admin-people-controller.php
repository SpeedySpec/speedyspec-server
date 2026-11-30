<?php
class WP_REST_Admin_People_Controller extends WP_REST_Admin_Controller {
	public function __construct() {
		$this->rest_base = 'people';
	}

	public function register_routes() {
		$ids = array( 'type' => 'array' );
		register_rest_route( $this->namespace, '/' . $this->rest_base . '/bulk', array( array( 'methods' => WP_REST_Server::CREATABLE ) ) );
		$this->register_profile_routes();
	}

	protected function register_profile_routes() {
		$id = '/' . $this->rest_base . '/(?P<id>[\d]+)';

		register_rest_route( $this->namespace, $id, array( array( 'methods' => WP_REST_Server::CREATABLE ) ) );
		register_rest_route( $this->namespace, $id . '/sessions', array( array( 'methods' => WP_REST_Server::DELETABLE ) ) );
		register_rest_route( $this->namespace, '/application-passwords/authorize', array( array( 'methods' => WP_REST_Server::CREATABLE ) ) );
	}
}
