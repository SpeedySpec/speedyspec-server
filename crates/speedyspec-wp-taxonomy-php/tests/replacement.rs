//! A PHP implementation bound at a taxonomy port's key (the contracts' keys) is the port the natives reach, for its
//! request: the registry source, the rewrite calls and the default terms. PHP boots once per process.
//!
//! Needs MySQL (`SPEEDYSPEC_TEST_MYSQL_URL`); without it the test reports that it was skipped.

mod support;

const SETUP: &str = r#"
if (!function_exists('get_post_type_object')) {
    function get_post_type_object($post_type) { return 'post' === $post_type ? (object) array() : null; }
}
final class Guide_One_Taxonomy implements SpeedySpec\WpTaxonomy\Taxonomies {
    private function one() { return (object) array('name' => 'only', 'public' => true, 'hierarchical' => true, 'object_type' => array('book')); }
    public function taxonomy($name) { return 'only' === $name ? $this->one() : null; }
    public function taxonomies() { return array('only' => $this->one()); }
}
final class Guide_Recorded_Rewrite implements SpeedySpec\WpTaxonomy\Rewrite {
    public static $calls = array();
    public function add_query_var($query_var) { self::$calls[] = array('qv', $query_var); }
    public function remove_query_var($query_var) { self::$calls[] = array('-qv', $query_var); }
    public function add_rewrite_tag($tag, $regex, $query) { self::$calls[] = array('tag', $tag, $regex, $query); }
    public function add_permastruct($name, $structure, $args) { self::$calls[] = array('struct', $name, $structure); }
    public function remove_rewrite_tag($tag) { self::$calls[] = array('-tag', $tag); }
    public function remove_permastruct($name) { self::$calls[] = array('-struct', $name); }
    public function using_index_permalinks() { return false; }
}
final class Guide_Admin implements SpeedySpec\WpTaxonomy\RequestContext {
    public function is_admin() { return true; }
}
final class Guide_Default_Terms implements SpeedySpec\WpTaxonomy\DefaultTerms {
    public static $asked = array();
    public function term_exists($name, $taxonomy) { self::$asked[] = array($name, $taxonomy); return 7; }
    public function insert_term($name, $taxonomy, $slug, $description) { return null; }
}
"#;

fn main() {
    let Some(url) = support::mysql("taxonomy_replacement") else {
        return;
    };
    let booted = support::boot(&url);
    let php = &booted.php;
    let mut failures = 0;
    let mut yes = |name: &str, code: &str| support::yes(php, SETUP, &mut failures, name, code);

    yes(
        "bound_registry_source_is_read",
        "SpeedySpec\\Container\\Container::getInstance()->bind('SpeedySpec\\WpTaxonomy\\Taxonomies', fn () => new Guide_One_Taxonomy(), true); \
         return taxonomy_exists('only') && !taxonomy_exists('category') \
             && array('only' => 'only') === get_taxonomies() \
             && array('only') === get_object_taxonomies('book') && true === is_taxonomy_hierarchical('only') \
             && false === get_taxonomy('only') && array() === get_taxonomies(array(), 'objects') && null === error_get_last();",
    );
    yes(
        "bound_rewrite_gets_the_rules",
        "$c = SpeedySpec\\Container\\Container::getInstance(); \
         $c->bind('SpeedySpec\\WpTaxonomy\\Rewrite', fn () => new Guide_Recorded_Rewrite(), true); \
         $c->bind('SpeedySpec\\WpTaxonomy\\RequestContext', fn () => new Guide_Admin(), true); \
         register_taxonomy('genre', 'post'); unregister_taxonomy('genre'); \
         return array(array('qv', 'genre'), array('tag', '%genre%', '([^/]+)', 'genre='), \
             array('struct', 'genre', 'genre/%genre%'), array('-qv', 'genre'), array('-tag', '%genre%'), \
             array('-struct', 'genre')) === Guide_Recorded_Rewrite::$calls;",
    );
    // The default-term option itself is pinned by compat/taxonomy-registry's default-term scenario, with WordPress
    // loaded; this worker has no options table, so only the port's call is checked here.
    yes(
        "bound_default_terms_are_asked",
        "SpeedySpec\\Container\\Container::getInstance()->bind('SpeedySpec\\WpTaxonomy\\DefaultTerms', fn () => new Guide_Default_Terms(), true); \
         register_taxonomy('genre', 'post', array('default_term' => 'Fiction')); \
         register_taxonomy('plain', 'post'); \
         return array(array('Fiction', 'genre')) === Guide_Default_Terms::$asked;",
    );
    yes(
        "binding_ends_with_the_request",
        "return taxonomy_exists('category') && !taxonomy_exists('only');",
    );
    support::finish(failures);
}
