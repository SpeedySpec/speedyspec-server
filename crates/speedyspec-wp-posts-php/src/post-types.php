declare(strict_types=1);

namespace
{
    use SpeedySpec\WpPosts\Native as N;

    // post.php (WordPress 7.2-RC2): the post type and post status registries, native.

    function create_initial_post_types()
    {
        N\create_initial_post_types();
    }

    function register_post_status($post_status, $args = array())
    {
        return N\register_post_status($post_status, $args);
    }

    function get_post_status_object($post_status)
    {
        return N\get_post_status_object($post_status);
    }

    function get_post_stati($args = array(), $output = 'names', $operator = 'and')
    {
        return N\get_post_stati($args, $output, $operator);
    }

    function is_post_type_hierarchical($post_type)
    {
        return N\is_post_type_hierarchical($post_type);
    }

    function post_type_exists($post_type)
    {
        return N\post_type_exists($post_type);
    }

    function get_post_type_object($post_type)
    {
        return N\get_post_type_object($post_type);
    }

    function get_post_types($args = array(), $output = 'names', $operator = 'and')
    {
        return N\get_post_types($args, $output, $operator);
    }

    function register_post_type($post_type, $args = array())
    {
        return N\register_post_type($post_type, $args);
    }

    function unregister_post_type($post_type)
    {
        return N\unregister_post_type($post_type);
    }

    function _post_type_meta_capabilities($capabilities = array()): void
    {
        N\_post_type_meta_capabilities($capabilities);
    }

    function get_post_type_capabilities($args)
    {
        return N\get_post_type_capabilities($args);
    }

    function get_post_type_labels($post_type_object)
    {
        return N\get_post_type_labels($post_type_object);
    }

    function _get_custom_object_labels($data_object, $nohier_vs_hier_defaults)
    {
        return N\_get_custom_object_labels($data_object, $nohier_vs_hier_defaults);
    }

    function add_post_type_support($post_type, $feature, ...$args)
    {
        N\add_post_type_support($post_type, $feature, ...$args);
    }

    function remove_post_type_support($post_type, $feature)
    {
        N\remove_post_type_support($post_type, $feature);
    }

    function get_all_post_type_supports($post_type)
    {
        return N\get_all_post_type_supports($post_type);
    }

    function post_type_supports($post_type, $feature)
    {
        return N\post_type_supports($post_type, $feature);
    }

    function get_post_types_by_support($feature, $operator = 'and')
    {
        return N\get_post_types_by_support($feature, $operator);
    }

    function is_post_type_viewable($post_type)
    {
        return N\is_post_type_viewable($post_type);
    }

    function is_post_status_viewable($post_status)
    {
        return N\is_post_status_viewable($post_status);
    }
}

/**
 * The writes the native functions leave to PHP, so the globals keep PHP's own key handling and references, and the
 * objects WordPress's classes make.
 */
namespace SpeedySpec\WpPosts\Php
{
    /**
     * Casts properties to a standard object.
     */
    function object(array $properties)
    {
        return (object) $properties;
    }

    /**
     * Makes the `WP_Error` a registry function returns.
     */
    function error($code, $message)
    {
        return new \WP_Error($code, $message);
    }

    /**
     * Makes `$wp_post_types` an array, as register_post_type() does first.
     */
    function types_init()
    {
        global $wp_post_types;
        if (!\is_array($wp_post_types))
        {
            $wp_post_types = array();
        }
    }

    /**
     * Makes `$wp_post_statuses` an array, as register_post_status() does first.
     */
    function statuses_init()
    {
        global $wp_post_statuses;
        if (!\is_array($wp_post_statuses))
        {
            $wp_post_statuses = array();
        }
    }

    /**
     * `new WP_Post_Type( $post_type, $args )`, for register_post_type().
     */
    function new_post_type($post_type, $args)
    {
        return new \WP_Post_Type($post_type, $args);
    }

    /**
     * `new $class( $argument )`, for a REST controller.
     */
    function new_instance($class, $argument)
    {
        return new $class($argument);
    }

    /**
     * `$object->$name = $value`.
     */
    function set_property($object, $name, $value)
    {
        $object->$name = $value;
    }

    /**
     * `$wp_rewrite->get_extra_permastruct( $name )`; `false` without `$wp_rewrite`.
     */
    function extra_permastruct($name)
    {
        global $wp_rewrite;
        return $wp_rewrite ? $wp_rewrite->get_extra_permastruct($name) : false;
    }

    /**
     * `unset( $object->$name )`.
     */
    function unset_property($object, $name)
    {
        unset($object->$name);
    }

    /**
     * Whether the global `$wp` is set, as WP_Post_Type::add_rewrite_rules() and remove_rewrite_rules() test it.
     */
    function wp_is_set()
    {
        global $wp;
        return (bool) $wp;
    }

