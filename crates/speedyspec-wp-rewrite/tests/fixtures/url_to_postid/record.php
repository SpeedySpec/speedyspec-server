<?php
/**
 * Records WordPress's own url_to_postid() and wp_resolve_numeric_slug_conflicts() for the url_to_postid tests.
 *
 *     php record.php /path/to/wordpress > cases.json
 *
 * Run it with the static PHP the runtime embeds (`.php-build/buildroot/bin/php`) against the pinned release that
 * `speedyspec_compat::wordpress_release()` unpacks. Only rewrite.php, class-wp-rewrite.php,
 * class-wp-matchesmapregex.php and class-wp.php are loaded: both functions run as WordPress ships them. What they
 * call outside those files is stubbed over each case's world (a post table, the registered post types, the options
 * and the home URL), and every such call is logged with its arguments and its answer:
 *
 * - `home_url( $path )`, `set_url_scheme( $url, $scheme )`, `get_post_types( array(), 'objects' )` (logged as the
 *   `[ query_var, post type ]` pairs url_to_postid() reads from it), `get_page_by_path()`, `get_post_status_object()`,
 *   `get_post()` and `new WP_Query()`;
 * - `WP_Query` resolves `p`, `page_id`, `attachment_id`, `pagename`, `attachment` and `name` (with `post_type`, and
 *   the date variables when given) against the post table; anything else is not singular.
 *
 * So `calls` is the sequence of collaborator calls url_to_postid() makes and `result` what it returns over that
 * world; the Rust port must make the same calls in the same order and return the same value. The rules are generated
 * by the real WP_Rewrite for the case's structure (with the category, tag and post format permastructs
 * register_taxonomy() adds, and each custom post type's) and stored as the `rewrite_rules` option before the call;
 * each distinct rule set is written once under `rule_sets`, and a case names its own by index.
 *
 * Query variables are written as lists of `[ key, value ]` pairs, so PHP's key order survives JSON; a nested array
 * is itself such a list.
 */

$root = rtrim( $argv[1] ?? '', '/' );
if ( ! is_file( "$root/wp-includes/class-wp-rewrite.php" ) ) {
	fwrite( STDERR, "usage: php record.php /path/to/wordpress\n" );
	exit( 1 );
}

define( 'OBJECT', 'OBJECT' );

$GLOBALS['case']  = array();
$GLOBALS['calls'] = null;

function logged( $function, array $args, $result ) {
	if ( is_array( $GLOBALS['calls'] ) ) {
		$GLOBALS['calls'][] = array( $function, $args, $result );
	}
	return $result;
}

function pairs( $value ) {
	if ( ! is_array( $value ) ) {
		return $value;
	}
	$out = array();
	foreach ( $value as $key => $item ) {
		$out[] = array( $key, pairs( $item ) );
	}
	return $out;
}

function get_option( $name ) {
	return $GLOBALS['case']['options'][ $name ] ?? false;
}
function update_option( $name, $value ) {
	$GLOBALS['case']['options'][ $name ] = $value;
	return true;
}
function delete_option( $name ) {
	unset( $GLOBALS['case']['options'][ $name ] );
	return true;
}
function home_url( $path = '' ) {
	$url = $GLOBALS['case']['home'];
	if ( $path && is_string( $path ) ) {
		$url .= '/' . ltrim( $path, '/' );
	}
	return logged( 'home_url', array( $path ), $url );
}
function site_url() {
	return $GLOBALS['case']['home'];
}
/** WordPress's set_url_scheme() for the schemes url_to_postid() passes, with is_ssl() false. */
function set_url_scheme( $url, $scheme = null ) {
	$args = array( $url, $scheme );
	if ( 'http' !== $scheme && 'https' !== $scheme ) {
		$scheme = 'http';
	}
	$url = trim( $url );
	if ( str_starts_with( $url, '//' ) ) {
		$url = 'http:' . $url;
	}
	return logged( 'set_url_scheme', $args, preg_replace( '#^\w+://#', $scheme . '://', $url ) );
}
function is_multisite() {
	return false;
}
function is_main_site() {
	return true;
}
function get_post_types( $args = array(), $output = 'names' ) {
	if ( array() === $args && 'objects' === $output ) {
		$types   = array();
		$logged  = array();
		foreach ( $GLOBALS['case']['post_types'] as $type ) {
			$types[ $type[0] ] = (object) array( 'name' => $type[0], 'query_var' => $type[1] );
			if ( ! empty( $type[1] ) ) {
				$logged[] = array( $type[1], $type[0] );
			}
		}
		logged( 'get_post_types', array(), $logged );
		return $types;
	}
	if ( isset( $args['_builtin'] ) && false === $args['_builtin'] ) {
		$names = array();
		foreach ( $GLOBALS['case']['cpts'] ?? array() as $cpt ) {
			$names[ $cpt ] = $cpt;
		}
		return $names;
	}
	return array();
}
function get_taxonomies( $args = array(), $output = 'names' ) {
	return array();
}
function is_post_type_hierarchical( $type ) {
	return false;
}
function wp_is_random_content_redirect_enabled() {
	return true;
}
function get_locale() {
	return 'en_US';
}
function switch_to_locale( $locale ) {
	return false;
}
function restore_previous_locale() {
	return false;
}
function _x( $text, $context ) {
	return $text;
}
function apply_filters( $hook, $value ) {
	return $value;
}
function apply_filters_deprecated( $hook, $args ) {
	return $args[0];
}
function do_action_ref_array( $hook, $args ) {
}
function did_action( $hook ) {
	return 1;
}
function trailingslashit( $value ) {
	return rtrim( $value, '/\\' ) . '/';
}
function absint( $maybeint ) {
	return abs( (int) $maybeint );
}
function esc_attr( $text ) {
	return htmlspecialchars( $text, ENT_QUOTES, 'UTF-8', false );
}
function wp_parse_args( $args, $defaults ) {
	return array_merge( $defaults, $args );
}

