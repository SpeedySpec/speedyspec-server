<?php
// The People recording site's configuration (record.sh copies it in). Local test values only: the database is
// the compose project's own, and the salts are fixed so a re-recording signs in the same way.
$parity_host      = isset( $_SERVER['HTTP_HOST'] ) ? $_SERVER['HTTP_HOST'] : 'localhost:8990';
$parity_multisite = ( false !== strpos( $parity_host, ':8992' ) );

define( 'DB_NAME', $parity_multisite ? 'wordpress_multisite' : 'wordpress_develop' );
define( 'DB_USER', 'root' );
define( 'DB_PASSWORD', 'password' );
define( 'DB_HOST', 'mysql' );
define( 'DB_CHARSET', 'utf8mb4' );
define( 'DB_COLLATE', '' );

define( 'AUTH_KEY', 'parity-people-auth' );
define( 'SECURE_AUTH_KEY', 'parity-people-secure-auth' );
define( 'LOGGED_IN_KEY', 'parity-people-logged-in' );
define( 'NONCE_KEY', 'parity-people-nonce' );
define( 'AUTH_SALT', 'parity-people-auth-salt' );
define( 'SECURE_AUTH_SALT', 'parity-people-secure-auth-salt' );
define( 'LOGGED_IN_SALT', 'parity-people-logged-in-salt' );
define( 'NONCE_SALT', 'parity-people-nonce-salt' );

$table_prefix = 'wp_';

define( 'WP_DEBUG', true );
define( 'WP_DEBUG_DISPLAY', false );
define( 'WP_DEBUG_LOG', '/var/www/debug.log' );
define( 'WP_ADMIN_SITE_URL', 'http://localhost:8993' );
define( 'PARITY_PLUGIN_DIR', '/var/www/parity-plugins' );
define( 'WP_ENVIRONMENT_TYPE', 'production' );

if ( $parity_multisite ) {
	define( 'WP_ALLOW_MULTISITE', true );
	if ( file_exists( '/var/www/multisite-installed' ) ) {
		define( 'MULTISITE', true );
		define( 'SUBDOMAIN_INSTALL', false );
		define( 'DOMAIN_CURRENT_SITE', 'localhost:8992' );
		define( 'PATH_CURRENT_SITE', '/' );
		define( 'SITE_ID_CURRENT_SITE', 1 );
		define( 'BLOG_ID_CURRENT_SITE', 1 );
	}
}

if ( ! defined( 'ABSPATH' ) ) {
	define( 'ABSPATH', __DIR__ . '/src/' );
}

require_once ABSPATH . 'wp-settings.php';
