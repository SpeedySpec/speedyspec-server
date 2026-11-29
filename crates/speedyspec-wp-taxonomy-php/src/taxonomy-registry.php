declare(strict_types=1);

namespace SpeedySpec\WpTaxonomy\Php
{
    // The private helpers the native functions read and write $wp_taxonomies, its objects and PHP's own values
    // through. Not API: the area evaluates this file at the start of every request.

    /** `$wp_taxonomies` made an array, as register_taxonomy() makes it. */
    function ensure(): void
    {
        if (!is_array($GLOBALS['wp_taxonomies'] ?? null)) {
            $GLOBALS['wp_taxonomies'] = array();
        }
    }

    /** `isset( $wp_taxonomies[ $taxonomy ] )`. */
    function has($taxonomy): bool
    {
        return isset($GLOBALS['wp_taxonomies'][$taxonomy]);
    }

    /**
     * `$wp_taxonomies[ $taxonomy ]`, the live object; false when the global has none (a bound registry source
     *  answers names only, so a name it knows may have no object here).
     */
    function get($taxonomy)
    {
        return $GLOBALS['wp_taxonomies'][$taxonomy] ?? false;
    }

    /** `$wp_taxonomies[ $taxonomy ] = $object`. */
    function put($taxonomy, $object): void
    {
        $GLOBALS['wp_taxonomies'][$taxonomy] = $object;
    }

    /** `unset( $wp_taxonomies[ $taxonomy ] )`. */
    function drop($taxonomy): void
    {
        unset($GLOBALS['wp_taxonomies'][$taxonomy]);
    }

    /** A registered taxonomy's properties, or null. */
    function lookup($taxonomy)
    {
        $registry = $GLOBALS['wp_taxonomies'] ?? array();
        if (!is_array($registry) || !isset($registry[$taxonomy]) || !is_object($registry[$taxonomy])) {
            return null;
        }
        return get_object_vars($registry[$taxonomy]);
    }

    /** One property of a registered taxonomy: `[ $value ]` where `isset()`, null where not (or not registered). */
    function field_of($taxonomy, string $field)
    {
        $registry = $GLOBALS['wp_taxonomies'] ?? array();
        $object = is_array($registry) ? ($registry[$taxonomy] ?? null) : null;
        return is_object($object) && isset($object->$field) ? array($object->$field) : null;
    }

    /** Every registered taxonomy's properties, by name. */
    function everything(): array
    {
        $out = array();
        foreach ((array) ($GLOBALS['wp_taxonomies'] ?? array()) as $key => $taxonomy) {
            $out[$key] = is_object($taxonomy) ? get_object_vars($taxonomy) : (array) $taxonomy;
        }
        return $out;
    }

    /** Each taxonomy's name and the named properties: `[ $value ]` where `isset()`, null where not. */
    function fields(array $fields): array
    {
        $rows = array();
        foreach ((array) ($GLOBALS['wp_taxonomies'] ?? array()) as $key => $taxonomy) {
            $row = array();
            foreach ($fields as $field) {
                $row[] = is_object($taxonomy) && isset($taxonomy->$field) ? array($taxonomy->$field) : null;
            }
            $rows[] = array($key, $row);
        }
        return $rows;
    }

    /** The registered objects for `$keys`, or each one's `name` (wp_list_pluck()), keyed by name. */
    function pick(array $keys, bool $names): array
    {
        $out = array();
        foreach ($keys as $key) {
            // A name a bound source answers without an object in the global is left out.
            if (!isset($GLOBALS['wp_taxonomies'][$key])) {
                continue;
            }
            $taxonomy = $GLOBALS['wp_taxonomies'][$key];
            $out[$key] = $names ? $taxonomy->name : $taxonomy;
        }
        return $out;
    }

    /** `get_object_vars( $object )`. */
    function vars($object): array
    {
        return get_object_vars($object);
    }

    /** An object's properties, or false for anything else (a bound source's answer). */
    function vars_or_false($value)
    {
        return is_object($value) ? get_object_vars($value) : false;
    }

    /** Each entry's properties, by key (a bound source's answer). */
    function vars_of_each($values): array
    {
        $out = array();
        foreach ((array) $values as $key => $value) {
            if (is_object($value)) {
                $out[$key] = get_object_vars($value);
            }
        }
        return $out;
    }

    /** `$object->$property = $value` for each pair, in order. */
    function assign($object, array $properties): void
    {
        foreach ($properties as $property => $value) {
            $object->$property = $value;
        }
    }

    /** `$object->$property`. */
    function prop($object, string $property)
    {
        return $object->$property;
    }

    /** `(array) $value`. */
    function cast($value): array
    {
        return (array) $value;
    }

    /** `(array) $value`. */
    function to_array($value): array
    {
        return (array) $value;
    }

    /** `new WP_Error( $code, $message )`. */
    function error(string $code, string $message)
    {
        return new \WP_Error($code, $message);
    }

    /** `new WP_Taxonomy( $taxonomy, $object_type, $args )`. */
    function make($taxonomy, $object_type, $args)
    {
        return new \WP_Taxonomy($taxonomy, $object_type, $args);
    }

    /** PHP's `parse_str()` into an array, as wp_parse_str() runs it. */
    function parse_str(string $text): array
    {
        \parse_str($text, $parsed);
        return $parsed;
    }

