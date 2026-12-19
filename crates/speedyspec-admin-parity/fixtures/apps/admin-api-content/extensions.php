<?php
/**
 * What the plugin routes call back into, for the extensions parity replay (`fixtures/recording/extensions/replay.sh`):
 * loaded by `index.php` only when `PARITY_WP_CONTENT_DIR` names the site's `wp-content`, so the content replay is
 * served as before. Functions copied verbatim from the reference commit are under the file they come from; the rest
 * stand in for a request with no recovery mode session and no translations, as the stand-in has none. Each is
 * declared only when nothing else declares it. Test data, never loaded by the runtime outside tests.
 *
 * Two stand-ins answer one fixed way, so they cannot confirm a native implementation, only agree with a recording made
 * with neither feature (the pin's recording has no translations and no recovery mode session):
 *
 * - `load_plugin_textdomain()` loads nothing. Translated plugin data (`get_plugin_data( ..., true )`) is always the
 *   header's own text: plugins-activate-requires (the plugin's name in the requirement error) would need a native
 *   text domain load to check a translated name.
 * - Recovery mode is never active (`Parity_Recovery_Mode`). `wp_paused_plugins()->delete()` then always fails and
 *   deactivation never clears a paused entry: plugins-resume-not-paused passes by that alone, and a resume that
 *   succeeds, or a deactivation in recovery mode (plugins-deactivate-*, plugins-bulk-deactivate-selected), would need
 *   native recovery mode.
 */

/**
 * `ABSPATH` for the stand-in: the files WordPress code requires through it, prepared as a release holds them (each
 * without the functions already declared, `parity_without_declared()`), in a folder of their own under the system's
 * temporary folder. WordPress's own `require_once ABSPATH . WPINC . '/admin/plugin.php'`
 * (`WP_Plugin_Dependencies::get_plugins()`) then declares nothing twice. The site's files are left as they are.
 *
 * @param string   $root  The site's `src/`.
 * @param string[] $files The files under it to prepare.
 * @return string The folder, with its trailing slash.
 */
function parity_prepared_abspath( $root, $files ) {
	$copies = array();
	foreach ( $files as $file ) {
		$copies[ $file ] = parity_without_declared( (string) file_get_contents( $root . '/' . $file ) );
	}
	$dir = sys_get_temp_dir() . '/parity-abspath-' . md5( $root . serialize( $copies ) ) . '/';
	foreach ( $copies as $file => $source ) {
		if ( ! is_file( $dir . $file ) ) {
			if ( ! is_dir( dirname( $dir . $file ) ) ) {
				mkdir( dirname( $dir . $file ), 0777, true );
			}
			file_put_contents( $dir . $file, $source );
		}
	}
	return $dir;
}

// The directories as wp_initial_constants(), wp_plugin_directory_constants() and wp-settings.php define them: the
// content and plugin directories are the site's own, so the plugin routes read, activate and deactivate its plugins.
// Each only when nothing defined it first, as WordPress defines them.
if ( ! defined( 'WPINC' ) ) {
	define( 'WPINC', 'wp-includes' );
}
if ( ! defined( 'WP_CONTENT_DIR' ) ) {
	define( 'WP_CONTENT_DIR', getenv( 'PARITY_WP_CONTENT_DIR' ) );
}
if ( ! defined( 'WP_PLUGIN_DIR' ) ) {
	define( 'WP_PLUGIN_DIR', WP_CONTENT_DIR . '/plugins' );
}
if ( ! defined( 'WPMU_PLUGIN_DIR' ) ) {
	define( 'WPMU_PLUGIN_DIR', WP_CONTENT_DIR . '/mu-plugins' );
}
if ( ! defined( 'ABSPATH' ) ) {
	define(
		'ABSPATH',
		parity_prepared_abspath( dirname( WP_CONTENT_DIR ), array( WPINC . '/version.php', WPINC . '/admin/plugin.php' ) )
	);
}

