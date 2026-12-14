//! `WP_Post_Type`, declared by the area (WordPress 7.2-RC2's class, each method one native call) in place of
//! `class-wp-post-type.php`, which the prepared release stubs:
//!
//! - `wp_post_type_is_declared_natively`: the class comes from the embedded `speedyspec://wp-post-type-class`, final,
//!   with `#[AllowDynamicProperties]` and stock's properties in stock order.
//! - `direct_new_equals_registered`: `new WP_Post_Type( 'book', $args )` has the registered object's properties, but
//!   for the `supports` that `register_post_type()`'s `add_supports()` unsets.
//! - `direct_method_calls`: `add_rewrite_rules()` then `remove_rewrite_rules()` on a directly built type leaves the
//!   rewrite tags, permastructs and top rules as they were, and the permastruct is there in between.
//! - `viewable_filter_decides_the_query_var`: `add_rewrite_rules()` asks `is_post_type_viewable( $this )`, filter
//!   and all, before it reads the permalink structure, and adds no query var when the filter says no.
//! - `rest_controller_is_cached`: a REST controller is built once, of the type's class, and handed back after; a type
//!   not shown in REST has none.
//! - `reset_default_labels_clears`: the default labels are kept in the class's static `$default_labels`, as stock
//!   keeps them, until `reset_default_labels()` empties it.
//!
//! Needs MySQL (`SPEEDYSPEC_TEST_MYSQL_URL`, database `<database>_posts_type_class`).

mod support;

use support::yes;

const PROPERTIES: &str = "['name', 'label', 'labels', 'default_labels', 'description', 'public', 'hierarchical', \
    'exclude_from_search', 'publicly_queryable', 'embeddable', 'randomable', 'show_ui', 'show_in_menu', \
    'show_in_nav_menus', 'show_in_admin_bar', 'menu_position', 'menu_icon', 'capability_type', 'map_meta_cap', \
    'register_meta_box_cb', 'taxonomies', 'has_archive', 'query_var', 'can_export', 'delete_with_user', 'template', \
    'template_lock', '_builtin', '_edit_link', 'cap', 'rewrite', 'supports', 'show_in_rest', 'show_in_abilities', \
    'rest_base', 'rest_namespace', 'rest_controller_class', 'rest_controller', 'revisions_rest_controller_class', \
    'revisions_rest_controller', 'autosave_rest_controller_class', 'autosave_rest_controller', \
    'late_route_registration']";

/// A REST controller class for the test (WordPress's base class loaded, if the setup has not).
const CONTROLLER: &str = r#"
if (!class_exists('WP_REST_Controller', false)) {
    require ABSPATH . WPINC . '/rest-api/endpoints/class-wp-rest-controller.php';
}
if (!class_exists('Speedyspec_Test_Controller', false)) {
    eval('class Speedyspec_Test_Controller extends WP_REST_Controller { public static $made = 0; public $type; public function __construct($type) { self::$made++; $this->type = $type; } }');
}
"#;

