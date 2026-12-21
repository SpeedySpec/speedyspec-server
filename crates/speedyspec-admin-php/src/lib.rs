//! The admin route API in PHP: the detached admin's `register_admin_page()` family and WordPress's admin menu
//! functions (`add_menu_page()` and friends), native over the Rust admin registries in `speedyspec-admin`.
//!
//! The bearer authenticator (`auth`) makes an API request's `Authorization: Bearer` session token, verified through
//! the users contracts' `SessionTokens` port, the current user; on an admin API request, an API token (`sst_…`),
//! verified through the tokens contracts' `ApiTokens` port, whose scopes [`request_token_scopes`] answers. A connected
//! installation's worker (`member`) installs no bearer: only the runtime front's assertion signs anyone in there.
//! The JWT is the session: on an admin API request, `wp_update_user()`'s auth cookie refresh sends no WordPress login
//! cookie (`cookie_refresh`).
//!
//! PHP registrations belong to one request: the registries are emptied as each request ends, and Rust
//! [`Registrar`]s fill them again as the next one starts.
//!
//! Patterns: Decorator (the users area's `AuthCookieRefresh` port, for each request); Adapter (the menu functions over `$menu`/`$submenu`, [`ClassicMenuSource`] back to menu entries,
//! [`PhpClassicAdmin`] behind the `ClassicAdmin` port, [`PhpClassicEnvironment`] behind the `ClassicEnvironment`
//! port, [`PhpWriteScope`], [`PhpBulkActions`] and [`PhpPrivacyStep`] behind the write-side ports,
//! [`PhpShellHelpers`] behind `TextHelpers`, [`PhpPeopleHelpers`], [`PhpColorSchemes`] and [`PhpProfilePage`]
//! behind the users routes' ports, which [`AdminArea::users_ports`] builds, and [`PhpContentHelpers`],
//! [`PhpContentAnswerBuilders`] and [`PhpDieCapture`] behind the content routes' ports; PHP callables behind the
//! contracts' ports); Registry (the page and route registries in the container); Factory Method (the runtime's
//! request-object builder for data callbacks); Memento (the screen globals the classic menu sets and puts back,
//! everything entering a classic screen changes, and the posted body a write withholds).

mod admin_init_guard;
mod admin_request;
mod admit;
mod answers;
mod auth;
mod blog;
mod bulk_actions;
mod callables;
mod classic;
mod classic_admin;
mod classic_menu;
mod content;
mod convert;
mod cookie_refresh;
mod core_menu;
mod die_capture;
mod exit_answer;
mod extensions;
mod gate_dispatch;
mod hosting;
mod journal;
mod keys;
mod live;
mod member;
mod members;
mod menu_functions;
mod metadata;
mod pages;
mod people;
mod people_form;
mod php_array;
mod privacy;
mod privacy_step;
mod redirect_class;
mod release;
mod settings;
mod settings_ports;
mod shell;
mod signatures;
mod stubs;
mod tokens;
mod wordpress_files;
mod wp;
mod write_scope;

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use speedyspec_admin::{MemoryPageRegistry, MemoryRouteRegistry, MenuBuilder};
use speedyspec_admin_contracts::{PageRegistry, Registrar, RouteRegistry};
use speedyspec_container::Container;
use speedyspec_hooks::Value;
use speedyspec_operation_contracts::Identity;
use speedyspec_php::NativeArea;
use speedyspec_php::ext_php_rs::builders::FunctionBuilder;
use speedyspec_php::native::NativeError;
use speedyspec_php_stubs::StubFunction;

pub use admit::{FrontKey, front_key_from_env, seal_launch_secret, verify_proof};
pub use answers::PhpContentAnswerBuilders;
pub use auth::request_token_scopes;
pub use bulk_actions::PhpBulkActions;
pub use callables::RequestObject;
pub use classic::PhpClassicEnvironment;
pub use classic_admin::PhpClassicAdmin;
use classic_menu::ClassicMenu;
pub use classic_menu::ClassicMenuSource;
pub use content::PhpContentHelpers;
pub use die_capture::PhpDieCapture;
pub use exit_answer::{ExitAnswer, default_exit_answer};
// The plugins' bulk adapter, apart from the generic `wp_admin_bulk_in_screen()` one above.
pub use extensions::PhpBulkActions as PhpPluginBulkActions;
pub use extensions::{
    PhpAnswerBuilders, PhpCallableBuilder, PhpExtensionGuard, PhpExtensionHelpers,
    PhpLoopbackCookies, PhpRequestFiles, PhpWriteRunner, thrown_error,
};
pub use hosting::{AdminHosting, SITE_ENDPOINTS, request_admin_origin};
pub use journal::{flush_runtime_cache, journal_error_log};
pub use keys::{PAGE_REGISTRY, ROUTE_REGISTRY};
pub use live::{AdminHandshake, SessionLiveGuard, wordpress_max_batch};
pub use member::connection_read_only;
pub use members::{
    BlogSequence, INSTALLATION_ID_ENV, MembersDatabase, MembersServices, MultisiteSource,
    installation_from_env,
};
pub use metadata::PhpMetadata;
pub use people::{PhpColorSchemes, PhpPeopleHelpers, PhpProfilePage};
pub use people_form::PhpFormHooks;
pub use privacy::PhpPrivacyHelpers;
pub use privacy_step::PhpPrivacyStep;
pub use release::{
    PAGE_REDIRECT_CLASS_FILE, PORTED_FUNCTIONS, SETTINGS_FUNCTIONS, prepare_release, strip_ported,
    strip_settings,
};
pub use settings::{ExitAwareSections, GuardedPrivacyPolicy, PhpSettingsHelpers};
pub use settings_ports::{GuardedAllowedOptions, GuardedOptions};
pub use shell::{
    PhpDatabaseHealth, PhpNetworkOptions, PhpOptions, PhpResponseCookies, PhpShellHelpers,
    PhpShellHooks,
};
pub use write_scope::PhpWriteScope;

