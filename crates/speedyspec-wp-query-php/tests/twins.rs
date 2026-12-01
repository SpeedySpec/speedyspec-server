//! The ports to unported code bound to PHP objects: an object implementing `SpeedySpec\WpQuery\Terms`,
//! `SpeedySpec\WpQuery\TaxQuery` or `SpeedySpec\WpQuery\Users`, bound in the container at the port's key, is what
//! the parse and run natives ask, in a bare worker where WordPress's own functions are not declared.
//!
//! - A `Terms` twin answers `get_queried_object()` for `cat=5`, `_make_cat_compat()` included.
//! - With a `TaxQuery` twin too, `parse_query( 'cat=5' )` builds the twin's tax query and is a category archive.
//! - A `Users` twin's logged-in user drops the search's `post_password` clause.
//! - An exception a twin throws reaches the caller as the same object, and the request goes on.
//! - A `Comments` twin answers the home comment feed of the run natives: its objects are `$q->comments`, and their
//!   posts are what the feed's posts query asks for; its exception reaches the caller as the same object.
//!
//! Each case runs in a fresh request. Needs MySQL (`SPEEDYSPEC_TEST_MYSQL_URL`, database `<database>_query_twins`).

mod support;

/// The natives' namespace, the twins and the thrown exception, in each case.
const PRELUDE: &str = r#"
use SpeedySpec\WpQuery\Native as N;
$GLOBALS['speedyspec_thrown'] = new RuntimeException('from a twin');
class Speedyspec_Terms implements SpeedySpec\WpQuery\Terms {
    public $calls = array();
    public $throw = false;
    public function get_term($term, $taxonomy): mixed {
        $this->calls[] = array('get_term', $term, $taxonomy);
        if ($this->throw) { throw $GLOBALS['speedyspec_thrown']; }
        return (object) array('term_id' => '5', 'taxonomy' => $taxonomy, 'slug' => 'twin');
    }
    public function get_term_by($field, $value, $taxonomy): mixed { return false; }
    public function sanitize_term_slug($value, $taxonomy): mixed { return $value; }
    public function make_cat_compat($term): mixed {
        $this->calls[] = array('make_cat_compat', $term->slug);
        $term->cat_ID = $term->term_id;
        return $term;
    }
    public function taxonomies_for_attachments(): mixed { return array(); }
    public function object_taxonomies($object_type): mixed { return array(); }
}
class Speedyspec_Tax_Query_Object {
    public $queries = array();
    public $relation = 'AND';
    public $queried_terms = array();
    public function __construct($tax_query) {
        // As WP_Tax_Query::sanitize_query() fills it, each clause has an operator.
        foreach ($tax_query as $clause) {
            $clause += array('operator' => 'IN');
            $this->queries[] = $clause;
            $this->queried_terms[$clause['taxonomy']] = array('terms' => $clause['terms'], 'field' => $clause['field']);
        }
    }
}
class Speedyspec_Tax_Query implements SpeedySpec\WpQuery\TaxQuery {
    public $built = array();
    public function query_var_taxonomies(): mixed { return array(); }
    public function build($tax_query): mixed {
        $this->built[] = $tax_query;
        return new Speedyspec_Tax_Query_Object($tax_query);
    }
    public function get_sql($tax_query, $primary_table, $primary_id_column): mixed {
        return array('join' => '', 'where' => '');
    }
}
class Speedyspec_Users implements SpeedySpec\WpQuery\Users {
    public function is_user_logged_in(): mixed { return true; }
    public function get_current_user_id(): mixed { return 1; }
    public function current_user_can($capability, $args): mixed { return false; }
    public function get_user_by($field, $value): mixed { return false; }
    public function get_userdata($user_id): mixed { return false; }
}
class Speedyspec_Comments implements SpeedySpec\WpQuery\Comments {
    public $calls = array();
    public $throw = false;
    public function feed_comments($ids): mixed {
        $this->calls[] = $ids;
        if ($this->throw) { throw $GLOBALS['speedyspec_thrown']; }
        return array_map(static fn ($id) => (object) array('comment_ID' => $id, 'comment_post_ID' => '5'), $ids);
    }
}
/** The tables the comment feed reads, with comment 9 on post 5, and the feed's option. */
function speedyspec_comment_tables(): void {
    global $wpdb;
    wp_cache_flush();
    $wpdb->query('DROP TABLE IF EXISTS wp_comments');
    $wpdb->query('DROP TABLE IF EXISTS wp_posts');
    $wpdb->query('CREATE TABLE wp_posts (ID bigint unsigned NOT NULL PRIMARY KEY, post_status varchar(20) NOT NULL, '
        . "post_type varchar(20) NOT NULL, post_name varchar(200) NOT NULL DEFAULT '', post_date datetime NOT NULL)");
    $wpdb->query('CREATE TABLE wp_comments (comment_ID bigint unsigned NOT NULL PRIMARY KEY, '
        . 'comment_post_ID bigint unsigned NOT NULL, comment_approved varchar(20) NOT NULL, '
        . 'comment_type varchar(20) NOT NULL, comment_date_gmt datetime NOT NULL)');
    $wpdb->query("INSERT INTO wp_posts VALUES (5, 'publish', 'post', 'about', '2026-01-01 00:00:00')");
    $wpdb->query("INSERT INTO wp_comments VALUES (9, 5, '1', 'comment', '2026-01-01 00:00:00')");
    // No wp_options and no post statuses in a bare worker: their errors are expected.
    $wpdb->suppress_errors(true);
    add_filter('pre_option_posts_per_rss', 'speedyspec_ten');
}
function speedyspec_ten() { return 10; }
function speedyspec_bind(string $port, object $twin): void {
    SpeedySpec\Container\Container::getInstance()->bind($port, fn () => $twin, true);
}
"#;

