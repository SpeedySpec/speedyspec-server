//! Boots PHP with the Secrets area over the memory storage and a local keyring, and declares stand-ins for the
//! WordPress functions the area calls (users and capabilities, the current blog, options, `WP_Error`).

use std::rc::Rc;

use speedyspec_container::Container;
use speedyspec_container_php::ContainerArea;
use speedyspec_hooks_memory::MemoryHooks;
use speedyspec_php::{BootOptions, NativeArea, Php};
use speedyspec_secrets::{LocalKeyring, MemorySecretStorage, ResolvedKeys};
use speedyspec_secrets_contracts::{DataKey, Keyring, SecretStorage};
use speedyspec_secrets_php::SecretsArea;
use speedyspec_secrets_sodium::SodiumCipher;
use speedyspec_wp_hooks_contracts::HookValue;
use speedyspec_wp_hooks_memory::MemoryHookStore;
use speedyspec_wp_hooks_php::WpHooksArea;

/// WordPress's functions as far as the Secrets area uses them. User 1 is an administrator (and, on a single site, a
/// super admin), user 2 a subscriber, user 0 nobody; a check can change `t_multisite`, `t_supers` and `t_caps`.
const STUBS: &str = r#"
if (!class_exists('WP_Error', false)) {
    class WP_Error {
        public function __construct(public $code = '', public $message = '') {}
        public function get_error_code() { return $this->code; }
        public function get_error_message() { return $this->message; }
    }
    function get_current_user_id() { return $GLOBALS['t_user'] ?? 0; }
    function is_multisite() { return $GLOBALS['t_multisite'] ?? false; }
    function is_super_admin($user = false) { return in_array((int) ($user ?: get_current_user_id()), $GLOBALS['t_supers'] ?? [1], true); }
    // As WordPress's has_cap(): a super admin on a multisite has every capability but do_not_allow.
    function current_user_can($cap, ...$args) {
        $user = get_current_user_id();
        $caps = apply_filters('map_meta_cap', [$cap], $cap, $user, $args);
        if (is_multisite() && is_super_admin($user)) { return !in_array('do_not_allow', $caps, true); }
        $have = ($GLOBALS['t_caps'] ?? [1 => ['manage_options', 'read'], 2 => ['read']])[$user] ?? [];
        foreach ($caps as $c) { if (!in_array($c, $have, true)) { return false; } }
        return true;
    }
    function get_current_blog_id() { return $GLOBALS['t_blog'] ?? 1; }
    function get_current_network_id() { return 1; }
    function get_sites($args = []) { return $GLOBALS['t_sites'] ?? [1]; }
    function switch_to_blog($id) { $GLOBALS['t_stack'][] = get_current_blog_id(); $GLOBALS['t_blog'] = $id; return true; }
    function restore_current_blog() { $GLOBALS['t_blog'] = array_pop($GLOBALS['t_stack']); return true; }
    function get_option($o, $default = false) { return array_key_exists($o, $GLOBALS['t_options'] ?? []) ? $GLOBALS['t_options'][$o] : $default; }
    function delete_option($o) { if (!array_key_exists($o, $GLOBALS['t_options'] ?? [])) { return false; } unset($GLOBALS['t_options'][$o]); return true; }
}
"#;

/// The master key the site boots with.
pub const KEY_A: [u8; 32] = [0xa1; 32];

/// A local keyring holding `current` and, during a rotation, `previous`.
pub fn keyring(current: &[u8; 32], previous: Option<&[u8; 32]>) -> Rc<dyn Keyring> {
    let cipher = Rc::new(SodiumCipher::new());
    let key = |k: &[u8; 32]| DataKey::from_slice(k).expect("32 bytes");
    let keys = ResolvedKeys {
        current: key(current),
        previous: previous.map(key),
        generated: None,
    };
    Rc::new(LocalKeyring::new(keys, cipher.clone(), cipher))
}

#[allow(dead_code)] // each test binary uses its own part
pub struct Site {
    pub php: Php,
    pub container: Rc<Container>,
    pub storage: Rc<dyn SecretStorage>,
    pub keyring: Rc<dyn Keyring>,
    pub area: Rc<SecretsArea>,
}

pub fn boot() -> Site {
    let container = Rc::new(Container::new());
    let hooks = WpHooksArea::new(container.clone(), Rc::new(MemoryHookStore::new()));
    let cipher = Rc::new(SodiumCipher::new());
    let keyring = keyring(&KEY_A, None);
    let storage: Rc<dyn SecretStorage> = Rc::new(MemorySecretStorage::new());
    let area = Rc::new(SecretsArea::new(hooks.api(), container.clone(), cipher));
    area.bind_defaults(storage.clone(), keyring.clone());
    let container_area = SecretsArea::ports(ContainerArea::new("test", container.clone()));
    let areas: Vec<Rc<dyn NativeArea>> = vec![
        speedyspec_php_ext::twins_area(),
        Rc::new(container_area),
        Rc::new(hooks),
        area.clone(),
    ];
    let php = Php::boot(BootOptions {
        hooks: Rc::new(MemoryHooks::new()),
        preload: &[],
        areas,
        strip_native_under: Vec::new(),
    })
    .expect("PHP boots");
    Site {
        php,
        container,
        storage,
        keyring,
        area,
    }
}

impl Site {
    /// Runs `code` in a fresh request, as user 1 unless the code says otherwise; passes when it returns `true`.
    pub fn check(&self, name: &str, code: &str) -> bool {
        self.php.restart_request().expect("a new request");
        if let Err(err) = self.php.eval("speedyspec://test/stubs", STUBS) {
            eprintln!("FAIL: {name}: stubs: {err}");
            return false;
        }
        let code = format!("namespace SpeedySpec\\Secrets; $GLOBALS['t_user'] = 1; {code}");
        let r = self.php.eval(&format!("speedyspec://test/{name}"), &code);
        if matches!(r, Ok(HookValue::Bool(true))) {
            println!("ok: {name}");
            true
        } else {
            eprintln!("FAIL: {name}: {r:?}");
            false
        }
    }
}

/// Exits non-zero when any check failed.
pub fn finish(ok: bool) {
    if !ok {
        std::process::exit(1);
    }
}
