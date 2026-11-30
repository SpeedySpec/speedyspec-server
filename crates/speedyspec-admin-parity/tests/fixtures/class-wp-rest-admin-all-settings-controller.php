<?php
class WP_REST_Admin_All_Settings_Controller extends WP_REST_Admin_Base_Settings_Controller {
	public function __construct() {
		parent::__construct( 'options', 'settings/all' );
	}
}
