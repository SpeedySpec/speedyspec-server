<?php
/**
 * Plugin Name: Acme Screen (parity fixture)
 * Description: Test data for speedyspec-admin-parity: one classic plugin page with a settings form (options.php), an
 *              admin-post.php form and a form posted back to its own page. Never loaded by the runtime outside tests.
 * Version:     1.0.0
 */

/**
 * Registers the page under its own top-level menu.
 */
function acme_screen_menu() {
	$hook = add_menu_page( 'Acme', 'Acme', 'manage_options', 'acme', 'acme_screen_render' );
	add_action( 'load-' . $hook, 'acme_screen_load' );
}
add_action( 'admin_menu', 'acme_screen_menu' );

/**
 * Registers the `acme` settings group, posted to options.php.
 */
function acme_screen_settings() {
	register_setting(
		'acme',
		'acme_greeting',
		array(
			'type'              => 'string',
			'sanitize_callback' => 'sanitize_text_field',
			'default'           => 'Hello',
		)
	);
}
add_action( 'admin_init', 'acme_screen_settings' );

/**
 * The page's own post (the form posted back to admin.php?page=acme): saves the note and redirects.
 */
function acme_screen_load() {
	if ( 'POST' !== $_SERVER['REQUEST_METHOD'] || ! isset( $_POST['acme_note'] ) ) {
		return;
	}
	check_admin_referer( 'acme-note' );
	update_option( 'acme_note', sanitize_text_field( wp_unslash( $_POST['acme_note'] ) ) );
	wp_safe_redirect( admin_url( 'admin.php?page=acme&noted=1' ) );
	exit;
}

/**
 * The admin-post.php action: saves the counter and redirects.
 */
function acme_screen_admin_post() {
	check_admin_referer( 'acme-count' );
	update_option( 'acme_count', absint( $_POST['acme_count'] ?? 0 ) );
	wp_safe_redirect( admin_url( 'admin.php?page=acme&counted=1' ) );
	exit;
}
add_action( 'admin_post_acme_count', 'acme_screen_admin_post' );

/**
 * Enqueues the page's script and style, on its own page only.
 *
 * @param string $hook_suffix The current admin page.
 */
function acme_screen_assets( $hook_suffix ) {
	if ( 'toplevel_page_acme' !== $hook_suffix ) {
		return;
	}
	wp_enqueue_script( 'acme-screen', plugins_url( 'acme-screen.js', __FILE__ ), array( 'jquery' ), '1.0.0', true );
	wp_enqueue_style( 'acme-screen', plugins_url( 'acme-screen.css', __FILE__ ), array(), '1.0.0' );
}
add_action( 'admin_enqueue_scripts', 'acme_screen_assets' );

/**
 * Prints the page: the greeting, and its three forms.
 */
function acme_screen_render() {
	echo '<div class="wrap"><h1>' . esc_html__( 'Acme' ) . '</h1>';
	echo '<p class="acme-greeting">' . esc_html( get_option( 'acme_greeting', 'Hello' ) ) . '</p>';

	echo '<form method="post" action="' . esc_url( admin_url( 'options.php' ) ) . '">';
	settings_fields( 'acme' );
	echo '<input type="text" name="acme_greeting" value="' . esc_attr( get_option( 'acme_greeting', 'Hello' ) ) . '" />';
	echo '</form>';

	echo '<form method="post" action="' . esc_url( admin_url( 'admin-post.php' ) ) . '">';
	echo '<input type="hidden" name="action" value="acme_count" />';
	wp_nonce_field( 'acme-count' );
	echo '<input type="number" name="acme_count" value="' . esc_attr( (string) get_option( 'acme_count', 0 ) ) . '" />';
	echo '</form>';

	echo '<form method="post" action="">';
	wp_nonce_field( 'acme-note' );
	echo '<input type="text" name="acme_note" value="' . esc_attr( get_option( 'acme_note', '' ) ) . '" />';
	echo '</form></div>';
}
