declare(strict_types=1);

namespace SpeedySpec\WpUsers\Php
{
    // The private helpers the native functions read and write `WP_User` objects and WordPress's own values through.
    // Not API: the area evaluates this file at the start of every request, after roles.php.
    //
    // A `WP_User`'s properties, its private `site_id`, its private method `get_caps_data()` and the private static
    // `$back_compat_keys` are reached from `WP_User`'s scope (`\Closure::bind( …, \WP_User::class )`), never the
    // object's own class, so a plugin's subclass has them too.

    /** `get_object_vars( $user )` from `WP_User`'s scope. */
    function user_props(\WP_User $user): array
    {
        return \Closure::bind(static fn (\WP_User $u): array => get_object_vars($u), null, \WP_User::class)($user);
    }

    /** `$user->$name` from `WP_User`'s scope. */
    function user_field(\WP_User $user, string $name)
    {
        return \Closure::bind(static fn (\WP_User $u) => $u->$name, null, \WP_User::class)($user);
    }

    /** `$user->$property = $value` for each pair, in order, from `WP_User`'s scope. */
    function user_assign(\WP_User $user, array $properties): void
    {
        \Closure::bind(static function (\WP_User $u) use ($properties): void {
            foreach ($properties as $property => $value) {
                $u->$property = $value;
            }
        }, null, \WP_User::class)($user);
    }

    /** `$this->$method( ...$args )` from `WP_User`'s scope: an override runs, and a private method is `WP_User`'s. */
    function user_call(\WP_User $user, string $method, array $args)
    {
        return \Closure::bind(static fn (\WP_User $u) => $u->$method(...$args), null, \WP_User::class)($user);
    }

    /** `WP_User::$back_compat_keys`, `null` until the first construction sets it. */
    function back_compat_keys(): ?array
    {
        return \Closure::bind(static fn () => \WP_User::$back_compat_keys, null, \WP_User::class)();
    }

    /** `WP_User::$back_compat_keys = $keys`. */
    function set_back_compat_keys(array $keys): void
    {
        \Closure::bind(static function () use ($keys): void {
            \WP_User::$back_compat_keys = $keys;
        }, null, \WP_User::class)();
    }

    /** `unset( WP_User::$back_compat_keys[ $key ] )`. */
    function unset_back_compat_key($key): void
    {
        \Closure::bind(static function () use ($key): void {
            unset(\WP_User::$back_compat_keys[$key]);
        }, null, \WP_User::class)();
    }

    /** `isset( $user->data->$key )`. */
    function data_isset(\WP_User $user, $key): bool
    {
        return \Closure::bind(static fn (\WP_User $u): bool => isset($u->data->$key), null, \WP_User::class)($user);
    }

    /** `$user->data->$key`. */
    function data_get(\WP_User $user, $key)
    {
        return \Closure::bind(static fn (\WP_User $u) => $u->data->$key, null, \WP_User::class)($user);
    }

    /** `$user->data->$key = $value`. */
    function data_set(\WP_User $user, $key, $value): void
    {
        \Closure::bind(static function (\WP_User $u) use ($key, $value): void {
            $u->data->$key = $value;
        }, null, \WP_User::class)($user);
    }

    /** `unset( $user->data->$key )`. */
    function data_unset(\WP_User $user, $key): void
    {
        \Closure::bind(static function (\WP_User $u) use ($key): void {
            unset($u->data->$key);
        }, null, \WP_User::class)($user);
    }

    /** `if ( ! isset( $data->ID ) ) { $data->ID = 0; }`, on the caller's own object. */
    function ensure_id($data): void
    {
        if (!isset($data->ID)) {
            $data->ID = 0;
        }
    }

    /** `new WP_User( ...$args )`. */
    function make_user(...$args): \WP_User
    {
        return new \WP_User(...$args);
    }

    /** `new stdClass()`. */
    function std_object(): \stdClass
    {
        return new \stdClass();
    }

    /** `$object->$name = $value` from outside the object, so an undeclared name reaches `__set`. */
    function set_prop($object, string $name, $value): void
    {
        $object->$name = $value;
    }

    /** `isset( $object->$name )` from outside the object, so an undeclared name reaches `__isset`. */
    function isset_prop($object, string $name): bool
    {
        return isset($object->$name);
    }

