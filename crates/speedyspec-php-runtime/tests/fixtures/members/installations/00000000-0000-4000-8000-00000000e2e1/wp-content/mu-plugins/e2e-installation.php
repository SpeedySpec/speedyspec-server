<?php
/**
 * Plugin Name: E2E Read-Write Installation (front_members fixture)
 * Description: Test data for tests/front_members.rs, the read-write installation's must-use plugin: two admin menu
 *              entries of its own, one an administrator sees (`manage_options`) and one an editor sees too
 *              (`edit_others_posts`). Never loaded outside tests.
 */

register_admin_page(
	'admin.php?page=e2e-rw-tools',
	array(
		'title'      => 'E2E RW Tools',
		'capability' => 'manage_options',
		'component'  => 'e2e/rw-tools',
		'module'     => 'e2e/rw-tools',
		'menu'       => array(
			'label'    => 'E2E RW Tools',
			'position' => 90,
		),
	)
);
register_admin_page(
	'admin.php?page=e2e-rw-posts',
	array(
		'title'      => 'E2E RW Posts',
		'capability' => 'edit_others_posts',
		'component'  => 'e2e/rw-posts',
		'module'     => 'e2e/rw-posts',
		'menu'       => array(
			'label'    => 'E2E RW Posts',
			'position' => 91,
		),
	)
);
