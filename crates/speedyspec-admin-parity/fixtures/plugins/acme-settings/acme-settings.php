<?php
/**
 * Plugin Name: Acme Settings (parity fixture)
 * Description: Test data for speedyspec-admin-parity: on each core settings page (General, Writing, Reading,
 *              Discussion, Media) a setting, a section and a field, registered on `admin_init` as plugins do; an
 *              `admin_init` callback that reads `$_POST`; and, when a request carries `X-Acme-Lock-Urls`, the
 *              `WP_SITEURL` and `WP_HOME` constants. Never loaded by the runtime outside tests.
 * Version:     1.0.0
 */

/**
 * The core settings pages this fixture adds to.
 *
 * @return string[]
 */
function acme_settings_pages() {
	return array( 'general', 'writing', 'reading', 'discussion', 'media' );
}

/**
 * Registers `acme_<page>_note` in each page's group, with a section and a field to show it.
 */
function acme_settings_register() {
	foreach ( acme_settings_pages() as $page ) {
		register_setting(
			$page,
			"acme_{$page}_note",
			array(
				'type'              => 'string',
				'sanitize_callback' => 'sanitize_text_field',
				'default'           => '',
			)
		);
		add_settings_section( "acme_{$page}", 'Acme', 'acme_settings_section', $page );
		add_settings_field(
			"acme_{$page}_note",
			'Acme note',
			'acme_settings_field',
			$page,
			"acme_{$page}",
			array(
				'label_for' => "acme_{$page}_note",
				'class'     => 'acme-row',
			)
		);
	}
}
add_action( 'admin_init', 'acme_settings_register' );

/**
 * Prints a section's introduction.
 *
 * @param array $section The section: id, title, callback.
 */
function acme_settings_section( $section ) {
	echo '<p class="acme-intro">' . esc_html( $section['id'] ) . '</p>';
}

/**
 * Prints a field's input.
 *
 * @param array $args The field's arguments: label_for, class.
 */
function acme_settings_field( $args ) {
	$name = $args['label_for'];
	echo '<input type="text" id="' . esc_attr( $name ) . '" name="' . esc_attr( $name ) . '" value="' . esc_attr( get_option( $name, '' ) ) . '" />';
}

/**
 * Reads `$_POST` on `admin_init`, as plugins that handle their own form controls do: notes `acme_probe`.
 */
function acme_settings_read_post() {
	// phpcs:ignore WordPress.Security.NonceVerification.Missing -- test data: the settings save checked its own nonce.
	if ( isset( $_POST['acme_probe'] ) && is_string( $_POST['acme_probe'] ) ) {
		update_option( 'acme_probe_seen', sanitize_text_field( wp_unslash( $_POST['acme_probe'] ) ) );
	}
}
add_action( 'admin_init', 'acme_settings_read_post' );

// The WordPress and site addresses fixed by constants, as wp-config.php fixes them: General shows both locked.
if ( ! empty( $_SERVER['HTTP_X_ACME_LOCK_URLS'] ) && ! defined( 'WP_SITEURL' ) && ! defined( 'WP_HOME' ) ) {
	define( 'WP_SITEURL', 'http://localhost:8996' );
	define( 'WP_HOME', 'http://localhost:8996' );
}
