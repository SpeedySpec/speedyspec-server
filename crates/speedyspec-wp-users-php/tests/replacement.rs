//! A PHP implementation bound at a users port's key (the contracts' keys) is the port the natives reach, for its
//! request: the role store, the post facts `map_meta_cap()` reads, and the capabilities surface.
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
}
"#;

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
