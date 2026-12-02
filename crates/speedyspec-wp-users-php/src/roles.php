declare(strict_types=1);

namespace SpeedySpec\WpUsers\Php
{
    // The private helpers the native functions read and write role objects and WordPress's own values through.
    // Not API: the area evaluates this file at the start of every request.

    /** An object's properties, read from inside its class (so `WP_Roles`' protected `site_id` shows). */
    function vars($object): array
    {
        return (fn () => get_object_vars($this))->call($object);
    }

    /** `$object->$property = $value` for each pair, in order, from inside its class. */
    function assign($object, array $properties): void
    {
        (function () use ($properties): void {
            foreach ($properties as $property => $value) {
                $this->$property = $value;
            }
        })->call($object);
    }

    /** `$object->$property[ $key ] = $value`. */
    function set_entry($object, string $property, $key, $value): void
    {
        (function () use ($property, $key, $value): void {
            $this->$property[$key] = $value;
        })->call($object);
    }

    /** `unset( $object->$property[ $key ] )`. */
    function unset_entry($object, string $property, $key): void
    {
        (function () use ($property, $key): void {
            unset($this->$property[$key]);
        })->call($object);
    }

    /** `$object->$property[ $key ] ?? null`. */
    function entry_or_null($object, string $property, $key)
    {
        return (fn () => $this->$property[$key] ?? null)->call($object);
    }

    /** `isset( $object->$property[ $key ] )`. */
    function has_entry($object, string $property, $key): bool
    {
        return (fn () => isset($this->$property[$key]))->call($object);
    }

    /** `$object->$method( ...$args )` from inside its class, so a protected method runs and an override wins. */
    function call_in($object, string $method, array $args)
    {
        return (fn () => $this->$method(...$args))->call($object);
    }

    /** `new WP_Role( $role, $capabilities )`. */
    function make_role($role, $capabilities)
    {
        return new \WP_Role($role, $capabilities);
    }

    /** `$object->$property`. */
    function prop($object, string $property)
    {
        return $object->$property;
    }

    /** `$GLOBALS[ $name ]`, wrapped: `array()` when unset, `array( $value )` when set. */
    function global_value(string $name): array
    {
        return array_key_exists($name, $GLOBALS) ? array($GLOBALS[$name]) : array();
    }

    /** `remove_action( 'switch_blog', 'wp_switch_roles_and_user', 1 )`, as `get_roles_data()` does. */
    function unhook_switch(): void
    {
        remove_action('switch_blog', 'wp_switch_roles_and_user', 1);
    }

    /** `add_action( 'switch_blog', 'wp_switch_roles_and_user', 1, 2 )`, as `get_roles_data()` does. */
    function rehook_switch(): void
    {
        add_action('switch_blog', 'wp_switch_roles_and_user', 1, 2);
    }

    // The facts map_meta_cap() reads, each with the neutral answer when WordPress's function isn't declared.

    /** `get_post( $post )`'s fields, or null. */
    function post_facts($post)
    {
        if (!function_exists('get_post')) {
            return null;
        }
        $found = get_post($post);
        if (!$found) {
            return null;
        }
        return array(
            'ID' => $found->ID,
            'post_type' => $found->post_type,
            'post_author' => $found->post_author,
            'post_status' => $found->post_status,
            'post_parent' => $found->post_parent,
        );
    }

    /** `get_post_status( $post )` of what the rule's `get_post()` was given (an id or a `WP_Post`), or false. */
    function post_status($post)
    {
        return function_exists('get_post_status') ? get_post_status($post) : false;
    }

    /** `get_post_status_object( $name )`'s `public` and `private`, or null. */
    function status_facts($name)
    {
        $status = function_exists('get_post_status_object') ? get_post_status_object($name) : null;
        return $status ? array('public' => (bool) $status->public, 'private' => (bool) $status->private) : null;
    }

    /** `get_post_type_object( $name )`'s `map_meta_cap` and `cap`, or null. */
    function type_facts($name)
    {
        $type = function_exists('get_post_type_object') ? get_post_type_object($name) : null;
        if (!$type) {
            return null;
        }
        return array('map_meta_cap' => (bool) $type->map_meta_cap, 'cap' => get_object_vars($type->cap));
    }

