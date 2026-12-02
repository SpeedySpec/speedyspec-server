//! WordPress's `WP_Roles`, `WP_Role` and capabilities.php's roles, capability mapping and super-admin functions in
//! PHP, native over the Rust users rules (`speedyspec-wp-users`), as WordPress 7.2-RC2 has them.
//!
//! [`UsersArea`] declares both classes (with WordPress's properties, defaults, visibility and
//! `#[AllowDynamicProperties]`) and twelve functions at the start of every request, from `roles.php`. Each body is one
//! line calling a native under `SpeedySpec\WpUsers\Native\`, except two, kept because they hold no rule:
//! `WP_Role::__construct()` is WordPress's two assignments, and `wp_roles()` is WordPress's body, because the global
//! must be made by PHP's `new` so a subclass a plugin put there is kept. `user_can()`, `current_user_can()`,
//! `author_can()` and their site variants stay WordPress's until the users port's later phases; they reach these
//! natives through `WP_User::has_cap()`.
//!
//! **Who owns roles.** During a request, `$wp_roles` and its properties are authoritative: the natives read and write
//! the object (from inside its class, so the protected `site_id` too), and call its methods through PHP dispatch, so a
//! plugin's subclass and its overrides run. The role option goes through the [`RoleStore`] bound at `ROLE_STORE`.
//!
//! **Defaults.** A worker doesn't run default-filters.php, so the area adds its part when each request starts: the
//! three `wp_maybe_grant_*` filters on `user_has_cap` (L790-L792). `$wp_roles` is left to wp-settings.php's own
//! `new WP_Roles()` (L726, after `wp_set_wpdb_vars()` has set the table prefix the role option is named from) and to
//! `wp_roles()`, which makes it on first use: made when a request starts, it would read the option before the prefix
//! is set.
//!
//! The ports to unported code are PHP adapters bound in the container at the contracts' keys, resolved on every call
//! ([`Resolved`]), with `#[php_port]` twins so PHP may bind its own ([`UsersArea::ports`]).
//!
//! Patterns: Facade (the PHP classes and functions), Adapter (the PHP adapters, [`port_twins::PhpBound`]), Proxy
//! ([`Resolved`]), Decorator (the parking Hook and options APIs), Repository ([`NativeRoleStore`]).

mod adapters;
mod codec;
mod native;
pub mod port_twins;
mod release;

use std::cell::RefCell;
use std::rc::Rc;

use speedyspec_container::Container;
use speedyspec_container_php::ContainerArea;
use speedyspec_php::NativeArea;
use speedyspec_php::ext_php_rs::builders::FunctionBuilder;
use speedyspec_php::native::NativeError;
use speedyspec_php_ext::Value;
use speedyspec_wp_hooks_contracts::HookApi;
use speedyspec_wp_options_contracts::{NetworkOptions, Options};
use speedyspec_wp_users_contracts::{
    CAPABILITIES, CAPABILITY_POSTS, CAPABILITY_TERMS, COMMENTS, CONSTANTS, Capabilities,
    CapabilityPosts, CapabilityTerms, Comments, Constants, FILE_MODS, FileMods, NOTICES, Notices,
    OBJECT_META, ObjectMeta, ROLE_STORE, ROLES, RoleStore, Roles, SITES, Sites, TRANSLATOR,
    Translator, USER_LOOKUP, UserLookup,
};

pub use adapters::{
    NativeCapabilities, NativeRoleStore, NativeRoles, PhpCapabilityPosts, PhpCapabilityTerms,
    PhpComments, PhpConstants, PhpFileMods, PhpNotices, PhpObjectMeta, PhpSites, PhpTranslator,
    PhpUserLookup, Resolved,
};
pub use codec::{Thrown, from_php, to_php};
pub use native::NATIVE;
pub use release::{
    CAPABILITIES_FILE, PORTED_FUNCTIONS, ROLE_CLASS_FILES, ROLE_CLASS_STUB, prepare_release,
    strip_ported,
};