// The paused plugins' storage and the plugin dependencies, as the recording site has them.
parity_load_wordpress_file( 'class-wp-paused-extensions-storage.php', 'WP_Paused_Extensions_Storage' );
parity_load_wordpress_file( 'class-wp-plugin-dependencies.php', 'WP_Plugin_Dependencies' );

/**
 * Recovery mode, never active: a REST request of the stand-in carries no recovery mode cookie. Fixed, so it cannot
 * stand for native recovery mode (see the file header).
 */
class Parity_Recovery_Mode {
	/**
	 * Whether recovery mode is active.
	 *
	 * @return bool
	 */
	public function is_active() {
		return false;
	}

	/**
	 * The recovery mode session's id.
	 *
	 * @return string
	 */
	public function get_session_id() {
		return '';
	}
}

// error-protection.php
if ( ! function_exists( 'wp_paused_plugins' ) ) {
	function wp_paused_plugins() {
		static $storage = null;

		if ( null === $storage ) {
			$storage = new WP_Paused_Extensions_Storage( 'plugin' );
		}

		return $storage;
	}
}
// error-protection.php, over the stand-in's recovery mode.
if ( ! function_exists( 'wp_recovery_mode' ) ) {
	function wp_recovery_mode() {
		static $wp_recovery_mode;

		if ( ! $wp_recovery_mode ) {
			$wp_recovery_mode = new Parity_Recovery_Mode();
		}

		return $wp_recovery_mode;
	}
}

// load.php
if ( ! function_exists( 'wp_is_recovery_mode' ) ) {
	function wp_is_recovery_mode() {
		return wp_recovery_mode()->is_active();
	}
}

// get_translations_for_domain() is now the runtime's native, WordPress's own: a domain with nothing loaded asks
// $wp_textdomain_registry for a just-in-time path, then answers with WordPress's NOOP_Translations. The stand-in
// declares and sets both as wp-settings.php does, with no translations.
if ( ! class_exists( 'NOOP_Translations' ) ) {
	class NOOP_Translations {
		public function translate( $singular, $context = null ) { return $singular; }
		public function translate_plural( $singular, $plural, $count, $context = null ) { return 1 === (int) $count ? $singular : $plural; }
	}
}
if ( class_exists( 'WP_Textdomain_Registry' ) && ! isset( $GLOBALS['wp_textdomain_registry'] ) ) {
	$GLOBALS['wp_textdomain_registry'] = new WP_Textdomain_Registry();
}
if ( ! function_exists( 'determine_locale' ) ) {
	function determine_locale() {
		return 'en_US';
	}
}
// l10n.php
if ( ! function_exists( 'is_textdomain_loaded' ) ) {
	function is_textdomain_loaded( $domain ) {
		global $l10n;
		return isset( $l10n[ $domain ] ) && ! $l10n[ $domain ] instanceof NOOP_Translations;
	}
}
// No translations: nothing is loaded, as load_plugin_textdomain() answers when no file is found. Fixed, so it cannot
// stand for a native text domain load (see the file header).
if ( ! function_exists( 'load_plugin_textdomain' ) ) {
	function load_plugin_textdomain( $domain, $deprecated = false, $plugin_rel_path = false ) {
		return false;
	}
}
// functions.php
if ( ! function_exists( 'wp_get_wp_version' ) ) {
	function wp_get_wp_version() {
		static $wp_version;

		if ( ! isset( $wp_version ) ) {
			require ABSPATH . WPINC . '/version.php';
		}

		/** @var non-falsy-string $wp_version */
		return $wp_version;
	}
}

