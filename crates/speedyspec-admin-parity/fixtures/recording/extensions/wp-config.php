<?php
// The Extensions recording site's configuration. Local test values only: the database is the compose project's
// own, and the salts are fixed so a re-recording signs in the same way.
define( 'DB_NAME', 'wordpress_develop' );
define( 'DB_USER', 'root' );
define( 'DB_PASSWORD', 'password' );
define( 'DB_HOST', 'mysql' );
define( 'DB_CHARSET', 'utf8mb4' );
define( 'DB_COLLATE', '' );

define( 'AUTH_KEY', 'parity-extensions-auth' );
define( 'SECURE_AUTH_KEY', 'parity-extensions-secure-auth' );
define( 'LOGGED_IN_KEY', 'parity-extensions-logged-in' );
define( 'NONCE_KEY', 'parity-extensions-nonce' );
define( 'AUTH_SALT', 'parity-extensions-auth-salt' );
define( 'SECURE_AUTH_SALT', 'parity-extensions-secure-auth-salt' );
define( 'LOGGED_IN_SALT', 'parity-extensions-logged-in-salt' );
define( 'NONCE_SALT', 'parity-extensions-nonce-salt' );

$table_prefix = 'wp_';

define( 'WP_DEBUG', true );
define( 'WP_DEBUG_DISPLAY', false );
define( 'WP_DEBUG_LOG', '/var/www/debug.log' );
define( 'WP_ADMIN_SITE_URL', 'http://localhost:8977' );
define( 'PARITY_PLUGIN_DIR', '/var/www/parity-plugins' );
define( 'WP_ENVIRONMENT_TYPE', 'production' );
// The site's files are writable by PHP in the container: write without asking for connection details.
define( 'FS_METHOD', 'direct' );
// No requests leave the site: plugins_api() and themes_api() fail as when WordPress.org cannot be reached, so the
// directory scenarios record that failure, the same on every run.
define( 'WP_HTTP_BLOCK_EXTERNAL', true );

if ( ! defined( 'ABSPATH' ) ) {
	define( 'ABSPATH', __DIR__ . '/src/' );
}

require_once ABSPATH . 'wp-settings.php';
