#![doc = include_str!("../README.md")]
//!
//! ## In detail
//!
//! The admin shell's routes under `ss-admin-api/v1`, as plain Rust over ports: [`ShellPorts`] holds the area
//! contracts (an unbound area is `None` and its route answers as unavailable), the WordPress helpers still in PHP
//! ([`ShellHelpers`]), WordPress's hooks ([`ShellHooks`]) and the cookie port ([`ResponseCookies`]).
//!
//! - [`shell_registrar`] registers the routes: `router` (`ss-admin-api/router`, an operation: it fires `admin_menu`,
//!   `_admin_menu`, `admin_page_access_denied` and pages' data callbacks), `session` (`GET`, `DELETE`; plain),
//!   `session` `POST` (`ss-admin-api/session-create`) and `session/admin-email` (`ss-admin-api/session-admin-email`),
//!   both operations because they fire hooks (`login_redirect`, the admin email intervals), and `notices`
//!   (`ss-admin-api/notices`) and `screen-assets` (`ss-admin-api/screen-assets`), operations that run a native page's
//!   classic screen hooks (`admin_notices` and the other notice actions, `admin_enqueue_scripts`), and
//!   `screen-preferences/{screen}` `POST` (`ss-admin-api/screen-preferences`), an operation for its screen option
//!   filters (`set-screen-option`, `set_screen_option_{option}`), `screens/{page}` `GET`
//!   (`ss-admin-api/screens-render`), an operation that runs a classic plugin page as `wp-admin/admin.php` does
//!   ([`ScreenRun`]), `screens/{page}` `POST` (`ss-admin-api/screens-post`), an operation that posts a plugin page's
//!   form to the page, `options.php` (the Settings API's save, [`update_options_page`]) or `admin-post.php`
//!   ([`PostTarget`]), and the plain `translations` (`GET`: a text domain's
//!   Jed locale data, core's, a plugin's or a theme's, with the page's script translations) and `sites` (`GET`: the
//!   user's sites).
//! - [`shell_operations`] gives those operations' contracts and handlers, for the runtime to register and bind.
//! - [`gate`] answers the gate's endpoints and the public probes at the app's root (`/ss-admin-api/v1/gate/*`,
//!   `/healthz`, `/readyz`, `/versionz`), which are not REST routes.
//! - [`errors`] gives WordPress's REST errors as the shell's routes answer them, for the area crates' routes too;
//!   [`area`] what the area crates' routes share (their argument checks, PHP's `(string)`, the write bracket).
//! - [`page_components`] is `get_page_components()`; [`sign_in_destination`] is `wp_admin_sign_in_destination()`;
//!   [`confirm_admin_email`] is `wp_admin_confirm_admin_email()`.
//!
//! Patterns: Ports and Adapters (every dependency is a port; PHP adapters live in `speedyspec-admin-php`); Service
//! Locator, optional (the ports are resolved per request by the factory the registrar is given); Strategy (the
//! session tokens behind `SessionTokens`, and [`PostTarget`]: where a plugin page's form posts to); Template Method
//! ([`ScreenRun`]: `admin.php`'s steps for a plugin page).

mod admin_email;
pub mod area;
mod components;
pub mod errors;
pub mod gate;
mod importer;
mod imports;
mod legacy;
mod native_screen;
mod notices;
mod operations;
mod ports;
mod router;
mod router_version;
mod screen_assets;
mod screen_preferences;
mod screens;
mod session;
mod settings;
mod sign_in;
mod sign_on;
mod sites;
mod translations;
mod value;

use std::rc::Rc;

use speedyspec_admin_contracts::{AdminRoute, Registrar, RouteHandler, RouteName};
use speedyspec_rest_contracts::RestMethod;

pub use admin_email::confirm_admin_email;
pub use components::{MAX_OTHER_SITES, OBJECT_META_CAPS, page_components};
pub use operations::{
    Everyone, NOTICES, Neutral, ROUTER, SCREEN_ASSETS, SCREEN_PREFERENCES, SCREENS_POST,
    SCREENS_RENDER, SESSION_ADMIN_EMAIL, SESSION_CREATE, ShellOperation, admin_operation,
    admin_operation as rest_operation, shell_operations, with_route_id,
};
pub use ports::{
    DataExitAnswer, DatabaseHealth, MemberNetwork, MemberNetworkRoot, MemberSite, MemberSites,
    MemberSitesError, ReadOnlyRequest, ResponseCookies, RestoreGlobals, ScreenExitAnswer,
    ShellFailure, ShellHelpers, ShellHooks, ShellPorts,
};
pub use screens::{
    AdminPostTarget, OptionsTarget, PageTarget, PostTarget, ScreenOutcome, ScreenRun,
};
pub use session::carrier_cookie_name;
pub use settings::{
    OptionsPageArgs, OptionsPageSettings, SettingsError, form_values, update_options_page,
};
pub use sign_in::{admin_email_due, sign_in_destination};
pub use value::{hook_int, hook_truthy, php_array, php_int, rest_integer, truthy};

/// Builds the ports for one call (they are resolved per request: what is bound can change between requests).
pub type PortsFactory = Rc<dyn Fn() -> ShellPorts>;

/// The plain `session` route's name.
pub const SESSION: &str = "ss-admin-api/session";

/// The plain `translations` route's name.
pub const TRANSLATIONS: &str = "ss-admin-api/translations";

/// The plain `sites` route's name.
pub const SITES: &str = "ss-admin-api/sites";

