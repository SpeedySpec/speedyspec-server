declare(strict_types=1);

namespace SpeedySpec\WpUsers\Php
{
    // The private helpers the current-user natives read and write PHP's globals through. Not API: the area evaluates
    // this file at the start of every request, after user.php. `global_value()` and `prop()` (roles.php) read a
    // global and `$object->ID`, and `isset_prop()` (user.php) asks `isset( $object->ID )`.

    /** `$GLOBALS[ $name ] = $value`. */
    function set_global(string $name, $value): void
    {
        $GLOBALS[$name] = $value;
    }

    /** `$value instanceof WP_User`. */
    function is_wp_user($value): bool
    {
        return $value instanceof \WP_User;
    }

    /** `$user->exists()`, as `is_user_logged_in()` calls it: an error when `$user` isn't an object. */
    function user_exists($user)
    {
        return $user->exists();
    }
}

namespace
{
    use SpeedySpec\WpUsers\Native as N;

    // pluggable.php's current-user functions, user.php's and capabilities.php's (WordPress 7.2-RC2), native. The
    // three pluggables always call the port bound at their key; pluggable.php's guarded copies are skipped.

    function wp_set_current_user($id, $name = '')
    {
        return N\wp_set_current_user($id, $name);
    }

    function wp_get_current_user()
    {
        return N\wp_get_current_user();
    }

    function is_user_logged_in()
    {
        return N\is_user_logged_in();
    }

    function _wp_get_current_user()
    {
        return N\_wp_get_current_user();
    }

    function get_current_user_id()
    {
        return N\get_current_user_id();
    }

    function setup_userdata($for_user_id = 0)
    {
        N\setup_userdata($for_user_id);
    }

    function current_user_can($capability, ...$args)
    {
        return N\current_user_can($capability, ...$args);
    }

    function current_user_can_for_site($site_id, $capability, ...$args)
    {
        return N\current_user_can_for_site($site_id, $capability, ...$args);
    }
}
