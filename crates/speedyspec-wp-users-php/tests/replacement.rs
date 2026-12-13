//! A PHP implementation bound at a users port's key (the contracts' keys) is the port the natives reach, for its
//! request: the role store, the post facts `map_meta_cap()` reads, the capabilities surface, `get_user_by()` (which
//! `get_userdata()` and `user_can()` reach), the user repository, and the formatting `get_data_by()` sanitizes the
//! login with, the current user's pluggables (`CurrentUserGetter`, `CurrentUserSetter`), and the keys' and nonces'
//! (`SaltSource`, `NonceVerifier`, `NonceTick`, and `Die`, which PHP implements as `Stops`, its `die()` as `stop()`) with the `Constants` a
//! key is read through.
//!
//! Needs MySQL (`SPEEDYSPEC_TEST_MYSQL_URL`); without it the test reports that it was skipped.

mod support;

use speedyspec_php_serialize::PhpValue;
use speedyspec_wp_users_contracts::{CAPABILITIES, Capabilities};

const PORTS: &str = r#"
final class Guide_Role_Store implements SpeedySpec\WpUsers\RoleStore {
    public static $saved = array();
    public function load($site, $key) { return array('only' => array('name' => 'Only', 'capabilities' => array('read' => true))); }
    public function save($site, $key, $roles, $autoload) { self::$saved[] = array($key, array_keys($roles), $autoload); }
}
final class Guide_Posts implements SpeedySpec\WpUsers\CapabilityPosts {
    public function post($post) { return array('ID' => 99, 'post_type' => 'post', 'post_author' => '7', 'post_status' => 'draft', 'post_parent' => 0); }
    public function post_status($id) { return 'draft'; }
    public function status_object($name) { return array('public' => false, 'private' => false); }
    public function post_type($name) { return array('map_meta_cap' => true, 'cap' => (array) get_post_type_object('post')->cap); }
    public function trash_meta_status($id) { return ''; }
    public function edit_post_cap_for_block_binding($post_type) { return 'edit_post'; }
    public function block_editor_context($context) { return array(); }
    public function meta_cap_alias($cap) { return null; }
}
final class Guide_Capabilities implements SpeedySpec\WpUsers\Capabilities {
    public function map_meta_cap($cap, $user_id, $args) { return array('bound'); }
    public function is_super_admin($user) { return true; }
    public function user_can($user, $capability, $args) { return false; }
    public function author_can($post, $capability, $args) { return false; }
    public function user_can_for_site($user, $site, $capability, $args) { return false; }
}
"#;

const USER_PORTS: &str = r#"
final class Guide_By_Field implements SpeedySpec\WpUsers\UserByField {
    public static $seen = array();
    public function get_user_by($field, $value) {
        self::$seen[] = array($field, $value);
        $user = new WP_User();
        $user->init((object) array('ID' => 5, 'user_login' => 'bound'));
        $user->allcaps = array('read' => true);
        return $user;
    }
}
final class Guide_Repository implements SpeedySpec\WpUsers\UserRepository {
    public static $seen = array();
    public function engine() { return 'php'; }
    public function find_by($field, $value) {
        self::$seen[] = array($field, $value);
        return array('ID' => '77', 'user_login' => 'ghost', 'user_pass' => '', 'user_nicename' => 'ghost',
            'user_email' => 'ghost@example.org', 'user_url' => '', 'user_registered' => '2026-01-01 00:00:00',
            'user_activation_key' => '', 'user_status' => '0', 'display_name' => 'ghost');
    }
    public function find_many($ids) { return array(); }
    public function insert($row) { return 0; }
    public function update($id, $changes) {}
    public function delete($id) { return false; }
    public function nicename_owner($nicename, $login) { return null; }
}
final class Guide_Formatting implements SpeedySpec\WpUsers\Formatting {
    public static $seen = array();
    public function sanitize_user($name, $strict) { self::$seen[] = $name; return 'ed'; }
    public function esc_html($text) { return $text; }
    public function esc_attr($text) { return $text; }
    public function esc_url($url) { return $url; }
    public function esc_js($text) { return $text; }
    public function parse_args($args) { return wp_parse_args($args); }
    public static $emails = array();
    public function sanitize_title($title) { return sanitize_title($title); }
    public function is_email($email) { self::$emails[] = $email; return is_email($email); }
    public function specialchars_decode($text) { return wp_specialchars_decode($text, ENT_QUOTES); }
    public function sanitize_text_field($text) { return sanitize_text_field($text); }
}
"#;

