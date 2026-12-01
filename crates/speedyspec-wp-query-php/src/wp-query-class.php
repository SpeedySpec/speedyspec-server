/**
 * WordPress 7.2-RC2's `WP_Query` (wp-includes/class-wp-query.php), declared by SpeedySpec's native query area at the
 * start of every request.
 *
 * The properties are WordPress's own, verbatim: names, visibility, types, defaults and `#[AllowDynamicProperties]`.
 * Every method keeps WordPress's signature (by-reference parameters, defaults and return types) and is one line over
 * its native under `SpeedySpec\WpQuery\Native\` (speedyspec-wp-query-php), given `$this` first, except:
 *
 * - the 18 conditionals that only read a flag keep WordPress's own one-line bodies (decision 2): a native would map
 *   the object to read one property;
 * - `parse_tax_query()`, `parse_search()` and `parse_search_order()` take `&$query_vars`: a native cannot take a
 *   reference, so each hands its native a by-reference accessor of the caller's variable (decision 3).
 *
 * Each native reads the properties its body needs, runs WordPress's method body in Rust (an exact `WP_Query`) or
 * through `$this` (a subclass, whose overrides of the `$this->` steps run where WordPress runs them), and writes
 * back what changed.
 *
 * @package WordPress
 * @subpackage Query
 */

use SpeedySpec\WpQuery\Native as N;

/**
 * The WordPress Query class.
 *
 * @link https://developer.wordpress.org/reference/classes/wp_query/
 *
 * @since 1.5.0
 * @since 4.5.0 Removed the `$comments_popup` property.
 *
 * @phpstan-property-read bool                                      $query_vars_changed
 * @phpstan-property-read false|(lowercase-string&non-falsy-string) $query_vars_hash
 * @phpstan-method void init_query_flags()
 */
#[AllowDynamicProperties]
class WP_Query {

	/**
	 * Query vars set by the user.
	 *
	 * @since 1.5.0
	 * @var ?array
	 */
	public $query;

	/**
	 * Query vars, after parsing.
	 *
	 * @since 1.5.0
	 * @var array
	 */
	public $query_vars = array();

	/**
	 * Taxonomy query, as passed to get_tax_sql().
	 *
	 * @since 3.1.0
	 * @var WP_Tax_Query|null A taxonomy query instance.
	 */
	public $tax_query;

	/**
	 * Metadata query container.
	 *
	 * @since 3.2.0
	 * @var WP_Meta_Query A meta query instance.
	 */
	public $meta_query = false;

	/**
	 * Date query container.
	 *
	 * @since 3.7.0
	 * @var WP_Date_Query A date query instance.
	 */
	public $date_query = false;

	/**
	 * Holds the data for a single object that is queried.
	 *
	 * Holds the contents of a post, page, category, attachment.
	 *
	 * @since 1.5.0
	 * @var WP_Term|WP_Post_Type|WP_Post|WP_User|null
	 */
	public $queried_object;

	/**
	 * The ID of the queried object.
	 *
	 * @since 1.5.0
	 * @var ?int
	 */
	public $queried_object_id;

	/**
	 * SQL for the database query.
	 *
	 * @since 2.0.1
	 * @var ?string
	 */
	public $request;

	/**
	 * Array of post objects or post IDs.
	 *
	 * @since 1.5.0
	 * @var WP_Post[]|int[]|null
	 */
	public $posts;

	/**
	 * The number of posts for the current query.
	 *
	 * @since 1.5.0
	 * @var int
	 */
	public $post_count = 0;

	/**
	 * Index of the current item in the loop.
	 *
	 * @since 1.5.0
	 * @var int
	 */
	public $current_post = -1;

	/**
	 * Whether the caller is before the loop.
	 *
	 * @since 6.3.0
	 * @var bool
	 */
	public $before_loop = true;

	/**
	 * Whether the loop has started and the caller is in the loop.
	 *
	 * @since 2.0.0
	 * @var bool
	 */
	public $in_the_loop = false;

	/**
	 * The current post.
	 *
	 * This property does not get populated when the `fields` argument is set to
	 * `ids` or `id=>parent`.
	 *
	 * @since 1.5.0
	 * @var WP_Post|null
	 */
	public $post;

	/**
	 * The list of comments for current post.
	 *
	 * @since 2.2.0
	 * @var ?WP_Comment[]
	 */
	public $comments;

	/**
	 * The number of comments for the posts.
	 *
	 * @since 2.2.0
	 * @var int
	 */
	public $comment_count = 0;

	/**
	 * The index of the comment in the comment loop.
	 *
	 * @since 2.2.0
	 * @var int
	 */
	public $current_comment = -1;

