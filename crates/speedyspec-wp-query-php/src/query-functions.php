/**
 * WordPress 7.2-RC2's query.php functions (wp-includes/query.php), declared by SpeedySpec's native query area at the
 * start of every request.
 *
 * Each of the 62 keeps WordPress's signature (defaults, the `WP_Query $query` and `array $post_ids` types, and the
 * return types) and is one line over its native of the same name under `SpeedySpec\WpQuery\Native\`
 * (speedyspec-wp-query-php), which reads `$GLOBALS['wp_query']` (or `$GLOBALS['wp_the_query']`) as the function's
 * `global` statement binds it and runs WordPress's body. Two are not a bare call (decision 3):
 * `wp_old_slug_redirect()` and `wp_random_content_redirect()` exit when their native answers that it called
 * `wp_redirect()`, as a native cannot end the request.
 *
 * @package WordPress
 * @subpackage Query
 */

use SpeedySpec\WpQuery\Native as N;

function get_query_var( $query_var, $default_value = '' ) {
	return N\get_query_var( $query_var, $default_value );
}

function get_queried_object() {
	return N\get_queried_object();
}

function get_queried_object_id() {
	return N\get_queried_object_id();
}

function set_query_var( $query_var, $value ) {
	N\set_query_var( $query_var, $value );
}

function query_posts( $query ) {
	return N\query_posts( $query );
}

function wp_reset_query() {
	N\wp_reset_query();
}

function wp_reset_postdata() {
	N\wp_reset_postdata();
}

function is_archive() {
	return N\is_archive();
}

function is_post_type_archive( $post_types = '' ) {
	return N\is_post_type_archive( $post_types );
}

function is_attachment( $attachment = '' ) {
	return N\is_attachment( $attachment );
}

function is_author( $author = '' ) {
	return N\is_author( $author );
}

function is_category( $category = '' ) {
	return N\is_category( $category );
}

function is_tag( $tag = '' ) {
	return N\is_tag( $tag );
}

function is_tax( $taxonomy = '', $term = '' ) {
	return N\is_tax( $taxonomy, $term );
}

function is_date() {
	return N\is_date();
}

function is_day() {
	return N\is_day();
}

function is_feed( $feeds = '' ) {
	return N\is_feed( $feeds );
}

function is_comment_feed() {
	return N\is_comment_feed();
}

function is_front_page() {
	return N\is_front_page();
}

function is_home() {
	return N\is_home();
}

function is_privacy_policy() {
	return N\is_privacy_policy();
}

function is_month() {
	return N\is_month();
}

function is_page( $page = '' ) {
	return N\is_page( $page );
}

function is_paged() {
	return N\is_paged();
}

function is_preview() {
	return N\is_preview();
}

function is_robots() {
	return N\is_robots();
}

function is_favicon() {
	return N\is_favicon();
}

function is_sitemap(): bool {
	return N\is_sitemap();
}

function is_random(): bool {
	return N\is_random();
}

function is_search() {
	return N\is_search();
}

function is_single( $post = '' ) {
	return N\is_single( $post );
}

function is_singular( $post_types = '' ) {
	return N\is_singular( $post_types );
}

function is_time() {
	return N\is_time();
}

function is_trackback() {
	return N\is_trackback();
}

function is_year() {
	return N\is_year();
}

function is_404() {
	return N\is_404();
}

function is_embed() {
	return N\is_embed();
}

function is_main_query() {
	return N\is_main_query();
}

function have_posts() {
	return N\have_posts();
}

function in_the_loop() {
	return N\in_the_loop();
}

function rewind_posts() {
	N\rewind_posts();
}

function the_post() {
	N\the_post();
}

function have_comments() {
	return N\have_comments();
}

function the_comment() {
	N\the_comment();
}

function wp_old_slug_redirect() {
	if ( N\wp_old_slug_redirect() ) {
		exit;
	}
}

function _find_post_by_old_slug( $post_type ) {
	return N\_find_post_by_old_slug( $post_type );
}

function _find_post_by_old_date( $post_type ) {
	return N\_find_post_by_old_date( $post_type );
}

function wp_is_random_content_redirect_enabled(): bool {
	return N\wp_is_random_content_redirect_enabled();
}

function wp_is_random_content_query( WP_Query $query ): bool {
	return N\wp_is_random_content_query( $query );
}

function wp_get_random_content_post_types( WP_Query $query ): array {
	return N\wp_get_random_content_post_types( $query );
}

function wp_random_content_pre_get_posts( $query ): void {
	N\wp_random_content_pre_get_posts( $query );
}

function wp_get_random_content_sample_ids(): array {
	return N\wp_get_random_content_sample_ids();
}

function _wp_random_content_sample_clause( array $post_ids ): string {
	return N\_wp_random_content_sample_clause( $post_ids );
}

function wp_random_content_posts_where( $where, WP_Query $query ): string {
	return N\wp_random_content_posts_where( $where, $query );
}

function wp_random_content_posts_orderby( $orderby, WP_Query $query ): string {
	return N\wp_random_content_posts_orderby( $orderby, $query );
}

function wp_random_content_post_limits( $limits, WP_Query $query ): string {
	return N\wp_random_content_post_limits( $limits, $query );
}

function wp_random_content_posts_fields( $fields, WP_Query $query ): string {
	return N\wp_random_content_posts_fields( $fields, $query );
}

function wp_random_content_posts_pre_query( $posts, WP_Query $query ) {
	return N\wp_random_content_posts_pre_query( $posts, $query );
}

function wp_random_content_redirect(): void {
	if ( N\wp_random_content_redirect() ) {
		exit;
	}
}

function wp_random_content_flush_rewrite_rules_for_post( $post_id, $post = null, $update = false, $post_before = null ): void {
	N\wp_random_content_flush_rewrite_rules_for_post( $post_id, $post, $update, $post_before );
}

function setup_postdata( $post ) {
	return N\setup_postdata( $post );
}

function generate_postdata( $post ) {
	return N\generate_postdata( $post );
}