#[AllowDynamicProperties]
final class WP_Post {
	public function __construct( array $row ) {
		foreach ( array( 'ID', 'post_name', 'post_type', 'post_status', 'post_date', 'post_content', 'post_parent' ) as $i => $field ) {
			$this->$field = $row[ $i ];
		}
	}
}

function post_row( $id ) {
	foreach ( $GLOBALS['case']['posts'] as $row ) {
		if ( $row[0] === $id ) {
			return $row;
		}
	}
	return null;
}

function post_ref( $post ) {
	return $post instanceof WP_Post ? array(
		'id'        => $post->ID,
		'status'    => $post->post_status,
		'post_type' => $post->post_type,
		'name'      => $post->post_name,
		'date'      => $post->post_date,
		'content'   => $post->post_content,
	) : null;
}

/** get_page_by_path()'s matching over the post table: the post whose ancestry spells the path, the type first. */
function find_by_path( $page_path, $post_type ) {
	$parts    = explode( '/', trim( str_replace( '%2F', '/', rawurlencode( urldecode( $page_path ) ) ), '/' ) );
	$revparts = array_reverse( $parts );
	$found    = null;
	foreach ( $GLOBALS['case']['posts'] as $row ) {
		if ( $row[1] !== $revparts[0] || ! in_array( $row[2], array( $post_type, 'attachment' ), true ) ) {
			continue;
		}
		$count = 0;
		$p     = $row;
		while ( 0 !== $p[6] && null !== post_row( $p[6] ) ) {
			++$count;
			$parent = post_row( $p[6] );
			if ( ! isset( $revparts[ $count ] ) || $parent[1] !== $revparts[ $count ] ) {
				break;
			}
			$p = $parent;
		}
		if ( 0 === $p[6] && count( $revparts ) === $count + 1 && $p[1] === $revparts[ $count ] ) {
			if ( $row[2] === $post_type ) {
				return new WP_Post( $row );
			}
			$found = $found ?? new WP_Post( $row );
		}
	}
	return $found;
}

function get_page_by_path( $page_path, $output = OBJECT, $post_type = 'page' ) {
	$found = find_by_path( $page_path, $post_type );
	logged( 'get_page_by_path', array( $page_path, $post_type ), post_ref( $found ) );
	return $found;
}

function get_post_status_object( $status ) {
	$flags = $GLOBALS['case']['statuses'][ $status ] ?? null;
	logged( 'get_post_status_object', array( $status ), $flags );
	return null === $flags ? null : (object) $flags;
}

function get_post( $id ) {
	$row  = post_row( (int) $id );
	$post = null === $row ? null : new WP_Post( $row );
	logged( 'get_post', array( (int) $id ), null !== $post );
	return $post;
}

#[AllowDynamicProperties]
final class WP_Query {
	public $posts       = array();
	public $post        = null;
	public $is_singular = false;

	public function __construct( $query ) {
		$found = $this->resolve( $query );
		if ( null !== $found ) {
			$this->post        = new WP_Post( $found );
			$this->posts       = array( $this->post );
			$this->is_singular = true;
		}
		logged( 'WP_Query', array( pairs( $query ) ), null === $found ? 0 : $found[0] );
	}