	/**
	 * Current comment object.
	 *
	 * @since 2.2.0
	 * @var ?WP_Comment
	 */
	public $comment;

	/**
	 * The number of found posts for the current query.
	 *
	 * If limit clause was not used, equals $post_count.
	 *
	 * @since 2.1.0
	 * @var int
	 * @phpstan-var int<0, max>
	 */
	public $found_posts = 0;

	/**
	 * The number of pages.
	 *
	 * @since 2.1.0
	 * @var int
	 * @phpstan-var int<0, max>
	 */
	public $max_num_pages = 0;

	/**
	 * The number of comment pages.
	 *
	 * @since 2.7.0
	 * @var int
	 */
	public $max_num_comment_pages = 0;

	/**
	 * Signifies whether the current query is for a single post.
	 *
	 * @since 1.5.0
	 * @var bool
	 */
	public $is_single = false;

	/**
	 * Signifies whether the current query is for a preview.
	 *
	 * @since 2.0.0
	 * @var bool
	 */
	public $is_preview = false;

	/**
	 * Signifies whether the current query is for a page.
	 *
	 * @since 1.5.0
	 * @var bool
	 */
	public $is_page = false;

	/**
	 * Signifies whether the current query is for an archive.
	 *
	 * @since 1.5.0
	 * @var bool
	 */
	public $is_archive = false;

	/**
	 * Signifies whether the current query is for a date archive.
	 *
	 * @since 1.5.0
	 * @var bool
	 */
	public $is_date = false;

	/**
	 * Signifies whether the current query is for a year archive.
	 *
	 * @since 1.5.0
	 * @var bool
	 */
	public $is_year = false;

	/**
	 * Signifies whether the current query is for a month archive.
	 *
	 * @since 1.5.0
	 * @var bool
	 */
	public $is_month = false;

	/**
	 * Signifies whether the current query is for a day archive.
	 *
	 * @since 1.5.0
	 * @var bool
	 */
	public $is_day = false;

	/**
	 * Signifies whether the current query is for a specific time.
	 *
	 * @since 1.5.0
	 * @var bool
	 */
	public $is_time = false;

	/**
	 * Signifies whether the current query is for an author archive.
	 *
	 * @since 1.5.0
	 * @var bool
	 */
	public $is_author = false;

	/**
	 * Signifies whether the current query is for a category archive.
	 *
	 * @since 1.5.0
	 * @var bool
	 */
	public $is_category = false;

	/**
	 * Signifies whether the current query is for a tag archive.
	 *
	 * @since 2.3.0
	 * @var bool
	 */
	public $is_tag = false;

	/**
	 * Signifies whether the current query is for a taxonomy archive.
	 *
	 * @since 2.5.0
	 * @var bool
	 */
	public $is_tax = false;

	/**
	 * Signifies whether the current query is for a search.
	 *
	 * @since 1.5.0
	 * @var bool
	 */
	public $is_search = false;

	/**
	 * Signifies whether the current query is for a feed.
	 *
	 * @since 1.5.0
	 * @var bool
	 */
	public $is_feed = false;

	/**
	 * Signifies whether the current query is for a comment feed.
	 *
	 * @since 2.2.0
	 * @var bool
	 */
	public $is_comment_feed = false;

	/**
	 * Signifies whether the current query is for trackback endpoint call.
	 *
	 * @since 1.5.0
	 * @var bool
	 */
	public $is_trackback = false;

	/**
	 * Signifies whether the current query is for the site homepage.
	 *
	 * @since 1.5.0
	 * @var bool
	 */
	public $is_home = false;

	/**
	 * Signifies whether the current query is for the Privacy Policy page.
	 *
	 * @since 5.2.0
	 * @var bool
	 */
	public $is_privacy_policy = false;

	/**
	 * Signifies whether the current query couldn't find anything.
	 *
	 * @since 1.5.0
	 * @var bool
	 */
	public $is_404 = false;

	/**
	 * Signifies whether the current query is for an embed.
	 *
	 * @since 4.4.0
	 * @var bool
	 */
	public $is_embed = false;

	/**
	 * Signifies whether the current query is for a paged result and not for the first page.
	 *
	 * @since 1.5.0
	 * @var bool
	 */
	public $is_paged = false;

	/**
	 * Signifies whether the current query is for an administrative interface page.
	 *
	 * @since 1.5.0
	 * @var bool
	 */
	public $is_admin = false;

	/**
	 * Signifies whether the current query is for an attachment page.
	 *
	 * @since 2.0.0
	 * @var bool
	 */
	public $is_attachment = false;

	/**
	 * Signifies whether the current query is for an existing single post of any post type
	 * (post, attachment, page, custom post types).
	 *
	 * @since 2.1.0
	 * @var bool
	 */
	public $is_singular = false;