fn main() {
    let Some(url) = support::mysql("posts_type_class") else {
        return;
    };
    let (_release, root) = support::prepared_with("posts-type-class", true);
    let (php, _container) = support::boot_with(&url, false, true);
    let setup = support::setup_code(&root);
    let mut ok = true;
    ok &= yes(
        &php,
        &setup,
        "wp_post_type_is_declared_natively",
        &format!(
            r#"$c = new ReflectionClass('WP_Post_Type');
            $names = array_map(fn ($p) => $p->getName(), $c->getProperties());
            return !$c->isInternal() && 'speedyspec://wp-post-type-class' === $c->getFileName() && $c->isFinal()
                && 1 === count($c->getAttributes('AllowDynamicProperties')) && {PROPERTIES} === $names
                ? true : [$c->getFileName(), $names];"#
        ),
    );
    ok &= yes(
        &php,
        &setup,
        "direct_new_equals_registered",
        r#"$args = ['public' => true, 'has_archive' => true, 'supports' => ['title', 'editor'], 'rewrite' => ['slug' => 'books'],
                'labels' => ['name' => 'Books'], 'show_in_rest' => true, 'taxonomies' => ['category']];
            $direct = get_object_vars(new WP_Post_Type('book', $args));
            $registered = get_object_vars(register_post_type('book', $args));
            $supports = $direct['supports'];
            unset($direct['supports']);
            return array_keys($direct) === array_keys($registered) && $direct == $registered
                && ['title', 'editor'] === $supports ? true : [$direct, $registered];"#,
    );
    ok &= yes(
        &php,
        &setup,
        "direct_method_calls",
        r#"global $wp_rewrite, $wp;
            foreach (['WP_Rewrite' => 'class-wp-rewrite.php', 'WP' => 'class-wp.php'] as $class => $file) {
                if (!class_exists($class, false)) { require ABSPATH . WPINC . '/' . $file; }
            }
            if (!function_exists('add_rewrite_tag')) { require ABSPATH . WPINC . '/rewrite.php'; }
            update_option('permalink_structure', '/%postname%/');
            $wp_rewrite = new WP_Rewrite();
            $wp = new WP();
            $before = [$wp_rewrite->extra_permastructs, $wp_rewrite->rewritecode, $wp_rewrite->extra_rules_top];
            $type = new WP_Post_Type('movie', ['public' => true, 'has_archive' => true, 'rewrite' => ['slug' => 'movies']]);
            $type->add_rewrite_rules();
            $during = isset($wp_rewrite->extra_permastructs['movie']) && in_array('%movie%', $wp_rewrite->rewritecode, true)
                && isset($wp_rewrite->extra_rules_top['movies/?$']);
            $type->remove_rewrite_rules();
            $after = [$wp_rewrite->extra_permastructs, $wp_rewrite->rewritecode, $wp_rewrite->extra_rules_top];
            return $during && $before === $after ? true : [$during, $before, $after];"#,
    );
    ok &= yes(
        &php,
        &setup,
        "viewable_filter_decides_the_query_var",
        r#"global $wp_rewrite, $wp;
            foreach (['WP_Rewrite' => 'class-wp-rewrite.php', 'WP' => 'class-wp.php'] as $class => $file) {
                if (!class_exists($class, false)) { require ABSPATH . WPINC . '/' . $file; }
            }
            if (!function_exists('add_rewrite_tag')) { require ABSPATH . WPINC . '/rewrite.php'; }
            update_option('permalink_structure', '/%postname%/');
            $wp_rewrite = new WP_Rewrite();
            $wp = new WP();
            $type = new WP_Post_Type('gizmo', ['public' => true, 'rewrite' => ['slug' => 'gizmos']]);
            $log = [];
            $viewable = function ($is, $object) use (&$log) { $log[] = 'viewable:' . $object->name; return false; };
            $permalinks = function ($value) use (&$log) { $log[] = 'permalinks'; return $value; };
            add_filter('is_post_type_viewable', $viewable, 10, 2);
            add_filter('option_permalink_structure', $permalinks);
            $type->add_rewrite_rules();
            remove_filter('is_post_type_viewable', $viewable, 10);
            remove_filter('option_permalink_structure', $permalinks);
            $added = in_array('gizmo', $wp->public_query_vars, true);
            $type->remove_rewrite_rules();
            return !$added && ['viewable:gizmo', 'permalinks'] === $log ? true : [$added, $log];"#,
    );
    ok &= yes(
        &php,
        &setup,
        "rest_controller_is_cached",
        &format!(
            r#"{CONTROLLER}
            $shown = new WP_Post_Type('book', ['show_in_rest' => true, 'rest_controller_class' => 'Speedyspec_Test_Controller']);
            $hidden = new WP_Post_Type('book', ['show_in_rest' => false, 'rest_controller_class' => 'Speedyspec_Test_Controller']);
            $first = $shown->get_rest_controller();
            $second = $shown->get_rest_controller();
            return $first instanceof Speedyspec_Test_Controller && $first === $second && 'book' === $first->type
                && 1 === Speedyspec_Test_Controller::$made && null === $hidden->get_rest_controller()
                && null === $shown->get_revisions_rest_controller()
                ? true : [$first, $second, Speedyspec_Test_Controller::$made];"#
        ),
    );
    ok &= yes(
        &php,
        &setup,
        "reset_default_labels_clears",
        r#"$cache = new ReflectionProperty('WP_Post_Type', 'default_labels');
            WP_Post_Type::reset_default_labels();
            $empty = $cache->getValue();
            $first = WP_Post_Type::get_default_labels();
            $kept = $cache->getValue();
            $again = WP_Post_Type::get_default_labels();
            WP_Post_Type::reset_default_labels();
            return [] === $empty && $first === $kept && $first === $again && [] === $cache->getValue()
                && ['Posts', 'Pages'] === $first['name'] && [null, 'Parent Page:'] === $first['parent_item_colon']
                && ['item_link', 'item_link_description'] === array_slice(array_keys($first), -2) ? true : [$empty, $first, $kept, $cache->getValue()];"#,
    );
    if !ok {
        std::process::exit(1);
    }
}