// general-template.php
if ( ! function_exists( 'get_bloginfo' ) ) {
	function get_bloginfo( $show = '', $filter = 'raw' ) {
		switch ( $show ) {
			case 'home':    // Deprecated.
			case 'siteurl': // Deprecated.
				_deprecated_argument(
					__FUNCTION__,
					'2.2.0',
					sprintf(
						/* translators: 1: 'siteurl'/'home' argument, 2: bloginfo() function name, 3: 'url' argument. */
						__( 'The %1$s option is deprecated for the family of %2$s functions. Use the %3$s option instead.' ),
						'<code>' . $show . '</code>',
						'<code>bloginfo()</code>',
						'<code>url</code>'
					)
				);
				// Intentional fall-through to be handled by the 'url' case.
			case 'url':
				$output = home_url();
				break;
			case 'wpurl':
				$output = site_url();
				break;
			case 'description':
				$output = get_option( 'blogdescription' );
				break;
			case 'rdf_url':
				$output = get_feed_link( 'rdf' );
				break;
			case 'rss_url':
				$output = get_feed_link( 'rss' );
				break;
			case 'rss2_url':
				$output = get_feed_link( 'rss2' );
				break;
			case 'atom_url':
				$output = get_feed_link( 'atom' );
				break;
			case 'comments_atom_url':
				$output = get_feed_link( 'comments_atom' );
				break;
			case 'comments_rss2_url':
				$output = get_feed_link( 'comments_rss2' );
				break;
			case 'pingback_url':
				$output = site_url( 'xmlrpc.php' );
				break;
			case 'stylesheet_url':
				$output = get_stylesheet_uri();
				break;
			case 'stylesheet_directory':
				$output = get_stylesheet_directory_uri();
				break;
			case 'template_directory':
			case 'template_url':
				$output = get_template_directory_uri();
				break;
			case 'admin_email':
				$output = get_option( 'admin_email' );
				break;
			case 'charset':
				$output = get_option( 'blog_charset' );
				if ( '' === $output ) {
					$output = 'UTF-8';
				}
				break;
			case 'html_type':
				$output = get_option( 'html_type' );
				break;
			case 'version':
				global $wp_version;
				$output = $wp_version;
				break;
			case 'language':
				/*
				 * translators: Translate this to the correct language tag for your locale,
				 * see https://www.w3.org/International/articles/language-tags/ for reference.
				 * Do not translate into your own language.
				 */
				$output = __( 'html_lang_attribute' );
				if ( 'html_lang_attribute' === $output || preg_match( '/[^a-zA-Z0-9-]/', $output ) ) {
					$output = determine_locale();
					$output = str_replace( '_', '-', $output );
				}
				break;
			case 'text_direction':
				_deprecated_argument(
					__FUNCTION__,
					'2.2.0',
					sprintf(
						/* translators: 1: 'text_direction' argument, 2: bloginfo() function name, 3: is_rtl() function name. */
						__( 'The %1$s option is deprecated for the family of %2$s functions. Use the %3$s function instead.' ),
						'<code>' . $show . '</code>',
						'<code>bloginfo()</code>',
						'<code>is_rtl()</code>'
					)
				);
				if ( function_exists( 'is_rtl' ) ) {
					$output = is_rtl() ? 'rtl' : 'ltr';
				} else {
					$output = 'ltr';
				}
				break;
			case 'name':
			default:
				$output = get_option( 'blogname' );
				break;
		}

		if ( 'display' === $filter ) {
			if (
				str_contains( $show, 'url' )
				|| str_contains( $show, 'directory' )
				|| str_contains( $show, 'home' )
			) {
				/**
				 * Filters the URL returned by get_bloginfo().
				 *
				 * @since 2.0.5
				 *
				 * @param string $output The URL returned by bloginfo().
				 * @param string $show   Type of information requested.
				 */
				$output = apply_filters( 'bloginfo_url', $output, $show );
			} else {
				/**
				 * Filters the site information returned by get_bloginfo().
				 *
				 * @since 0.71
				 *
				 * @param mixed  $output The requested non-URL site information.
				 * @param string $show   Type of information requested.
				 */
				$output = apply_filters( 'bloginfo', $output, $show );
			}
		}

		return $output;
	}
}