/// Capabilities from PHP's `current_user_can()`, for menu pruning.
struct PhpCurrentUser;

impl Identity for PhpCurrentUser {
    fn can(
        &self,
        _user: Option<u64>,
        capability: &str,
        _args: &[speedyspec_operation_contracts::Value],
    ) -> bool {
        wp::current_user_can(&Value::Str(capability.to_owned())).unwrap_or(false)
    }
}

struct State {
    pages: Rc<MemoryPageRegistry>,
    /// The pages whose data the registrars gave this request, which a PHP registration without data keeps (R12).
    rust_data: pages::RustPageData,
    routes: Rc<MemoryRouteRegistry>,
    menu_built: Rc<Cell<bool>>,
    registrars: RefCell<Vec<Registrar>>,
    request_object: RequestObject,
    hosting: RefCell<AdminHosting>,
    container: Rc<Container>,
    /// The shell's ports for the gate's dispatch, when this app serves the gate.
    gate: RefCell<Option<speedyspec_admin_shell::PortsFactory>>,
    /// Whether this app serves the extension routes: the `after_switch_theme` guard.
    extensions: Cell<bool>,
    /// A deleted hub user's grants and links cleanup, in every worker with a database (Ruling P24).
    members_cleanup: RefCell<Option<Rc<members::Cleanup>>>,
    /// The hub's own installation id, when the worker's environment names one.
    hub_installation: Cell<Option<speedyspec_admin_members_contracts::InstallationId>>,
    /// In a connected installation's worker: how it verifies the front's assertion.
    member: RefCell<Option<Rc<member::MemberAuth>>>,
}

/// The admin area: PHP functions over the page and route registries it binds in the container.
#[derive(Clone)]
pub struct AdminArea {
    state: Rc<State>,
}

type Body = fn(&Rc<State>, &[Value]) -> Result<Value, NativeError>;

