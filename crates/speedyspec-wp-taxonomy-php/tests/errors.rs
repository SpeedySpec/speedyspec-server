//! An exception a hook callback or a bound port throws reaches the caller of the native function as the very same
//! object, and the registry is left as WordPress leaves it at that point. PHP boots once per process.
//!
//! Needs MySQL (`SPEEDYSPEC_TEST_MYSQL_URL`); without it the test reports that it was skipped.

mod support;

const SETUP: &str = r#"
function guide_throwing($value = null) { throw $GLOBALS['guide_thrown'] = new RuntimeException('from a hook'); }
function guide_same(callable $work) { try { $work(); } catch (RuntimeException $e) { return $e === $GLOBALS['guide_thrown']; } return false; }
if (!function_exists('__')) {
    function __($text, $domain = 'default') { return apply_filters('gettext', $text, $text, $domain); }
    function _x($text, $context, $domain = 'default') { return apply_filters('gettext_with_context', $text, $text, $context, $domain); }
}
if (!function_exists('get_post_type_object')) {
    function get_post_type_object($post_type) { return 'post' === $post_type || 'page' === $post_type ? (object) array() : null; }
}
"#;

fn main() {
    let Some(url) = support::mysql("taxonomy_errors") else {
        return;
    };
    let booted = support::boot(&url);
    let php = &booted.php;
    let mut failures = 0;
    let mut yes = |name: &str, code: &str| support::yes(php, SETUP, &mut failures, name, code);

    for hook in [
        "register_taxonomy_args",
        "register_genre_taxonomy_args",
        "taxonomy_labels_genre",
    ] {
        yes(
            &format!("{hook}_throws_through_and_registers_nothing"),
            &format!(
                "add_filter('{hook}', 'guide_throwing'); \
                 return guide_same(fn () => register_taxonomy('genre', 'post')) && !taxonomy_exists('genre');"
            ),
        );
    }
    yes(
        "registered_taxonomy_throws_through_and_stays_registered",
        "add_action('registered_taxonomy', 'guide_throwing'); \
         return guide_same(fn () => register_taxonomy('genre', 'post')) && taxonomy_exists('genre');",
    );
    yes(
        "registered_taxonomy_for_object_type_throws_through",
        "register_taxonomy('genre', 'post'); add_action('registered_taxonomy_for_object_type', 'guide_throwing'); \
         return guide_same(fn () => register_taxonomy_for_object_type('genre', 'page')) \
             && in_array('page', get_taxonomy('genre')->object_type, true);",
    );
    yes(
        "unregistered_taxonomy_throws_through_and_stays_removed",
        "$GLOBALS['wp'] = new class { public function add_query_var($qv) {} public function remove_query_var($qv) {} }; \
         register_taxonomy('genre', 'post'); add_action('unregistered_taxonomy', 'guide_throwing'); \
         return guide_same(fn () => unregister_taxonomy('genre')) && !taxonomy_exists('genre');",
    );
    yes(
        "post_format_rewrite_base_throws_through",
        "add_filter('post_format_rewrite_base', 'guide_throwing'); \
         return guide_same(fn () => do_action('init'));",
    );
    yes(
        "a_bound_port_throws_through",
        "final class Guide_Throwing_Formatting implements SpeedySpec\\WpTaxonomy\\Formatting { \
             public function parse_args($value) { guide_throwing(); } \
             public function sanitize_title_with_dashes($title) { return $title; } \
             public function sanitize_title($title) { return $title; } } \
         SpeedySpec\\Container\\Container::getInstance()->bind('SpeedySpec\\WpTaxonomy\\Formatting', fn () => new Guide_Throwing_Formatting(), true); \
         return guide_same(fn () => register_taxonomy('genre', 'post')) && !taxonomy_exists('genre');",
    );
    yes(
        "an_option_hook_throws_through",
        "add_filter('pre_option_permalink_structure', 'guide_throwing'); \
         return guide_same(fn () => register_taxonomy('genre', 'post')) && !taxonomy_exists('genre');",
    );
    yes(
        "gettext_throws_through_and_registers_nothing",
        "WP_Taxonomy::reset_default_labels(); add_filter('gettext', 'guide_throwing'); \
         return guide_same(fn () => register_taxonomy('genre', 'post')) && !taxonomy_exists('genre');",
    );
    yes(
        "gettext_stops_the_initial_taxonomies",
        "WP_Taxonomy::reset_default_labels(); $GLOBALS['wp_taxonomies'] = array(); add_filter('gettext', 'guide_throwing'); \
         return guide_same(fn () => create_initial_taxonomies()) && array() === $GLOBALS['wp_taxonomies'];",
    );
    support::finish(failures);
}
