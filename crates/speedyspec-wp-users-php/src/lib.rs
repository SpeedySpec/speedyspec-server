//! WordPress's `WP_Roles`, `WP_Role`, `WP_User`, capabilities.php's roles, capability mapping, super-admin and user
//! check functions, and the user read functions of user.php, pluggable.php and ms-functions.php in PHP, native over
//! the Rust users rules (`speedyspec-wp-users`), as WordPress 7.2-RC2 has them.
//!
//! [`UsersArea`] declares the role classes and twelve functions at the start of every request, from `roles.php`, then
//! `WP_User` and 23 user functions from `user.php` (each class with WordPress's properties, defaults, visibility and
//! `#[AllowDynamicProperties]`). Each body is one line calling a native under `SpeedySpec\WpUsers\Native\`, except
//! two, kept because they hold no rule: `WP_Role::__construct()` is WordPress's two assignments, and `wp_roles()` is
//! WordPress's body, because the global must be made by PHP's `new` so a subclass a plugin put there is kept.
//! Then `current.php` declares the eight current-user functions: pluggable.php's `wp_set_current_user()`,
//! `wp_get_current_user()` and `is_user_logged_in()`, user.php's `_wp_get_current_user()`, `get_current_user_id()` and
//! `setup_userdata()`, and capabilities.php's `current_user_can()` and `current_user_can_for_site()`.
//!
//! **Multisite only.** `add_user_to_blog()`, `remove_user_from_blog()` and `is_user_spammy()` aren't declared by the
//! area: [`prepare_release`] keeps them in `ms-functions.php`, each body one line over its native, so they exist only
//! where WordPress loads that file (`if ( is_multisite() )`, wp-settings.php L505).
//!
//! **The pluggables are ports.** `get_userdata()`, `get_user_by()`, `cache_users()`, `wp_set_current_user()`,
//! `wp_get_current_user()` and `is_user_logged_in()` call the [`UserById`], [`UserByField`], [`UserCacheWarmer`],
//! [`CurrentUserSetter`], [`CurrentUserGetter`] and [`LoggedInCheck`] bound at their keys; each default reaches the next through its port, as
//! WordPress calls the function. pluggable.php's guarded copies are skipped, since the area declares them first.
//!
//! **The consumers' ports.** `UsersArea::new` binds [`NativePostUsers`] at posts' key ([`POST_USERS`]),
//! [`NativeQueryUsers`] at query's and [`NativeIdentity`] at `IDENTITY`; each resolves the users ports on every call.
//! [`IdentityProxy`] is what the runtime hands the transport areas: the `Identity` bound at `IDENTITY`, or the PHP
//! adapter when nothing is.
//!
//! **Who owns the current user.** The global `$current_user` and the seven `setup_userdata()` globals are
//! authoritative: the natives read and write them live and cache no user in Rust. On `determine_current_user` the
//! area adds WordPress's two cookie callbacks, `wp_validate_auth_cookie` at 10 and `wp_validate_logged_in_cookie` at
//! 20 (default-filters.php), and nothing on `set_current_user` (kses and the block supports own theirs). The admin's
//! JWT bearer is the admin area's own callback, not this one's. [`CurrentUser`] is the Rust surface.
//!
//! **Who owns roles.** During a request, `$wp_roles` and its properties are authoritative: the natives read and write
//! the object (from inside its class, so the protected `site_id` too), and call its methods through PHP dispatch, so a
//! plugin's subclass and its overrides run. The role option goes through the [`RoleStore`] bound at `ROLE_STORE`.
//!
//! **Defaults.** A worker doesn't run default-filters.php, so the area adds its part when each request starts: the
//! three `wp_maybe_grant_*` filters on `user_has_cap` (L790-L792), and `wp_cache_set_users_last_changed` on the user
//! meta and role actions (L130-L135). `$wp_roles` is left to wp-settings.php's own
//! `new WP_Roles()` (L726, after `wp_set_wpdb_vars()` has set the table prefix the role option is named from) and to
//! `wp_roles()`, which makes it on first use: made when a request starts, it would read the option before the prefix
//! is set.
//!
//! The ports to unported code are PHP adapters bound in the container at the contracts' keys, resolved on every call
//! ([`Resolved`]), with `#[php_port]` twins so PHP may bind its own ([`UsersArea::ports`]).
//!
//! **Writing users.** `user-write.php` declares user.php's twelve writing functions and pluggable.php's
//! `wp_set_password()` (whose guarded copy is skipped), each one line over its native; [`prepare_release`] gives
//! wp-admin/includes/user.php's `wp_delete_user()` and `get_editable_roles()` one-line native bodies, so they exist
//! only where WordPress loads that file. The natives call [`NativeUserWrites`] (bound at `USER_WRITES`) and
//! [`NativePasswordSetter`] (at `PASSWORD_SETTER`); the code the users port doesn't own (passwords, mail, links, posts,
//! locales, URLs, `WP_Error`, the request, admin notices, meta registration, the auth cookies and the new-user
//! notification) is reached through PHP adapters at the write ports' keys ([`WRITE_KEYS`]).
//!
//! Patterns: Facade (the PHP classes and functions), Adapter (the PHP adapters, [`port_twins::PhpBound`]), Proxy
//! ([`Resolved`]), Decorator (the parking Hook, options and metadata APIs), Repository ([`NativeRoleStore`], and
//! `SqlUserRepository` bound at `USER_REPOSITORY`), Plugin (the pluggable functions as ports), Identity Map (the user
//! caches, through the rules).

mod adapters;
mod auth_adapters;
mod auth_native;
mod authentication;
mod codec;
mod consumers;
mod counts_native;
mod current_adapters;
mod current_native;
mod keys_adapters;
mod keys_native;
mod native;
pub mod port_twins;
mod query_adapters;
mod query_native;
mod query_steps;
mod release;
mod sessions_native;
mod user_adapters;
mod user_native;
mod write_adapters;
mod write_native;
mod write_steps;

use std::cell::RefCell;
use std::rc::Rc;