    /** `get_post_meta( $id, '_wp_trash_meta_status', true )`. */
    function trash_meta_status($id)
    {
        return function_exists('get_post_meta') ? get_post_meta($id, '_wp_trash_meta_status', true) : '';
    }

    /** `edit_block_binding`'s capability step (capabilities.php L831-L835). */
    function block_binding_cap($post_type)
    {
        $post_type_object = get_post_type_object($post_type);
        // Initialize empty array if it doesn't exist.
        $post_type_object->capabilities ??= array();
        return get_post_type_capabilities($post_type_object)->edit_post;
    }

    /** What `edit_block_binding` reads from its context: `post_id` and `name`, each when set. */
    function block_context($context): array
    {
        $out = array();
        if (isset($context->post)) {
            $out['post_id'] = $context->post->ID;
        }
        if (isset($context->name)) {
            $out['name'] = $context->name;
        }
        return $out;
    }

    /** `$post_type_meta_caps[ $cap ]`, wrapped: `array( $value )` when set, null otherwise. */
    function meta_cap_alias($cap)
    {
        global $post_type_meta_caps;
        return isset($post_type_meta_caps[$cap]) ? array($post_type_meta_caps[$cap]) : null;
    }

    /** `get_term( $id )`'s `term_id` and `taxonomy`, or null for none or a `WP_Error`. */
    function term_facts($id)
    {
        if (!function_exists('get_term')) {
            return null;
        }
        $term = get_term($id);
        if (!$term || is_wp_error($term)) {
            return null;
        }
        return array('term_id' => $term->term_id, 'taxonomy' => $term->taxonomy);
    }

    /** `get_taxonomy( $taxonomy )->cap->$name`, wrapped: `array( $value )`, or null with no taxonomy. */
    function taxonomy_cap($taxonomy, $name)
    {
        $tax = function_exists('get_taxonomy') ? get_taxonomy($taxonomy) : false;
        return $tax ? array($tax->cap->$name) : null;
    }

    /** `get_comment( $id )->comment_post_ID`, wrapped: `array( $value )`, or null with no comment. */
    function comment_post($comment)
    {
        $found = function_exists('get_comment') ? get_comment($comment) : null;
        return $found ? array($found->comment_post_ID) : null;
    }

    /** `get_object_subtype( $type, $id )`, or `''`. */
    function subtype($type, $id)
    {
        return function_exists('get_object_subtype') ? get_object_subtype($type, $id) : '';
    }

    /** `is_protected_meta( $key, $type )`, or false. */
    function is_protected($key, $type): bool
    {
        return function_exists('is_protected_meta') && is_protected_meta($key, $type);
    }

    /** `wp_is_file_mod_allowed( $context )`, or `! DISALLOW_FILE_MODS` with no filter. */
    function file_mod_allowed($context): bool
    {
        if (function_exists('wp_is_file_mod_allowed')) {
            return (bool) wp_is_file_mod_allowed($context);
        }
        return !defined('DISALLOW_FILE_MODS') || !DISALLOW_FILE_MODS;
    }

    /** `defined( $name ) && constant( $name )`. */
    function constant_true(string $name): bool
    {
        return defined($name) && constant($name);
    }

    /** `$wpdb->get_blog_prefix( $site )`, or `$table_prefix`. */
    function blog_prefix($site)
    {
        global $wpdb, $table_prefix;
        if (isset($wpdb) && is_object($wpdb)) {
            return $wpdb->get_blog_prefix($site);
        }
        return $table_prefix ?? 'wp_';
    }

    /** The user `is_super_admin()` means: the current one for a falsy value, else `get_userdata()`'s. */
    function user_of($user)
    {
        if (!$user) {
            return function_exists('wp_get_current_user') ? wp_get_current_user() : null;
        }
        return function_exists('get_userdata') ? get_userdata($user) : false;
    }

    /** That user's login, or null unless the user exists. */
    function user_login($user)
    {
        $found = user_of($user);
        return ($found && $found->exists()) ? $found->user_login : null;
    }