impl AdminArea {
    /// The PHP functions this area declares.
    pub const FUNCTION_NAMES: &'static [&'static str] = &[
        "register_admin_page",
        "unregister_admin_page",
        "register_admin_component_replacement",
        "register_admin_slot_module",
        "register_admin_help_tab",
        "unregister_admin_help_tab",
        "register_admin_help_sidebar",
        "wp_admin_redirect_target",
        "_wp_admin_remember_admin_init_redirect",
        "_wp_admin_admin_init_exit_response",
        "_wp_admin_exit_handler",
        "_wp_admin_die_handler",
        "_wp_admin_throw_die",
        "_wp_admin_redirect_filter",
        "_wp_admin_upload_prefilters_ran",
        "_wp_admin_answer_guard_echo",
        "_wp_admin_answer_guard_serve",
        "_ss_admin_allowed_http_origins",
        "_ss_admin_base_admin_url",
        "_ss_admin_base_network_admin_url",
        "_ss_admin_base_user_admin_url",
        "_ss_admin_allowed_redirect_hosts",
        "_ss_admin_bearer_determine_current_user",
        "_ss_admin_bearer_authentication_errors",
        "_ss_admin_member_determine_current_user",
        "_ss_admin_member_authentication_errors",
        "_ss_admin_member_route_guard",
        "_ss_admin_member_request_guard",
        "_ss_admin_blog_guard",
        "_ss_admin_restore_blog",
        "_ss_admin_no_batch",
        "_ss_admin_forced_locale",
        "_ss_admin_privacy_export_page",
        "_ss_admin_privacy_erasure_page",
        "_ss_admin_privacy_default_first_exporters",
        "_ss_admin_privacy_default_exporters",
        "_ss_admin_privacy_default_erasers",
        "_ss_admin_gate_dispatch",
        "_ss_admin_core_page_data_callback",
        "_ss_admin_guard_after_switch_theme",
        "_ss_admin_end_after_switch_theme_guard",
        "_ss_admin_members_deleted_user",
        "_ss_admin_members_wpmu_delete_user",
        "add_menu_page",
        "add_submenu_page",
        "add_management_page",
        "add_options_page",
        "add_theme_page",
        "add_plugins_page",
        "add_users_page",
        "add_dashboard_page",
        "add_posts_page",
        "add_media_page",
        "add_links_page",
        "add_pages_page",
        "add_comments_page",
        "remove_menu_page",
        "remove_submenu_page",
        "menu_page_url",
        "get_admin_page_parent",
        "get_plugin_page_hook",
        "get_plugin_page_hookname",
    ];

    /// The area, binding its registries in `container` at [`PAGE_REGISTRY`] and [`ROUTE_REGISTRY`].
    ///
    /// `request_object` builds the `WP_REST_Request` a page's `data_callback` is given (the runtime passes the REST
    /// adapter's proxy, so this crate does not depend on that adapter).
    pub fn new(container: Rc<Container>, request_object: RequestObject) -> Self {
        let pages = Rc::new(MemoryPageRegistry::new());
        let routes = Rc::new(MemoryRouteRegistry::new());
        let bound_pages: Rc<dyn PageRegistry> = pages.clone();
        let bound_routes: Rc<dyn RouteRegistry> = routes.clone();
        container
            .singleton_port::<dyn PageRegistry>(PAGE_REGISTRY, move |_, _| Ok(bound_pages.clone()));
        container.singleton_port::<dyn RouteRegistry>(ROUTE_REGISTRY, move |_, _| {
            Ok(bound_routes.clone())
        });
        AdminArea {
            state: Rc::new(State {
                pages,
                rust_data: pages::RustPageData::default(),
                routes,
                menu_built: Rc::new(Cell::new(false)),
                registrars: RefCell::new(Vec::new()),
                request_object,
                hosting: RefCell::new(AdminHosting::default()),
                container,
                gate: RefCell::new(None),
                extensions: Cell::new(false),
                members_cleanup: RefCell::new(None),
                hub_installation: Cell::new(None),
                member: RefCell::new(None),
            }),
        }
    }

    /// Adds `registrar`, run at the start of every request.
    pub fn add_registrar(&self, registrar: Registrar) {
        self.state.registrars.borrow_mut().push(registrar);
    }

    /// Sets where the detached admin may be served from: its exact origins go on `allowed_http_origins` and their
    /// hosts on `allowed_redirect_hosts`; with [`AdminHosting::with_admin_base`], a request's `X-SS-Admin-Base` on an
    /// allowed origin replaces `admin_url()`'s base for that request.
    pub fn set_hosting(&self, hosting: AdminHosting) {
        *self.state.hosting.borrow_mut() = hosting;
    }

    /// Serves the gate's endpoints and the public probes at the app's root (`/ss-admin-api/v1/gate/*`, `/healthz`,
    /// `/readyz`, `/versionz`) from `parse_request`, over the shell ports `ports` builds. Only the admin API app does.
    pub fn serve_gate(&self, ports: speedyspec_admin_shell::PortsFactory) {
        *self.state.gate.borrow_mut() = Some(ports);
    }

    /// Serves the extension routes' PHP side (only the admin API app does, where their registrar runs): each request,
    /// `after_switch_theme` is guarded on an `ss-admin-api/v1` request.
    pub fn serve_extensions(&self) {
        self.state.extensions.set(true);
    }

    /// Connected installations. In the hub's workers with a database, a deleted hub user's grants and links are
    /// removed (`deleted_user`, `wpmu_delete_user`; nothing while the members tables do not exist). Only when `env`
    /// names the admin API app (`SPEEDYSPEC_APP_ROLE=admin-api`) are the members ports bound over `services` (none
    /// without a database, so every route answers 501 area `members`) and the management routes registered, with the
    /// `tokens` routes (over `ApiTokens`; 501 area `tokens` while it is unbound). The hub's
    /// installation id is read from [`INSTALLATION_ID_ENV`] there; without it the routes still work, and admitting a
    /// viewer to a member cannot (501 area `members`). The front's routes (admit, launch, link) register there too;
    /// they answer only requests carrying a proof signed with [`FRONT_KEY_ENV`](speedyspec_front_wire::FRONT_KEY_ENV),
    /// and without that key (no front started this worker) they answer 404 with `members` unavailable.
    ///
    /// In a connected installation's worker (`admin-api-member`) none of that: the worker reads how it verifies the
    /// front's assertion (`SPEEDYSPEC_INSTALLATION_ID`, `SPEEDYSPEC_HUB_INSTALLATION_ID`,
    /// `SPEEDYSPEC_MEMBER_ASSERTION_KEY`, `SPEEDYSPEC_MEMBER_ACCESS`), binds the member's `MemberRoles` (and the
    /// members crate's `MemberGrantRoles`, the same object), and from then on signs in only the user an assertion
    /// names and serves only the admin API; the bearer authenticator is not installed.
    ///
    /// # Errors
    ///
    /// A message naming [`INSTALLATION_ID_ENV`] when it is set but not a lowercase hyphenated UUID, or naming
    /// [`FRONT_KEY_ENV`](speedyspec_front_wire::FRONT_KEY_ENV) when it is set but not 64 hex characters; in a member
    /// worker, a message naming whichever of its variables is missing or malformed.
    pub fn serve_members(
        &self,
        env: &[(String, String)],
        services: MembersServices,
    ) -> Result<(), String> {
        if speedyspec_admin_rest::is_member(env) {
            let auth = member::auth_from_env(env)?;
            member::bind_roles(&self.state.container, auth.read_only());
            *self.state.member.borrow_mut() = Some(Rc::new(auth));
            return Ok(());
        }
        let serves = speedyspec_admin_rest::serves_admin(env);
        let (installation, front_key) = if serves {
            (installation_from_env(env)?, front_key_from_env(env)?)
        } else {
            (None, None)
        };
        if let Some(database) = services.database {
            *self.state.members_cleanup.borrow_mut() =
                Some(Rc::new(members::Cleanup::new(&database)));
            if serves {
                members::bind(
                    &self.state.container,
                    Rc::new(database),
                    services.secrets,
                    services.multisite,
                );
            }
        }
        if serves {
            self.add_registrar(tokens::registrar(self.state.container.clone()));
            self.add_registrar(members::registrar(self.state.container.clone()));
            self.add_registrar(admit::registrar(
                self.state.container.clone(),
                front_key.map(Rc::new),
                installation,
                self.state.routes.clone(),
            ));
            self.state.hub_installation.set(installation);
        }
        Ok(())
    }

    /// The hub's own installation id ([`INSTALLATION_ID_ENV`]), when this app serves the members routes and the
    /// environment names one.
    pub fn hub_installation(&self) -> Option<speedyspec_admin_members_contracts::InstallationId> {
        self.state.hub_installation.get()
    }

    /// Whether the request being served may only read, for the admin routes' read-only decorator
    /// (`AdminRestRoutes::with_read_only`): in a member worker, while its connection or the request's assertion is
    /// read-only (or nobody is signed in), by the same answer as its REST guard; never elsewhere.
    pub fn read_only_when(&self) -> speedyspec_admin_rest::ReadOnlyWhen {
        let state = Rc::downgrade(&self.state);
        Rc::new(move || {
            let Some(state) = state.upgrade() else {
                return true;
            };
            let auth = state.member.borrow().clone();
            auth.is_some_and(|auth| member::read_only(&state.container, &auth))
        })
    }

    pub fn pages(&self) -> Rc<dyn PageRegistry> {
        self.state.pages.clone()
    }

    pub fn routes(&self) -> Rc<dyn RouteRegistry> {
        self.state.routes.clone()
    }

    /// The classic menu (`$menu`, `$submenu`) as a menu source.
    pub fn classic_menu(&self) -> ClassicMenuSource {
        ClassicMenuSource::new(self.loader())
    }

    /// The classic admin's menu and page globals, behind the `ClassicAdmin` port.
    pub fn classic_admin(&self) -> PhpClassicAdmin {
        PhpClassicAdmin::new(self.loader())
    }

    /// The request's classic menu, built once whoever asks first.
    fn loader(&self) -> ClassicMenu {
        ClassicMenu::new(self.state.menu_built.clone(), self.pages())
    }

    /// The admin menu: the classic menu, then registered pages (which win at the same path), pruned by
    /// `current_user_can()`.
    pub fn menu(&self) -> MenuBuilder {
        MenuBuilder::new(vec![Rc::new(self.classic_menu())], Rc::new(PhpCurrentUser))
            .with_pages(self.pages())
    }

    /// The admin shell's ports for the current request: every area resolved from the container (`None` where
    /// nothing is bound), the classic adapters, and the PHP helpers, hooks and cookies. `identity` checks
    /// capabilities for a user (the runtime's `user_can()`), `options` and `meta` are the database's options and
    /// metadata APIs, `translation_files` reads language files, `database` tells whether the database answers.
    pub fn shell_ports(
        &self,
        identity: Rc<dyn Identity>,
        options: Rc<dyn speedyspec_wp_options_contracts::Options>,
        meta: Rc<dyn speedyspec_wp_meta_contracts::Metadata>,
        translation_files: Rc<dyn speedyspec_wp_i18n_contracts::TranslationFileReader>,
        database: Rc<dyn speedyspec_admin_shell::DatabaseHealth>,
        runtime_version: &'static str,
    ) -> speedyspec_admin_shell::ShellPorts {
        use speedyspec_wp_i18n_contracts::{TextDomainDirectories, keys::TEXT_DOMAIN_DIRECTORIES};
        use speedyspec_wp_screen_contracts::{Screens, keys::SCREENS};
        use speedyspec_wp_scripts_contracts::keys::{SCRIPT_MODULES, SCRIPTS, STYLES};
        use speedyspec_wp_scripts_contracts::{Dependencies, ScriptModules};
        use speedyspec_wp_settings_contracts::keys::{ALLOWED_OPTIONS, SETTINGS_ERRORS};
        use speedyspec_wp_settings_contracts::{AllowedOptions, SettingsErrors};
        use speedyspec_wp_sites_contracts::{MySites, keys::MY_SITES};
        use speedyspec_wp_users_contracts as users;

        let container = &self.state.container;
        macro_rules! port {
            ($t:ty, $key:expr) => {
                speedyspec_admin::optional_port::<$t>(container, $key)
                    .ok()
                    .flatten()
            };
        }
        let screens = port!(dyn Screens, SCREENS);
        let scripts = port!(dyn Dependencies, SCRIPTS);
        let styles = port!(dyn Dependencies, STYLES);
        let hosting = self.state.hosting.borrow().clone();
        // One helpers instance: the guarded settings port keeps a die where `take_failure()` reads it.
        let mut helpers = PhpShellHelpers::new(hosting)
            .with_classic_admin(self.classic_admin())
            .with_dependencies(scripts.clone(), styles.clone());
        if let Some(clock) = port!(
            dyn speedyspec_admin_journal_contracts::AdminClock,
            speedyspec_admin_journal_contracts::ADMIN_CLOCK
        ) {
            helpers = helpers.with_clock(clock);
        }
        let helpers = Rc::new(helpers);
        let settings_allowed = port!(dyn AllowedOptions, ALLOWED_OPTIONS).map(|inner| {
            Rc::new(GuardedAllowedOptions {
                inner,
                helpers: helpers.clone(),
            }) as Rc<dyn AllowedOptions>
        });
        speedyspec_admin_shell::ShellPorts {
            identity,
            pages: self.pages(),
            routes: self.routes(),
            menu: Rc::new(self.classic_menu()),
            options,
            meta,
            users: port!(dyn users::Users, users::USERS),
            profiles: port!(dyn users::UserProfiles, users::USER_PROFILES),
            capabilities: port!(dyn users::Capabilities, users::CAPABILITIES),
            user_sites: port!(dyn users::Sites, users::SITES),
            auth: port!(dyn users::Authentication, users::AUTHENTICATION),
            tokens: port!(dyn users::SessionTokens, users::SESSION_TOKENS),
            changes: port!(dyn users::SessionChanges, users::SESSION_CHANGES),
            nonces: port!(dyn users::Nonces, users::NONCES),
            sites: port!(dyn MySites, MY_SITES),
            settings_allowed,
            settings_errors: port!(dyn SettingsErrors, SETTINGS_ERRORS),
            text_domains: port!(dyn TextDomainDirectories, TEXT_DOMAIN_DIRECTORIES),
            translation_files,
            screens: screens.clone(),
            scripts: scripts.clone(),
            styles: styles.clone(),
            modules: port!(dyn ScriptModules, SCRIPT_MODULES),
            classic: Rc::new(
                PhpClassicEnvironment::new(screens, scripts.clone(), styles.clone())
                    .with_admin_origin(request_admin_origin()),
            ),
            classic_admin: Rc::new(self.classic_admin()),
            cookies: Rc::new(PhpResponseCookies),
            helpers,
            hooks: Rc::new(PhpShellHooks),
            multisite: wp::call("is_multisite", &[]).is_ok_and(|v| wp::truthy(&v)),
            runtime_version,
            database,
            members: members::member_sites(&self.state.container),
            token_scopes: auth::request_token_scopes(),
            read_only: self.read_only_when(),
        }
    }

    /// The extension routes' ports for the current request: every area resolved from the container with
    /// `optional_port` at its contracts crate's key (`None` where nothing is bound), the classic screen entry and the
    /// `screen` and `nonces` areas as [`AdminArea::shell_ports`] has them, and the PHP edge (helpers, hooks, the
    /// answer builders filter, the write runner, the extension guard, the request's files and the plugins' bulk
    /// handlers). `identity` checks capabilities for a user, `options`,
    /// `network_options` and `meta` are the database's options, network options and metadata APIs.
    pub fn extension_ports(
        &self,
        identity: Rc<dyn Identity>,
        options: Rc<dyn speedyspec_wp_options_contracts::Options>,
        network_options: Rc<dyn speedyspec_wp_options_contracts::NetworkOptions>,
        meta: Rc<dyn speedyspec_wp_meta_contracts::Metadata>,
    ) -> speedyspec_admin_extensions::ExtensionPorts {
        use speedyspec_wp_extension_directory_contracts as directory;
        use speedyspec_wp_filesystem_contracts as filesystem;
        use speedyspec_wp_plugins_contracts as plugins;
        use speedyspec_wp_screen_contracts::{Screens, keys::SCREENS};
        use speedyspec_wp_scripts_contracts::Dependencies;
        use speedyspec_wp_scripts_contracts::keys::{SCRIPTS, STYLES};
        use speedyspec_wp_themes_contracts as themes;
        use speedyspec_wp_updates_contracts as updates;
        use speedyspec_wp_upgrader_contracts as upgrader;
        use speedyspec_wp_users_contracts as users;

        let container = &self.state.container;
        macro_rules! port {
            ($t:ty, $key:expr) => {
                speedyspec_admin::optional_port::<$t>(container, $key)
                    .ok()
                    .flatten()
            };
        }
        let screens = port!(dyn Screens, SCREENS);
        let scripts = port!(dyn Dependencies, SCRIPTS);
        let styles = port!(dyn Dependencies, STYLES);
        speedyspec_admin_extensions::ExtensionPorts {
            identity,
            options,
            network_options,
            meta,
            hooks: Rc::new(PhpShellHooks),
            builders: Rc::new(PhpAnswerBuilders),
            helpers: Rc::new(PhpExtensionHelpers::new()),
            writes: Rc::new(PhpWriteRunner),
            guard: Rc::new(PhpExtensionGuard::new()),
            files: Rc::new(PhpRequestFiles),
            loopback: Rc::new(PhpLoopbackCookies),
            bulk: Rc::new(PhpPluginBulkActions),
            classic: Rc::new(
                PhpClassicEnvironment::new(screens.clone(), scripts, styles)
                    .with_admin_origin(request_admin_origin()),
            ),
            screens,
            nonces: port!(dyn users::Nonces, users::NONCES),
            plugins: port!(dyn plugins::Plugins, plugins::keys::PLUGINS),
            themes: port!(dyn themes::Themes, themes::keys::THEMES),
            filesystem: port!(dyn filesystem::Filesystem, filesystem::keys::FILESYSTEM),
            file_editor: port!(dyn filesystem::FileEditor, filesystem::keys::FILE_EDITOR),
            upgrader: port!(dyn upgrader::Upgrader, upgrader::keys::UPGRADER),
            packages: port!(
                dyn upgrader::UploadedPackages,
                upgrader::keys::UPLOADED_PACKAGES
            ),
            update_checks: port!(dyn updates::UpdateChecks, updates::keys::UPDATE_CHECKS),
            auto_updates: port!(dyn updates::AutoUpdates, updates::keys::AUTO_UPDATES),
            directory: port!(
                dyn directory::ExtensionDirectory,
                directory::keys::EXTENSION_DIRECTORY
            ),
            multisite: wp::call("is_multisite", &[]).is_ok_and(|v| wp::truthy(&v)),
        }
    }

    /// The settings screens' ports for the current request, over `shell` (the shell's ports for the same request) and
    /// `hooks` (the Hook API PHP's `add_filter()` uses): the settings helpers in PHP, every area resolved from the
    /// container (`None` where nothing is bound), and a fresh collector of the areas a save skipped. The shell's helpers
    /// are replaced by the ones the settings helpers keep their failures in, so `take_failure()` sees them all.
    pub fn settings_ports(
        &self,
        shell: speedyspec_admin_shell::ShellPorts,
        hooks: Rc<dyn speedyspec_wp_hooks_contracts::HookApi>,
    ) -> speedyspec_admin_settings::SettingsPorts {
        settings::settings_ports(self, shell, hooks)
    }

    /// The content routes' ports for the current request: every area resolved from the container at the contracts'
    /// keys (`None` where nothing is bound), the PHP adapters behind the write-side ports ([`PhpWriteScope`],
    /// [`PhpDieCapture`], [`PhpBulkActions`], [`PhpContentAnswerBuilders`]), the classic adapters, and the PHP helpers
    /// ([`PhpContentHelpers`]) and hooks. `identity`, `options` and `meta` are as for [`AdminArea::shell_ports`].
    pub fn content_ports(
        &self,
        identity: Rc<dyn Identity>,
        options: Rc<dyn speedyspec_wp_options_contracts::Options>,
        meta: Rc<dyn speedyspec_wp_meta_contracts::Metadata>,
    ) -> speedyspec_admin_content::ContentPorts {
        content::ports(self, identity, options, meta)
    }

    /// The PHP functions' declarations, for PHPStorm stubs.
    pub fn stubs() -> Vec<StubFunction> {
        stubs::stubs()
    }

    fn bodies() -> Vec<(&'static str, Body)> {
        vec![
            ("register_admin_page", |s, a| {
                pages::register_admin_page(&s.pages, &s.rust_data, &s.request_object, a)
            }),
            ("unregister_admin_page", |s, a| {
                pages::unregister_admin_page(&s.pages, &s.rust_data, a)
            }),
            ("register_admin_component_replacement", |s, a| {
                pages::register_replacement(&s.pages, a)
            }),
            ("register_admin_slot_module", |s, a| {
                pages::register_slot_module(&s.pages, a)
            }),
            ("register_admin_help_tab", |s, a| {
                pages::register_help_tab(&s.pages, a)
            }),
            ("unregister_admin_help_tab", |s, a| {
                pages::unregister_help_tab(&s.pages, a)
            }),
            ("register_admin_help_sidebar", |s, a| {
                pages::register_help_sidebar(&s.pages, a)
            }),
            ("wp_admin_redirect_target", |_, a| {
                pages::wp_admin_redirect_target(a)
            }),
            (admin_init_guard::REMEMBER_REDIRECT, |_, a| {
                admin_init_guard::remember_redirect(a)
            }),
            (admin_init_guard::EXIT_RESPONSE, |_, _| {
                admin_init_guard::exit_response()
            }),
            (exit_answer::EXIT_HANDLER, |s, _| {
                let cors = s.hosting.borrow().cors();
                exit_answer::exit_handler(&cors)
            }),
            (classic::die::DIE_HANDLER_FILTER, |_, a| {
                classic::die::die_handler_filter(a)
            }),
            (classic::die::THROW_DIE, |_, a| classic::die::throw_die(a)),
            (classic::die::REDIRECT_FILTER, |_, a| {
                classic::die::redirect_filter(a)
            }),
            (die_capture::PREFILTERS_RAN, |_, a| {
                die_capture::prefilters_ran(a)
            }),
            (exit_answer::ANSWER_GUARD_ECHO, |_, a| {
                exit_answer::answer_guard_echo(a)
            }),
            (exit_answer::ANSWER_GUARD_SERVE, |_, a| {
                exit_answer::answer_guard_serve(a)
            }),
            (hosting::ALLOWED_ORIGINS_FILTER, |s, a| {
                hosting::allowed_http_origins(&s.hosting.borrow(), a)
            }),
            (hosting::REDIRECT_HOSTS_FILTER, |s, a| {
                hosting::allowed_redirect_hosts(&s.hosting.borrow(), a)
            }),
            (hosting::ADMIN_URL_FILTER, |_, a| hosting::base_url("", a)),
            (hosting::NETWORK_ADMIN_URL_FILTER, |_, a| {
                hosting::base_url("network/", a)
            }),
            (hosting::USER_ADMIN_URL_FILTER, |_, a| {
                hosting::base_url("user/", a)
            }),
            (auth::DETERMINE_CURRENT_USER, |s, a| {
                auth::determine_current_user(&s.container, a)
            }),
            (auth::AUTHENTICATION_ERRORS, |_, a| {
                auth::authentication_errors(a)
            }),
            (member::DETERMINE_CURRENT_USER, |s, _| {
                let auth = s.member.borrow().clone();
                match auth {
                    Some(auth) => member::determine_current_user(&s.container, &auth),
                    None => Ok(Value::Bool(false)),
                }
            }),
            (member::AUTHENTICATION_ERRORS, |s, a| {
                let auth = s.member.borrow().clone();
                match auth {
                    Some(auth) => member::authentication_errors(&s.container, &auth, a),
                    None => Ok(a.first().cloned().unwrap_or(Value::Null)),
                }
            }),
            (member::ROUTE_GUARD, |s, a| {
                if s.member.borrow().is_some() {
                    member::route_guard(a)
                } else {
                    Ok(Value::Null)
                }
            }),
            (member::REQUEST_GUARD, |s, a| {
                let auth = s.member.borrow().clone();
                match auth {
                    Some(auth) => member::request_guard(&s.container, &auth, a),
                    None => Ok(a.first().cloned().unwrap_or(Value::Null)),
                }
            }),
            (blog::BLOG_GUARD, |s, a| {
                let auth = s.member.borrow().clone();
                let entrant = match auth {
                    Some(auth) => blog::Entrant::Member(member::signed_in(&s.container, &auth)),
                    None => blog::Entrant::Hub(wp::current_user_id().unwrap_or(0)),
                };
                blog::guard(&s.container, entrant, a)
            }),
            (blog::RESTORE_BLOG, |_, _| {
                blog::restore();
                Ok(Value::Null)
            }),
            (shell::NO_BATCH_FILTER, |_, a| shell::no_batch(a)),
            (shell::FORCED_LOCALE_FILTER, |_, a| shell::forced_locale(a)),
            (people_form::TEXT_FILTER, |_, a| people_form::filter_text(a)),
            (privacy::EXPORT_PAGE_FILTER, |s, a| {
                privacy::export_page_filter(&s.container, a)
            }),
            (privacy::ERASURE_PAGE_FILTER, |s, a| {
                privacy::erasure_page_filter(&s.container, a)
            }),
            (privacy::FIRST_EXPORTERS_FILTER, |s, a| {
                privacy::default_registrations(&s.container, privacy::Defaults::FirstExporters, a)
            }),
            (privacy::DEFAULT_EXPORTERS_FILTER, |s, a| {
                privacy::default_registrations(&s.container, privacy::Defaults::Exporters, a)
            }),
            (privacy::DEFAULT_ERASERS_FILTER, |s, a| {
                privacy::default_registrations(&s.container, privacy::Defaults::Erasers, a)
            }),
            (gate_dispatch::GATE_DISPATCH, |s, _| {
                let ports = s.gate.borrow().clone();
                let cors = s.hosting.borrow().cors();
                match ports {
                    Some(ports) => gate_dispatch::dispatch(&ports, &cors),
                    None => Ok(Value::Null),
                }
            }),
            (pages::CORE_PAGE_DATA_FILTER, |s, a| {
                pages::core_page_data_callback(&s.pages, &s.rust_data, a)
            }),
            (extensions::after_switch::GUARD_START, |_, _| {
                extensions::after_switch::start()
            }),
            (extensions::after_switch::GUARD_END, |_, _| {
                extensions::after_switch::end()
            }),
            (members::DELETED_USER, |s, a| {
                let cleanup = s.members_cleanup.borrow().clone();
                members::deleted_user(cleanup.as_deref(), a)
            }),
            (members::WPMU_DELETE_USER, |s, a| {
                let cleanup = s.members_cleanup.borrow().clone();
                members::wpmu_delete_user(cleanup.as_deref(), a)
            }),
            ("add_menu_page", |_, a| menu_functions::add_menu_page(a)),
            ("add_submenu_page", |_, a| {
                menu_functions::add_submenu_page(a)
            }),
            ("add_management_page", |_, a| {
                menu_functions::add_page_under("tools.php", a)
            }),
            ("add_options_page", |_, a| {
                menu_functions::add_page_under("options-general.php", a)
            }),
            ("add_theme_page", |_, a| {
                menu_functions::add_page_under("themes.php", a)
            }),
            ("add_plugins_page", |_, a| {
                menu_functions::add_page_under("plugins.php", a)
            }),
            ("add_users_page", |_, a| menu_functions::add_users_page(a)),
            ("add_dashboard_page", |_, a| {
                menu_functions::add_page_under("index.php", a)
            }),
            ("add_posts_page", |_, a| {
                menu_functions::add_page_under("edit.php", a)
            }),
            ("add_media_page", |_, a| {
                menu_functions::add_page_under("upload.php", a)
            }),
            ("add_links_page", |_, a| {
                menu_functions::add_page_under("link-manager.php", a)
            }),
            ("add_pages_page", |_, a| {
                menu_functions::add_page_under("edit.php?post_type=page", a)
            }),
            ("add_comments_page", |_, a| {
                menu_functions::add_page_under("edit-comments.php", a)
            }),
            ("remove_menu_page", |_, a| {
                menu_functions::remove_menu_page(a)
            }),
            ("remove_submenu_page", |_, a| {
                menu_functions::remove_submenu_page(a)
            }),
            ("menu_page_url", |_, a| menu_functions::menu_page_url(a)),
            ("get_admin_page_parent", |_, a| {
                let parent = a.first().map(wp::text_of).unwrap_or_default();
                menu_functions::get_admin_page_parent(&parent).map(Value::Str)
            }),
            ("get_plugin_page_hook", |_, a| {
                menu_functions::get_plugin_page_hook(a)
            }),
            ("get_plugin_page_hookname", |_, a| {
                let page = a.first().map(wp::text_of).unwrap_or_default();
                let parent = a.get(1).map(wp::text_of).unwrap_or_default();
                menu_functions::get_plugin_page_hookname(&page, &parent).map(Value::Str)
            }),
        ]
    }
}

