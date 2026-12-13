declare(strict_types=1);

namespace SpeedySpec\WpUsers\Php
{
    // The private helpers the session natives reach PHP's object model through. Not API: the area evaluates this
    // file at the start of every request, after keys.php.

    /**
     * Whether `$class` names a `WP_Session_Tokens` subclass PHP can make: the store of a `session_token_manager`
     * class other than WordPress's.
     */
    function session_class(string $class): bool
    {
        return class_exists($class) && is_subclass_of($class, \WP_Session_Tokens::class)
            && !(new \ReflectionClass($class))->isAbstract();
    }

    /**
     * `new $class( $user_id )`, from inside `WP_Session_Tokens` (whose constructor is protected), or `null` when
     * `$class` is no such subclass.
     */
    function session_manager(string $class, $user_id): ?\WP_Session_Tokens
    {
        if (!session_class($class)) {
            return null;
        }
        $make = \Closure::bind(static fn () => new $class($user_id), null, \WP_Session_Tokens::class);
        return $make();
    }

    /** `$this->user_id`, read from inside the object's class (it is protected). */
    function session_user_id(\WP_Session_Tokens $tokens)
    {
        return (fn () => $this->user_id)->call($tokens);
    }
}

namespace
{
    use SpeedySpec\WpUsers\Native as N;

    // class-wp-session-tokens.php and class-wp-user-meta-session-tokens.php (WordPress 7.2-RC2), native. Each method
    // with a rule is one line over its native, which reaches `$this`'s other methods through PHP dispatch, so a
    // subclass's storage runs. The constructor, get_instance() and the empty drop_sessions() hold no rule and are
    // WordPress's own lines: the instance must be made by PHP's `new`, as the filter names it.

    #[AllowDynamicProperties]
    abstract class WP_Session_Tokens
    {
        protected $user_id;

        protected function __construct($user_id)
        {
            $this->user_id = $user_id;
        }

        final public static function get_instance($user_id)
        {
            $manager = apply_filters('session_token_manager', 'WP_User_Meta_Session_Tokens');
            return new $manager($user_id);
        }

        private function hash_token($token)
        {
            return N\session_hash_token($token);
        }

        final public function get($token)
        {
            return N\session_get($this, $token);
        }

        final public function verify($token)
        {
            return N\session_verify($this, $token);
        }

        final public function create($expiration)
        {
            return N\session_create($this, $expiration);
        }

        final public function update($token, $session)
        {
            N\session_update($this, $token, $session);
        }

        final public function destroy($token)
        {
            N\session_destroy($this, $token);
        }

        final public function destroy_others($token_to_keep)
        {
            N\session_destroy_others($this, $token_to_keep);
        }

        final protected function is_still_valid($session)
        {
            return N\session_is_still_valid($session);
        }

        final public function destroy_all()
        {
            N\session_destroy_all($this);
        }

        final public static function destroy_all_for_all_users()
        {
            N\session_destroy_all_for_all_users();
        }

        final public function get_all()
        {
            return N\session_get_all($this);
        }

        abstract protected function get_sessions();

        abstract protected function get_session($verifier);

        abstract protected function update_session($verifier, $session = null);

        abstract protected function destroy_other_sessions($verifier);

        abstract protected function destroy_all_sessions();

        public static function drop_sessions() {}
    }

    class WP_User_Meta_Session_Tokens extends WP_Session_Tokens
    {
        protected function get_sessions()
        {
            return N\meta_sessions_get_sessions($this);
        }

        protected function prepare_session($session)
        {
            return N\meta_sessions_prepare_session($session);
        }

        protected function get_session($verifier)
        {
            return N\meta_sessions_get_session($this, $verifier);
        }

        protected function update_session($verifier, $session = null)
        {
            N\meta_sessions_update_session($this, $verifier, $session);
        }

        protected function update_sessions($sessions)
        {
            N\meta_sessions_update_sessions($this, $sessions);
        }

        protected function destroy_other_sessions($verifier)
        {
            N\meta_sessions_destroy_other_sessions($this, $verifier);
        }

        protected function destroy_all_sessions()
        {
            N\meta_sessions_destroy_all_sessions($this);
        }

        public static function drop_sessions()
        {
            N\meta_sessions_drop_sessions();
        }
    }
}