/// The shell's routes, registered at the start of every request.
pub fn shell_registrar(ports: PortsFactory) -> Registrar {
    Rc::new(move |_pages, routes| {
        let session = AdminRoute {
            name: route_name(SESSION),
            route: "/session".into(),
            methods: vec![RestMethod::Get, RestMethod::Delete],
            handler: RouteHandler::Plain(Rc::new(session::SessionRoute {
                ports: ports.clone(),
            })),
            capability: None,
            hooks: Vec::new(),
        };
        let router = AdminRoute {
            name: route_name(ROUTER),
            route: "/router".into(),
            methods: vec![RestMethod::Get],
            handler: RouteHandler::Operation(ROUTER.into()),
            capability: None,
            hooks: vec![
                "admin_menu".into(),
                "_admin_menu".into(),
                "admin_page_access_denied".into(),
            ],
        };
        let create = AdminRoute {
            name: route_name(SESSION_CREATE),
            route: "/session".into(),
            methods: vec![RestMethod::Post],
            handler: RouteHandler::Operation(SESSION_CREATE.into()),
            capability: None,
            hooks: vec!["login_redirect".into()],
        };
        let admin_email = AdminRoute {
            name: route_name(SESSION_ADMIN_EMAIL),
            route: "/session/admin-email".into(),
            methods: vec![RestMethod::Post],
            handler: RouteHandler::Operation(SESSION_ADMIN_EMAIL.into()),
            capability: None,
            hooks: vec![
                "admin_email_check_interval".into(),
                "admin_email_remind_interval".into(),
            ],
        };
        let notices = AdminRoute {
            name: route_name(NOTICES),
            route: "/notices".into(),
            methods: vec![RestMethod::Get],
            handler: RouteHandler::Operation(NOTICES.into()),
            capability: None,
            hooks: vec![
                "admin_notices".into(),
                "network_admin_notices".into(),
                "user_admin_notices".into(),
                "all_admin_notices".into(),
            ],
        };
        let screen_assets = AdminRoute {
            name: route_name(SCREEN_ASSETS),
            route: "/screen-assets".into(),
            methods: vec![RestMethod::Get],
            handler: RouteHandler::Operation(SCREEN_ASSETS.into()),
            capability: None,
            hooks: vec!["admin_enqueue_scripts".into()],
        };
        let screen_preferences = AdminRoute {
            name: route_name(SCREEN_PREFERENCES),
            route: "/screen-preferences/(?P<screen>[^/]+)".into(),
            methods: vec![RestMethod::Post],
            handler: RouteHandler::Operation(SCREEN_PREFERENCES.into()),
            capability: None,
            hooks: vec![
                "set-screen-option".into(),
                "set_screen_option_{option}".into(),
            ],
        };
        let screens_render = AdminRoute {
            name: route_name(SCREENS_RENDER),
            route: "/screens/(?P<page>[^/]+)".into(),
            methods: vec![RestMethod::Get],
            handler: RouteHandler::Operation(SCREENS_RENDER.into()),
            capability: None,
            // In the order wp-admin/admin.php fires them.
            hooks: [
                "admin_init",
                "current_screen",
                "load-{hook}",
                "admin_enqueue_scripts",
                "admin_print_styles-{hook}",
                "admin_print_styles",
                "admin_print_scripts-{hook}",
                "admin_print_scripts",
                "admin_head-{hook}",
                "admin_head",
                "admin_notices",
                "all_admin_notices",
                "{hook}",
                "admin_footer",
                "admin_print_footer_scripts-{hook}",
                "admin_print_footer_scripts",
                "admin_footer-{hook}",
            ]
            .map(String::from)
            .to_vec(),
        };
        let screens_post = AdminRoute {
            name: route_name(SCREENS_POST),
            route: "/screens/(?P<page>[^/]+)".into(),
            methods: vec![RestMethod::Post],
            handler: RouteHandler::Operation(SCREENS_POST.into()),
            capability: None,
            // The page's own run fires the screens_render route's hooks; options.php and admin-post.php fire these.
            hooks: [
                "admin_init",
                "current_screen",
                "option_page_capability_{option_page}",
                "check_admin_referer",
                "allowed_options",
                "admin_post_{action}",
                "admin_post_nopriv_{action}",
                "admin_post",
                "admin_post_nopriv",
            ]
            .map(String::from)
            .to_vec(),
        };
        let translations = AdminRoute {
            name: route_name(TRANSLATIONS),
            route: "/translations".into(),
            methods: vec![RestMethod::Get],
            handler: RouteHandler::Plain(Rc::new(translations::TranslationsRoute {
                ports: ports.clone(),
            })),
            capability: None,
            hooks: Vec::new(),
        };
        let sites = AdminRoute {
            name: route_name(SITES),
            route: "/sites".into(),
            methods: vec![RestMethod::Get],
            handler: RouteHandler::Plain(Rc::new(sites::SitesRoute {
                ports: ports.clone(),
            })),
            capability: None,
            hooks: Vec::new(),
        };
        for route in [
            router,
            session,
            create,
            admin_email,
            notices,
            screen_assets,
            screen_preferences,
            screens_render,
            screens_post,
            translations,
            sites,
        ] {
            // The shell's own patterns always compile.
            let _ = routes.register(route);
        }
    })
}

fn route_name(name: &str) -> RouteName {
    RouteName::new(name).expect("the shell's route names are valid")
}