    /**
     * What WP_Post_Type::add_rewrite_rules() reads after its query var step:
     * `is_admin() || get_option( 'permalink_structure' )` (asked only for a type with rewrites, as WordPress's `&&`
     * asks it), and `$wp_rewrite`'s front, root, feeds and pagination base.
     */
    function rewrite_context($has_rewrites)
    {
        global $wp_rewrite;
        return array(
            'rewrites' => $has_rewrites && (\is_admin() || \get_option('permalink_structure')),
            'front' => $wp_rewrite->front ?? '',
            'root' => $wp_rewrite->root ?? '',
            'feeds' => $wp_rewrite->feeds ?? array(),
            'pagination_base' => $wp_rewrite->pagination_base ?? '',
        );
    }

    /**
     * `$wp->add_query_var( $query_var )`.
     */
    function wp_add_query_var($query_var)
    {
        global $wp;
        $wp->add_query_var($query_var);
    }

    /**
     * `$wp->remove_query_var( $query_var )`.
     */
    function wp_remove_query_var($query_var)
    {
        global $wp;
        $wp->remove_query_var($query_var);
    }

    /**
     * Unsets every `$wp_rewrite->extra_rules_top` rule whose query contains `$needle`.
     */
    function remove_top_rules($needle)
    {
        global $wp_rewrite;
        foreach ($wp_rewrite->extra_rules_top as $regex => $query)
        {
            if (\str_contains($query, $needle))
            {
                unset($wp_rewrite->extra_rules_top[$regex]);
            }
        }
    }

    /**
     * Stores a post type object in `$wp_post_types`.
     */
    function store_post_type($post_type, $post_type_object)
    {
        global $wp_post_types;
        $wp_post_types[$post_type] = $post_type_object;
    }

    /**
     * Removes a post type from `$wp_post_types`.
     */
    function forget_post_type($post_type)
    {
        global $wp_post_types;
        unset($wp_post_types[$post_type]);
    }

    /**
     * Stores a status's properties as the object register_post_status() returns.
     */
    function store_status($post_status, array $properties)
    {
        global $wp_post_statuses;
        $status = (object) $properties;
        $wp_post_statuses[$post_status] = $status;
        return $status;
    }

    /**
     * Writes add_post_type_support()'s features: each `true`, or the args list when there are args.
     */
    function add_support($post_type, $features, array $args)
    {
        global $_wp_post_type_features;
        foreach ((array) $features as $feature)
        {
            $_wp_post_type_features[$post_type][$feature] = $args ? $args : true;
        }
    }

    /**
     * Compares two values as `WP_List_Util::filter()` does (`==`), for the objects the native side holds as markers.
     */
    function loose_equals($a, $b)
    {
        return $a == $b;
    }

    /**
     * The fields of each entry of `$list` that `$wanted` names, as `[name, value]` pairs in the entry's order: an
     * object's non-null public properties (`get_object_vars()`), an array's entries, none for anything else. One call
     * for the whole list, so the native filter converts only the fields it compares.
     */
    function list_fields(array $list, array $wanted)
    {
        $names = array_flip($wanted);
        $out = [];
        foreach ($list as $value)
        {
            $object = is_object($value);
            $items = $object ? get_object_vars($value) : (is_array($value) ? $value : []);
            $fields = [];
            foreach ($items as $name => $field)
            {
                if (isset($names[$name]) && !($object && null === $field))
                {
                    $fields[] = [(string) $name, $field];
                }
            }
            $out[] = $fields;
        }
        return $out;
    }

    /**
     * Each value's `name` for `WP_List_Util::pluck( 'name' )`: `[true, name]` for an object (null when it has no such
     * public property) or an array (null when it has no such key), `[false]` for anything else.
     */
    function list_names(array $list)
    {
        $out = [];
        foreach ($list as $value)
        {
            if (is_object($value))
            {
                $vars = get_object_vars($value);
                $out[] = [true, array_key_exists('name', $vars) ? $vars['name'] : null];
            }
            elseif (is_array($value))
            {
                $out[] = [true, array_key_exists('name', $value) ? $value['name'] : null];
            }
            else
            {
                $out[] = [false];
            }
        }
        return $out;
    }

    /**
     * remove_post_type_support()'s write.
     */
    function remove_support($post_type, $feature)
    {
        global $_wp_post_type_features;
        unset($_wp_post_type_features[$post_type][$feature]);
    }

    /**
     * WP_Post_Type::remove_supports()' write.
     */
    function remove_supports($post_type)
    {
        global $_wp_post_type_features;
        unset($_wp_post_type_features[$post_type]);
    }

    /**
     * `$post_type_meta_caps[ $custom ] = $core` for each pair.
     *
     * @param list<array{0: string, 1: string}> $pairs
     */
    function meta_caps_add(array $pairs)
    {
        global $post_type_meta_caps;
        foreach ($pairs as $pair)
        {
            $post_type_meta_caps[$pair[0]] = $pair[1];
        }
    }

    /**
     * Replaces `$post_type_meta_caps` with the pairs, as unregister_post_type() rebuilds it.
     *
     * @param list<array{0: string, 1: string}> $pairs
     */
    function meta_caps_set(array $pairs)
    {
        global $post_type_meta_caps;
        $post_type_meta_caps = array();
        meta_caps_add($pairs);
    }

    /**
     * `$object->$name = $value`.
     */
    function set_prop($object, $name, $value)
    {
        $object->$name = $value;
    }
}