	private function resolve( array $q ) {
		foreach ( array( 'p', 'page_id', 'attachment_id' ) as $id ) {
			if ( ! empty( $q[ $id ] ) ) {
				return post_row( (int) $q[ $id ] );
			}
		}
		if ( isset( $q['pagename'] ) && '' !== $q['pagename'] ) {
			$page = find_by_path( $q['pagename'], 'page' );
			return $page ? post_row( $page->ID ) : null;
		}
		if ( isset( $q['attachment'] ) && '' !== $q['attachment'] ) {
			return $this->by_name( $q['attachment'], 'attachment', $q );
		}
		if ( isset( $q['name'] ) && '' !== $q['name'] ) {
			return $this->by_name( $q['name'], $q['post_type'] ?? 'post', $q );
		}
		return null;
	}

	private function by_name( $name, $type, array $q ) {
		foreach ( $GLOBALS['case']['posts'] as $row ) {
			if ( $row[1] !== $name || $row[2] !== $type || ( 'attachment' !== $type && 'publish' !== $row[3] ) ) {
				continue;
			}
			$date = array_map( 'intval', explode( '-', substr( $row[4], 0, 10 ) ) );
			if ( ( isset( $q['year'] ) && (int) $q['year'] !== $date[0] )
				|| ( isset( $q['monthnum'] ) && (int) $q['monthnum'] !== $date[1] )
				|| ( isset( $q['day'] ) && (int) $q['day'] !== $date[2] ) ) {
				continue;
			}
			return $row;
		}
		return null;
	}
}

require "$root/wp-includes/class-wp-rewrite.php";
require "$root/wp-includes/class-wp-matchesmapregex.php";
require "$root/wp-includes/class-wp.php";
require "$root/wp-includes/rewrite.php";

/** Post statuses as register_post_status() leaves them for the flags rewriting reads. */
$statuses = array(
	'publish' => array( 'public' => true, 'protected' => false, 'private' => false, 'exclude_from_search' => false ),
	'draft'   => array( 'public' => false, 'protected' => true, 'private' => false, 'exclude_from_search' => false ),
	'private' => array( 'public' => false, 'protected' => false, 'private' => true, 'exclude_from_search' => false ),
	'trash'   => array( 'public' => false, 'protected' => false, 'private' => false, 'exclude_from_search' => true ),
	'inherit' => array( 'public' => false, 'protected' => false, 'private' => false, 'exclude_from_search' => false ),
);

/** The built-in post types' query variables, as create_initial_post_types() registers them. */
$builtin = array(
	array( 'post', false ),
	array( 'page', false ),
	array( 'attachment', 'attachment' ),
	array( 'revision', false ),
	array( 'nav_menu_item', false ),
	array( 'wp_block', false ),
);

$date = '/%year%/%monthnum%/%day%/%postname%/';

/** Rows: ID, post_name, post_type, post_status, post_date, post_content, post_parent. */
$posts = array(
	array( 1, 'hello-world', 'post', 'publish', '2015-01-02 10:00:00', 'Hello', 0 ),
	array( 2, 'sample-page', 'page', 'publish', '2015-01-03 10:00:00', 'Sample', 0 ),
	array( 3, 'parent', 'page', 'publish', '2015-01-04 10:00:00', '', 0 ),
	array( 4, 'child', 'page', 'publish', '2015-01-04 10:00:00', '', 3 ),
	array( 5, 'child2', 'page', 'publish', '2015-01-04 10:00:00', '', 3 ),
	array( 6, 'grandchild', 'page', 'publish', '2015-01-04 10:00:00', '', 4 ),
	array( 7, 'grandchild', 'page', 'publish', '2015-01-04 10:00:00', '', 5 ),
	array( 8, 'photo', 'attachment', 'inherit', '2015-01-02 10:00:00', '', 1 ),
	array( 9, 'drafted', 'page', 'draft', '2015-01-05 10:00:00', '', 0 ),
	array( 10, 'binned', 'page', 'trash', '2015-01-05 10:00:00', '', 0 ),
);