/// The write ports, bound in PHP.
const WRITE_PORTS: &str = r#"
final class Guide_Password_Setter implements SpeedySpec\WpUsers\PasswordSetter {
    public static $seen = array();
    public function set_password($password, $user_id) { self::$seen[] = array($password, $user_id); }
}
final class Guide_Mailer implements SpeedySpec\WpUsers\Mailer {
    public static $seen = array();
    public function mail($to, $subject, $message, $headers) { self::$seen[] = $to; return true; }
}
final class Guide_Write_Repository implements SpeedySpec\WpUsers\UserRepository {
    public static $inserted = array();
    public function engine() { return 'php'; }
    public function find_by($field, $value) { return null; }
    public function find_many($ids) { return array(); }
    public function insert($row) { self::$inserted[] = $row; return 501; }
    public function update($id, $changes) {}
    public function delete($id) { return false; }
    public function nicename_owner($nicename, $login) { return null; }
}
final class Guide_Write_Formatting implements SpeedySpec\WpUsers\Formatting {
    public static $emails = array();
    public function sanitize_user($name, $strict) { return sanitize_user($name, $strict); }
    public function esc_html($text) { return esc_html($text); }
    public function esc_attr($text) { return esc_attr($text); }
    public function esc_url($url) { return esc_url($url); }
    public function esc_js($text) { return esc_js($text); }
    public function parse_args($args) { return wp_parse_args($args); }
    public function sanitize_title($title) { return sanitize_title($title); }
    public function is_email($email) { self::$emails[] = $email; return is_email($email); }
    public function specialchars_decode($text) { return wp_specialchars_decode($text, ENT_QUOTES); }
    public function sanitize_text_field($text) { return sanitize_text_field($text); }
}
"#;

/// The current user's pluggables, bound in PHP.
const CURRENT_PORTS: &str = r#"
final class Guide_Getter implements SpeedySpec\WpUsers\CurrentUserGetter {
    public static $user = null;
    public static $calls = 0;
    public function wp_get_current_user() { self::$calls++; return self::$user; }
}
final class Guide_Setter implements SpeedySpec\WpUsers\CurrentUserSetter {
    public static $seen = array();
    public function wp_set_current_user($id, $name) {
        self::$seen[] = array($id, $name);
        $user = new WP_User($id, $name);
        $user->guide = 'bound';
        $GLOBALS['current_user'] = $user;
        return $user;
    }
}
"#;

/// The user query's posts port and the query surface, bound in PHP.
const QUERY_PORTS: &str = r#"
final class Guide_Query_Posts implements SpeedySpec\WpUsers\UserQueryPosts {
    public static $seen = array();
    public function posts_by_author_sql($post_type, $full, $author, $public_only) { self::$seen[] = is_array($post_type) ? implode(',', $post_type) : $post_type; return 'WHERE 7 = 7'; }
    public function public_post_types() { self::$seen[] = 'public_post_types'; return array('guide_type' => 'guide_type'); }
}
final class Guide_Queries implements SpeedySpec\WpUsers\UserQueries {
    public function fill_query_vars($args) { return $args; }
    public function prepare_query($state, $owner, $query) { return $state; }
    public function query($state, $owner) { return $state; }
    public function get_search_sql($search, $columns, $wild) { return ''; }
    public function parse_orderby($state, $orderby) { return array('', $state); }
    public function get_users($args) { return array('bound'); }
}
"#;