use speedyspec_container::Container;
use speedyspec_container_php::ContainerArea;
use speedyspec_php::NativeArea;
use speedyspec_php::ext_php_rs::builders::FunctionBuilder;
use speedyspec_php::native::NativeError;
use speedyspec_php_ext::Value;
use speedyspec_secrets_contracts::{SECRETS_STORE, SecretsStore};
use speedyspec_wp_db_contracts::Wpdb;
use speedyspec_wp_hooks_contracts::HookApi;
use speedyspec_wp_meta_contracts::Metadata;
use speedyspec_wp_object_cache_contracts::ObjectCache;
use speedyspec_wp_options_contracts::{NetworkOptions, Options};
use speedyspec_wp_users::{SaltCache, UserReadPorts};
use speedyspec_wp_users_contracts::{
    ACTION_COUNTS, ActionCounts, CACHE_CLEANERS, CAPABILITIES, CAPABILITY_POSTS, CAPABILITY_TERMS,
    COMMENTS, CONSTANTS, COUNT_SCHEDULE, CURRENT_USER, CURRENT_USER_GETTER, CURRENT_USER_SETTER,
    CacheCleaners, Capabilities, CapabilityPosts, CapabilityTerms, Comments, Constants,
    CountSchedule, CurrentUser, CurrentUserGetter, CurrentUserSetter, FILE_MODS, FORMATTING,
    FileMods, Formatting, IDENTITY, LOGGED_IN_CHECK, LoggedInCheck, MICROTIME, Microtime, NOTICES,
    Notices, OBJECT_META, ObjectMeta, ROLE_STORE, ROLES, RoleStore, Roles, SITES, SQL_TEXT, Sites,
    SqlText, TRANSLATOR, Translator, USER_BY_FIELD, USER_BY_ID, USER_CACHE_WARMER, USER_COUNTS,
    USER_LOOKUP, USER_QUERIES, USER_QUERY_CLAUSES, USER_QUERY_POSTS, USER_REPOSITORY, USERS,
    UserByField, UserById, UserCacheWarmer, UserCounts, UserLookup, UserQueries, UserQueryClauses,
    UserQueryPosts, UserRepository, Users,
};
use speedyspec_wp_users_contracts::{
    ADMIN_NOTICES, AUTH_COOKIE_REFRESH, AdminNotices, AuthCookieRefresh, ERROR_OBJECTS,
    ErrorObjects, LINKS, LOCALES, Links, Locales, MAILER, META_REGISTRATION, Mailer,
    MetaRegistration, NEW_USER_NOTIFICATION, NewUserNotification, PASSWORD_SETTER, PASSWORDS,
    PasswordSetter, Passwords, REQUEST_VALUES, RequestValues, URLS, USER_POSTS, USER_WRITES, Urls,
    UserPosts, UserWrites,
};
use speedyspec_wp_users_contracts::{
    ADMIN_REFERER_CHECK, AJAX_REFERER_CHECK, AdminRefererCheck, AjaxRefererCheck, DIE, Die,
    HASH_HMAC, HashHmac, KEYED_HASHER, KEYS, KeyedHasher, Keys, NONCE_CREATOR, NONCE_TICK,
    NONCE_VERIFIER, NONCES, NonceCreator, NonceTick, NonceVerifier, Nonces, REDIRECTS, Redirects,
    SALT_SOURCE, SESSION_TOKEN_SOURCE, SaltSource, SessionTokenSource,
};
use speedyspec_wp_users_contracts::{
    APPLICATION_PASSWORD_LOOKUP, AUTH_COOKIE_CLEARER, AUTH_COOKIE_GENERATOR, AUTH_COOKIE_PARSER,
    AUTH_COOKIE_SETTER, AUTH_COOKIE_VALIDATOR, AUTH_REDIRECT, AUTHENTICATION, AUTHENTICATOR,
    ApplicationPasswordLookup, AuthCookieClearer, AuthCookieGenerator, AuthCookieParser,
    AuthCookieSetter, AuthCookieValidator, AuthRedirect, Authentication, Authenticator, LOGOUT,
    Logout, RESPONSE_COOKIES, ResponseCookies, SESSION_MANAGER, SessionManager, USER_SESSIONS,
    UserSessions,
};
use speedyspec_wp_users_sql::SqlUserRepository;

pub use adapters::{
    NativeCapabilities, NativeRoleStore, NativeRoles, PhpCapabilityPosts, PhpCapabilityTerms,
    PhpComments, PhpConstants, PhpFileMods, PhpNotices, PhpObjectMeta, PhpSites, PhpTranslator,
    PhpUserLookup, Resolved,
};
pub use auth_adapters::{
    CapturingCookies, NativeSessionManager, PhpApplicationPasswordLookup, PhpProfiles,
    PhpResponseCookies, PhpSessionManager, PhpSessionManagers, PhpSignInSteps,
};
pub use auth_native::{
    NativeAuthCookieClearer, NativeAuthCookieGenerator, NativeAuthCookieParser,
    NativeAuthCookieSetter, NativeAuthCookieValidator, NativeAuthRedirect, NativeAuthenticator,
    NativeLogout,
};
pub use authentication::{NativeAuthentication, NativeUserSessions};
pub use codec::{Thrown, copied, from_php, to_php};
pub use consumers::{IdentityProxy, NativeIdentity, NativePostUsers, NativeQueryUsers, POST_USERS};
pub use current_adapters::{
    NativeCurrentUser, NativeCurrentUserGetter, NativeCurrentUserSetter, NativeLoggedInCheck,
};
pub use keys_adapters::{
    PhpDie, PhpHashHmac, PhpRedirects, PhpSessionTokenSource, UnboundSecretsStore,
};
pub use keys_native::{
    NativeAdminRefererCheck, NativeAjaxRefererCheck, NativeKeyedHasher, NativeKeys,
    NativeNonceCreator, NativeNonceTick, NativeNonceVerifier, NativeNonces, NativeSaltSource,
};
pub use native::NATIVE;
pub use query_adapters::{
    PhpActionCounts, PhpCountSchedule, PhpSqlText, PhpUserQueryClauses, PhpUserQueryPosts,
    PhpUserQueryRoles,
};
pub use query_native::{NativeUserCounts, NativeUserQueries};
pub use release::{
    ADMIN_USER_FILE, ADMIN_USER_FUNCTIONS, CAPABILITIES_FILE, MULTISITE_FILE, MULTISITE_FUNCTIONS,
    PORTED_FUNCTIONS, ROLE_CLASS_FILES, ROLE_CLASS_STUB, SESSION_CLASS_FILES, SESSION_CLASS_STUB,
    USER_CLASS_FILE, USER_CLASS_STUB, USER_FUNCTIONS, USER_QUERY_FILE, USER_QUERY_STUB,
    native_bodies, prepare_release, strip_functions, strip_ported,
};
pub use user_adapters::{
    NativeUserByField, NativeUserById, NativeUserCacheWarmer, NativeUserLookup, NativeUsers,
    PhpCacheCleaners, PhpFormatting, PhpMicrotime,
};
pub use write_adapters::{
    PhpAdminNotices, PhpAuthCookieRefresh, PhpErrorObjects, PhpLinks, PhpLocales, PhpMailer,
    PhpMetaRegistration, PhpNewUserNotification, PhpPasswords, PhpRequestValues, PhpUrls,
    PhpUserPosts,
};
pub use write_native::{NativePasswordSetter, NativeUserWrites};

