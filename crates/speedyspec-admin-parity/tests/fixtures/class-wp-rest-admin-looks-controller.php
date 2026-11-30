<?php
class WP_REST_Admin_Looks_Controller extends WP_REST_Admin_Controller {
	public function __construct() {
		$this->rest_base = 'themes';
	}

	public function register_routes() {
		$routes = array(
			'activate' => array( 'callback' => 'activate_item' ),
			'delete'   => array( 'callback' => 'delete_package' ),
		);

		foreach ( $routes as $route => $definition ) {
			register_rest_route(
				$this->namespace,
				'/' . $this->rest_base . '/' . $route,
				array(
					array(
						'methods'  => WP_REST_Server::CREATABLE,
						'callback' => array( $this, $definition['callback'] ),
					),
				)
			);
		}
	}
}