    /** `$wpdb->prefix`, or `$table_prefix`. */
    function wpdb_prefix()
    {
        global $wpdb, $table_prefix;
        if (isset($wpdb) && is_object($wpdb)) {
            return $wpdb->prefix;
        }
        return $table_prefix ?? 'wp_';
    }

    /** `$wpdb->base_prefix`, or `$table_prefix`. */
    function base_prefix()
    {
        global $wpdb, $table_prefix;
        if (isset($wpdb) && is_object($wpdb)) {
            return $wpdb->base_prefix;
        }
        return $table_prefix ?? 'wp_';
    }

    /**
     * `get_site( $id )`'s stored fields, or null. Not `blogname` or `siteurl`: reading those runs
     * `WP_Site::get_details()`, which `is_user_member_of_blog()` and `add_user_to_blog()` never do.
     */
    function site_facts($id)
    {
        if (!function_exists('get_site')) {
            return null;
        }
        $site = get_site($id);
        if (!$site) {
            return null;
        }
        return array(
            'id' => $site->id,
            'domain' => $site->domain,
            'path' => $site->path,
            'network_id' => $site->network_id,
            'archived' => $site->archived,
            'mature' => $site->mature,
            'spam' => $site->spam,
            'deleted' => $site->deleted,
        );
    }

    /** `get_sites()` with `get_blogs_of_user()`'s arguments (user.php L1127-L1137), each site's fields in its order. */
    function sites_facts(array $ids, $all): array
    {
        if (!function_exists('get_sites')) {
            return array();
        }
        $args = array(
            'number' => '',
            'site__in' => $ids,
        );
        if (!$all) {
            $args['archived'] = 0;
            $args['spam'] = 0;
            $args['deleted'] = 0;
        }
        $out = array();
        foreach (get_sites($args) as $site) {
            $out[] = array(
                'id' => $site->id,
                'blogname' => $site->blogname,
                'domain' => $site->domain,
                'path' => $site->path,
                'network_id' => $site->network_id,
                'siteurl' => $site->siteurl,
                'archived' => $site->archived,
                'mature' => $site->mature,
                'spam' => $site->spam,
                'deleted' => $site->deleted,
            );
        }
        return $out;
    }

    /** `new WP_Error( $code, $message, ...$data )`. */
    function make_error($code, $message, ...$data): \WP_Error
    {
        return new \WP_Error($code, $message, ...$data);
    }
}

namespace
{
    use SpeedySpec\WpUsers\Native as N;

    // class-wp-user.php, user.php's user reads, pluggable.php's user functions, capabilities.php's user checks and
    // ms-functions.php's site membership (WordPress 7.2-RC2), native.

    #[AllowDynamicProperties]
    class WP_User
    {
        public $data;
        public $ID = 0;
        public $caps = array();
        public $cap_key;
        public $roles = array();
        public $allcaps = array();
        public $filter = null;
        private $site_id = 0;
        private static $back_compat_keys;

        public function __construct($id = 0, $name = '', $site_id = 0)
        {
            N\user___construct($this, $id, $name, $site_id);
        }

        public function init($data, $site_id = 0)
        {
            N\user_init($this, $data, $site_id);
        }

        public static function get_data_by($field, $value)
        {
            return N\user_get_data_by($field, $value);
        }

        public function __isset($key)
        {
            return N\user___isset($this, $key);
        }

        public function __get($key)
        {
            return N\user___get($this, $key);
        }

        public function __set($key, $value)
        {
            N\user___set($this, $key, $value);
        }

        public function __unset($key)
        {
            N\user___unset($this, $key);
        }

        public function exists()
        {
            return N\user_exists($this);
        }

        public function get($key)
        {
            return N\user_get($this, $key);
        }

        public function has_prop($key)
        {
            return N\user_has_prop($this, $key);
        }

        public function to_array()
        {
            return N\user_to_array($this);
        }

        public function __call($name, $arguments)
        {
            return N\user___call($this, $name, $arguments);
        }

        protected function _init_caps($cap_key = '')
        {
            N\user__init_caps($this, $cap_key);
        }

        public function get_role_caps()
        {
            return N\user_get_role_caps($this);
        }

        public function add_role($role)
        {
            N\user_add_role($this, $role);
        }

        public function remove_role($role)
        {
            N\user_remove_role($this, $role);
        }

        public function set_role($role)
        {
            N\user_set_role($this, $role);
        }

