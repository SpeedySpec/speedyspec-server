//! The native taxonomy registry in a worker with no WordPress loaded: a plugin's change to `$wp_taxonomies` seen
//! live, the objects `get_taxonomies()` answers being the registry's own, `get_taxonomy_labels()` changing its
//! argument as WordPress does, the default labels' cache, the class's shape, the initial taxonomies the area
//! registers, and `get_rest_controller()`. PHP boots once per process (`harness = false`); each case is a request.
//!
//! Needs MySQL (`SPEEDYSPEC_TEST_MYSQL_URL`); without it the test reports that it was skipped.

mod support;

/// What WordPress would have declared that the cases use: `WP_Error`, a post type lookup, and a REST controller.
const SETUP: &str = r#"
if (!class_exists('WP_Error')) {
    class WP_Error { public $code; public $message;
        public function __construct($code = '', $message = '') { $this->code = $code; $this->message = $message; }
        public function get_error_code() { return $this->code; } }
    function is_wp_error($thing) { return $thing instanceof WP_Error; }
}
if (!function_exists('get_post_type_object')) {
    function get_post_type_object($post_type) { return in_array($post_type, array('post', 'page'), true) ? (object) array('name' => $post_type) : null; }
}
if (!class_exists('WP_REST_Controller')) {
    class WP_REST_Controller {}
    class Guide_Genre_Controller extends WP_REST_Controller { public $taxonomy; public function __construct($taxonomy) { $this->taxonomy = $taxonomy; } }
}
"#;