	/**
	 * Signifies whether the current query is for the robots.txt file.
	 *
	 * @since 2.1.0
	 * @var bool
	 */
	public $is_robots = false;

	/**
	 * Signifies whether the current query is for the favicon.ico file.
	 *
	 * @since 5.4.0
	 * @var bool
	 */
	public $is_favicon = false;

	/**
	 * Signifies whether the current query is for a sitemap.
	 *
	 * @since 7.1.0
	 */
	public bool $is_sitemap = false;

	/**
	 * Signifies whether the current query is for random content.
	 *
	 * True for a blog home or archive request that includes the `random` query
	 * variable, for example `example.com/random/` or `example.com/random/category/news/`.
	 * Search, feed, trackback, robots.txt, favicon and sitemap requests are never for
	 * random content.
	 *
	 * @since 7.2.0
	 */
	public bool $is_random = false;

	/**
	 * Signifies whether the current query is for the page_for_posts page.
	 *
	 * Basically, the homepage if the option isn't set for the static homepage.
	 *
	 * @since 2.1.0
	 * @var bool
	 */
	public $is_posts_page = false;

	/**
	 * Signifies whether the current query is for a post type archive.
	 *
	 * @since 3.1.0
	 * @var bool
	 */
	public $is_post_type_archive = false;

	/**
	 * Stores the ->query_vars state like md5(serialize( $this->query_vars ) ) so we know
	 * whether we have to re-parse because something has changed
	 *
	 * @since 3.1.0
	 * @var bool|string
	 * @phpstan-var false|(lowercase-string&non-falsy-string)
	 */
	private $query_vars_hash = false;

	/**
	 * Whether query vars have changed since the initial parse_query() call. Used to catch modifications to query vars made
	 * via pre_get_posts hooks.
	 *
	 * @since 3.1.1
	 * @var bool
	 */
	private $query_vars_changed = true;

	/**
	 * Set if post thumbnails are cached
	 *
	 * @since 3.2.0
	 * @var bool
	 */
	public $thumbnails_cached = false;

	/**
	 * Controls whether an attachment query should include filenames or not.
	 *
	 * @since 6.0.3
	 * @var bool
	 */
	protected $allow_query_attachment_by_filename = false;

	/**
	 * Cached list of search stopwords.
	 *
	 * @since 3.7.0
	 * @var ?array
	 */
	private $stopwords;

	private $compat_fields = array( 'query_vars_hash', 'query_vars_changed' );

	private $compat_methods = array( 'init_query_flags', 'parse_tax_query' );

	/**
	 * The cache key generated by the query.
	 *
	 * The cache key is generated by the method ::generate_cache_key() after the
	 * query has been normalized.
	 *
	 * @since 6.8.0
	 * @var string
	 */
	private $query_cache_key = '';

	private function init_query_flags() {
		N\query_init_query_flags( $this );
	}

	public function init() {
		N\query_init( $this );
	}

	public function parse_query_vars() {
		N\query_parse_query_vars( $this );
	}

	public function fill_query_vars( $query_vars ) {
		return N\query_fill_query_vars( $this, $query_vars );
	}

	public function parse_query( $query = '' ) {
		N\query_parse_query( $this, $query );
	}

	public function parse_tax_query( &$query_vars ) {
		N\query_parse_tax_query( $this, $query_vars, static function &( ...$v ) use ( &$query_vars ) { if ( $v ) { $query_vars = $v[0]; } return $query_vars; } );
	}

	protected function parse_search( &$query_vars ) {
		return N\query_parse_search( $this, $query_vars, static function &( ...$v ) use ( &$query_vars ) { if ( $v ) { $query_vars = $v[0]; } return $query_vars; } );
	}

	protected function parse_search_terms( $terms ) {
		return N\query_parse_search_terms( $this, $terms );
	}

	protected function get_search_stopwords() {
		return N\query_get_search_stopwords( $this );
	}

	protected function parse_search_order( &$query_vars ) {
		return N\query_parse_search_order( $this, $query_vars, static function &( ...$v ) use ( &$query_vars ) { if ( $v ) { $query_vars = $v[0]; } return $query_vars; } );
	}

	protected function parse_orderby( $orderby ) {
		return N\query_parse_orderby( $this, $orderby );
	}

	protected function parse_order( $order ) {
		return N\query_parse_order( $this, $order );
	}

	public function set_404() {
		N\query_set_404( $this );
	}

	public function get( $query_var, $default_value = '' ) {
		return N\query_get( $this, $query_var, $default_value );
	}

	public function set( $query_var, $value ) {
		N\query_set( $this, $query_var, $value );
	}