        public function level_reduction($max, $item)
        {
            return N\user_level_reduction($this, $max, $item);
        }

        public function update_user_level_from_caps()
        {
            N\user_update_user_level_from_caps($this);
        }

        public function add_cap($cap, $grant = true)
        {
            N\user_add_cap($this, $cap, $grant);
        }

        public function remove_cap($cap)
        {
            N\user_remove_cap($this, $cap);
        }

        public function remove_all_caps()
        {
            N\user_remove_all_caps($this);
        }

        public function has_cap($cap, ...$args)
        {
            return N\user_has_cap($this, $cap, ...$args);
        }

        public function translate_level_to_cap($level)
        {
            return N\user_translate_level_to_cap($this, $level);
        }

        public function for_blog($blog_id = 0)
        {
            N\user_for_blog($this, $blog_id);
        }

        public function for_site($site_id = 0)
        {
            N\user_for_site($this, $site_id);
        }

        public function get_site_id()
        {
            return N\user_get_site_id($this);
        }

        private function get_caps_data()
        {
            return N\user_get_caps_data($this);
        }
    }

    function get_user_option($option, $user = 0, $deprecated = '')
    {
        return N\get_user_option($option, $user, $deprecated);
    }

    function update_user_option($user_id, $option_name, $newvalue, $is_global = false)
    {
        return N\update_user_option($user_id, $option_name, $newvalue, $is_global);
    }

    function delete_user_option($user_id, $option_name, $is_global = false)
    {
        return N\delete_user_option($user_id, $option_name, $is_global);
    }

    function get_user($user_id)
    {
        return N\get_user($user_id);
    }

    function get_blogs_of_user($user_id, $all = false)
    {
        return N\get_blogs_of_user($user_id, $all);
    }

    function is_user_member_of_blog($user_id = 0, $blog_id = 0)
    {
        return N\is_user_member_of_blog($user_id, $blog_id);
    }

    function add_user_meta($user_id, $meta_key, $meta_value, $unique = false)
    {
        return N\add_user_meta($user_id, $meta_key, $meta_value, $unique);
    }

    function delete_user_meta($user_id, $meta_key, $meta_value = '')
    {
        return N\delete_user_meta($user_id, $meta_key, $meta_value);
    }

    function get_user_meta($user_id, $key = '', $single = false)
    {
        return N\get_user_meta($user_id, $key, $single);
    }

    function update_user_meta($user_id, $meta_key, $meta_value, $prev_value = '')
    {
        return N\update_user_meta($user_id, $meta_key, $meta_value, $prev_value);
    }

    function sanitize_user_field($field, $value, $user_id, $context)
    {
        return N\sanitize_user_field($field, $value, $user_id, $context);
    }

    function update_user_caches($user)
    {
        return N\update_user_caches($user);
    }

    function clean_user_cache($user)
    {
        N\clean_user_cache($user);
    }

    function wp_cache_set_users_last_changed()
    {
        N\wp_cache_set_users_last_changed();
    }

    function wp_get_user_contact_methods($user = null)
    {
        return N\wp_get_user_contact_methods($user);
    }

    function _wp_get_user_contactmethods($user = null)
    {
        return N\_wp_get_user_contactmethods($user);
    }

    function wp_get_password_hint()
    {
        return N\wp_get_password_hint();
    }

    function get_userdata($user_id)
    {
        return N\get_userdata($user_id);
    }

    function get_user_by($field, $value)
    {
        return N\get_user_by($field, $value);
    }

    function cache_users($user_ids)
    {
        N\cache_users($user_ids);
    }

    function user_can($user, $capability, ...$args)
    {
        return N\user_can($user, $capability, ...$args);
    }

    function author_can($post, $capability, ...$args)
    {
        return N\author_can($post, $capability, ...$args);
    }

    function user_can_for_site($user, $site_id, $capability, ...$args)
    {
        return N\user_can_for_site($user, $site_id, $capability, ...$args);
    }

    function add_user_to_blog($blog_id, $user_id, $role)
    {
        return N\add_user_to_blog($blog_id, $user_id, $role);
    }

    function remove_user_from_blog($user_id, $blog_id = 0, $reassign = 0)
    {
        return N\remove_user_from_blog($user_id, $blog_id, $reassign);
    }

    function is_user_spammy($user = null)
    {
        return N\is_user_spammy($user);
    }
}