$url_cases = array(
	array( 'name' => 'post_permalink', 'structure' => $date, 'url' => 'http://example.org/2015/01/02/hello-world/' ),
	array( 'name' => 'page_permalink', 'structure' => $date, 'url' => 'http://example.org/sample-page/' ),
	array( 'name' => 'post_https_to_http', 'structure' => $date, 'url' => 'https://example.org/2015/01/02/hello-world/' ),
	array( 'name' => 'page_https_to_http', 'structure' => $date, 'url' => 'https://example.org/sample-page/' ),
	array( 'name' => 'child_page', 'structure' => $date, 'url' => 'http://example.org/parent/child/' ),
	array( 'name' => 'grandchild_1', 'structure' => $date, 'url' => 'http://example.org/parent/child/grandchild/' ),
	array( 'name' => 'grandchild_2', 'structure' => $date, 'url' => 'http://example.org/parent/child2/grandchild/' ),
	array( 'name' => 'only_path', 'structure' => $date, 'url' => '/example/' ),
	array( 'name' => 'attachment', 'structure' => $date, 'url' => 'http://example.org/2015/01/02/hello-world/photo/' ),
	array( 'name' => 'fragment_and_query', 'structure' => $date, 'url' => 'http://example.org/sample-page/?foo=bar#top' ),
	array( 'name' => 'p_zero_falls_through', 'structure' => $date, 'url' => 'http://example.org/sample-page/?p=0' ),
	array( 'name' => 'page_id_param', 'structure' => $date, 'url' => 'http://example.org/anything/?page_id=2' ),
	array( 'name' => 'attachment_id_param', 'structure' => $date, 'url' => 'http://example.org/?attachment_id=8' ),
	array( 'name' => 'index_php_stripped', 'structure' => $date, 'url' => 'http://example.org/index.php/sample-page/' ),
	array( 'name' => 'missing_post', 'structure' => $date, 'url' => 'http://example.org/2015/01/02/nothing-here/' ),
	array( 'name' => 'date_archive', 'structure' => $date, 'url' => 'http://example.org/2015/01/' ),
	array( 'name' => 'home_itself', 'structure' => $date, 'url' => 'http://example.org' ),
	array( 'name' => 'host_mismatch', 'structure' => $date, 'url' => 'http://some-other-domain.com/2015/01/02/hello-world/' ),
	array( 'name' => 'www_added', 'structure' => $date, 'home' => 'http://www.example.org', 'url' => 'http://example.org/sample-page/' ),
	array( 'name' => 'www_stripped', 'structure' => $date, 'url' => 'http://www.example.org/sample-page/' ),
	array( 'name' => 'index_permalinks', 'structure' => '/index.php/%postname%/', 'url' => 'http://example.org/index.php/hello-world/' ),
	array( 'name' => 'plain_p_param', 'structure' => '', 'url' => 'http://example.org/?p=5' ),
	array( 'name' => 'plain_no_rules', 'structure' => '', 'url' => 'http://example.org/hello-world/' ),
	array( 'name' => 'verbose_page', 'structure' => '/%postname%/', 'url' => 'http://example.org/sample-page/' ),
	array( 'name' => 'verbose_post', 'structure' => '/%postname%/', 'url' => 'http://example.org/hello-world/' ),
	array( 'name' => 'verbose_missing_page', 'structure' => '/%postname%/', 'url' => 'http://example.org/no-such-page/' ),
	array( 'name' => 'verbose_draft_page', 'structure' => '/%postname%/', 'url' => 'http://example.org/drafted/' ),
	array( 'name' => 'verbose_trashed_page', 'structure' => '/%postname%/', 'url' => 'http://example.org/binned/' ),
	array( 'name' => 'verbose_unknown_status', 'structure' => '/%postname%/', 'url' => 'http://example.org/odd/', 'posts' => array( array( 11, 'odd', 'page', 'odd-status', '2015-01-05 10:00:00', '', 0 ) ) ),
	array( 'name' => 'verbose_child_page', 'structure' => '/%postname%/', 'url' => 'http://example.org/parent/child2/' ),
	array(
		'name'      => 'trashed_page_clash',
		'structure' => '/%postname%/',
		'url'       => 'http://example.org/clash/',
		'posts'     => array(
			array( 20, 'clash__trashed', 'page', 'trash', '2015-01-05 10:00:00', '', 0 ),
			array( 21, 'clash', 'post', 'publish', '2015-01-05 10:00:00', '', 0 ),
		),
	),
	array( 'name' => 'custom_post_type', 'structure' => $date, 'cpt' => 'url_to_postid', 'url' => 'http://example.org/url_to_postid/cpt-post/', 'posts' => array( array( 30, 'cpt-post', 'url_to_postid', 'publish', '2015-01-05 10:00:00', '', 0 ) ) ),
	array(
		'name'      => 'non_public_query_var_dropped',
		'structure' => $date,
		'top'       => array( array( 'secret/([^/]+)/?$', 'index.php?secretvar=$matches[1]&p=2' ) ),
		'url'       => 'http://example.org/secret/value/',
	),
	array(
		'name'      => 'nested_query_var',
		'structure' => $date,
		'top'       => array( array( 'nested/([^/]+)/?$', 'index.php?name[a]=$matches[1]&cat[]=4' ) ),
		'url'       => 'http://example.org/nested/value/',
	),
	array(
		'name'      => 'quote_in_capture',
		'structure' => $date,
		'url'       => "http://example.org/2015/01/02/o'brien/",
		'posts'     => array( array( 40, "o'brien", 'post', 'publish', '2015-01-02 10:00:00', '', 0 ) ),
	),
	array( 'name' => 'front_page_posts', 'structure' => $date, 'url' => 'http://example.org/', 'options' => array( 'show_on_front' => 'posts', 'page_on_front' => '2' ) ),
	array( 'name' => 'front_page_http', 'structure' => $date, 'url' => 'http://example.org', 'options' => array( 'show_on_front' => 'page', 'page_on_front' => '2' ) ),
	array( 'name' => 'front_page_https', 'structure' => $date, 'url' => 'https://example.org', 'options' => array( 'show_on_front' => 'page', 'page_on_front' => '2' ) ),
	array( 'name' => 'front_page_www', 'structure' => $date, 'url' => 'http://www.example.org', 'options' => array( 'show_on_front' => 'page', 'page_on_front' => '2' ) ),
	array( 'name' => 'front_page_fragment', 'structure' => $date, 'url' => 'http://example.org#random', 'options' => array( 'show_on_front' => 'page', 'page_on_front' => '2' ) ),
	array( 'name' => 'front_page_query', 'structure' => $date, 'url' => 'http://example.org?random', 'options' => array( 'show_on_front' => 'page', 'page_on_front' => '2' ) ),
	array( 'name' => 'front_page_missing', 'structure' => $date, 'url' => 'http://example.org/', 'options' => array( 'show_on_front' => 'page', 'page_on_front' => '99' ) ),
	array( 'name' => 'numeric_year_slug', 'structure' => '/%postname%/', 'url' => 'http://example.org/2015/', 'posts' => array( array( 50, '2015', 'post', 'publish', '2015-02-01 01:00:00', 'content', 0 ) ) ),
	array( 'name' => 'numeric_month_slug', 'structure' => '/%year%/%postname%/', 'url' => 'http://example.org/2015/02/', 'posts' => array( array( 51, '02', 'post', 'publish', '2015-02-01 01:00:00', 'content', 0 ) ) ),
	array( 'name' => 'numeric_month_slug_no_zero', 'structure' => '/%year%/%postname%/', 'url' => 'http://example.org/2015/2/', 'posts' => array( array( 52, '2', 'post', 'publish', '2015-02-01 01:00:00', 'content', 0 ) ) ),
	array( 'name' => 'numeric_day_slug', 'structure' => '/%year%/%monthnum%/%postname%/', 'url' => 'http://example.org/2015/02/01/', 'posts' => array( array( 53, '01', 'post', 'publish', '2015-02-01 01:00:00', 'content', 0 ) ) ),
	array( 'name' => 'numeric_month_wrong_year', 'structure' => '/%year%/%postname%/', 'url' => 'http://example.org/2015/02/', 'posts' => array( array( 54, '02', 'post', 'publish', '2013-02-01 01:00:00', 'content', 0 ) ) ),
	array( 'name' => 'numeric_valid_pagination', 'structure' => '/%year%/%postname%/', 'url' => 'http://example.org/2015/02/1/', 'posts' => array( array( 55, '02', 'post', 'publish', '2015-02-01 01:00:00', 'Page 0<!--nextpage-->Page 1<!--nextpage-->Page 2<!--nextpage-->Page 3', 0 ) ) ),
	array( 'name' => 'numeric_too_high_pagination', 'structure' => '/%year%/%postname%/', 'url' => 'http://example.org/2015/02/5/', 'posts' => array( array( 56, '02', 'post', 'publish', '2015-02-05 01:00:00', 'Page 0<!--nextpage-->Page 1<!--nextpage-->Page 2<!--nextpage-->Page 3', 0 ) ) ),
	array( 'name' => 'home_path_page', 'structure' => $date, 'home' => 'http://example.org/example', 'url' => 'http://example.org/example/examp/', 'posts' => array( array( 60, 'examp', 'page', 'publish', '2015-01-05 10:00:00', '', 0 ) ) ),
	array( 'name' => 'home_path_no_slash', 'structure' => $date, 'home' => 'http://example.org/example', 'url' => 'http://example.org/example/examp', 'posts' => array( array( 60, 'examp', 'page', 'publish', '2015-01-05 10:00:00', '', 0 ) ) ),
	array( 'name' => 'home_path_relative', 'structure' => $date, 'home' => 'http://example.org/example', 'url' => '/example/examp/', 'posts' => array( array( 60, 'examp', 'page', 'publish', '2015-01-05 10:00:00', '', 0 ) ) ),
	array( 'name' => 'home_path_relative_no_slash', 'structure' => $date, 'home' => 'http://example.org/example', 'url' => '/example/examp', 'posts' => array( array( 60, 'examp', 'page', 'publish', '2015-01-05 10:00:00', '', 0 ) ) ),
	array( 'name' => 'home_path_partial', 'structure' => $date, 'home' => 'http://example.org/example', 'url' => 'http://example.org/example/ex', 'posts' => array( array( 60, 'examp', 'page', 'publish', '2015-01-05 10:00:00', '', 0 ) ) ),
	array( 'name' => 'home_path_other_prefix', 'structure' => $date, 'home' => 'http://example.org/example', 'url' => '/example-page/example/', 'posts' => array( array( 60, 'examp', 'page', 'publish', '2015-01-05 10:00:00', '', 0 ) ) ),
	array( 'name' => 'home_path_dupe', 'structure' => $date, 'home' => 'http://example.org/example', 'url' => '/example/example', 'posts' => array( array( 61, 'example', 'page', 'publish', '2015-01-05 10:00:00', '', 0 ) ) ),
	array( 'name' => 'home_url_collision', 'structure' => $date, 'home' => 'http://example.org/example', 'url' => 'http://example.org/example-collision', 'posts' => array( array( 62, 'collision', 'page', 'publish', '2015-01-05 10:00:00', '', 0 ) ) ),
	array( 'name' => 'regex_in_home_path', 'structure' => $date, 'home' => 'http://example.org/a+b', 'url' => '/a+b/sample-page/' ),
);