/// A `Sites` over the request's own, whose `sites()` and `base_prefix()` are its own answers.
const SITES_PORT: &str = r#"
final class Guide_Sites implements SpeedySpec\WpUsers\Sites {
    public static $seen = array();
    public static $base = null;
    public function is_multisite() { return is_multisite(); }
    public function current_blog_id() { return get_current_blog_id(); }
    public function blog_prefix($site) { return $GLOBALS['wpdb']->get_blog_prefix($site); }
    public function blog_option($site, $name, $default) { return get_blog_option($site, $name, $default); }
    public function update_blog_option($site, $name, $value) { return update_blog_option($site, $name, $value); }
    public function base_prefix() { return self::$base ?? $GLOBALS['wpdb']->base_prefix; }
    public function switch_to_blog($site) { return switch_to_blog($site); }
    public function restore_current_blog() { return restore_current_blog(); }
    public static $large = 0;
    public function is_main_site() { return is_main_site(); }
    public function current_network_id() { return get_current_network_id(); }
    public function is_user_spammy($user) { return function_exists('is_user_spammy') && is_user_spammy($user); }
    public function network() { return null; }
    public function is_subdomain_install() { return function_exists('is_subdomain_install') && is_subdomain_install(); }
    public function is_large_network_users() { self::$large++; return true; }
    public function site($id) {
        return array('id' => $id, 'domain' => 'bound.example', 'path' => '/', 'network_id' => 1, 'archived' => '0',
            'mature' => '0', 'spam' => '0', 'deleted' => '0');
    }
    public function sites($ids, $all) {
        self::$seen[] = array($ids, $all);
        return array(array('id' => 42, 'domain' => 'bound.example', 'path' => '/bound/', 'network_id' => 1,
            'blogname' => 'Bound', 'siteurl' => 'http://bound.example/bound', 'archived' => '0', 'mature' => '0',
            'spam' => '0', 'deleted' => '0'));
    }
}
"#;

/// The keys' and nonces' pluggables and the constants port, bound in PHP.
const KEYS_PORTS: &str = r#"
final class Guide_Salt implements SpeedySpec\WpUsers\SaltSource {
    public static $seen = array();
    public function wp_salt($scheme) { self::$seen[] = $scheme; return 'guide-salt-' . $scheme; }
}
final class Guide_Verifier implements SpeedySpec\WpUsers\NonceVerifier {
    public static $seen = array();
    public function wp_verify_nonce($nonce, $action) { self::$seen[] = array($nonce, $action); return 2; }
}
final class Guide_Stop extends RuntimeException {}
final class Guide_Die implements SpeedySpec\WpUsers\Stops {
    public function nonce_ays($action) { throw new Guide_Stop('ays ' . $action); }
    public function wp_die($message, $status) { throw new Guide_Stop('die ' . $status); }
    public function stop($status) { throw new Guide_Stop('stop'); }
    public function doing_ajax() { return false; }
}
final class Guide_Tick implements SpeedySpec\WpUsers\NonceTick {
    public function wp_nonce_tick($action) { return 12345; }
}
final class Guide_Constants implements SpeedySpec\WpUsers\Constants {
    public function is_true($name) { return 'AUTH_KEY' === $name || (defined($name) && constant($name)); }
    public function is_defined($name) { return 'AUTH_KEY' === $name || defined($name); }
    public function value($name) { return 'AUTH_KEY' === $name ? 'guide-bound-auth-key-value' : (defined($name) ? constant($name) : null); }
    public function define($name, $value) { return !defined($name) && define($name, $value); }
}
"#;

/// A nonce as pluggable.php makes one logged out with no session, over `$tick`, as PHP code.
const LOGGED_OUT_NONCE: &str = "substr(wp_hash($tick . '|guide|0|', 'nonce'), -12, 10)";