    /** `if ( $wp ) $wp->add_query_var( $qv )`, as WP_Taxonomy::add_rewrite_rules() calls it. */
    function add_query_var($query_var): void
    {
        global $wp;
        if ($wp) {
            $wp->add_query_var($query_var);
        }
    }

    /** `$wp->remove_query_var( $qv )`, as WP_Taxonomy::remove_rewrite_rules() calls it. */
    function remove_query_var($query_var): void
    {
        global $wp;
        $wp->remove_query_var($query_var);
    }

    /** `$wp_rewrite->using_index_permalinks()`; false without a `$wp_rewrite`. */
    function using_index_permalinks(): bool
    {
        global $wp_rewrite;
        return $wp_rewrite ? (bool) $wp_rewrite->using_index_permalinks() : false;
    }

    /** WP_Taxonomy::get_rest_controller()' steps after its class choice (class-wp-taxonomy.php L568-L592). */
    function rest_controller($taxonomy, string $class)
    {
        if (!class_exists($class)) {
            return null;
        }
        if (!is_subclass_of($class, \WP_REST_Controller::class)) {
            return null;
        }
        if (!$taxonomy->rest_controller) {
            $taxonomy->rest_controller = new $class($taxonomy->name);
        }
        if (!($taxonomy->rest_controller instanceof $class)) {
            return null;
        }
        return $taxonomy->rest_controller;
    }

    /** `$term['term_id']` of term_exists()' or wp_insert_term()'s answer. */
    function term_id($term)
    {
        return is_array($term) ? ($term['term_id'] ?? null) : $term;
    }
}

namespace
{
    use SpeedySpec\WpTaxonomy\Native as N;

    // class-wp-taxonomy.php and taxonomy.php's registry (WordPress 7.2-RC2), native.

    #[AllowDynamicProperties]
    final class WP_Taxonomy
    {
        public $name;
        public $label;
        public $labels;
        protected static $default_labels = array();
        public $description = '';
        public $public = true;
        public $publicly_queryable = true;
        public $hierarchical = false;
        public $show_ui = true;
        public $show_in_menu = true;
        public $show_in_nav_menus = true;
        public $show_tagcloud = true;
        public $show_in_quick_edit = true;
        public $show_admin_column = false;
        public $meta_box_cb = null;
        public $meta_box_sanitize_cb = null;
        public $object_type = null;
        public $cap;
        public $rewrite;
        public $query_var;
        public $update_count_callback;
        public $show_in_rest;
        public $rest_base;
        public $rest_namespace;
        public $rest_controller_class;
        public $rest_controller;
        public $default_term;
        public $sort = null;
        public $args = null;
        public $_builtin;

        public function __construct($taxonomy, $object_type, $args = array())
        {
            N\taxonomy_construct($this, $taxonomy, $object_type, $args);
        }

        public function set_props($object_type, $args)
        {
            N\taxonomy_set_props($this, $object_type, $args);
        }

        public function add_rewrite_rules()
        {
            N\taxonomy_add_rewrite_rules($this);
        }

        public function remove_rewrite_rules()
        {
            N\taxonomy_remove_rewrite_rules($this);
        }

        public function add_hooks()
        {
            N\taxonomy_add_hooks($this);
        }

        public function remove_hooks()
        {
            N\taxonomy_remove_hooks($this);
        }

        public function get_rest_controller()
        {
            return N\taxonomy_get_rest_controller($this);
        }

        public static function get_default_labels()
        {
            if (!empty(self::$default_labels)) {
                return self::$default_labels;
            }
            return self::$default_labels = N\taxonomy_default_labels();
        }

        public static function reset_default_labels()
        {
            self::$default_labels = array();
        }
    }

    function create_initial_taxonomies()
    {
        N\create_initial_taxonomies();
    }

    function get_taxonomies($args = array(), $output = 'names', $operator = 'and')
    {
        return N\get_taxonomies($args, $output, $operator);
    }

    function get_object_taxonomies($object_type, $output = 'names')
    {
        return N\get_object_taxonomies($object_type, $output);
    }

    function get_taxonomy($taxonomy)
    {
        return N\get_taxonomy($taxonomy);
    }

    function taxonomy_exists($taxonomy)
    {
        return N\taxonomy_exists($taxonomy);
    }

    function is_taxonomy_hierarchical($taxonomy)
    {
        return N\is_taxonomy_hierarchical($taxonomy);
    }

    function register_taxonomy($taxonomy, $object_type, $args = array())
    {
        return N\register_taxonomy($taxonomy, $object_type, $args);
    }

    function unregister_taxonomy($taxonomy)
    {
        return N\unregister_taxonomy($taxonomy);
    }

    function get_taxonomy_labels($tax)
    {
        return N\get_taxonomy_labels($tax);
    }

    function register_taxonomy_for_object_type($taxonomy, $object_type)
    {
        return N\register_taxonomy_for_object_type($taxonomy, $object_type);
    }

    function unregister_taxonomy_for_object_type($taxonomy, $object_type)
    {
        return N\unregister_taxonomy_for_object_type($taxonomy, $object_type);
    }

    function is_taxonomy_viewable($taxonomy)
    {
        return N\is_taxonomy_viewable($taxonomy);
    }
}