const SHIM: &str = include_str!("roles.php");

/// What the native functions share for the life of the worker: the Hook and options APIs (each failure's PHP
/// exception parked), and every port, each resolved from the container on every call.
pub(crate) struct Shared {
    pub(crate) hooks: adapters::ParkingHooks,
    pub(crate) options: adapters::ParkingOptions,
    pub(crate) network: adapters::ParkingNetworkOptions,
    pub(crate) store: Rc<dyn RoleStore>,
    pub(crate) posts: Rc<dyn CapabilityPosts>,
    pub(crate) terms: Rc<dyn CapabilityTerms>,
    pub(crate) comments: Rc<dyn Comments>,
    pub(crate) meta: Rc<dyn ObjectMeta>,
    pub(crate) file_mods: Rc<dyn FileMods>,
    pub(crate) constants: Rc<dyn Constants>,
    pub(crate) sites: Rc<dyn Sites>,
    pub(crate) users: Rc<dyn UserLookup>,
    pub(crate) translator: Rc<dyn Translator>,
    pub(crate) notices: Rc<dyn Notices>,
}

thread_local! {
    pub(crate) static SHARED: RefCell<Option<Rc<Shared>>> = const { RefCell::new(None) };
}

/// The area's shared state, or the error a native answers before the area exists.
pub(crate) fn shared() -> Result<Rc<Shared>, NativeError> {
    SHARED
        .with(|s| s.borrow().clone())
        .ok_or_else(|| NativeError::throw("Error", "the users area is not available"))
}

/// The native area of WordPress's roles and capability mapping.
pub struct UsersArea;

impl UsersArea {
    /// The area over `hooks`, `options` and `network`, with the role store, roles and capabilities bound at their keys
    /// and each port's PHP adapter bound at its key, in `container`.
    pub fn new(
        container: Rc<Container>,
        hooks: Rc<dyn HookApi>,
        options: Rc<dyn Options>,
        network: Rc<dyn NetworkOptions>,
    ) -> UsersArea {
        let sites: Rc<dyn Sites> = Rc::new(Resolved::<dyn Sites>::bind(
            &container,
            SITES,
            Rc::new(PhpSites),
        ));
        let parked_options: Rc<dyn Options> = Rc::new(adapters::ParkingOptions(options.clone()));
        let store: Rc<dyn RoleStore> = Rc::new(Resolved::<dyn RoleStore>::bind(
            &container,
            ROLE_STORE,
            Rc::new(NativeRoleStore {
                options: parked_options,
                sites: sites.clone(),
            }),
        ));
        let _roles: Rc<dyn Roles> = Rc::new(Resolved::<dyn Roles>::bind(
            &container,
            ROLES,
            Rc::new(NativeRoles {
                store: store.clone(),
                sites: sites.clone(),
            }),
        ));
        let _capabilities: Rc<dyn Capabilities> = Rc::new(Resolved::<dyn Capabilities>::bind(
            &container,
            CAPABILITIES,
            Rc::new(NativeCapabilities),
        ));
        let shared = Rc::new(Shared {
            hooks: adapters::ParkingHooks(hooks),
            options: adapters::ParkingOptions(options),
            network: adapters::ParkingNetworkOptions(network),
            store,
            posts: Rc::new(Resolved::<dyn CapabilityPosts>::bind(
                &container,
                CAPABILITY_POSTS,
                Rc::new(PhpCapabilityPosts),
            )),
            terms: Rc::new(Resolved::<dyn CapabilityTerms>::bind(
                &container,
                CAPABILITY_TERMS,
                Rc::new(PhpCapabilityTerms),
            )),
            comments: Rc::new(Resolved::<dyn Comments>::bind(
                &container,
                COMMENTS,
                Rc::new(PhpComments),
            )),
            meta: Rc::new(Resolved::<dyn ObjectMeta>::bind(
                &container,
                OBJECT_META,
                Rc::new(PhpObjectMeta),
            )),
            file_mods: Rc::new(Resolved::<dyn FileMods>::bind(
                &container,
                FILE_MODS,
                Rc::new(PhpFileMods),
            )),
            constants: Rc::new(Resolved::<dyn Constants>::bind(
                &container,
                CONSTANTS,
                Rc::new(PhpConstants),
            )),
            sites,
            users: Rc::new(Resolved::<dyn UserLookup>::bind(
                &container,
                USER_LOOKUP,
                Rc::new(PhpUserLookup),
            )),
            translator: Rc::new(Resolved::<dyn Translator>::bind(
                &container,
                TRANSLATOR,
                Rc::new(PhpTranslator),
            )),
            notices: Rc::new(Resolved::<dyn Notices>::bind(
                &container,
                NOTICES,
                Rc::new(PhpNotices),
            )),
        });
        SHARED.with(|s| *s.borrow_mut() = Some(shared));
        UsersArea
    }