impl NativeArea for AdminArea {
    fn functions(&self) -> Vec<FunctionBuilder<'static>> {
        Self::bodies()
            .into_iter()
            .map(|(name, body)| {
                let state = self.state.clone();
                signatures::declare(name, move |args| body(&state, args))
            })
            .collect()
    }

    fn register_classes(&self) -> Result<(), String> {
        redirect_class::register_classes()
    }

    fn request_start(&self) {
        // Nothing a previous request left carries over: its `request_end` may not have run (a panic in teardown), and
        // a stale admin base, latched exit answer or interception would otherwise answer for this one (as `auth`
        // resets its status on both ends).
        self.forget_request();
        hosting::request_start(&self.state.hosting.borrow());
        // A member worker trusts only the front's assertion: no bearer.
        let is_member = self.state.member.borrow().is_some();
        if is_member {
            member::request_start();
        } else {
            auth::request_start();
        }
        // The addressed blog, entered once the user is known (after the member's own guards).
        blog::request_start(is_member);
        shell::request_start();
        privacy::request_start(&self.state.container);
        cookie_refresh::request_start(&self.state.container);
        if self.state.gate.borrow().is_some() {
            gate_dispatch::request_start();
        }
        if self.state.extensions.get() {
            extensions::after_switch::request_start();
        }
        if self.state.members_cleanup.borrow().is_some() {
            members::request_start();
        }
        for registrar in self.state.registrars.borrow().iter() {
            registrar(self.state.pages.as_ref(), self.state.routes.as_ref());
        }
        self.state.rust_data.remember(&self.state.pages);
        // Whichever registrar gave a core page Rust data, WordPress registers that page without its PHP data callback.
        if self.state.rust_data.has_source(&self.state.pages) {
            pages::keep_rust_core_page_data();
        }
    }

    fn request_end(&self) {
        self.forget_request();
    }
}