fn main() {
    let Some(url) = support::mysql("taxonomy_php") else {
        return;
    };
    let booted = support::boot(&url);
    let php = &booted.php;
    let mut failures = 0;
    let mut yes = |name: &str, code: &str| support::yes(php, SETUP, &mut failures, name, code);

    yes(
        "area_registers_the_initial_taxonomies",
        "return array_keys($GLOBALS['wp_taxonomies']) === array('category', 'post_tag', 'nav_menu', 'link_category', \
         'post_format', 'wp_theme', 'wp_template_part_area', 'wp_pattern_category') \
         && false === get_taxonomy('category')->rewrite && 'category_name' === get_taxonomy('category')->query_var \
         && 'tags' === get_taxonomy('post_tag')->rest_base && has_action('init', 'create_initial_taxonomies') === 0 \
         && has_action('change_locale', 'create_initial_taxonomies') === 10;",
    );
    yes(
        "live_mutation_seen",
        "register_taxonomy('genre', 'post'); \
         $GLOBALS['wp_taxonomies']['genre']->labels->name = 'Kinds'; \
         $GLOBALS['wp_taxonomies']['genre']->object_type[] = 'page'; \
         $GLOBALS['wp_taxonomies']['genre']->publicly_queryable = false; \
         $queryable = get_taxonomies(array('publicly_queryable' => true), 'objects'); \
         return 'Kinds' === get_taxonomy('genre')->labels->name \
             && in_array('genre', get_object_taxonomies('page'), true) \
             && false === is_taxonomy_viewable('genre') \
             && !isset($queryable['genre']) && isset($queryable['category']);",
    );
    yes(
        "objects_are_identical",
        "$all = get_taxonomies(array(), 'objects'); \
         $mine = get_object_taxonomies('post', 'objects'); \
         return $all['category'] === $GLOBALS['wp_taxonomies']['category'] \
             && $mine['post_tag'] === $GLOBALS['wp_taxonomies']['post_tag'] \
             && get_taxonomy('nav_menu') === $GLOBALS['wp_taxonomies']['nav_menu'];",
    );
    yes(
        "get_taxonomy_labels_mutates_its_argument",
        "$tax = (object) array('name' => 'genre', 'labels' => array('name' => 'Genres'), 'hierarchical' => false); \
         $labels = get_taxonomy_labels($tax); \
         return is_object($tax->labels) && 'Genres' === $tax->labels->name && 'Genres' === $tax->labels->singular_name \
             && 'Genres' === $labels->name && 'Genres Archives' === $labels->template_name \
             && 'Search Tags' === $labels->search_items;",
    );
    yes(
        "reset_default_labels_then_change_locale_rebuilds",
        "$GLOBALS['wp_taxonomies']['category']->labels->name = 'Topics'; \
         WP_Taxonomy::reset_default_labels(); \
         do_action('change_locale', 'en_US'); \
         return 'Categories' === get_taxonomy('category')->labels->name;",
    );
    yes(
        "class_is_final_with_wordpress_properties",
        "$class = new ReflectionClass('WP_Taxonomy'); \
         $expected = array('name', 'label', 'labels', 'description', 'public', 'publicly_queryable', 'hierarchical', \
             'show_ui', 'show_in_menu', 'show_in_nav_menus', 'show_tagcloud', 'show_in_quick_edit', \
             'show_admin_column', 'meta_box_cb', 'meta_box_sanitize_cb', 'object_type', 'cap', 'rewrite', \
             'query_var', 'update_count_callback', 'show_in_rest', 'rest_base', 'rest_namespace', \
             'rest_controller_class', 'rest_controller', 'default_term', 'sort', 'args', '_builtin'); \
         $defaults = get_class_vars('WP_Taxonomy'); \
         return $class->isFinal() && array_keys($defaults) === $expected && '' === $defaults['description'] \
             && true === $defaults['public'] && false === $defaults['hierarchical'] && null === $defaults['cap'] \
             && $class->hasProperty('default_labels') && $class->getProperty('default_labels')->isStatic() \
             && $class->getProperty('default_labels')->isProtected() \
             && !empty($class->getAttributes('AllowDynamicProperties'));",
    );
    yes(
        "get_rest_controller_caches",
        "register_taxonomy('genre', 'post', array('show_in_rest' => true, 'rest_controller_class' => 'Guide_Genre_Controller')); \
         register_taxonomy('hidden', 'post'); \
         $genre = get_taxonomy('genre'); \
         $controller = $genre->get_rest_controller(); \
         return $controller instanceof Guide_Genre_Controller && $controller === $genre->get_rest_controller() \
             && 'genre' === $controller->taxonomy && null === get_taxonomy('hidden')->get_rest_controller() \
             && 'wp/v2' === $genre->rest_namespace;",
    );
    yes(
        "errors_are_wp_errors",
        "$short = register_taxonomy('', 'post'); $long = register_taxonomy(str_repeat('a', 33), 'post'); \
         $missing = unregister_taxonomy('nope'); $builtin = unregister_taxonomy('category'); \
         return 'taxonomy_length_invalid' === $short->get_error_code() && 'taxonomy_length_invalid' === $long->get_error_code() \
             && 'invalid_taxonomy' === $missing->get_error_code() && 'invalid_taxonomy' === $builtin->get_error_code() \
             && 'Unregistering a built-in taxonomy is not allowed.' === $builtin->message && taxonomy_exists('category');",
    );
    yes(
        "object_types_change",
        "register_taxonomy('genre', 'post'); \
         $added = register_taxonomy_for_object_type('genre', 'page'); $again = register_taxonomy_for_object_type('genre', 'page'); \
         $unknown = register_taxonomy_for_object_type('genre', 'book'); \
         $removed = unregister_taxonomy_for_object_type('genre', 'post'); $gone = unregister_taxonomy_for_object_type('genre', 'post'); \
         return $added && $again && !$unknown && $removed && !$gone \
             && array(1 => 'page') === get_taxonomy('genre')->object_type;",
    );
    yes(
        "unregister_without_wp_fails_as_wordpress_does",
        "register_taxonomy('genre', 'post'); \
         try { unregister_taxonomy('genre'); } catch (Error $e) { \
             return 'Call to a member function remove_query_var() on null' === $e->getMessage() && taxonomy_exists('genre'); } \
         return false;",
    );
    yes(
        "unregister_removes",
        "$GLOBALS['wp'] = new class { public $removed = array(); public $added = array(); \
             public function add_query_var($qv) { $this->added[] = $qv; } \
             public function remove_query_var($qv) { $this->removed[] = $qv; } }; \
         register_taxonomy('genre', 'post'); \
         return true === unregister_taxonomy('genre') && !taxonomy_exists('genre') && false === get_taxonomy('genre') \
             && array('genre') === $GLOBALS['wp']->added && array('genre') === $GLOBALS['wp']->removed \
             && !has_filter('wp_ajax_add-genre');",
    );
    support::finish(failures);
}
