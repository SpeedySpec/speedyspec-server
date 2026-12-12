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

    /**
     * Whether this request is a REST request, as the worker routes it, before `rest_api_loaded()` defines
     * `REST_REQUEST`: that constant, a `rest_route` query var (`WP::parse_request()` reads `$_POST`, then `$_GET`), or
     * a path under `rest_get_url_prefix()` below the home path, with or without `/index.php` (PATH_INFO permalinks).
     */
    function rest_request(): bool
    {
        if (defined('REST_REQUEST') && REST_REQUEST) {
            return true;
        }
        if (isset($_POST['rest_route']) || isset($_GET['rest_route'])) {
            return true;
        }
        $uri = $_SERVER['REQUEST_URI'] ?? '';
        if (!is_string($uri) || '' === $uri) {
            return false;
        }
        $path = (string) parse_url($uri, PHP_URL_PATH);
        $prefix = function_exists('rest_get_url_prefix')
            ? rest_get_url_prefix()
            : apply_filters('rest_url_prefix', 'wp-json');
        $prefix = trim((string) $prefix, '/');
        if ('' === $prefix) {
            return false;
        }
        $home = function_exists('home_url') ? (string) parse_url(home_url('/'), PHP_URL_PATH) : '/';
        $home = '/' . trim($home, '/');
        $home = '/' === $home ? '' : $home;
        foreach (array($home . '/' . $prefix, $home . '/index.php/' . $prefix) as $base) {
            if ($path === $base || str_starts_with($path, $base . '/')) {
                return true;
            }
        }
        return false;
    }

    /**
     * The cookie constants, defined once the network is known (`muplugins_loaded`, at `PHP_INT_MAX`, which the area
     * adds as the request starts): `ms_cookie_constants()` on multisite, then `wp_cookie_constants()`, as wp-settings.php
     * L582-L586 calls them right after that action. Each skips a constant already defined, so a must-use plugin's own
     * `COOKIE_DOMAIN` or `COOKIEPATH` stands, and wp-settings.php's own calls then define nothing more.
     */
    function cookie_constants(): void
    {
        if (is_multisite()) {
            \ms_cookie_constants();
        }
        \wp_cookie_constants();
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