    /** That user's `has_cap( $cap )`, or false with no user. */
    function user_has_cap($user, $cap): bool
    {
        $found = user_of($user);
        return $found ? (bool) $found->has_cap($cap) : false;
    }

    /** `user_can( $user_id, $cap )`, or false. */
    function user_can($user_id, $cap): bool
    {
        return function_exists('user_can') && \user_can($user_id, $cap);
    }
}

namespace
{
    use SpeedySpec\WpUsers\Native as N;

    // class-wp-roles.php, class-wp-role.php and capabilities.php's roles, capability mapping and super admins
    // (WordPress 7.2-RC2), native.

    #[AllowDynamicProperties]
    class WP_Roles
    {
        public $roles;
        public $role_objects = array();
        public $role_names = array();
        public $role_key;
        public $use_db = true;
        protected $site_id = 0;

        public function __construct($site_id = null)
        {
            N\roles_construct($this, $site_id);
        }

        public function __call($name, $arguments)
        {
            return N\roles_call($this, $name, $arguments);
        }

        protected function _init()
        {
            N\roles_init_deprecated($this);
        }

        public function reinit()
        {
            N\roles_reinit($this);
        }

        public function add_role($role, $display_name, $capabilities = array())
        {
            return N\roles_add_role($this, $role, $display_name, $capabilities);
        }

        public function remove_role($role)
        {
            N\roles_remove_role($this, $role);
        }

        public function add_cap($role, $cap, $grant = true)
        {
            N\roles_add_cap($this, $role, $cap, $grant);
        }

        public function remove_cap($role, $cap)
        {
            N\roles_remove_cap($this, $role, $cap);
        }

        public function get_role($role)
        {
            return N\roles_get_role($this, $role);
        }

        public function get_names()
        {
            return N\roles_get_names($this);
        }

        public function is_role($role)
        {
            return N\roles_is_role($this, $role);
        }

        public function init_roles()
        {
            N\roles_init_roles($this);
        }

        public function for_site($site_id = null)
        {
            N\roles_for_site($this, $site_id);
        }

        public function get_site_id()
        {
            return N\roles_get_site_id($this);
        }

        protected function get_roles_data()
        {
            return N\roles_get_roles_data($this);
        }
    }

    #[AllowDynamicProperties]
    class WP_Role
    {
        public $name;
        public $capabilities;

        public function __construct($role, $capabilities)
        {
            $this->name         = $role;
            $this->capabilities = $capabilities;
        }

        public function add_cap($cap, $grant = true)
        {
            N\role_add_cap($this, $cap, $grant);
        }

        public function remove_cap($cap)
        {
            N\role_remove_cap($this, $cap);
        }

        public function has_cap($cap)
        {
            return N\role_has_cap($this, $cap);
        }
    }

    function map_meta_cap($cap, $user_id, ...$args)
    {
        return N\map_meta_cap($cap, $user_id, ...$args);
    }

    function wp_roles(): WP_Roles
    {
        global $wp_roles;

        if (!($wp_roles instanceof WP_Roles)) {
            $wp_roles = new WP_Roles();
        }
        return $wp_roles;
    }

    function get_role($role)
    {
        return N\get_role($role);
    }

    function add_role($role, $display_name, $capabilities = array())
    {
        return N\add_role($role, $display_name, $capabilities);
    }

    function remove_role($role)
    {
        N\remove_role($role);
    }

    function get_super_admins()
    {
        return N\get_super_admins();
    }

    function is_super_admin($user_id = false)
    {
        return N\is_super_admin($user_id);
    }

    function grant_super_admin($user_id)
    {
        return N\grant_super_admin($user_id);
    }

    function revoke_super_admin($user_id)
    {
        return N\revoke_super_admin($user_id);
    }

    function wp_maybe_grant_install_languages_cap($allcaps)
    {
        return N\wp_maybe_grant_install_languages_cap($allcaps);
    }

    function wp_maybe_grant_resume_extensions_caps($allcaps)
    {
        return N\wp_maybe_grant_resume_extensions_caps($allcaps);
    }

    function wp_maybe_grant_site_health_caps($allcaps, $caps, $args, $user)
    {
        return N\wp_maybe_grant_site_health_caps($allcaps, $caps, $args, $user);
    }
}