impl AdminArea {
    /// Forgets everything one request keeps (its registrations and every per-request thread-local), without calling
    /// into PHP: run as a request ends and again as the next starts.
    fn forget_request(&self) {
        self.state.pages.clear();
        self.state.rust_data.clear();
        self.state.routes.clear();
        self.state.menu_built.set(false);
        forget_request_locals();
    }
}

/// Every per-request thread-local of the area, reset. A blog the request entered is restored through the port it was
/// entered with (the only call out of this function).
fn forget_request_locals() {
    blog::request_end();
    admin_init_guard::request_end();
    classic_menu::request_end();
    classic::die::request_end();
    exit_answer::request_end();
    hosting::request_end();
    auth::request_end();
    member::request_end();
    gate_dispatch::request_end();
    shell::request_end();
    write_scope::request_end();
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Every area's state, soiled (`true`) or checked clean (`false`).
    fn soil(dirty: bool) -> Vec<(&'static str, bool)> {
        vec![
            ("auth", auth::soil(dirty)),
            ("member", member::soil(dirty)),
            ("blog", blog::soil(dirty)),
            ("hosting", hosting::soil(dirty)),
            ("exit_answer", exit_answer::soil(dirty)),
            ("admin_init_guard", admin_init_guard::soil(dirty)),
            ("classic_menu", classic_menu::soil(dirty)),
            ("die", classic::die::soil(dirty)),
            ("gate_dispatch", gate_dispatch::soil(dirty)),
            ("shell", shell::soil(dirty)),
            ("write_scope", write_scope::soil(dirty)),
        ]
    }

    /// A request whose `request_end` never ran (a panic in teardown) leaves nothing for the next: the next
    /// `request_start` forgets it first, before reading its own request.
    #[test]
    fn a_skipped_request_end_leaks_nothing_into_the_next_request() {
        let soiled = soil(true);
        assert!(
            soiled.iter().all(|(_, clean)| !clean),
            "every area was soiled: {soiled:?}"
        );
        forget_request_locals();
        let after = soil(false);
        assert!(after.iter().all(|(_, clean)| *clean), "{after:?}");
    }
}