const SHIM: &str = include_str!("roles.php");
const USER_SHIM: &str = include_str!("user.php");
const CURRENT_SHIM: &str = include_str!("current.php");
const QUERY_SHIM: &str = include_str!("user-query.php");
const WRITE_SHIM: &str = include_str!("user-write.php");
const KEYS_SHIM: &str = include_str!("keys.php");
const SESSIONS_SHIM: &str = include_str!("sessions.php");
const AUTH_SHIM: &str = include_str!("auth.php");

/// keys.php's label.
const KEYS_LABEL: &str = "speedyspec://wp-users-keys";

/// The files the area evaluates at the start of every request, in order: each label, its code, and what it installs.
const SHIMS: [(&str, &str, &str); 8] = [
    (
        "speedyspec://wp-users-roles",
        SHIM,
        "the roles and capabilities",
    ),
    (
        "speedyspec://wp-users-user",
        USER_SHIM,
        "WP_User and the user functions",
    ),
    (
        "speedyspec://wp-users-current",
        CURRENT_SHIM,
        "the current-user functions",
    ),
    (
        "speedyspec://wp-users-query",
        QUERY_SHIM,
        "WP_User_Query and the user counts",
    ),
    (
        "speedyspec://wp-users-write",
        WRITE_SHIM,
        "the user write functions",
    ),
    (KEYS_LABEL, KEYS_SHIM, "the keys and nonces"),
    (
        "speedyspec://wp-users-sessions",
        SESSIONS_SHIM,
        "the session tokens",
    ),
    (
        "speedyspec://wp-users-auth",
        AUTH_SHIM,
        "the sessions and sign-in",
    ),
];

/// The keys of the sign-in's ports, in [`UsersArea::ports`]' order: pluggable.php's eight sign-in and cookie
/// functions, the three ports they reach unported code through (each with a twin), then the two Rust surfaces.
pub const AUTH_KEYS: [&str; 13] = [
    "SpeedySpec\\WpUsers\\Authenticator",
    "SpeedySpec\\WpUsers\\Logout",
    "SpeedySpec\\WpUsers\\AuthCookieValidator",
    "SpeedySpec\\WpUsers\\AuthCookieGenerator",
    "SpeedySpec\\WpUsers\\AuthCookieParser",
    "SpeedySpec\\WpUsers\\AuthCookieSetter",
    "SpeedySpec\\WpUsers\\AuthCookieClearer",
    "SpeedySpec\\WpUsers\\AuthRedirect",
    "SpeedySpec\\WpUsers\\ResponseCookies",
    "SpeedySpec\\WpUsers\\ApplicationPasswordLookup",
    "SpeedySpec\\WpUsers\\SessionManager",
    "SpeedySpec\\WpUsers\\Authentication",
    "SpeedySpec\\WpUsers\\UserSessions",
];

/// The log event of a request whose `sessions.php` or `auth.php` failed to install: pluggable.php's and user.php's
/// own sign-in then run, over WordPress's own session classes if the release still declares them. The detail names
/// the file, never a value.
pub const AUTH_INSTALL_FAILED: &str = "users_auth_install_failed";

/// The files [`AUTH_INSTALL_FAILED`] reports: those after keys.php.
const AUTH_LABELS: [&str; 2] = [
    "speedyspec://wp-users-sessions",
    "speedyspec://wp-users-auth",
];

/// The keys of the keys' and nonces' twins, in [`UsersArea::ports`]' order: pluggable.php's seven functions, then the
/// four ports they reach unported code through.
pub const KEYS_KEYS: [&str; 11] = [
    "SpeedySpec\\WpUsers\\SaltSource",
    "SpeedySpec\\WpUsers\\KeyedHasher",
    "SpeedySpec\\WpUsers\\NonceTick",
    "SpeedySpec\\WpUsers\\NonceCreator",
    "SpeedySpec\\WpUsers\\NonceVerifier",
    "SpeedySpec\\WpUsers\\AdminRefererCheck",
    "SpeedySpec\\WpUsers\\AjaxRefererCheck",
    "SpeedySpec\\WpUsers\\SessionTokenSource",
    "SpeedySpec\\WpUsers\\HashHmac",
    "SpeedySpec\\WpUsers\\Redirects",
    "SpeedySpec\\WpUsers\\Die",
];

/// The log event of a request whose `keys.php` failed to install, or wasn't reached because a file the area installs
/// before it failed: pluggable.php's own keys and nonces then run. The detail names the file.
pub const KEYS_INSTALL_FAILED: &str = "users_keys_install_failed";

/// The log event of a nonce the admin shell's [`Nonces::create`] could not make (it answers `""`, which never
/// verifies). The detail is the error's `Display`: a class and message, never a key.
pub const NONCE_FAILED: &str = "users_nonce_failed";

/// Where the area finds the Secrets API's store: the secrets contracts' key, resolved on every call.
pub const SECRETS_STORE_KEY: &str = SECRETS_STORE;

/// The `ms_loaded` listener that adds `wp_send_new_user_notifications()` on the network screens' actions, as
/// ms-default-filters.php L30-L32 does: named, so a plugin may remove it.
pub const NETWORK_USER_NOTIFICATIONS: &str =
    "SpeedySpec\\WpUsers\\Php\\add_network_user_notifications";

/// The keys of the write ports' twins, in [`UsersArea::ports`]' order: the write surface, `wp_set_password()`'s port
/// and the twelve ports to code the users port doesn't own.
pub const WRITE_KEYS: [&str; 14] = [
    "SpeedySpec\\WpUsers\\UserWrites",
    "SpeedySpec\\WpUsers\\PasswordSetter",
    "SpeedySpec\\WpUsers\\Passwords",
    "SpeedySpec\\WpUsers\\Mailer",
    "SpeedySpec\\WpUsers\\Links",
    "SpeedySpec\\WpUsers\\UserPosts",
    "SpeedySpec\\WpUsers\\Locales",
    "SpeedySpec\\WpUsers\\Urls",
    "SpeedySpec\\WpUsers\\ErrorObjects",
    "SpeedySpec\\WpUsers\\RequestValues",
    "SpeedySpec\\WpUsers\\AdminNotices",
    "SpeedySpec\\WpUsers\\MetaRegistration",
    "SpeedySpec\\WpUsers\\AuthCookieRefresh",
    "SpeedySpec\\WpUsers\\NewUserNotification",
];

