declare(strict_types=1);

namespace SpeedySpec\WpUsers\Php
{
    // The private helpers the user query natives read and write `WP_User_Query` objects through. Not API: the area
    // evaluates this file at the start of every request, after current.php. Each reaches the object from
    // `WP_User_Query`'s scope (`\Closure::bind( …, \WP_User_Query::class )`), so a plugin's subclass has the private
    // `results`, `total_users` and `compat_fields` too.

    /** `get_object_vars( $query )` from `WP_User_Query`'s scope. */
    function query_props(\WP_User_Query $query): array
    {
        return \Closure::bind(static fn (\WP_User_Query $q): array => get_object_vars($q), null, \WP_User_Query::class)($query);
    }

    /** `$query->$property = $value` for each pair, in order, from `WP_User_Query`'s scope. */
    function query_assign(\WP_User_Query $query, array $properties): void
    {
        \Closure::bind(static function (\WP_User_Query $q) use ($properties): void {
            foreach ($properties as $property => $value) {
                $q->$property = $value;
            }
        }, null, \WP_User_Query::class)($query);
    }

    /** `$query->query_vars[ $key ] = $value` for each pair, and `unset( $query->query_vars[ $key ] )` for each of `$gone`. */
    function query_vars_assign(\WP_User_Query $query, array $vars, array $gone): void
    {
        foreach ($gone as $key) {
            unset($query->query_vars[$key]);
        }
        foreach ($vars as $key => $value) {
            $query->query_vars[$key] = $value;
        }
    }

    /** `unset( $query->$name )` from `WP_User_Query`'s scope. */
    function query_unset(\WP_User_Query $query, string $name): void
    {
        \Closure::bind(static function (\WP_User_Query $q) use ($name): void {
            unset($q->$name);
        }, null, \WP_User_Query::class)($query);
    }

    /** `isset( $query->$name )` from `WP_User_Query`'s scope. */
    function query_isset(\WP_User_Query $query, string $name): bool
    {
        return \Closure::bind(static fn (\WP_User_Query $q): bool => isset($q->$name), null, \WP_User_Query::class)($query);
    }

    /** `$query->$name` from `WP_User_Query`'s scope. */
    function query_get(\WP_User_Query $query, string $name)
    {
        return \Closure::bind(static fn (\WP_User_Query $q) => $q->$name, null, \WP_User_Query::class)($query);
    }

    /** `$query->$method( ...$args )` from `WP_User_Query`'s scope: a protected method runs, and an override wins. */
    function query_call(\WP_User_Query $query, string $method, array $args)
    {
        return \Closure::bind(static fn (\WP_User_Query $q) => $q->$method(...$args), null, \WP_User_Query::class)($query);
    }

    /** `new WP_User_Query( $args )`. */
    function make_user_query($args): \WP_User_Query
    {
        return new \WP_User_Query($args);
    }

    /** `get_class( $query ) === 'WP_User_Query'`. */
    function query_is_exact($query): bool
    {
        return \WP_User_Query::class === get_class($query);
    }

    /** `isset( $rows[0]->ID )`, then `$row->id = $row->ID` for each row, on the very objects
     *  (`WP_User_Query::query()`, class-wp-user-query.php L880-L884). */
    function copy_ids($rows)
    {
        if (isset($rows[0]->ID)) {
            foreach ($rows as $row) {
                $row->id = $row->ID;
            }
        }
        return $rows;
    }

    /** `new WP_Meta_Query()`: PHP's "Class not found" Error when the class isn't declared, as in WordPress. */
    function new_meta_query(): \WP_Meta_Query
    {
        return new \WP_Meta_Query();
    }

    /** `( new WP_Date_Query( $date_query, 'user_registered' ) )->get_sql()`: PHP's "Class not found" Error when the
     *  class isn't declared, as in WordPress. */
    function date_query_sql($date_query)
    {
        return (new \WP_Date_Query($date_query, 'user_registered'))->get_sql();
    }

    /** `$object->$property = $value` from outside. */
    function set_public($object, string $property, $value): void
    {
        $object->$property = $value;
    }

    /** `$wp_roles->for_site( $blog_id ); $wp_roles->roles`, made by `wp_roles()` first when it isn't an object. */
    function roles_for_site($blog_id)
    {
        if (!isset($GLOBALS['wp_roles']) || !is_object($GLOBALS['wp_roles'])) {
            wp_roles();
        }
        $GLOBALS['wp_roles']->for_site($blog_id);
        return $GLOBALS['wp_roles']->roles;
    }