    /// `area` with the users ports' PHP twins, so a PHP object bound at a port's key is that port.
    pub fn ports(area: ContainerArea) -> ContainerArea {
        area.port::<dyn RoleStore>(ROLE_STORE, port_twins::role_store)
            .port::<dyn Roles>(ROLES, port_twins::roles)
            .port::<dyn Capabilities>(CAPABILITIES, port_twins::capabilities)
            .port::<dyn CapabilityPosts>(CAPABILITY_POSTS, port_twins::capability_posts)
            .port::<dyn CapabilityTerms>(CAPABILITY_TERMS, port_twins::capability_terms)
            .port::<dyn Comments>(COMMENTS, port_twins::comments)
            .port::<dyn ObjectMeta>(OBJECT_META, port_twins::object_meta)
            .port::<dyn FileMods>(FILE_MODS, port_twins::file_mods)
            .port::<dyn Constants>(CONSTANTS, port_twins::constants)
            .port::<dyn Sites>(SITES, port_twins::sites)
            .port::<dyn UserLookup>(USER_LOOKUP, port_twins::user_lookup)
            .port::<dyn Translator>(TRANSLATOR, port_twins::translator)
            .port::<dyn Notices>(NOTICES, port_twins::notices)
    }

    /// `add_filter( 'user_has_cap', $callback, 1, $accepted )`, through PHP's own `add_filter()`.
    fn grant_filter(&self, callback: &str, accepted: i64) {
        let args = [
            Value::Str("user_has_cap".into()),
            Value::Str(callback.into()),
            Value::Int(1),
            Value::Int(accepted),
        ];
        if speedyspec_php::call_catching(&Value::Str("add_filter".into()), &args).is_err() {
            eprintln!("speedyspec_wordpress: adding {callback}() on user_has_cap failed");
        }
    }
}

impl NativeArea for UsersArea {
    fn functions(&self) -> Vec<FunctionBuilder<'static>> {
        native::functions()
    }

    fn request_start(&self) {
        // A request that ended without its end (a fatal error, an aborted worker) leaves nothing behind.
        codec::clear_live();
        codec::reset_depth();
        native::reset_depth();
        let _ = adapters::take_parked();
        if let Err(err) = speedyspec_php::eval("speedyspec://wp-users-roles", SHIM) {
            eprintln!("speedyspec_wordpress: installing the roles and capabilities failed: {err}");
            return;
        }
        // default-filters.php L790-L792.
        self.grant_filter("wp_maybe_grant_install_languages_cap", 1);
        self.grant_filter("wp_maybe_grant_resume_extensions_caps", 1);
        self.grant_filter("wp_maybe_grant_site_health_caps", 4);
    }

    fn request_end(&self) {
        codec::clear_live();
        codec::reset_depth();
        native::reset_depth();
        let _ = adapters::take_parked();
    }
}
