//! Shared by the Abilities PHP test binaries (each boots PHP once, with its own `main()`).
#![allow(dead_code)]

use std::rc::Rc;

use speedyspec_abilities_php::{AbilitiesArea, AbilitiesService};
use speedyspec_container::Container;
use speedyspec_container_php::ContainerArea;
use speedyspec_hooks_memory::MemoryHooks;
use speedyspec_operation::identity::MemoryIdentity;
use speedyspec_operation_contracts::Identity;
use speedyspec_operation_php::{FixedSiteKey, OperationArea, SiteId};
use speedyspec_php::{BootOptions, NativeArea, Php, PhpError};
use speedyspec_php_ext::Value as PhpValue;
use speedyspec_transport::MemoryBindingStore;

/// WordPress's hook functions, minimal (filters with accepted-args counts and priorities, actions, removal).
pub const HOOKS: &str = r#"
function add_filter( string $hook, callable $callback, int $priority = 10, int $accepted_args = 1 ): bool {
    $GLOBALS['__filters'][ $hook ][ $priority ][] = [ $callback, $accepted_args ];
    ksort( $GLOBALS['__filters'][ $hook ] );
    return true;
}
function has_filter( string $hook, $callback = false, $priority = false ) {
    foreach ( $GLOBALS['__filters'][ $hook ] ?? [] as $p => $list ) {
        foreach ( $list as [ $cb ] ) {
            if ( $cb === $callback ) {
                return $p;
            }
        }
    }
    return false;
}
function remove_filter( string $hook, $callback, int $priority = 10 ): bool {
    foreach ( $GLOBALS['__filters'][ $hook ][ $priority ] ?? [] as $i => [ $cb ] ) {
        if ( $cb === $callback ) {
            unset( $GLOBALS['__filters'][ $hook ][ $priority ][ $i ] );
            return true;
        }
    }
    return false;
}
function apply_filters( string $hook, mixed $value, mixed ...$args ): mixed {
    foreach ( $GLOBALS['__filters'][ $hook ] ?? [] as $list ) {
        foreach ( $list as [ $callback, $accepted ] ) {
            $value = $callback( $value, ...array_slice( $args, 0, max( 0, $accepted - 1 ) ) );
        }
    }
    return $value;
}
function add_action( string $hook, callable $callback, int $priority = 10, int $accepted_args = 1 ): bool {
    return add_filter( $hook, $callback, $priority, $accepted_args );
}
function do_action( string $hook, mixed ...$args ): void {
    foreach ( $GLOBALS['__filters'][ $hook ] ?? [] as $list ) {
        foreach ( $list as [ $callback, $accepted ] ) {
            $callback( ...array_slice( $args, 0, $accepted ) );
        }
    }
}
"#;

/// The WordPress helpers the adapters and WordPress's ability files call, with no hook functions.
pub const HELPERS: &str = r#"
function __( $text, $domain = 'default' ) { return $text; }
function __return_true() { return true; }
function __return_false() { return false; }
function wp_parse_args( $args, $defaults = array() ) { return array_merge( $defaults, is_array( $args ) ? $args : array() ); }
function get_current_user_id() { return $GLOBALS['uid'] ?? 0; }
function is_wp_error( $thing ) { return $thing instanceof WP_Error; }
function _doing_it_wrong( $function_name, $message, $version ) { $GLOBALS['__doing_it_wrong'][] = $function_name . ': ' . $message . ' (' . $version . ')'; }
"#;

pub fn check(name: &str, ok: bool, detail: impl std::fmt::Debug) {
    if ok {
        println!("ok: {name}");
    } else {
        eprintln!("FAIL: {name}: {detail:?}");
        std::process::exit(1);
    }
}

pub struct Booted {
    pub service: Rc<AbilitiesService>,
    pub php: Php,
    pub container: Rc<Container>,
    pub operations: Rc<OperationArea>,
    pub bindings: Rc<MemoryBindingStore>,
    pub identity: Rc<dyn Identity>,
}

pub fn boot() -> Booted {
    boot_with(false)
}

/// Booted with WordPress's native Hook API (`add_action`, `did_action`, `doing_action`, …), as WordPress's registries
/// need.
pub fn boot_native() -> Booted {
    boot_with(true)
}

fn boot_with(native_hooks: bool) -> Booted {
    let container = Rc::new(Container::new());
    let identity: Rc<dyn Identity> = Rc::new(MemoryIdentity::new().grant(7, "edit_report"));
    let bindings = Rc::new(MemoryBindingStore::new());
    let operations = Rc::new(OperationArea::new(
        container.clone(),
        identity.clone(),
        Rc::new(FixedSiteKey(SiteId {
            blog: 1,
            fingerprint: String::new(),
        })),
    ));
    let service = Rc::new(AbilitiesService::new(
        container.clone(),
        operations.clone(),
        bindings.clone(),
        identity.clone(),
    ));
    let mut areas: Vec<Rc<dyn NativeArea>> = Vec::new();
    if native_hooks {
        areas.push(speedyspec_php_ext::twins_area());
        areas.push(Rc::new(
            speedyspec_wp_hooks_php::WpHooksArea::new(
                container.clone(),
                Rc::new(speedyspec_wp_hooks_memory::MemoryHookStore::new()),
            )
            .with_testing(),
        ));
    }
    areas.extend::<Vec<Rc<dyn NativeArea>>>(vec![
        Rc::new(ContainerArea::new("test", container.clone())),
        operations.clone(),
        Rc::new(AbilitiesArea::new(bindings.clone()).with_service(service.clone())),
    ]);
    let php = Php::boot(BootOptions {
        hooks: Rc::new(MemoryHooks::new()),
        preload: &[],
        areas,
        strip_native_under: Vec::new(),
    })
    .expect("PHP boots");
    Booted {
        service,
        php,
        container,
        operations,
        bindings,
        identity,
    }
}

/// The pinned WordPress release's root.
pub fn release() -> std::path::PathBuf {
    speedyspec_compat::wordpress_release(&speedyspec_compat::pinned_wordpress())
        .expect("the pinned WordPress release")
}

/// Loads the stub hook functions, the helpers, `WP_Error` and `WP_Filter_Sentinel` into the current request.
pub fn load_wordpress(php: &Php) {
    load(php, HOOKS);
    load_files(php);
}

/// The helpers, `WP_Error` and `WP_Filter_Sentinel`, for a PHP booted with WordPress's native Hook API
/// ([`boot_native`]).
pub fn load_wordpress_native(php: &Php) {
    load_files(php);
}

fn load_files(php: &Php) {
    load(php, HELPERS);
    load(
        php,
        "function esc_html( $text ) { return htmlspecialchars( (string) $text, ENT_QUOTES ); }",
    );
    let root = release().join("wp-includes");
    for file in ["class-wp-error.php", "class-wp-filter-sentinel.php"] {
        load(
            php,
            &format!("require_once {:?};", root.join(file).display().to_string()),
        );
    }
}

pub fn load(php: &Php, code: &str) {
    if let Err(err) = php.eval("fixture", code) {
        panic!("the fixture failed to load: {err:?}");
    }
}

pub fn eval(php: &Php, code: &str) -> Result<PhpValue, PhpError> {
    php.eval("t", code)
}

pub fn global(php: &Php, name: &str) -> PhpValue {
    eval(php, &format!("return $GLOBALS[{name:?}] ?? null;")).unwrap_or(PhpValue::Null)
}