/// The `ms_loaded` listener that removes the count's schedule actions on multisite, as ms-default-filters.php L91-L92
/// does: named, so a plugin may remove it.
pub const COUNT_SCHEDULE_REMOVER: &str = "SpeedySpec\\WpUsers\\Php\\remove_count_schedule";

/// The actions default-filters.php hooks `wp_cache_set_users_last_changed` on (L130-L135).
const LAST_CHANGED_ACTIONS: [&str; 6] = [
    "added_user_meta",
    "updated_user_meta",
    "deleted_user_meta",
    "add_user_role",
    "set_user_role",
    "remove_user_role",
];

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
    pub(crate) cache: Rc<dyn ObjectCache>,
    pub(crate) metadata: adapters::ParkingMetadata,
    pub(crate) wpdb: Rc<dyn Wpdb>,
    pub(crate) repository: Rc<dyn UserRepository>,
    pub(crate) formatting: Rc<dyn Formatting>,
    pub(crate) clock: Rc<dyn Microtime>,
    pub(crate) cleaners: Rc<dyn CacheCleaners>,
    pub(crate) by_id: Rc<dyn UserById>,
    pub(crate) by_field: Rc<dyn UserByField>,
    pub(crate) warmer: Rc<dyn UserCacheWarmer>,
    pub(crate) current: Rc<dyn CurrentUser>,
    pub(crate) setter: Rc<dyn CurrentUserSetter>,
    pub(crate) getter: Rc<dyn CurrentUserGetter>,
    pub(crate) logged_in: Rc<dyn LoggedInCheck>,
    pub(crate) capabilities: Rc<dyn Capabilities>,
    pub(crate) queries: Rc<dyn UserQueries>,
    pub(crate) counts: Rc<dyn UserCounts>,
    pub(crate) clauses: Rc<dyn UserQueryClauses>,
    pub(crate) query_posts: Rc<dyn UserQueryPosts>,
    pub(crate) sql: Rc<dyn SqlText>,
    pub(crate) actions: Rc<dyn ActionCounts>,
    pub(crate) schedule: Rc<dyn CountSchedule>,
    pub(crate) writes: Rc<dyn UserWrites>,
    pub(crate) password_setter: Rc<dyn PasswordSetter>,
    pub(crate) passwords: Rc<dyn Passwords>,
    pub(crate) mailer: Rc<dyn Mailer>,
    pub(crate) links: Rc<dyn Links>,
    pub(crate) user_posts: Rc<dyn UserPosts>,
    pub(crate) locales: Rc<dyn Locales>,
    pub(crate) urls: Rc<dyn Urls>,
    pub(crate) error_objects: Rc<dyn ErrorObjects>,
    pub(crate) request: Rc<dyn RequestValues>,
    pub(crate) admin_notices: Rc<dyn AdminNotices>,
    pub(crate) registration: Rc<dyn MetaRegistration>,
    pub(crate) cookies: Rc<dyn AuthCookieRefresh>,
    pub(crate) notifier: Rc<dyn NewUserNotification>,
    /// This request's `wp_salt()` cache, replaced when a request starts.
    pub(crate) salts: RefCell<Rc<SaltCache>>,
    /// The area's log: `(event, detail)`.
    pub(crate) log: RefCell<Rc<Log>>,
    /// `wp_salt()`'s port, kept as the proxy so [`NativeKeys`] can tell the native default from a PHP rebinding.
    pub(crate) salt_source: Rc<Resolved<dyn SaltSource>>,
    pub(crate) hasher: Rc<dyn KeyedHasher>,
    pub(crate) tick: Rc<dyn NonceTick>,
    pub(crate) creator: Rc<dyn NonceCreator>,
    pub(crate) verifier: Rc<dyn NonceVerifier>,
    pub(crate) admin_referer: Rc<dyn AdminRefererCheck>,
    pub(crate) ajax_referer: Rc<dyn AjaxRefererCheck>,
    pub(crate) token: Rc<dyn SessionTokenSource>,
    pub(crate) hmac: Rc<dyn HashHmac>,
    pub(crate) redirects: Rc<dyn Redirects>,
    pub(crate) stops: Rc<dyn Die>,
    pub(crate) secrets: Rc<dyn SecretsStore>,
    pub(crate) authenticator: Rc<dyn Authenticator>,
    pub(crate) logout: Rc<dyn Logout>,
    pub(crate) validator: Rc<dyn AuthCookieValidator>,
    pub(crate) generator: Rc<dyn AuthCookieGenerator>,
    pub(crate) parser: Rc<dyn AuthCookieParser>,
    pub(crate) auth_setter: Rc<dyn AuthCookieSetter>,
    pub(crate) clearer: Rc<dyn AuthCookieClearer>,
    pub(crate) auth_redirect: Rc<dyn AuthRedirect>,
    /// `setcookie()` through the port at `RESPONSE_COOKIES`, captured while [`NativeAuthentication`] runs.
    pub(crate) response_cookies: Rc<CapturingCookies>,
    pub(crate) app_passwords: Rc<dyn ApplicationPasswordLookup>,
    /// `SESSION_MANAGER`, resolved per call; WordPress's own `WP_User_Meta_Session_Tokens` diverts to it while
    /// another store is bound there (final review I1).
    pub(crate) session_manager: Rc<Resolved<dyn SessionManager>>,
}

/// A log line, `(event, detail)`.
type Log = dyn Fn(&str, &str);

/// The area's log when the worker gives none: stderr, as the Secrets area's.
fn stderr_log(event: &str, detail: &str) {
    eprintln!("speedyspec_wordpress: {event}: {detail}");
}

impl Shared {
    /// What reading users reaches, for one call.
    pub(crate) fn read_ports(&self) -> UserReadPorts<'_> {
        UserReadPorts {
            hooks: &self.hooks,
            cache: self.cache.as_ref(),
            meta: &self.metadata,
            users: self.repository.as_ref(),
            formatting: self.formatting.as_ref(),
            notices: self.notices.as_ref(),
            translator: self.translator.as_ref(),
            clock: self.clock.as_ref(),
            sites: self.sites.as_ref(),
        }
    }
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

