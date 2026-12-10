<?php
// The Settings recording site's configuration (record.sh copies it in). Local test values only: the database is
// the compose project's own, and the salts are fixed so a re-recording signs in the same way.
define( 'DB_NAME', 'wordpress_develop' );
define( 'DB_USER', 'root' );
define( 'DB_PASSWORD', 'password' );
define( 'DB_HOST', 'mysql' );
define( 'DB_CHARSET', 'utf8mb4' );
define( 'DB_COLLATE', '' );

define( 'AUTH_KEY', 'parity-settings-auth' );
define( 'SECURE_AUTH_KEY', 'parity-settings-secure-auth' );
define( 'LOGGED_IN_KEY', 'parity-settings-logged-in' );
define( 'NONCE_KEY', 'parity-settings-nonce' );
define( 'AUTH_SALT', 'parity-settings-auth-salt' );
define( 'SECURE_AUTH_SALT', 'parity-settings-secure-auth-salt' );
define( 'LOGGED_IN_SALT', 'parity-settings-logged-in-salt' );
define( 'NONCE_SALT', 'parity-settings-nonce-salt' );

$table_prefix = 'wp_';

define( 'WP_DEBUG', true );
define( 'WP_DEBUG_DISPLAY', false );
define( 'WP_DEBUG_LOG', '/var/www/debug.log' );
define( 'WP_ADMIN_SITE_URL', 'http://localhost:8998' );
define( 'PARITY_PLUGIN_DIR', '/var/www/parity-plugins' );
define( 'WP_ENVIRONMENT_TYPE', 'production' );
define( 'WP_HTTP_BLOCK_EXTERNAL', true );
// No cron during a recording: it would add and remove transient rows between scenarios.
define( 'DISABLE_WP_CRON', true );

if ( ! defined( 'ABSPATH' ) ) {
	define( 'ABSPATH', __DIR__ . '/src/' );
}

require_once ABSPATH . 'wp-settings.php';
