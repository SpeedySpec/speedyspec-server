<?php
class WP_REST_Admin_Things_Controller extends WP_REST_Admin_Controller {
	public function __construct() {
		$this->namespace = 'wp-admin/v1';
		$this->rest_base = 'things';
	}

	public function register_routes() {
		register_rest_route(
			$this->namespace,
			'/' . $this->rest_base,
			array(
				array(
					'methods'  => WP_REST_Server::READABLE,
					'callback' => array( $this, 'get_items' ),
					'args'     => array( 'note' => array( 'description' => __( 'Not a route: register_rest_route( x ).' ) ) ),
				),
				array(
					'methods'  => WP_REST_Server::CREATABLE,
					'callback' => array( $this, 'create_item' ),
				),
			)
		);
		register_rest_route(
			$this->namespace,
			'/' . $this->rest_base . '/(?P<id>[\d]+)',
			array(
				array(
					'methods'  => WP_REST_Server::EDITABLE,
					'callback' => array( $this, 'update_item' ),
				),
				array(
					'methods'  => WP_REST_Server::DELETABLE,
					'callback' => array( $this, 'delete_item' ),
				),
			)
		);
		register_rest_route(
			$this->namespace,
			'/literal',
			array( 'methods' => 'GET, POST', 'callback' => array( $this, 'x' ) )
		);
	}
}
