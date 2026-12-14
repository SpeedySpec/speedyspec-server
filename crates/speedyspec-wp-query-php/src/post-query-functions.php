/**
 * WordPress 7.2-RC2's `get_posts()` family from post.php (`get_children()`, `get_posts()`, `wp_get_recent_posts()`
 * and `get_pages()`), and its two MIME type helpers (`wp_match_mime_types()` and `wp_post_mime_type_where()`),
 * declared by SpeedySpec's native query area at the start of every request (decision 1): each
 * keeps WordPress's signature and is one line over its native of the same name under `SpeedySpec\WpQuery\Native\`
 * (speedyspec-wp-query-php), whose `WP_Query` runs natively. The prepared release's post.php declares none of them.
 *
 * @package WordPress
 * @subpackage Post
 */

use SpeedySpec\WpQuery\Native as N;

function get_children( $args = '', $output = OBJECT ) {
	return N\get_children( $args, $output );
}

function get_posts( $args = null ) {
	return N\get_posts( $args );
}

function wp_get_recent_posts( $args = array(), $output = ARRAY_A ) {
	return N\wp_get_recent_posts( $args, $output );
}

function get_pages( $args = array() ) {
	return N\get_pages( $args );
}

function wp_match_mime_types( $wildcard_mime_types, $real_mime_types ) {
	return N\wp_match_mime_types( $wildcard_mime_types, $real_mime_types );
}

function wp_post_mime_type_where( $post_mime_types, $table_alias = '' ) {
	return N\wp_post_mime_type_where( $post_mime_types, $table_alias );
}
