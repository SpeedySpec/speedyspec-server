declare(strict_types=1);

namespace SpeedySpec\WpUsers\Php
{
    // The one private helper the keys' and nonces' adapters reach PHP through (the others are user-write.php's). Not
    // API: the area evaluates this file at the start of every request, after user-write.php.

    /** PHP's `die`, as `check_admin_referer()` and `check_ajax_referer()` end a request: `0` is a bare `die()`. */
    function stop($status): void
    {
        if (0 === $status) {
            die();
        }
        die($status);
    }
}

namespace
{
    use SpeedySpec\WpUsers\Native as N;

    // pluggable.php's keys, nonces and referer checks (WordPress 7.2-RC2), native. Each calls the port bound at its
    // key; pluggable.php's guarded copies are skipped.

    function check_admin_referer($action = -1, $query_arg = '_wpnonce')
    {
        return N\check_admin_referer($action, $query_arg);
    }

    function check_ajax_referer($action = -1, $query_arg = false, $stop = true)
    {
        return N\check_ajax_referer($action, $query_arg, $stop);
    }

    function wp_nonce_tick($action = -1)
    {
        return N\wp_nonce_tick($action);
    }

    function wp_verify_nonce($nonce, $action = -1)
    {
        return N\wp_verify_nonce($nonce, $action);
    }

    function wp_create_nonce($action = -1)
    {
        return N\wp_create_nonce($action);
    }

    function wp_salt($scheme = 'auth')
    {
        return N\wp_salt($scheme);
    }

    function wp_hash($data, $scheme = 'auth', $algo = 'md5')
    {
        return N\wp_hash($data, $scheme, $algo);
    }
}
