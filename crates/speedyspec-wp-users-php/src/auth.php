declare(strict_types=1);

namespace SpeedySpec\WpUsers\Php
{
    // The private helpers the sign-in's adapters reach PHP through. Not API: the area evaluates this file at the
    // start of every request, after sessions.php.

    /** `define( $name, $value )` when `! defined( $name )`: whether it defined it. */
    function define_constant(string $name, $value): bool
    {
        if (defined($name)) {
            return false;
        }
        return define($name, $value);
    }

    /** `array( isset, $_SERVER[ $name ] )`, without PHP's warning for an unset key. */
    function server_value(string $name): array
    {
        return array(array_key_exists($name, $_SERVER), $_SERVER[$name] ?? null);
    }

    /** `get_network()`'s `path`, `domain` and `cookie_domain`, or `null` without a network. */
    function network_facts(): ?array
    {
        $network = get_network();
        if (!$network) {
            return null;
        }
        return array(
            'path' => $network->path,
            'domain' => $network->domain,
            'cookie_domain' => $network->cookie_domain,
        );
    }

    /** `wp_redirect( $location ); exit;`, as `auth_redirect()` ends the request. */
    function redirect_exit($location): void
    {
        wp_redirect($location);
        exit;
    }

    /** `do_action_ref_array( 'wp_authenticate', array( &$login, &$password ) )`: both as the callbacks left them. */
    function authenticate_action($login, #[\SensitiveParameter] $password): array
    {
        do_action_ref_array('wp_authenticate', array(&$login, &$password));
        return array($login, $password);
    }

    /** `new WP_User( $id )`. */
    function new_user($id): \WP_User
    {
        return new \WP_User($id);
    }
}

namespace
{
    use SpeedySpec\WpUsers\Native as N;

    // pluggable.php's sign-in and auth cookie functions, user.php's sign-in, authentication callbacks and session
    // functions, and the cookie constants of default-constants.php and ms-default-constants.php (WordPress
    // 7.2-RC2), native. The pluggables call the port bound at their key; pluggable.php's guarded copies are skipped.

    function wp_authenticate($username, #[\SensitiveParameter] $password)
    {
        return N\wp_authenticate($username, $password);
    }

    function wp_logout()
    {
        N\wp_logout();
    }

    function wp_validate_auth_cookie($cookie = '', $scheme = '')
    {
        return N\wp_validate_auth_cookie($cookie, $scheme);
    }

    function wp_generate_auth_cookie($user_id, $expiration, $scheme = 'auth', $token = '')
    {
        return N\wp_generate_auth_cookie($user_id, $expiration, $scheme, $token);
    }

    function wp_parse_auth_cookie($cookie = '', $scheme = '')
    {
        return N\wp_parse_auth_cookie($cookie, $scheme);
    }

    function wp_set_auth_cookie($user_id, $remember = false, $secure = '', $token = '')
    {
        N\wp_set_auth_cookie($user_id, $remember, $secure, $token);
    }

    function wp_clear_auth_cookie()
    {
        N\wp_clear_auth_cookie();
    }

    function auth_redirect()
    {
        N\auth_redirect();
    }

    function wp_signon($credentials = array(), $secure_cookie = '')
    {
        return N\wp_signon($credentials, $secure_cookie);
    }

    function wp_authenticate_username_password($user, $username, #[\SensitiveParameter] $password)
    {
        return N\wp_authenticate_username_password($user, $username, $password);
    }

    function wp_authenticate_email_password($user, $email, #[\SensitiveParameter] $password)
    {
        return N\wp_authenticate_email_password($user, $email, $password);
    }

    function wp_authenticate_cookie($user, $username, #[\SensitiveParameter] $password)
    {
        return N\wp_authenticate_cookie($user, $username, $password);
    }

    function wp_authenticate_spam_check($user)
    {
        return N\wp_authenticate_spam_check($user);
    }

    function wp_validate_logged_in_cookie($user_id)
    {
        return N\wp_validate_logged_in_cookie($user_id);
    }

    function wp_get_session_token()
    {
        return N\wp_get_session_token();
    }

    function wp_get_all_sessions()
    {
        return N\wp_get_all_sessions();
    }

    function wp_destroy_current_session()
    {
        N\wp_destroy_current_session();
    }

    function wp_destroy_other_sessions()
    {
        N\wp_destroy_other_sessions();
    }

    function wp_destroy_all_sessions()
    {
        N\wp_destroy_all_sessions();
    }

    function wp_cookie_constants()
    {
        N\wp_cookie_constants();
    }

    function ms_cookie_constants()
    {
        N\ms_cookie_constants();
    }
}