fn main() {
    let Some(url) = support::mysql("users_replacement") else {
        return;
    };
    let booted = support::boot(&url);
    let php = &booted.php;
    let setup = format!(
        "{} {PORTS}",
        support::fixture_code(&support::prepared(), false)
    );
    let mut failures = 0;
    {
        let mut yes = |name: &str, code: &str| support::yes(php, &setup, &mut failures, name, code);
        yes(
            "bound_role_store_gets_the_write",
            "SpeedySpec\\Container\\Container::getInstance()->bind('SpeedySpec\\WpUsers\\RoleStore', fn () => new Guide_Role_Store(), true); \
             $GLOBALS['wp_roles'] = new WP_Roles(); add_role('temp', 'Temp', array('read')); \
             return array('only' => 'Only', 'temp' => 'Temp') === wp_roles()->get_names() \
                 && array(array('wp_user_roles', array('only', 'temp'), true)) === Guide_Role_Store::$saved;",
        );
        yes(
            "bound_post_facts_answer_edit_post",
            "SpeedySpec\\Container\\Container::getInstance()->bind('SpeedySpec\\WpUsers\\CapabilityPosts', fn () => new Guide_Posts(), true); \
             return array('edit_posts') === map_meta_cap('edit_post', 7, 12345) \
                 && array('edit_others_posts') === map_meta_cap('edit_post', 8, 12345);",
        );
    }
    // The user ports, over compat/users-read's fixture.
    let read = format!(
        "{} {USER_PORTS}",
        support::area_fixture_code("users-read", &support::prepared(), false)
    );
    let ed = "$GLOBALS['speedyspec_compat_users_ids']['user:ed']";
    for (name, code) in [
        (
            "bound_user_by_field_is_what_get_userdata_and_user_can_reach",
            format!(
                "SpeedySpec\\Container\\Container::getInstance()->bind('SpeedySpec\\WpUsers\\UserByField', fn () => new Guide_By_Field(), true); \
                 $found = get_userdata({ed}); $can = user_can(5, 'read'); \
                 return 'bound' === $found->user_login && 5 === $found->ID && $can \
                     && array(array('id', {ed}), array('id', 5)) === Guide_By_Field::$seen;"
            ),
        ),
        (
            "bound_repository_answers_a_cache_miss",
            "SpeedySpec\\Container\\Container::getInstance()->bind('SpeedySpec\\WpUsers\\UserRepository', fn () => new Guide_Repository(), true); \
             $ghost = get_user_by('login', 'ghost'); \
             return $ghost instanceof WP_User && 77 === $ghost->ID && 'ghost' === $ghost->user_login \
                 && '77' === $ghost->data->ID && array(array('login', 'ghost')) === Guide_Repository::$seen \
                 && 77 === wp_cache_get('ghost', 'userlogins') - 0;"
                .to_owned(),
        ),
        (
            "bound_formatting_changes_the_sanitized_login",
            "SpeedySpec\\Container\\Container::getInstance()->bind('SpeedySpec\\WpUsers\\Formatting', fn () => new Guide_Formatting(), true); \
             $found = get_user_by('login', 'anything at all'); \
             return $found instanceof WP_User && 'ed' === $found->user_login && array('anything at all') === Guide_Formatting::$seen;"
                .to_owned(),
        ),
    ] {
        support::yes(php, &read, &mut failures, name, &code);
    }

    // A PHP `Sites` bound at its key is what the multisite membership functions reach: its `sites()` and its
    // `base_prefix()`, not the contract's defaults.
    let network = format!(
        "{} {SITES_PORT}",
        support::area_fixture_code("users-read", &support::prepared(), true)
    );
    for (name, code) in [
        (
            "bound_sites_answer_get_blogs_of_user",
            format!(
                "SpeedySpec\\Container\\Container::getInstance()->bind('SpeedySpec\\WpUsers\\Sites', fn () => new Guide_Sites(), true); \
                 $blogs = get_blogs_of_user({ed}, true); \
                 return array(42) === array_keys($blogs) && 'bound.example' === $blogs[42]->domain \
                     && 'Bound' === $blogs[42]->blogname && array(array(array(1, 2), true)) === Guide_Sites::$seen;"
            ),
        ),
        (
            "bound_sites_base_prefix_keys_is_user_member_of_blog",
            format!(
                "SpeedySpec\\Container\\Container::getInstance()->bind('SpeedySpec\\WpUsers\\Sites', fn () => new Guide_Sites(), true); \
                 $before = is_user_member_of_blog({ed}, 1); Guide_Sites::$base = 'bound_'; \
                 return true === $before && false === is_user_member_of_blog({ed}, 1);"
            ),
        ),
    ] {
        support::yes(php, &network, &mut failures, name, &code);
    }

    // The current user's pluggables, over compat/users-current's fixture: a PHP CurrentUserGetter is the user every
    // current-user function sees, and a PHP CurrentUserSetter is what _wp_get_current_user() calls after
    // determine_current_user.
    let current = format!(
        "{} {CURRENT_PORTS}",
        support::area_fixture_code("users-current", &support::prepared(), false)
    );
    let user = |label: &str| format!("$GLOBALS['speedyspec_compat_users_ids']['user:{label}']");
    for (name, code) in [
        (
            "bound_getter_is_the_current_user_everywhere",
            format!(
                "Guide_Getter::$user = new WP_User({ed}); wp_set_current_user(0); \
                 SpeedySpec\\Container\\Container::getInstance()->bind('SpeedySpec\\WpUsers\\CurrentUserGetter', fn () => new Guide_Getter(), true); \
                 setup_userdata(); \
                 return {ed} === get_current_user_id() && is_user_logged_in() && current_user_can('edit_others_posts') \
                     && !current_user_can('manage_options') && {ed} === $GLOBALS['user_ID'] && 'ed' === $GLOBALS['user_login'] \
                     && 0 === $GLOBALS['current_user']->ID && Guide_Getter::$calls >= 4;",
                ed = user("ed")
            ),
        ),
        (
            "bound_setter_is_what_determine_reaches",
            format!(
                "function guide_determine($id) {{ return {sub}; }} add_filter('determine_current_user', 'guide_determine'); \
                 SpeedySpec\\Container\\Container::getInstance()->bind('SpeedySpec\\WpUsers\\CurrentUserSetter', fn () => new Guide_Setter(), true); \
                 $GLOBALS['current_user'] = null; $found = wp_get_current_user(); \
                 return array(array({sub}, '')) === Guide_Setter::$seen && $found instanceof WP_User && 'bound' === $found->guide;",
                sub = user("sub")
            ),
        ),
        (
            "bound_logged_in_check_is_what_is_user_logged_in_reaches",
            "final class Guide_Logged_In implements SpeedySpec\\WpUsers\\LoggedInCheck { \
                 public function is_user_logged_in() { return true; } } \
             wp_set_current_user(0); $before = is_user_logged_in(); \
             SpeedySpec\\Container\\Container::getInstance()->bind('SpeedySpec\\WpUsers\\LoggedInCheck', fn () => new Guide_Logged_In(), true); \
             return false === $before && true === is_user_logged_in() && 0 === get_current_user_id();"
                .to_owned(),
        ),
    ] {
        support::yes(php, &current, &mut failures, name, &code);
    }

    // The user query's and counts' ports, over compat/users-query's fixture.
    let query = format!(
        "{} {SITES_PORT} {QUERY_PORTS}",
        support::area_fixture_code("users-query", &support::prepared(), false)
    );
    let multi_query = format!(
        "{} {SITES_PORT} {QUERY_PORTS}",
        support::area_fixture_code("users-query", &support::prepared(), true)
    );
    for (name, code, network) in [
        (
            "bound_query_posts_is_what_has_published_posts_and_post_count_reach",
            "SpeedySpec\\Container\\Container::getInstance()->bind('SpeedySpec\\WpUsers\\UserQueryPosts', fn () => new Guide_Query_Posts(), true); \
             $a = new WP_User_Query(array('fields' => 'ID', 'has_published_posts' => true)); \
             $b = new WP_User_Query(array('fields' => 'ID', 'orderby' => 'post_count')); \
             return str_contains($a->query_where, \"post_type IN ( 'guide_type' )\") && str_contains($b->query_from, 'WHERE 7 = 7') \
                 && array('public_post_types', 'post') === Guide_Query_Posts::$seen;",
            false,
        ),
        (
            "bound_user_queries_is_what_get_users_calls",
            "SpeedySpec\\Container\\Container::getInstance()->bind('SpeedySpec\\WpUsers\\UserQueries', fn () => new Guide_Queries(), true); \
             return array('bound') === get_users(array('role' => 'editor'));",
            false,
        ),
        (
            "bound_sites_answer_the_large_network_check",
            "SpeedySpec\\Container\\Container::getInstance()->bind('SpeedySpec\\WpUsers\\Sites', fn () => new Guide_Sites(), true); \
             $q = new WP_User_Query(array('fields' => 'ID', 'search' => 'http://ed.example.org')); \
             return 1 === Guide_Sites::$large && str_contains($q->query_where, 'user_login LIKE');",
            true,
        ),
    ] {
        support::yes(
            php,
            if network { &multi_query } else { &query },
            &mut failures,
            name,
            code,
        );
    }

    // The write ports: wp_set_password(), the change mail, the repository's insert and the formatting registration
    // checks the email with, over users-write's fixture with every port class declared, so a read port and a write
    // port bound in one request are each what the natives reach. Registration binds Guide_Write_Formatting: the read
    // cases' Guide_Formatting sanitizes every login to 'ed', which register_new_user() rejects as invalid_username.
    let write = format!(
        "{} {PORTS} {USER_PORTS} {WRITE_PORTS}",
        support::area_fixture_code("users-write", &support::prepared(), false)
    );
    let ed = "$GLOBALS['speedyspec_compat_users_ids']['user:ed']";
    for (name, code) in [
        (
            "bound_read_and_write_ports_together",
            "SpeedySpec\\Container\\Container::getInstance()->bind('SpeedySpec\\WpUsers\\UserRepository', fn () => new Guide_Repository(), true); \
             SpeedySpec\\Container\\Container::getInstance()->bind('SpeedySpec\\WpUsers\\PasswordSetter', fn () => new Guide_Password_Setter(), true); \
             $ghost = get_user_by('login', 'ghost'); wp_set_password('a-passphrase', 9); \
             return 77 === $ghost->ID && array(array('login', 'ghost')) === Guide_Repository::$seen \
                 && array(array('a-passphrase', 9)) === Guide_Password_Setter::$seen;"
                .to_owned(),
        ),
        (
            "bound_password_setter_is_what_wp_set_password_calls",
            "SpeedySpec\\Container\\Container::getInstance()->bind('SpeedySpec\\WpUsers\\PasswordSetter', fn () => new Guide_Password_Setter(), true); \
             wp_set_password('a-passphrase', 5); \
             return array(array('a-passphrase', 5)) === Guide_Password_Setter::$seen;"
                .to_owned(),
        ),
        (
            "bound_mailer_gets_the_change_mail",
            format!(
                "SpeedySpec\\Container\\Container::getInstance()->bind('SpeedySpec\\WpUsers\\Mailer', fn () => new Guide_Mailer(), true); \
                 $old = get_userdata({ed})->user_email; \
                 $id = wp_update_user(array('ID' => {ed}, 'user_email' => 'ed-new@example.org')); \
                 return {ed} === $id && array($old) === Guide_Mailer::$seen;"
            ),
        ),
        (
            "bound_repository_gets_the_inserted_row",
            "SpeedySpec\\Container\\Container::getInstance()->bind('SpeedySpec\\WpUsers\\UserRepository', fn () => new Guide_Write_Repository(), true); \
             $id = wp_insert_user(array('user_login' => 'g_repo', 'user_pass' => 'x', 'user_email' => 'g_repo@example.org')); \
             return 501 === $id && 1 === count(Guide_Write_Repository::$inserted) \
                 && 'g_repo' === Guide_Write_Repository::$inserted[0]['user_login'] \
                 && 'g_repo@example.org' === Guide_Write_Repository::$inserted[0]['user_email'];"
                .to_owned(),
        ),
        (
            "bound_formatting_checks_the_registration_email",
            "SpeedySpec\\Container\\Container::getInstance()->bind('SpeedySpec\\WpUsers\\Formatting', fn () => new Guide_Write_Formatting(), true); \
             $r = register_new_user('g_fmt', 'g_fmt@example.org'); \
             return is_int($r) && in_array('g_fmt@example.org', Guide_Write_Formatting::$emails, true);"
                .to_owned(),
        ),
    ] {
        support::yes(php, &write, &mut failures, name, &code);
    }

    // The keys' and nonces' ports, over compat/users-keys' fixture: each is what the natives reach for its request.
    let keys = format!(
        "{} {KEYS_PORTS}",
        support::area_fixture_code("users-keys", &support::prepared(), false)
    );
    let bind = |key: &str, class: &str| {
        format!(
            "SpeedySpec\\Container\\Container::getInstance()->bind('SpeedySpec\\WpUsers\\{key}', fn () => new {class}(), true);"
        )
    };
    for (name, code) in [
        (
            "bound_salt_source_is_what_salt_hash_and_nonces_reach",
            format!(
                "{} $tick = wp_nonce_tick('guide'); $nonce = wp_create_nonce('guide'); \
                 return 'guide-salt-auth' === wp_salt() \
                     && hash_hmac('md5', 'guide-data', 'guide-salt-auth') === wp_hash('guide-data') \
                     && {LOGGED_OUT_NONCE} === $nonce && 1 === wp_verify_nonce($nonce, 'guide') \
                     && 2 <= count(array_keys(Guide_Salt::$seen, 'nonce', true));",
                bind("SaltSource", "Guide_Salt")
            ),
        ),
        (
            "bound_verifier_is_what_check_admin_referer_calls",
            format!(
                "{} $_REQUEST = array('_wpnonce' => 'guide-nonce'); \
                 return 2 === check_admin_referer('guide') \
                     && array(array('guide-nonce', 'guide')) === Guide_Verifier::$seen;",
                bind("NonceVerifier", "Guide_Verifier")
            ),
        ),
        (
            "bound_tick_changes_the_nonce",
            format!(
                "$before = wp_create_nonce('guide'); {} $tick = 12345; $after = wp_create_nonce('guide'); \
                 return 12345 === wp_nonce_tick('guide') && $before !== $after && {LOGGED_OUT_NONCE} === $after;",
                bind("NonceTick", "Guide_Tick")
            ),
        ),
        (
            "bound_die_is_how_check_admin_referer_stops",
            format!(
                "{} $_REQUEST = array('_wpnonce' => 'not-a-nonce'); \
                 try {{ check_admin_referer('guide'); return 'returned'; }} \
                 catch (Guide_Stop $stop) {{ return 'ays guide' === $stop->getMessage(); }}",
                bind("Die", "Guide_Die")
            ),
        ),
        (
            "bound_constants_value_supplies_a_key",
            format!(
                "{} return !defined('AUTH_KEY') && str_starts_with(wp_salt('auth'), 'guide-bound-auth-key-value') \
                     && strlen(wp_salt('auth')) === strlen('guide-bound-auth-key-value') + 64;",
                bind("Constants", "Guide_Constants")
            ),
        ),
    ] {
        support::yes(php, &keys, &mut failures, name, &code);
    }

    // The capabilities surface as Rust reaches it: the PHP object bound at its key, for the request.
    php.restart_request().unwrap();
    php.eval("speedyspec://users/setup", &setup).unwrap();
    php.eval(
        "speedyspec://users/bind",
        "SpeedySpec\\Container\\Container::getInstance()->bind('SpeedySpec\\WpUsers\\Capabilities', fn () => new Guide_Capabilities(), true); return true;",
    )
    .unwrap();
    let capabilities = booted
        .container
        .make_port::<dyn Capabilities>(CAPABILITIES)
        .expect("bound");
    let answer = capabilities.map_meta_cap(
        &PhpValue::Str(b"edit_posts".to_vec()),
        &PhpValue::Int(1),
        &[],
    );
    support::check(
        &mut failures,
        "bound_capabilities_reached",
        matches!(&answer, Ok(v) if speedyspec_php_serialize::from_hook_value(v).ok()
            == Some(PhpValue::Array(vec![(speedyspec_php_serialize::PhpKey::Int(0), PhpValue::Str(b"bound".to_vec()))]))),
        &answer,
    );
    support::finish(failures);
}
