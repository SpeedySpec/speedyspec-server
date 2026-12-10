<?php
/**
 * Plugin Name: E2E Read-Only Installation (front_members fixture)
 * Description: Test data for tests/front_members.rs, the read-only installation's must-use plugin: an admin menu
 *              entry of its own. Never loaded outside tests.
 */

register_admin_page(
	'admin.php?page=e2e-ro-entry',
	array(
		'title'      => 'E2E RO Entry',
		'capability' => 'read',
		'component'  => 'e2e/ro-entry',
		'module'     => 'e2e/ro-entry',
		'menu'       => array(
			'label'    => 'E2E RO Entry',
			'position' => 90,
		),
	)
);