/// The native area of WordPress's roles, capability mapping and user reads.
pub struct UsersArea;

impl UsersArea {
    /// The area over `hooks`, `options`, `network`, the object cache, `wpdb` and the metadata API, with the role
    /// store, roles, capabilities, the user repository, the users read surface and the pluggable user functions
    /// bound at their keys, and each port's PHP adapter bound at its key, in `container`.
    pub fn new(
        container: Rc<Container>,
        hooks: Rc<dyn HookApi>,
        options: Rc<dyn Options>,
        network: Rc<dyn NetworkOptions>,
        cache: Rc<dyn ObjectCache>,
        wpdb: Rc<dyn Wpdb>,
        metadata: Rc<dyn Metadata>,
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
        let capabilities: Rc<dyn Capabilities> = Rc::new(Resolved::<dyn Capabilities>::bind(
            &container,
            CAPABILITIES,
            Rc::new(NativeCapabilities),
        ));
        // The Rust surfaces of the keys and nonces (the admin shell's): bound for Rust callers, never called here.
        let keys: Rc<dyn Keys> = Rc::new(NativeKeys);
        container.bind_port::<dyn Keys>(KEYS, move |_, _| Ok(keys.clone()));
        let nonces: Rc<dyn Nonces> = Rc::new(NativeNonces);
        container.bind_port::<dyn Nonces>(NONCES, move |_, _| Ok(nonces.clone()));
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
                Rc::new(NativeUserLookup),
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
            cache,
            metadata: adapters::ParkingMetadata(metadata),
            repository: Rc::new(Resolved::<dyn UserRepository>::bind(
                &container,
                USER_REPOSITORY,
                Rc::new(SqlUserRepository::new(wpdb.clone(), "default")),
            )),
            wpdb,
            formatting: Rc::new(Resolved::<dyn Formatting>::bind(
                &container,
                FORMATTING,
                Rc::new(PhpFormatting),
            )),
            clock: Rc::new(Resolved::<dyn Microtime>::bind(
                &container,
                MICROTIME,
                Rc::new(PhpMicrotime),
            )),
            cleaners: Rc::new(Resolved::<dyn CacheCleaners>::bind(
                &container,
                CACHE_CLEANERS,
                Rc::new(PhpCacheCleaners),
            )),
            by_id: Rc::new(Resolved::<dyn UserById>::bind(
                &container,
                USER_BY_ID,
                Rc::new(NativeUserById),
            )),
            by_field: Rc::new(Resolved::<dyn UserByField>::bind(
                &container,
                USER_BY_FIELD,
                Rc::new(NativeUserByField),
            )),
            warmer: Rc::new(Resolved::<dyn UserCacheWarmer>::bind(
                &container,
                USER_CACHE_WARMER,
                Rc::new(NativeUserCacheWarmer),
            )),
            current: Rc::new(Resolved::<dyn CurrentUser>::bind(
                &container,
                CURRENT_USER,
                Rc::new(NativeCurrentUser),
            )),
            setter: Rc::new(Resolved::<dyn CurrentUserSetter>::bind(
                &container,
                CURRENT_USER_SETTER,
                Rc::new(NativeCurrentUserSetter),
            )),
            getter: Rc::new(Resolved::<dyn CurrentUserGetter>::bind(
                &container,
                CURRENT_USER_GETTER,
                Rc::new(NativeCurrentUserGetter),
            )),
            logged_in: Rc::new(Resolved::<dyn LoggedInCheck>::bind(
                &container,
                LOGGED_IN_CHECK,
                Rc::new(NativeLoggedInCheck),
            )),
            capabilities,
            queries: Rc::new(Resolved::<dyn UserQueries>::bind(
                &container,
                USER_QUERIES,
                Rc::new(NativeUserQueries),
            )),
            counts: Rc::new(Resolved::<dyn UserCounts>::bind(
                &container,
                USER_COUNTS,
                Rc::new(NativeUserCounts),
            )),
            clauses: Rc::new(Resolved::<dyn UserQueryClauses>::bind(
                &container,
                USER_QUERY_CLAUSES,
                Rc::new(PhpUserQueryClauses),
            )),
            query_posts: Rc::new(Resolved::<dyn UserQueryPosts>::bind(
                &container,
                USER_QUERY_POSTS,
                Rc::new(PhpUserQueryPosts),
            )),
            sql: Rc::new(Resolved::<dyn SqlText>::bind(
                &container,
                SQL_TEXT,
                Rc::new(PhpSqlText),
            )),
            actions: Rc::new(Resolved::<dyn ActionCounts>::bind(
                &container,
                ACTION_COUNTS,
                Rc::new(PhpActionCounts),
            )),
            schedule: Rc::new(Resolved::<dyn CountSchedule>::bind(
                &container,
                COUNT_SCHEDULE,
                Rc::new(PhpCountSchedule),
            )),
            writes: Rc::new(Resolved::<dyn UserWrites>::bind(
                &container,
                USER_WRITES,
                Rc::new(NativeUserWrites),
            )),
            password_setter: Rc::new(Resolved::<dyn PasswordSetter>::bind(
                &container,
                PASSWORD_SETTER,
                Rc::new(NativePasswordSetter),
            )),
            passwords: Rc::new(Resolved::<dyn Passwords>::bind(
                &container,
                PASSWORDS,
                Rc::new(PhpPasswords),
            )),
            mailer: Rc::new(Resolved::<dyn Mailer>::bind(
                &container,
                MAILER,
                Rc::new(PhpMailer),
            )),
            links: Rc::new(Resolved::<dyn Links>::bind(
                &container,
                LINKS,
                Rc::new(PhpLinks),
            )),
            user_posts: Rc::new(Resolved::<dyn UserPosts>::bind(
                &container,
                USER_POSTS,
                Rc::new(PhpUserPosts),
            )),
            locales: Rc::new(Resolved::<dyn Locales>::bind(
                &container,
                LOCALES,
                Rc::new(PhpLocales),
            )),
            urls: Rc::new(Resolved::<dyn Urls>::bind(
                &container,
                URLS,
                Rc::new(PhpUrls),
            )),
            error_objects: Rc::new(Resolved::<dyn ErrorObjects>::bind(
                &container,
                ERROR_OBJECTS,
                Rc::new(PhpErrorObjects),
            )),
            request: Rc::new(Resolved::<dyn RequestValues>::bind(
                &container,
                REQUEST_VALUES,
                Rc::new(PhpRequestValues),
            )),
            admin_notices: Rc::new(Resolved::<dyn AdminNotices>::bind(
                &container,
                ADMIN_NOTICES,
                Rc::new(PhpAdminNotices),
            )),
            registration: Rc::new(Resolved::<dyn MetaRegistration>::bind(
                &container,
                META_REGISTRATION,
                Rc::new(PhpMetaRegistration),
            )),
            cookies: Rc::new(Resolved::<dyn AuthCookieRefresh>::bind(
                &container,
                AUTH_COOKIE_REFRESH,
                Rc::new(PhpAuthCookieRefresh),
            )),
            notifier: Rc::new(Resolved::<dyn NewUserNotification>::bind(
                &container,
                NEW_USER_NOTIFICATION,
                Rc::new(PhpNewUserNotification),
            )),
            salts: RefCell::new(Rc::new(SaltCache::new())),
            log: RefCell::new(Rc::new(stderr_log)),
            salt_source: Rc::new(Resolved::<dyn SaltSource>::bind(
                &container,
                SALT_SOURCE,
                Rc::new(NativeSaltSource),
            )),
            hasher: Rc::new(Resolved::<dyn KeyedHasher>::bind(
                &container,
                KEYED_HASHER,
                Rc::new(NativeKeyedHasher),
            )),
            tick: Rc::new(Resolved::<dyn NonceTick>::bind(
                &container,
                NONCE_TICK,
                Rc::new(NativeNonceTick),
            )),
            creator: Rc::new(Resolved::<dyn NonceCreator>::bind(
                &container,
                NONCE_CREATOR,
                Rc::new(NativeNonceCreator),
            )),
            verifier: Rc::new(Resolved::<dyn NonceVerifier>::bind(
                &container,
                NONCE_VERIFIER,
                Rc::new(NativeNonceVerifier),
            )),
            admin_referer: Rc::new(Resolved::<dyn AdminRefererCheck>::bind(
                &container,
                ADMIN_REFERER_CHECK,
                Rc::new(NativeAdminRefererCheck),
            )),
            ajax_referer: Rc::new(Resolved::<dyn AjaxRefererCheck>::bind(
                &container,
                AJAX_REFERER_CHECK,
                Rc::new(NativeAjaxRefererCheck),
            )),
            token: Rc::new(Resolved::<dyn SessionTokenSource>::bind(
                &container,
                SESSION_TOKEN_SOURCE,
                Rc::new(PhpSessionTokenSource),
            )),
            hmac: Rc::new(Resolved::<dyn HashHmac>::bind(
                &container,
                HASH_HMAC,
                Rc::new(PhpHashHmac),
            )),
            redirects: Rc::new(Resolved::<dyn Redirects>::bind(
                &container,
                REDIRECTS,
                Rc::new(PhpRedirects),
            )),
            stops: Rc::new(Resolved::<dyn Die>::bind(&container, DIE, Rc::new(PhpDie))),
            // Bound by the Secrets area, before or after this one: resolved on every call, and never bound here.
            secrets: Rc::new(Resolved::<dyn SecretsStore>::unbound(
                &container,
                SECRETS_STORE,
                Rc::new(UnboundSecretsStore),
            )),
            authenticator: Rc::new(Resolved::<dyn Authenticator>::bind(
                &container,
                AUTHENTICATOR,
                Rc::new(NativeAuthenticator),
            )),
            logout: Rc::new(Resolved::<dyn Logout>::bind(
                &container,
                LOGOUT,
                Rc::new(NativeLogout),
            )),
            validator: Rc::new(Resolved::<dyn AuthCookieValidator>::bind(
                &container,
                AUTH_COOKIE_VALIDATOR,
                Rc::new(NativeAuthCookieValidator),
            )),
            generator: Rc::new(Resolved::<dyn AuthCookieGenerator>::bind(
                &container,
                AUTH_COOKIE_GENERATOR,
                Rc::new(NativeAuthCookieGenerator),
            )),
            parser: Rc::new(Resolved::<dyn AuthCookieParser>::bind(
                &container,
                AUTH_COOKIE_PARSER,
                Rc::new(NativeAuthCookieParser),
            )),
            auth_setter: Rc::new(Resolved::<dyn AuthCookieSetter>::bind(
                &container,
                AUTH_COOKIE_SETTER,
                Rc::new(NativeAuthCookieSetter),
            )),
            clearer: Rc::new(Resolved::<dyn AuthCookieClearer>::bind(
                &container,
                AUTH_COOKIE_CLEARER,
                Rc::new(NativeAuthCookieClearer),
            )),
            auth_redirect: Rc::new(Resolved::<dyn AuthRedirect>::bind(
                &container,
                AUTH_REDIRECT,
                Rc::new(NativeAuthRedirect),
            )),
            response_cookies: Rc::new(CapturingCookies::new(Rc::new(Resolved::<
                dyn ResponseCookies,
            >::bind(
                &container,
                RESPONSE_COOKIES,
                Rc::new(PhpResponseCookies),
            )))),
            app_passwords: Rc::new(Resolved::<dyn ApplicationPasswordLookup>::bind(
                &container,
                APPLICATION_PASSWORD_LOOKUP,
                Rc::new(PhpApplicationPasswordLookup),
            )),
            session_manager: Rc::new(Resolved::<dyn SessionManager>::bind(
                &container,
                SESSION_MANAGER,
                Rc::new(NativeSessionManager),
            )),
        });
        // The Rust surfaces of the sessions and sign-in (the admin API's): bound for Rust callers, never called here.
        let _authentication: Rc<dyn Authentication> =
            Rc::new(Resolved::<dyn Authentication>::bind(
                &container,
                AUTHENTICATION,
                Rc::new(NativeAuthentication),
            ));
        let _sessions: Rc<dyn UserSessions> = Rc::new(Resolved::<dyn UserSessions>::bind(
            &container,
            USER_SESSIONS,
            Rc::new(NativeUserSessions),
        ));
        let _users: Rc<dyn Users> = Rc::new(Resolved::<dyn Users>::bind(
            &container,
            USERS,
            Rc::new(NativeUsers),
        ));
        SHARED.with(|s| *s.borrow_mut() = Some(shared));
        // The consumers' ports (Adapter), at their keys: the area registers after posts and query, so these replace
        // their PHP adapters; a PHP object bound at a key in a request still wins.
        let post_users: Rc<dyn speedyspec_wp_posts_contracts::Users> = Rc::new(NativePostUsers);
        container.bind_port::<dyn speedyspec_wp_posts_contracts::Users>(POST_USERS, move |_, _| {
            Ok(post_users.clone())
        });
        let query_users: Rc<dyn speedyspec_wp_query_contracts::Users> = Rc::new(NativeQueryUsers);
        container.bind_port::<dyn speedyspec_wp_query_contracts::Users>(
            speedyspec_wp_query_contracts::USERS,
            move |_, _| Ok(query_users.clone()),
        );
        let identity: Rc<dyn speedyspec_operation_contracts::Identity> = Rc::new(NativeIdentity);
        container
            .bind_port::<dyn speedyspec_operation_contracts::Identity>(IDENTITY, move |_, _| {
                Ok(identity.clone())
            });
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
            .port::<dyn UserRepository>(USER_REPOSITORY, port_twins::user_repository)
            .port::<dyn Users>(USERS, port_twins::users)
            .port::<dyn UserById>(USER_BY_ID, port_twins::user_by_id)
            .port::<dyn UserByField>(USER_BY_FIELD, port_twins::user_by_field)
            .port::<dyn UserCacheWarmer>(USER_CACHE_WARMER, port_twins::user_cache_warmer)
            .port::<dyn Formatting>(FORMATTING, port_twins::formatting)
            .port::<dyn Microtime>(MICROTIME, port_twins::microtime)
            .port::<dyn CacheCleaners>(CACHE_CLEANERS, port_twins::cache_cleaners)
            .port::<dyn CurrentUser>(CURRENT_USER, port_twins::current_user)
            .port::<dyn CurrentUserSetter>(CURRENT_USER_SETTER, port_twins::current_user_setter)
            .port::<dyn CurrentUserGetter>(CURRENT_USER_GETTER, port_twins::current_user_getter)
            .port::<dyn LoggedInCheck>(LOGGED_IN_CHECK, port_twins::logged_in_check)
            .port::<dyn speedyspec_operation_contracts::Identity>(IDENTITY, port_twins::identity)
            .port::<dyn UserQueries>(USER_QUERIES, port_twins::user_queries)
            .port::<dyn UserCounts>(USER_COUNTS, port_twins::user_counts)
            .port::<dyn UserQueryClauses>(USER_QUERY_CLAUSES, port_twins::user_query_clauses)
            .port::<dyn UserQueryPosts>(USER_QUERY_POSTS, port_twins::user_query_posts)
            .port::<dyn SqlText>(SQL_TEXT, port_twins::sql_text)
            .port::<dyn ActionCounts>(ACTION_COUNTS, port_twins::action_counts)
            .port::<dyn CountSchedule>(COUNT_SCHEDULE, port_twins::count_schedule)
            .port::<dyn UserWrites>(USER_WRITES, port_twins::user_writes)
            .port::<dyn PasswordSetter>(PASSWORD_SETTER, port_twins::password_setter)
            .port::<dyn Passwords>(PASSWORDS, port_twins::passwords)
            .port::<dyn Mailer>(MAILER, port_twins::mailer)
            .port::<dyn Links>(LINKS, port_twins::links)
            .port::<dyn UserPosts>(USER_POSTS, port_twins::user_posts)
            .port::<dyn Locales>(LOCALES, port_twins::locales)
            .port::<dyn Urls>(URLS, port_twins::urls)
            .port::<dyn ErrorObjects>(ERROR_OBJECTS, port_twins::error_objects)
            .port::<dyn RequestValues>(REQUEST_VALUES, port_twins::request_values)
            .port::<dyn AdminNotices>(ADMIN_NOTICES, port_twins::admin_notices)
            .port::<dyn MetaRegistration>(META_REGISTRATION, port_twins::meta_registration)
            .port::<dyn AuthCookieRefresh>(AUTH_COOKIE_REFRESH, port_twins::auth_cookie_refresh)
            .port::<dyn NewUserNotification>(
                NEW_USER_NOTIFICATION,
                port_twins::new_user_notification,
            )
            .port::<dyn SaltSource>(SALT_SOURCE, port_twins::salt_source)
            .port::<dyn KeyedHasher>(KEYED_HASHER, port_twins::keyed_hasher)
            .port::<dyn NonceTick>(NONCE_TICK, port_twins::nonce_tick)
            .port::<dyn NonceCreator>(NONCE_CREATOR, port_twins::nonce_creator)
            .port::<dyn NonceVerifier>(NONCE_VERIFIER, port_twins::nonce_verifier)
            .port::<dyn AdminRefererCheck>(ADMIN_REFERER_CHECK, port_twins::admin_referer_check)
            .port::<dyn AjaxRefererCheck>(AJAX_REFERER_CHECK, port_twins::ajax_referer_check)
            .port::<dyn SessionTokenSource>(SESSION_TOKEN_SOURCE, port_twins::session_token_source)
            .port::<dyn HashHmac>(HASH_HMAC, port_twins::hash_hmac)
            .port::<dyn Redirects>(REDIRECTS, port_twins::redirects)
            .port::<dyn Die>(DIE, port_twins::die)
            .port::<dyn Authenticator>(AUTHENTICATOR, port_twins::authenticator)
            .port::<dyn Logout>(LOGOUT, port_twins::logout)
            .port::<dyn AuthCookieValidator>(
                AUTH_COOKIE_VALIDATOR,
                port_twins::auth_cookie_validator,
            )
            .port::<dyn AuthCookieGenerator>(
                AUTH_COOKIE_GENERATOR,
                port_twins::auth_cookie_generator,
            )
            .port::<dyn AuthCookieParser>(AUTH_COOKIE_PARSER, port_twins::auth_cookie_parser)
            .port::<dyn AuthCookieSetter>(AUTH_COOKIE_SETTER, port_twins::auth_cookie_setter)
            .port::<dyn AuthCookieClearer>(AUTH_COOKIE_CLEARER, port_twins::auth_cookie_clearer)
            .port::<dyn AuthRedirect>(AUTH_REDIRECT, port_twins::auth_redirect)
            .port::<dyn ResponseCookies>(RESPONSE_COOKIES, port_twins::response_cookies)
            .port::<dyn ApplicationPasswordLookup>(
                APPLICATION_PASSWORD_LOOKUP,
                port_twins::application_password_lookup,
            )
            .port::<dyn SessionManager>(SESSION_MANAGER, port_twins::session_manager)
    }

    /// The area logging through `log( $event, $detail )` (the worker's JSON log line) instead of stderr: a request
    /// whose keys the Secrets API couldn't answer logs `users_keys_unavailable` once, with the error's `Display`,
    /// never a value.
    pub fn with_log(self, log: impl Fn(&str, &str) + 'static) -> UsersArea {
        SHARED.with(|s| {
            if let Some(shared) = s.borrow().as_ref() {
                *shared.log.borrow_mut() = Rc::new(log);
            }
        });
        self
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

    /// `add_action( $hook, $callback, $priority, $accepted )`, through PHP's own `add_action()`.
    fn action(&self, hook: &str, callback: &str, priority: i64, accepted: i64) {
        let args = [
            Value::Str(hook.into()),
            Value::Str(callback.into()),
            Value::Int(priority),
            Value::Int(accepted),
        ];
        if speedyspec_php::call_catching(&Value::Str("add_action".into()), &args).is_err() {
            eprintln!("speedyspec_wordpress: adding {callback}() on {hook} failed");
        }
    }

    /// `add_action( $hook, 'wp_cache_set_users_last_changed' )`, through PHP's own `add_action()`.
    fn last_changed_action(&self, hook: &str) {
        let args = [
            Value::Str(hook.into()),
            Value::Str("wp_cache_set_users_last_changed".into()),
        ];
        if speedyspec_php::call_catching(&Value::Str("add_action".into()), &args).is_err() {
            eprintln!(
                "speedyspec_wordpress: adding wp_cache_set_users_last_changed() on {hook} failed"
            );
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
        // RC2's `static $cached_salts` and `$duplicated_keys` live for one request.
        SHARED.with(|s| {
            if let Some(shared) = s.borrow().as_ref() {
                *shared.salts.borrow_mut() = Rc::new(SaltCache::new());
                shared.response_cookies.reset();
            }
        });
        auth_native::reset_wiring();
        for (label, code, what) in SHIMS {
            if let Err(err) = speedyspec_php::eval(label, code) {
                // Without keys.php (and every file before it), pluggable.php's own copies would run over WordPress's
                // option rows; without sessions.php or auth.php, its own sign-in would: the worker's log must show it.
                let (event, detail) = if AUTH_LABELS.contains(&label) {
                    (
                        AUTH_INSTALL_FAILED,
                        format!("installing {what} failed: {err}"),
                    )
                } else if label == KEYS_LABEL {
                    (
                        KEYS_INSTALL_FAILED,
                        format!("installing {what} failed: {err}"),
                    )
                } else {
                    (
                        KEYS_INSTALL_FAILED,
                        format!("installing {what} failed, so keys.php is not installed: {err}"),
                    )
                };
                SHARED.with(|s| match s.borrow().as_ref() {
                    Some(shared) => {
                        let log = shared.log.borrow().clone();
                        log(event, &detail);
                    }
                    None => eprintln!("speedyspec_wordpress: {detail}"),
                });
                return;
            }
        }
        // default-filters.php L790-L792.
        self.grant_filter("wp_maybe_grant_install_languages_cap", 1);
        self.grant_filter("wp_maybe_grant_resume_extensions_caps", 1);
        self.grant_filter("wp_maybe_grant_site_health_caps", 4);
        // default-filters.php L130-L135.
        for hook in LAST_CHANGED_ACTIONS {
            self.last_changed_action(hook);
        }
        // default-filters.php L117-L122: the count's schedule and its refresh. On multisite, ms-default-filters.php
        // L91-L92 removes the two schedule actions, which a worker (loading no ms-default-filters.php) does on
        // `ms_loaded`.
        self.action("admin_init", "wp_schedule_update_user_counts", 10, 1);
        self.action(
            "wp_update_user_counts",
            "wp_schedule_update_user_counts",
            10,
            0,
        );
        for hook in ["user_register", "deleted_user"] {
            self.action(hook, "wp_maybe_update_user_counts", 10, 0);
        }
        self.action("ms_loaded", COUNT_SCHEDULE_REMOVER, 10, 0);
        // default-filters.php L555-L556 and L813; new_user_email_admin_notice() is hooked nowhere (user-edit.php calls
        // it), and personal_options_update is admin-filters.php's. On multisite, ms-default-filters.php L30-L32 adds
        // the network screens' notifications, which a worker does on `ms_loaded`.
        self.action("register_new_user", "wp_send_new_user_notifications", 10, 1);
        self.action(
            "edit_user_created_user",
            "wp_send_new_user_notifications",
            10,
            2,
        );
        self.action("init", "wp_register_persisted_preferences_meta", 10, 1);
        self.action("ms_loaded", NETWORK_USER_NOTIFICATIONS, 10, 0);
        // default-filters.php's sign-in lines (L470-L476): the area declares these callbacks. The application
        // password callbacks (user.php) and the REST cookie lines (rest-api.php, owner decision 4) are wired once
        // their functions are declared: here when they already are, else by wp_cookie_constants().
        self.action("authenticate", "wp_authenticate_username_password", 20, 3);
        self.action("authenticate", "wp_authenticate_email_password", 20, 3);
        self.action("authenticate", "wp_authenticate_spam_check", 99, 1);
        self.action("determine_current_user", "wp_validate_auth_cookie", 10, 1);
        self.action(
            "determine_current_user",
            "wp_validate_logged_in_cookie",
            20,
            1,
        );
        // The cookie constants, defined at wp-settings.php L582-L586's point: once the network is known and the
        // must-use plugins (which may define their own) have loaded, before anything can run determine_current_user's
        // cookie callbacks (RC2 loads pluggable.php at L640).
        self.action(
            "muplugins_loaded",
            "SpeedySpec\\WpUsers\\Php\\cookie_constants",
            i64::MAX,
            0,
        );
        if let Err(err) = adapters::rust_entry(auth_native::wire_late) {
            eprintln!("speedyspec_wordpress: wiring the sign-in's late lines failed: {err}");
        }
        // Review I1: where wp-settings.php never runs (the admin API's roles), nothing fires muplugins_loaded, so the
        // constants are defined now, once the worker's preload has given the network and before the script runs.
        if auth_native::runs_without_settings()
            && let Err(err) = auth_native::define_configured_cookie_constants()
        {
            eprintln!("speedyspec_wordpress: defining the cookie constants failed: {err}");
        }
    }

    fn request_end(&self) {
        SHARED.with(|s| {
            if let Some(shared) = s.borrow().as_ref() {
                shared.response_cookies.reset();
            }
        });
        codec::clear_live();
        codec::reset_depth();
        native::reset_depth();
        let _ = adapters::take_parked();
    }
}