foreach ( array( 'example.com', 'www.example.com', 'exwww.ample.com', 'example.cwww.om', 'evil.com', 'example.com.evil.com' ) as $host ) {
	$url_cases[] = array( 'name' => "host_$host", 'structure' => $date, 'home' => 'https://example.com', 'url' => "https://$host/?p=1" );
}

function taxonomies( WP_Rewrite $rewrite ) {
	$rewrite->add_rewrite_tag( '%category%', '(.+?)', 'category_name=' );
	$rewrite->add_rewrite_tag( '%post_tag%', '([^/]+)', 'tag=' );
	$rewrite->add_rewrite_tag( '%post_format%', '([^/]+)', 'post_format=' );
	$rewrite->add_permastruct( 'category', 'category/%category%', array( 'with_front' => true, 'ep_mask' => EP_CATEGORIES ) );
	$rewrite->add_permastruct( 'post_tag', 'tag/%post_tag%', array( 'with_front' => true, 'ep_mask' => EP_TAGS ) );
	$rewrite->add_permastruct( 'post_format', 'type/%post_format%', array( 'with_front' => true ) );
}

$out = array( 'rule_sets' => array(), 'url_to_postid' => array(), 'numeric_slugs' => array() );
foreach ( $url_cases as $case ) {
	$case['home']       = $case['home'] ?? 'http://example.org';
	$case['options']    = array_merge( array( 'permalink_structure' => $case['structure'] ), $case['options'] ?? array() );
	$case['posts']      = array_merge( $posts, $case['posts'] ?? array() );
	$case['statuses']   = $statuses;
	$case['post_types'] = $builtin;
	$case['cpts']       = array();
	$GLOBALS['case']    = $case;
	$GLOBALS['calls']   = null;

	$GLOBALS['wp']         = new WP();
	$GLOBALS['wp_rewrite'] = new WP_Rewrite();
	$rewrite               = $GLOBALS['wp_rewrite'];
	taxonomies( $rewrite );
	if ( isset( $case['cpt'] ) ) {
		$cpt = $case['cpt'];
		$GLOBALS['case']['post_types'][] = array( $cpt, $cpt );
		$GLOBALS['case']['cpts'][]       = $cpt;
		$rewrite->add_rewrite_tag( "%$cpt%", '([^/]+)', "$cpt=" );
		$rewrite->add_permastruct( $cpt, "$cpt/%$cpt%", array( 'with_front' => true, 'ep_mask' => EP_PERMALINK ) );
		$GLOBALS['wp']->add_query_var( $cpt );
	}
	foreach ( $case['top'] ?? array() as $rule ) {
		$rewrite->add_rule( $rule[0], $rule[1], 'top' );
	}
	$rewrite->matches = 'matches';
	$rules            = $rewrite->rewrite_rules();
	$GLOBALS['case']['options']['rewrite_rules'] = $rules;
	$rewrite->init();

	$GLOBALS['calls'] = array();
	$result           = url_to_postid( $case['url'] );
	$recorded         = $GLOBALS['calls'];
	$GLOBALS['calls'] = null;

	$rule_pairs = array();
	foreach ( $rules as $regex => $query ) {
		$rule_pairs[] = array( (string) $regex, $query );
	}
	$rule_set = array_search( $rule_pairs, $out['rule_sets'], true );
	if ( false === $rule_set ) {
		$rule_set                      = count( $out['rule_sets'] );
		$out['rule_sets'][ $rule_set ] = $rule_pairs;
	}
	$out['url_to_postid'][] = array(
		'name'              => $case['name'],
		'home'              => $case['home'],
		'options'           => (object) array_diff_key( $case['options'], array( 'rewrite_rules' => true ) ),
		'rule_set'          => $rule_set,
		'public_query_vars' => $GLOBALS['wp']->public_query_vars,
		'url'               => $case['url'],
		'result'            => $result,
		'calls'             => $recorded,
	);
}