	public function get_posts() {
		return N\query_get_posts( $this );
	}

	private function set_found_posts( $query_vars, $limits ) {
		N\query_set_found_posts( $this, $query_vars, $limits );
	}

	public function next_post() {
		return N\query_next_post( $this );
	}

	public function the_post() {
		N\query_the_post( $this );
	}

	public function have_posts() {
		return N\query_have_posts( $this );
	}

	public function rewind_posts() {
		N\query_rewind_posts( $this );
	}

	public function next_comment() {
		return N\query_next_comment( $this );
	}

	public function the_comment() {
		N\query_the_comment( $this );
	}

	public function have_comments() {
		return N\query_have_comments( $this );
	}

	public function rewind_comments() {
		N\query_rewind_comments( $this );
	}

	public function query( $query ) {
		return N\query_query( $this, $query );
	}

	public function get_queried_object() {
		return N\query_get_queried_object( $this );
	}

	public function get_queried_object_id() {
		return N\query_get_queried_object_id( $this );
	}

	public function __construct( $query = '' ) {
		N\query_construct( $this, $query );
	}

	public function __get( $name ) {
		return N\query_magic_get( $this, $name );
	}

	public function __isset( $name ) {
		return N\query_magic_isset( $this, $name );
	}

	public function __call( $name, $arguments ) {
		return N\query_magic_call( $this, $name, $arguments );
	}

	public function is_archive() {
		return (bool) $this->is_archive;
	}

	public function is_post_type_archive( $post_types = '' ) {
		return N\query_is_post_type_archive( $this, $post_types );
	}

	public function is_attachment( $attachment = '' ) {
		return N\query_is_attachment( $this, $attachment );
	}

	public function is_author( $author = '' ) {
		return N\query_is_author( $this, $author );
	}

	public function is_category( $category = '' ) {
		return N\query_is_category( $this, $category );
	}

	public function is_tag( $tag = '' ) {
		return N\query_is_tag( $this, $tag );
	}

	public function is_tax( $taxonomy = '', $term = '' ) {
		return N\query_is_tax( $this, $taxonomy, $term );
	}

	public function is_comments_popup() {
		return N\query_is_comments_popup( $this );
	}

	public function is_date() {
		return (bool) $this->is_date;
	}

	public function is_day() {
		return (bool) $this->is_day;
	}

	public function is_feed( $feeds = '' ) {
		return N\query_is_feed( $this, $feeds );
	}

	public function is_comment_feed() {
		return (bool) $this->is_comment_feed;
	}

	public function is_front_page() {
		return N\query_is_front_page( $this );
	}

	public function is_home() {
		return (bool) $this->is_home;
	}

	public function is_privacy_policy() {
		return N\query_is_privacy_policy( $this );
	}

	public function is_month() {
		return (bool) $this->is_month;
	}

	public function is_page( $page = '' ) {
		return N\query_is_page( $this, $page );
	}

	public function is_paged() {
		return (bool) $this->is_paged;
	}

	public function is_preview() {
		return (bool) $this->is_preview;
	}

	public function is_robots() {
		return (bool) $this->is_robots;
	}

	public function is_favicon() {
		return (bool) $this->is_favicon;
	}

	public function is_sitemap(): bool {
		return $this->is_sitemap;
	}

	public function is_random(): bool {
		return $this->is_random;
	}

	public function is_search() {
		return (bool) $this->is_search;
	}

	public function is_single( $post = '' ) {
		return N\query_is_single( $this, $post );
	}

	public function is_singular( $post_types = '' ) {
		return N\query_is_singular( $this, $post_types );
	}

	public function is_time() {
		return (bool) $this->is_time;
	}

	public function is_trackback() {
		return (bool) $this->is_trackback;
	}

	public function is_year() {
		return (bool) $this->is_year;
	}

	public function is_404() {
		return (bool) $this->is_404;
	}

	public function is_embed() {
		return (bool) $this->is_embed;
	}

	public function is_main_query() {
		return N\query_is_main_query( $this );
	}

	public function setup_postdata( $post ) {
		return N\query_setup_postdata( $this, $post );
	}

	public function generate_postdata( $post ) {
		return N\query_generate_postdata( $this, $post );
	}

	protected function generate_cache_key( array $args, $sql ) {
		return N\query_generate_cache_key( $this, $args, $sql );
	}

	public function reset_postdata() {
		N\query_reset_postdata( $this );
	}

	public function lazyload_term_meta( $check, $term_id ) {
		return N\query_lazyload_term_meta( $this, $check, $term_id );
	}

	public function lazyload_comment_meta( $check, $comment_id ) {
		return N\query_lazyload_comment_meta( $this, $check, $comment_id );
	}
}
