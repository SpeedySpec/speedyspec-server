<?php
class WP_REST_Admin_Map_Controller extends WP_REST_Admin_Controller {
	public function __construct() {
		$this->rest_base = 'plugins';
	}

	public function register_routes() {
		$shared = array( 'type' => 'string' );
		$routes = array(
			'activate'     => array(
				'methods'  => WP_REST_Server::CREATABLE,
				'callback' => 'activate_item',
				'args'     => array( 'plugin' => $shared ),
			),
			'recent'       => array(
				'methods'  => WP_REST_Server::DELETABLE,
				'callback' => 'clear_recent',
			),
		);

		foreach ( $routes as $route => $definition ) {
			register_rest_route(
				$this->namespace,
				'/' . $this->rest_base . '/' . $route,
				$definition
			);
		}
	}
}