// l10n.php
if ( ! function_exists( 'wp_get_list_item_separator' ) ) {
	function wp_get_list_item_separator() {
		global $wp_locale;

		if ( ! ( $wp_locale instanceof WP_Locale ) ) {
			// Default value of WP_Locale::get_list_item_separator().
			/* translators: Used between list items, there is a space after the comma. */
			return __( ', ' );
		}

		return $wp_locale->get_list_item_separator();
	}
}

// functions.php
if ( ! function_exists( 'wp_get_default_update_php_url' ) ) {
	function wp_get_default_update_php_url() {
		return _x( 'https://wordpress.org/support/update-php/', 'localized PHP upgrade information page' );
	}
}

// functions.php
if ( ! function_exists( 'wp_get_update_php_url' ) ) {
	function wp_get_update_php_url() {
		$default_url = wp_get_default_update_php_url();

		$update_url = $default_url;
		if ( false !== getenv( 'WP_UPDATE_PHP_URL' ) ) {
			$update_url = getenv( 'WP_UPDATE_PHP_URL' );
		}

		/**
		 * Filters the URL to learn more about updating the PHP version the site is running on.
		 *
		 * Providing an empty string is not allowed and will result in the default URL being used. Furthermore
		 * the page the URL links to should preferably be localized in the site language.
		 *
		 * @since 5.1.0
		 *
		 * @param string $update_url URL to learn more about updating PHP.
		 */
		$update_url = apply_filters( 'wp_update_php_url', $update_url );

		if ( empty( $update_url ) ) {
			$update_url = $default_url;
		}

		return $update_url;
	}
}

// functions.php
if ( ! function_exists( 'wp_get_update_php_annotation' ) ) {
	function wp_get_update_php_annotation() {
		$update_url  = wp_get_update_php_url();
		$default_url = wp_get_default_update_php_url();

		if ( $update_url === $default_url ) {
			return '';
		}

		$annotation = sprintf(
			/* translators: %s: Default Update PHP page URL. */
			__( 'This resource is provided by your web host, and is specific to your site. For more information, <a href="%s" target="_blank">see the official WordPress documentation</a>.' ),
			esc_url( $default_url )
		);

		return $annotation;
	}
}

// link-template.php
if ( ! function_exists( 'network_admin_url' ) ) {
	function network_admin_url( $path = '', $scheme = 'admin' ) {
		if ( ! is_multisite() ) {
			return admin_url( $path, $scheme );
		}

		if ( function_exists( '_wp_admin_uses_detached_urls' ) && _wp_admin_uses_detached_urls( $path ) ) {
			$url = _wp_admin_detached_url( 'network', $path );
		} else {
			$url = network_site_url( 'wp-admin/network/', $scheme );

			if ( $path && is_string( $path ) ) {
				$url .= ltrim( $path, '/' );
			}
		}

		/**
		 * Filters the network admin URL.
		 *
		 * @since 3.0.0
		 * @since 5.8.0 The `$scheme` parameter was added.
		 *
		 * @param string      $url    The complete network admin URL including scheme and path.
		 * @param string      $path   Path relative to the network admin URL. Blank string if
		 *                            no path is specified.
		 * @param string|null $scheme The scheme to use. Accepts 'http', 'https',
		 *                            'admin', or null. Default is 'admin', which obeys force_ssl_admin() and is_ssl().
		 */
		return apply_filters( 'network_admin_url', $url, $path, $scheme );
	}
}

// load.php
if ( ! function_exists( 'is_admin' ) ) {
	function is_admin() {
		if ( isset( $GLOBALS['current_screen'] ) ) {
			return $GLOBALS['current_screen']->in_admin();
		} elseif ( defined( 'WP_ADMIN' ) ) {
			return WP_ADMIN;
		}

		return false;
	}
}