fn main() {
    let Some(url) = support::mysql("query_twins") else {
        return;
    };
    let booted = support::boot_stock_class(&url);
    let root = support::prepared_stock();
    let setup = support::bare_code(&root);
    let php = &booted.php;
    let mut failures = 0;
    let mut yes = |name: &str, code: &str| {
        let code = format!("{PRELUDE}\n{code}");
        support::yes(php, &setup, &mut failures, name, &code)
    };

    yes(
        "terms_twin_answers_the_queried_object",
        r#"
        if (function_exists('get_term') || function_exists('_make_cat_compat')) { return 'WordPress is loaded'; }
        $terms = new Speedyspec_Terms();
        speedyspec_bind('SpeedySpec\WpQuery\Terms', $terms);
        $q = new WP_Query();
        $q->query_vars = array('cat' => 5);
        $q->is_category = true;
        $object = N\query_get_queried_object($q);
        return (is_object($object) && 'twin' === $object->slug && '5' === $object->cat_ID
            && $object === $q->queried_object && 5 === $q->queried_object_id
            && 5 === N\query_get_queried_object_id($q)
            && array(array('get_term', 5, 'category'), array('make_cat_compat', 'twin')) === $terms->calls)
            ?: var_export(array($object, $q->queried_object_id, $terms->calls), true);
        "#,
    );

    yes(
        "tax_query_twin_makes_a_category_archive",
        r#"
        if (class_exists('WP_Tax_Query', false)) { return 'WordPress is loaded'; }
        $tax = new Speedyspec_Tax_Query();
        $terms = new Speedyspec_Terms();
        speedyspec_bind('SpeedySpec\WpQuery\TaxQuery', $tax);
        speedyspec_bind('SpeedySpec\WpQuery\Terms', $terms);
        $q = new WP_Query();
        N\query_parse_query($q, array('cat' => '5'));
        $object = N\query_get_queried_object($q);
        return ($q->tax_query instanceof Speedyspec_Tax_Query_Object && 1 === count($tax->built)
            && 'category' === $tax->built[0][0]['taxonomy'] && true === $q->is_category && true === $q->is_archive
            && is_object($object) && 'twin' === $object->slug && 5 === $q->queried_object_id)
            ?: var_export(array($tax->built, $q->tax_query, $q->is_category, $object), true);
        "#,
    );

    yes(
        "users_twin_logs_a_user_in",
        r#"
        $vars = array('s' => 'foo', 'sentence' => '', 'exact' => '', 'search_columns' => array());
        $anonymous = N\query_parse_search(new WP_Query(), $vars, null);
        speedyspec_bind('SpeedySpec\WpQuery\Users', new Speedyspec_Users());
        $logged_in = N\query_parse_search(new WP_Query(), $vars, null);
        return (str_contains($anonymous, "post_password = ''") && !str_contains($logged_in, 'post_password'))
            ?: var_export(array($anonymous, $logged_in), true);
        "#,
    );

    yes(
        "twin_exception_is_the_same_object",
        r#"
        $terms = new Speedyspec_Terms();
        $terms->throw = true;
        speedyspec_bind('SpeedySpec\WpQuery\Terms', $terms);
        $q = new WP_Query();
        $q->query_vars = array('cat' => 5);
        $q->is_category = true;
        try {
            N\query_get_queried_object($q);
            return 'no exception';
        } catch (RuntimeException $e) {
            if ($e !== $GLOBALS['speedyspec_thrown']) { return 'another exception: ' . $e->getMessage(); }
        }
        // Nothing stays kept: the next call asks the twin again and answers.
        $terms->throw = false;
        $r = new WP_Query();
        $r->query_vars = array('cat' => 5);
        $r->is_category = true;
        $object = N\query_get_queried_object($r);
        return (is_object($object) && 'twin' === $object->slug && 3 === count($terms->calls))
            ?: var_export(array($object, $terms->calls), true);
        "#,
    );

    yes(
        "comments_twin_answers_the_comment_feed",
        r#"
        if (function_exists('get_comment') || function_exists('_prime_comment_caches')) { return 'WordPress is loaded'; }
        speedyspec_comment_tables();
        $comments = new Speedyspec_Comments();
        speedyspec_bind('SpeedySpec\WpQuery\Comments', $comments);
        $q = new WP_Query();
        N\query_query($q, array('feed' => 'comments-rss2'));
        return (array(array('9')) === $comments->calls && 1 === count($q->comments)
            && '9' === $q->comments[0]->comment_ID && 1 === $q->comment_count
            && str_contains($q->request, 'AND wp_posts.ID IN (5)'))
            ?: var_export(array($comments->calls, $q->comments, $q->comment_count, $q->request), true);
        "#,
    );

    yes(
        "comments_twin_exception_is_the_same_object",
        r#"
        speedyspec_comment_tables();
        $comments = new Speedyspec_Comments();
        $comments->throw = true;
        speedyspec_bind('SpeedySpec\WpQuery\Comments', $comments);
        try {
            N\query_query(new WP_Query(), array('feed' => 'comments-rss2'));
            return 'no exception';
        } catch (RuntimeException $e) {
            if ($e !== $GLOBALS['speedyspec_thrown']) { return 'another exception: ' . $e->getMessage(); }
        }
        // Nothing stays kept: the next query asks the twin again and answers.
        $comments->throw = false;
        wp_cache_flush();
        $q = new WP_Query();
        N\query_query($q, array('feed' => 'comments-rss2'));
        return (2 === count($comments->calls) && 1 === $q->comment_count)
            ?: var_export(array($comments->calls, $q->comments), true);
        "#,
    );

    support::finish(failures);
}