    /** `wp_roles()->get_names()`. */
    function role_names()
    {
        return wp_roles()->get_names();
    }

    /** ms-default-filters.php L91-L92: the count's schedule actions removed on multisite (the area's `ms_loaded`
     *  listener). */
    function remove_count_schedule(): void
    {
        remove_action('admin_init', 'wp_schedule_update_user_counts');
        remove_action('wp_update_user_counts', 'wp_schedule_update_user_counts');
    }

    /** `$wpdb->$method( ...$args )`. */
    function wpdb_call(string $method, array $args)
    {
        return $GLOBALS['wpdb']->$method(...$args);
    }

    /** `function_exists( $name ) ? $name( ...$args ) : $default`. */
    function call_or(string $name, array $args, $default)
    {
        return function_exists($name) ? $name(...$args) : $default;
    }
}

namespace
{
    use SpeedySpec\WpUsers\Native as N;

    // class-wp-user-query.php and user.php's user query and count functions (WordPress 7.2-RC2), native.

    #[AllowDynamicProperties]
    class WP_User_Query
    {
        public $query_vars = array();
        private $results;
        private $total_users = 0;
        public $meta_query = false;
        public $request;
        private $compat_fields = array( 'results', 'total_users' );
        public $query_fields;
        public $query_from;
        public $query_where;
        public $query_orderby;
        public $query_limit;

        public function __construct($query = null)
        {
            N\user_query___construct($this, $query);
        }

        public static function fill_query_vars($args)
        {
            return N\user_query_fill_query_vars($args);
        }

        public function prepare_query($query = array())
        {
            N\user_query_prepare_query($this, $query);
        }

        public function query()
        {
            N\user_query_query($this);
        }

        public function get($query_var)
        {
            return N\user_query_get($this, $query_var);
        }

        public function set($query_var, $value)
        {
            N\user_query_set($this, $query_var, $value);
        }

        protected function get_search_sql($search, $columns, $wild = false)
        {
            return N\user_query_get_search_sql($this, $search, $columns, $wild);
        }

        public function get_results()
        {
            return N\user_query_get_results($this);
        }

        public function get_total()
        {
            return N\user_query_get_total($this);
        }

        protected function parse_orderby($orderby)
        {
            return N\user_query_parse_orderby($this, $orderby);
        }

        protected function generate_cache_key(array $deprecated, $sql)
        {
            return N\user_query_generate_cache_key($this, $deprecated, $sql);
        }

        protected function get_cache_last_changed(array $args)
        {
            return N\user_query_get_cache_last_changed($this, $args);
        }

        protected function parse_order($order)
        {
            return N\user_query_parse_order($this, $order);
        }

        public function __get($name)
        {
            return N\user_query___get($this, $name);
        }

        public function __set($name, $value)
        {
            N\user_query___set($this, $name, $value);
        }

        public function __isset($name)
        {
            return N\user_query___isset($this, $name);
        }

        public function __unset($name)
        {
            N\user_query___unset($this, $name);
        }

        public function __call($name, $arguments)
        {
            return N\user_query___call($this, $name, $arguments);
        }
    }

    function get_users($args = array())
    {
        return N\get_users($args);
    }

    function count_users($strategy = 'time', $site_id = null)
    {
        return N\count_users($strategy, $site_id);
    }

    function get_user_count($network_id = null)
    {
        return N\get_user_count($network_id);
    }

    function wp_maybe_update_user_counts($network_id = null)
    {
        return N\wp_maybe_update_user_counts($network_id);
    }

    function wp_update_user_counts($network_id = null)
    {
        return N\wp_update_user_counts($network_id);
    }

    function wp_schedule_update_user_counts()
    {
        N\wp_schedule_update_user_counts();
    }

    function wp_is_large_user_count($network_id = null)
    {
        return N\wp_is_large_user_count($network_id);
    }

    function wp_get_users_with_no_role($site_id = null)
    {
        return N\wp_get_users_with_no_role($site_id);
    }

    function count_user_posts($userid, $post_type = 'post', $public_only = false)
    {
        return N\count_user_posts($userid, $post_type, $public_only);
    }

    function count_many_users_posts($users, $post_type = 'post', $public_only = false)
    {
        return N\count_many_users_posts($users, $post_type, $public_only);
    }
}