$numeric = array(
	array( 'name' => 'missing_year', 'structure' => '/%postname%/', 'vars' => array( 'monthnum' => 1, 'day' => 15 ) ),
	array( 'name' => 'month_only', 'structure' => '/%postname%/', 'vars' => array( 'monthnum' => 1 ) ),
	array( 'name' => 'year_missing_month', 'structure' => '/%year%/%postname%/', 'vars' => array( 'year' => 2020, 'day' => 15 ) ),
	array( 'name' => 'no_date_vars', 'structure' => '/%postname%/', 'vars' => array( 'name' => '2015', 'page' => '' ) ),
	array( 'name' => 'no_postname', 'structure' => '/%year%/%post_id%/', 'vars' => array( 'year' => '2015' ) ),
	array( 'name' => 'empty_structure', 'structure' => '', 'vars' => array( 'year' => '2015' ) ),
	array( 'name' => 'year_clash', 'structure' => '/%postname%/', 'vars' => array( 'year' => '2015' ), 'posts' => array( array( 50, '2015', 'post', 'publish', '2015-02-01 01:00:00', 'content', 0 ) ) ),
	array( 'name' => 'year_clash_keeps_others', 'structure' => '/%postname%/', 'vars' => array( 'feed' => 'rss', 'year' => '2015', 'page' => '3', 'cpage' => '2' ), 'posts' => array( array( 50, '2015', 'post', 'publish', '2015-02-01 01:00:00', 'content', 0 ) ) ),
	array( 'name' => 'year_clash_unknown_post', 'structure' => '/%postname%/', 'vars' => array( 'year' => '2016' ), 'posts' => array( array( 50, '2015', 'post', 'publish', '2015-02-01 01:00:00', 'content', 0 ) ) ),
	array( 'name' => 'year_clash_page_candidate_single_page', 'structure' => '/%postname%/', 'vars' => array( 'year' => '2015', 'monthnum' => '2' ), 'posts' => array( array( 50, '2015', 'post', 'publish', '2015-02-01 01:00:00', 'content', 0 ) ) ),
	array( 'name' => 'year_clash_paginated', 'structure' => '/%postname%/', 'vars' => array( 'year' => '2015', 'monthnum' => '2' ), 'posts' => array( array( 50, '2015', 'post', 'publish', '2015-02-01 01:00:00', 'a<!--nextpage-->b<!--nextpage-->c', 0 ) ) ),
	array( 'name' => 'month_clash', 'structure' => '/%year%/%postname%/', 'vars' => array( 'year' => '2015', 'monthnum' => '02' ), 'posts' => array( array( 51, '02', 'post', 'publish', '2015-02-01 01:00:00', 'content', 0 ) ) ),
	array( 'name' => 'month_clash_wrong_year', 'structure' => '/%year%/%postname%/', 'vars' => array( 'year' => '2015', 'monthnum' => '02' ), 'posts' => array( array( 51, '02', 'post', 'publish', '2013-02-01 01:00:00', 'content', 0 ) ) ),
	array( 'name' => 'month_clash_int_year', 'structure' => '/%year%/%postname%/', 'vars' => array( 'year' => 2015, 'monthnum' => 2 ), 'posts' => array( array( 52, '2', 'post', 'publish', '2015-02-01 01:00:00', 'content', 0 ) ) ),
	array( 'name' => 'month_clash_valid_page', 'structure' => '/%year%/%postname%/', 'vars' => array( 'year' => '2015', 'monthnum' => '02', 'day' => '1' ), 'posts' => array( array( 55, '02', 'post', 'publish', '2015-02-01 01:00:00', 'Page 0<!--nextpage-->Page 1<!--nextpage-->Page 2<!--nextpage-->Page 3', 0 ) ) ),
	array( 'name' => 'month_clash_too_high_page', 'structure' => '/%year%/%postname%/', 'vars' => array( 'year' => '2015', 'monthnum' => '02', 'day' => '5' ), 'posts' => array( array( 55, '02', 'post', 'publish', '2015-02-01 01:00:00', 'Page 0<!--nextpage-->Page 1<!--nextpage-->Page 2<!--nextpage-->Page 3', 0 ) ) ),
	array( 'name' => 'month_clash_page_no_pagination', 'structure' => '/%year%/%postname%/', 'vars' => array( 'year' => '2015', 'monthnum' => '02', 'day' => '5' ), 'posts' => array( array( 55, '02', 'post', 'publish', '2015-02-05 01:00:00', 'No pages.', 0 ) ) ),
	array( 'name' => 'month_clash_slashed_page', 'structure' => '/%year%/%postname%/', 'vars' => array( 'year' => '2015', 'monthnum' => '02', 'day' => '/3' ), 'posts' => array( array( 55, '02', 'post', 'publish', '2015-02-01 01:00:00', 'a<!--nextpage-->b<!--nextpage-->c<!--nextpage-->d', 0 ) ) ),
	array( 'name' => 'day_clash', 'structure' => '/%year%/%monthnum%/%postname%/', 'vars' => array( 'year' => '2015', 'monthnum' => '02', 'day' => '01' ), 'posts' => array( array( 53, '01', 'post', 'publish', '2015-02-01 01:00:00', 'content', 0 ) ) ),
	array( 'name' => 'day_clash_wrong_month', 'structure' => '/%year%/%monthnum%/%postname%/', 'vars' => array( 'year' => '2015', 'monthnum' => '01', 'day' => '02' ), 'posts' => array( array( 53, '02', 'post', 'publish', '2015-02-02 01:00:00', 'content', 0 ) ) ),
	array( 'name' => 'day_clash_without_year', 'structure' => '/%year%/%monthnum%/%postname%/', 'vars' => array( 'monthnum' => '02', 'day' => '01' ), 'posts' => array( array( 53, '01', 'post', 'publish', '2014-03-01 01:00:00', 'content', 0 ) ) ),
	array( 'name' => 'leading_numeric_year', 'structure' => '/%year%/%postname%/', 'vars' => array( 'year' => '2015abc', 'monthnum' => '02' ), 'posts' => array( array( 51, '02', 'post', 'publish', '2015-02-01 01:00:00', 'content', 0 ) ) ),
	array( 'name' => 'zero_segment_filtered', 'structure' => '/0/%postname%/', 'vars' => array( 'year' => '2015' ), 'posts' => array( array( 50, '2015', 'post', 'publish', '2015-02-01 01:00:00', 'content', 0 ) ) ),
);

foreach ( $numeric as $case ) {
	$case['options']  = array( 'permalink_structure' => $case['structure'] );
	$case['posts']    = array_merge( $posts, $case['posts'] ?? array() );
	$case['statuses'] = $statuses;
	$GLOBALS['case']  = $case;
	$GLOBALS['calls'] = array();
	$result           = wp_resolve_numeric_slug_conflicts( $case['vars'] );
	$out['numeric_slugs'][] = array(
		'name'      => $case['name'],
		'structure' => $case['structure'],
		'vars'      => pairs( $case['vars'] ),
		'result'    => pairs( $result ),
		'calls'     => $GLOBALS['calls'],
	);
	$GLOBALS['calls'] = null;
}

echo json_encode( $out, JSON_PRETTY_PRINT | JSON_UNESCAPED_SLASHES | JSON_UNESCAPED_UNICODE ), "\n";
