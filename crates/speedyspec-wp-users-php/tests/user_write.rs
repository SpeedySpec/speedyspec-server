//! The native user writes in a worker over the prepared release, with `compat/users-write`'s fixture loaded: the
//! functions have WordPress 7.2-RC2's shape (wp-admin/includes/user.php's two one line over their natives), a user
//! inserted natively reads back, the objects RC2 converts give its arrays, the role is set on the one `WP_User` the
//! hooks receive, and the area wires default-filters.php's lines (and ms-default-filters.php's on `ms_loaded`). PHP
//! boots once per process (`harness = false`); each case is a request.
//!
//! Needs MySQL (`SPEEDYSPEC_TEST_MYSQL_URL`); without it the test reports that it was skipped.

mod support;

fn main() {
    let Some(url) = support::mysql("users_write") else {
        return;
    };
    let booted = support::boot(&url);
    let php = &booted.php;
    let root = support::prepared();
    let setup = support::area_fixture_code("users-write", &root, false);
    let mut failures = 0;
    let mut yes =
        |name: &str, setup: &str, code: &str| support::yes(php, setup, &mut failures, name, code);

    yes(
        "functions_are_whole",
        &setup,
        "$sig = function ($f) { $out = array(); foreach ($f->getParameters() as $p) { \
             $out[] = $p->getName() . ($p->isDefaultValueAvailable() ? '=' . var_export($p->getDefaultValue(), true) : '') \
                 . (count($p->getAttributes('SensitiveParameter')) ? '#' : ''); } return implode(',', $out); }; \
         $functions = array('username_exists' => 'username', 'email_exists' => 'email', 'validate_username' => 'username', \
             'wp_insert_user' => 'userdata', 'wp_update_user' => 'userdata', 'wp_create_user' => \"username,password#,email=''\", \
             '_get_additional_user_keys' => 'user', 'register_new_user' => 'user_login,user_email', \
             'wp_send_new_user_notifications' => \"user_id,notify='both'\", 'send_confirmation_on_profile_email' => 'user_id=0', \
             'new_user_email_admin_notice' => '', 'wp_register_persisted_preferences_meta' => '', \
             'wp_set_password' => 'password#,user_id'); \
         foreach ($functions as $f => $want) { $r = new ReflectionFunction($f); \
             if ($sig($r) !== $want || 'speedyspec://wp-users-write' !== $r->getFileName()) { \
                 return 'function ' . $f . ': ' . $sig($r) . ' ' . $r->getFileName(); } } \
         $admin = array('wp_delete_user' => 'id,reassign=NULL', 'get_editable_roles' => ''); \
         foreach ($admin as $f => $want) { $r = new ReflectionFunction($f); \
             $file = (string) $r->getFileName(); \
             $body = implode('', array_slice(file($file), $r->getStartLine(), $r->getEndLine() - $r->getStartLine() - 1)); \
             if ($sig($r) !== $want || !str_ends_with($file, 'wp-admin/includes/user.php') \
                 || trim($body) !== 'return \\\\SpeedySpec\\\\WpUsers\\\\Native\\\\' . $f . ('' === $want ? '()' : '( $id, $reassign )') . ';') { \
                 return 'admin ' . $f . ': ' . $sig($r) . ' ' . $file . ' ' . $body; } } \
         return true;",
    );

    yes(
        "insert_then_read",
        &setup,
        "$id = wp_insert_user(array('user_login' => 'guide_new', 'user_pass' => 'a-long-passphrase', \
             'user_email' => 'guide_new@example.org', 'role' => 'author')); \
         if (!is_int($id)) { return $id; } \
         $user = get_userdata($id); \
         $checks = array('guide_new' === $user->user_login, $id === get_user_by('login', 'guide_new')->ID, \
             $id === username_exists('guide_new'), $id === email_exists('guide_new@example.org'), \
             array('author') === $user->roles, wp_check_password('a-long-passphrase', $user->user_pass, $id), \
             !wp_check_password('another', $user->user_pass, $id)); \
         return !in_array(false, $checks, true) ?: var_export($checks, true);",
    );

    yes(
        "objects_convert",
        &setup,
        "$seen = array(); $keep = function ($id, $userdata) use (&$seen) { $seen[] = $userdata; }; \
         add_action('user_register', $keep, 10, 2); \
         $std = (object) array('user_login' => 'g_std', 'user_pass' => 'x', 'user_email' => 'g_std@example.org'); \
         class Guide_Array_User extends WP_User { public function to_array() { $GLOBALS['guide_to_array'] = true; \
             return array('user_login' => 'g_wpu', 'user_pass' => 'x', 'user_email' => 'g_wpu@example.org'); } } \
         $wpu = new Guide_Array_User(); \
         $ao = new ArrayObject(array('user_login' => 'g_ao', 'user_pass' => 'x', 'user_email' => 'g_ao@example.org')); \
         class Guide_Access implements ArrayAccess { public $d; public function __construct($d) { $this->d = $d; } \
             public function offsetExists($k): bool { return isset($this->d[$k]); } \
             public function offsetGet($k): mixed { return $this->d[$k]; } \
             public function offsetSet($k, $v): void { $this->d[$k] = $v; } \
             public function offsetUnset($k): void { unset($this->d[$k]); } } \
         $aa = new Guide_Access(array('user_email' => 'g_aa@example.org', 'extra' => 'dropped', 'user_login' => 'g_aa', \
             'user_pass' => 'x', 'nickname' => null)); \
         foreach (array($std, $wpu, $ao, $aa) as $data) { if (!is_int(wp_insert_user($data))) { return 'insert'; } } \
         $want = array( \
             array('user_login' => 'g_std', 'user_pass' => 'x', 'user_email' => 'g_std@example.org'), \
             array('user_login' => 'g_wpu', 'user_pass' => 'x', 'user_email' => 'g_wpu@example.org'), \
             array('user_login' => 'g_ao', 'user_pass' => 'x', 'user_email' => 'g_ao@example.org'), \
             array('user_pass' => 'x', 'user_login' => 'g_aa', 'user_email' => 'g_aa@example.org')); \
         return $want === $seen && !empty($GLOBALS['guide_to_array']);",
    );

    yes(
        "role_through_subclass",
        &setup,
        "$held = null; $hold = function ($meta, $user) use (&$held) { $held = $user; return $meta; }; \
         add_filter('insert_user_meta', $hold, 10, 2); \
         $roles = array(); $watch = function ($id, $role, $old) use (&$roles) { $roles[] = array($id, $role, $old); }; \
         add_action('set_user_role', $watch, 10, 3); \
         $id = wp_insert_user(array('user_login' => 'g_role', 'user_pass' => 'x', 'user_email' => 'g_role@example.org', \
             'role' => 'editor')); \
         return $held instanceof WP_User && $id === $held->ID && array('editor') === $held->roles \
             && array(array($id, 'editor', array())) === $roles;",
    );

    // An object inside $userdata reaches every hook as itself, as RC2 passes $userdata on.
    yes(
        "meta_objects_reach_hooks",
        &setup,
        "function guide_prefs_registered($user_id, $userdata) { $GLOBALS['guide_prefs'][] = $userdata['meta_input']['prefs']; } \
         function guide_prefs_updated($user_id, $old_user_data, $userdata) { $GLOBALS['guide_prefs'][] = $userdata['meta_input']['prefs']; } \
         function guide_prefs_meta($custom_meta, $user, $update, $userdata) { $GLOBALS['guide_prefs'][] = $userdata['meta_input']['prefs']; \
             return $custom_meta; } \
         add_action('user_register', 'guide_prefs_registered', 10, 2); \
         add_action('profile_update', 'guide_prefs_updated', 10, 3); \
         add_filter('insert_custom_user_meta', 'guide_prefs_meta', 10, 4); \
         $prefs = (object) array('x' => 1); \
         $id = wp_insert_user(array('user_login' => 'g_prefs', 'user_pass' => 'x', 'user_email' => 'g_prefs@example.org', \
             'meta_input' => array('prefs' => $prefs))); \
         if (!is_int($id)) { return $id; } \
         $later = (object) array('y' => 2); \
         $updated = wp_update_user(array('ID' => $id, 'meta_input' => array('prefs' => $later))); \
         if ($updated !== $id) { return $updated; } \
         $seen = $GLOBALS['guide_prefs'] ?? array(); \
         return (4 === count($seen) && $prefs === $seen[0] && $prefs === $seen[1] && $later === $seen[2] && $later === $seen[3] \
             && $later == get_user_meta($id, 'prefs', true)) ?: var_export($seen, true);",
    );

    // With no callback on the hooks, the object is stored as maybe_serialize() writes it.
    yes(
        "meta_objects_stored",
        &setup,
        "global $wpdb; \
         $id = wp_insert_user(array('user_login' => 'g_stored', 'user_pass' => 'x', 'user_email' => 'g_stored@example.org', \
             'meta_input' => array('prefs' => (object) array('x' => 1)))); \
         if (!is_int($id)) { return $id; } \
         $stored = $wpdb->get_var($wpdb->prepare(\"SELECT meta_value FROM $wpdb->usermeta WHERE user_id = %d AND meta_key = 'prefs'\", $id)); \
         return 'O:8:\"stdClass\":1:{s:1:\"x\";i:1;}' === $stored ?: var_export($stored, true);",
    );

    // Without the compat setup, which takes default-filters.php L555-L556 away again.
    yes(
        "wiring",
        "",
        "$single = 10 === has_action('register_new_user', 'wp_send_new_user_notifications') \
             && 10 === has_action('edit_user_created_user', 'wp_send_new_user_notifications') \
             && 10 === has_action('init', 'wp_register_persisted_preferences_meta') \
             && false === has_action('admin_notices', 'new_user_email_admin_notice') \
             && false === has_action('personal_options_update', 'send_confirmation_on_profile_email') \
             && false === has_action('network_user_new_created_user', 'wp_send_new_user_notifications'); \
         do_action('ms_loaded'); \
         return $single && 10 === has_action('network_site_new_created_user', 'wp_send_new_user_notifications') \
             && 10 === has_action('network_site_users_created_user', 'wp_send_new_user_notifications') \
             && 10 === has_action('network_user_new_created_user', 'wp_send_new_user_notifications');",
    );

    support::finish(failures);
}
