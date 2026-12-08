declare(strict_types=1);

namespace SpeedySpec\WpUsers\Php
{
    // The private helpers the user write natives convert their arguments and reach the request through. Not API: the
    // area evaluates this file at the start of every request, after user-query.php.

    /** `wp_insert_user()`'s conversion of `$userdata` (user.php L2255-L2299): an object's array, as RC2 builds it. */
    function insert_data($userdata)
    {
        if ($userdata instanceof \stdClass) {
            return get_object_vars($userdata);
        }
        if ($userdata instanceof \WP_User) {
            return $userdata->to_array();
        }
        if ($userdata instanceof \Traversable) {
            return iterator_to_array($userdata);
        }
        if ($userdata instanceof \ArrayAccess) {
            $out = array();
            foreach (
                array(
                    'ID', 'user_pass', 'user_login', 'user_nicename', 'user_url', 'user_email', 'display_name',
                    'nickname', 'first_name', 'last_name', 'description', 'rich_editing', 'syntax_highlighting',
                    'infinite_scrolling', 'comment_shortcuts', 'admin_color', 'use_ssl', 'user_registered',
                    'user_activation_key', 'spam', 'show_admin_bar_front', 'role', 'locale', 'meta_input',
                ) as $key
            ) {
                if (isset($userdata[$key])) {
                    $out[$key] = $userdata[$key];
                }
            }
            return $out;
        }
        return (array) $userdata;
    }

    /** `wp_update_user()`'s conversion of `$userdata` (user.php L2765-L2769). */
    function update_data($userdata)
    {
        if ($userdata instanceof \stdClass) {
            return get_object_vars($userdata);
        }
        if ($userdata instanceof \WP_User) {
            return $userdata->to_array();
        }
        return $userdata;
    }

    /** `array( isset( $_REQUEST[ $key ] ), $_REQUEST[ $key ] ?? null )`, for the `RequestValues` adapter. */
    function request_value(string $key): array
    {
        return array(isset($_REQUEST[$key]), $_REQUEST[$key] ?? null);
    }

    /** `array( defined( $name ), defined( $name ) ? constant( $name ) : null )`, for the `Constants` adapter. */
    function constant_value(string $name): array
    {
        return defined($name) ? array(true, constant($name)) : array(false, null);
    }

    /** `array( isset( $_POST[ $key ] ), $_POST[ $key ] ?? null )`. */
    function post_value(string $key): array
    {
        return array(isset($_POST[$key]), $_POST[$key] ?? null);
    }

    /** `$_POST[ $key ] = $value`. */
    function set_post_value(string $key, $value): void
    {
        $_POST[$key] = $value;
    }

    /** `array( isset( $_COOKIE[ $key ] ), $_COOKIE[ $key ] ?? null )`. */
    function cookie_value(string $key): array
    {
        return array(isset($_COOKIE[$key]), $_COOKIE[$key] ?? null);
    }

    /** `$GLOBALS[ $name ] ?? null`. */
    function global_get(string $name)
    {
        return $GLOBALS[$name] ?? null;
    }

    /** What `wp_delete_user()` reads from each registered post type (wp-admin/includes/user.php L408-L418). */
    function post_type_facts(): array
    {
        $out = array();
        foreach (get_post_types(array(), 'objects') as $post_type) {
            $out[] = array(
                'name'             => $post_type->name,
                'delete_with_user' => $post_type->delete_with_user,
                'supports_author'  => post_type_supports($post_type->name, 'author'),
            );
        }
        return $out;
    }

    /** `new WP_Error()`. */
    function new_error(): \WP_Error
    {
        return new \WP_Error();
    }

    /** Adds wp_send_new_user_notifications() on the network screens' actions (ms-default-filters.php L30-L32). */
    function add_network_user_notifications(): void
    {
        add_action('network_site_new_created_user', 'wp_send_new_user_notifications');
        add_action('network_site_users_created_user', 'wp_send_new_user_notifications');
        add_action('network_user_new_created_user', 'wp_send_new_user_notifications');
    }
}

namespace
{
    use SpeedySpec\WpUsers\Native as N;

    // user.php's user writes and pluggable.php's wp_set_password() (WordPress 7.2-RC2), native. wp-admin/includes/
    // user.php's wp_delete_user() and get_editable_roles() stay in the prepared admin file, one line over their
    // natives, so they exist only where WordPress loads that file.

    function username_exists($username)
    {
        return N\username_exists($username);
    }

    function email_exists($email)
    {
        return N\email_exists($email);
    }

    function validate_username($username)
    {
        return N\validate_username($username);
    }

    function wp_insert_user($userdata)
    {
        return N\wp_insert_user($userdata);
    }

    function wp_update_user($userdata)
    {
        return N\wp_update_user($userdata);
    }

    function wp_create_user(
        $username,
        #[\SensitiveParameter]
        $password,
        $email = ''
    ) {
        return N\wp_create_user($username, $password, $email);
    }

    function _get_additional_user_keys($user)
    {
        return N\_get_additional_user_keys($user);
    }

    function register_new_user($user_login, $user_email)
    {
        return N\register_new_user($user_login, $user_email);
    }

    function wp_send_new_user_notifications($user_id, $notify = 'both')
    {
        N\wp_send_new_user_notifications($user_id, $notify);
    }

    function send_confirmation_on_profile_email($user_id = 0)
    {
        return N\send_confirmation_on_profile_email($user_id);
    }

    function new_user_email_admin_notice()
    {
        N\new_user_email_admin_notice();
    }

    function wp_register_persisted_preferences_meta()
    {
        N\wp_register_persisted_preferences_meta();
    }

    function wp_set_password(
        #[\SensitiveParameter]
        $password,
        $user_id
    ) {
        N\wp_set_password($password, $user_id);
    }
}
