#![doc = include_str!("../README.md")]
//!
//! ## In detail
//!
//! The admin's extension routes under `ss-admin-api/v1`, as plain Rust over ports: [`ExtensionPorts`] holds the area
//! contracts (an unbound area is `None` and its route answers as unavailable, [`require`]), the WordPress helpers
//! still in PHP ([`ExtensionHelpers`]), WordPress's hooks (the shell's `ShellHooks`), the write runner
//! ([`WriteRunner`]), the answer builders filter ([`AnswerBuilders`]), the extension guard ([`ExtensionGuard`]) and
//! the request's uploaded files ([`RequestFiles`]).
//!
//! What every route shares: [`ExtError`] (a `WP_Error` with its data) and the checks made first ([`not_logged_in`],
//! [`check_capability`]); [`validate_file`], WordPress's path check, in Rust; the list query a plugin write returns
//! to ([`scalar_query`], [`list_query`]) and its location ([`plugin_list_location`]); and the reads of a directory
//! answer ([`php_value`], [`str_field`]).
//!
//! - [`extensions_registrar`] registers the routes: `filesystem-credentials` (`GET`, `ss-admin-api/filesystem-credentials`,
//!   an operation: it fires `request_filesystem_credentials` and `fs_ftp_connection_types`); `plugins/activate`
//!   (`POST`, [`PLUGINS_ACTIVATE`], an operation: it fires `wp_admin_plugin_answer_builders`); `plugins/resume` and
//!   `themes/resume` (`POST`, [`PLUGINS_RESUME`], [`THEMES_RESUME`], plain); `plugins/deactivate` (`POST`,
//!   [`PLUGINS_DEACTIVATE`], plain); `plugins/bulk` (`POST`, [`PLUGINS_BULK`], an operation: it fires `all_plugins` and
//!   `handle_bulk_actions-plugins`, the latter through [`BulkActions`] in the classic `plugins` screen);
//!   `plugins/auto-updates` (`POST`, [`PLUGINS_AUTO_UPDATES`], an operation: it fires `all_plugins`);
//!   `themes/auto-updates` and `themes/activate` (`POST`, [`THEMES_AUTO_UPDATES`], [`THEMES_ACTIVATE`], plain; the
//!   switch runs in the classic `themes` screen); `plugins/recent` (`DELETE`, [`PLUGINS_RECENT`], plain); and the package writes `plugins/update`,
//!   `plugins/delete`, `themes/update` and `themes/delete` (`POST`, [`PLUGINS_UPDATE`], [`PLUGINS_DELETE`],
//!   [`THEMES_UPDATE`], [`THEMES_DELETE`], operations: they fire their family's answer builders filter,
//!   `request_filesystem_credentials` and `fs_ftp_connection_types`, and a plugin's delete `wp_plugin_dependencies_slug`),
//!   each run by [`PackageWrite`] with the request's filesystem credentials; `plugins/install` (`POST`,
//!   [`PLUGINS_INSTALL`], an operation, with the same hooks and `wp_plugin_dependencies_slug`) installs from
//!   WordPress.org the same way; `plugins/information` (`GET`, [`PLUGINS_INFORMATION`], plain) reads the plugin
//!   information dialog; `plugins/favorites-user` (`POST`, [`PLUGINS_FAVORITES_USER`], plain) saves the Favorites
//!   tab's username; `themes/directory` (`GET`, [`THEMES_DIRECTORY`], an operation: it fires
//!   `install_themes_table_api_args_{browse}`) reads a page of the theme directory as cards; `themes/install`
//!   (`POST`, [`THEMES_INSTALL`], an operation, with the theme builders and credentials hooks) installs a theme from
//!   WordPress.org as `plugins/install` does; `themes/favorites-user` (`POST`, [`THEMES_FAVORITES_USER`], plain)
//!   saves the Favorites browse's username; the uploads `plugins/upload`, `themes/upload` and their
//!   `upload/{package}` (`POST`, [`PLUGINS_UPLOAD`], [`PLUGINS_UPLOAD_PACKAGE`], [`THEMES_UPLOAD`],
//!   [`THEMES_UPLOAD_PACKAGE`], operations: they fire `install_{plugin,theme}_overwrite_comparison`,
//!   `install_{plugin,theme}_overwrite_actions`, `install_{plugin,theme}_complete_actions` and the credentials hooks)
//!   store an uploaded package and install it, and `DELETE …/upload/{package}` ([`PLUGINS_UPLOAD_CANCEL`],
//!   [`THEMES_UPLOAD_CANCEL`], plain) deletes it; `file-editor/save` (`POST`, [`FILE_EDITOR_SAVE`], plain) writes a
//!   theme or plugin file through the file editor, its path refused in Rust before the editor is asked, and
//!   `file-editor/warning` (`POST`, [`FILE_EDITOR_WARNING`], plain) dismisses the editor's warning. Those that run extension code run it under the write
//!   runner and the extension guard; what the guard answers if the code ends the request is decided before it runs.
//! - It also registers the data of the core pages `themes.php` and `theme-install.php` ([`ThemesPage`],
//!   [`ThemeInstallPage`]) as `PageData::Source`s (R12): PHP still registers the pages themselves, without a
//!   `data_callback`, and keeps this data.
//! - [`extensions_operations`] gives those operations' contracts and handlers, for the runtime to register and bind.
//! - The filesystem credentials ([`resolve`], [`form`], [`credentials_required`], [`redact`]), which every package
//!   write shares.
//! - The answer builders ([`builder_for`]: the Rust defaults, then the `wp_admin_{plugin,theme}_answer_builders`
//!   filter through [`AnswerBuilders`]), the `plugins`, `plugin-install`, `import`, `themes` and `theme-install`
//!   parts, the lists behind the first and fourth ([`plugins_list`], [`themes_read`]), and the directories' cards
//!   ([`plugin_install_card`], [`theme_card`]).
//! - The upgrader's skin ([`RestUpgraderSkin`]) and the error of an upgrader run ([`package_error`]).
//! - What the package uploads build on: the overwrite comparison of an installed package and an uploaded one
//!   ([`plugin_comparison`], [`theme_comparison`], [`OverwriteComparison`]) and the actions after an install
//!   ([`plugin_install_actions`], [`theme_install_actions`]).

mod builders;
mod credentials;
mod directory;
mod errors;
mod locations;
mod operations;
mod package_write;
mod pages;
mod paths;
mod ports;
mod query_args;
mod routes;
mod skin;
mod uploads;
mod value;

use std::rc::Rc;

use speedyspec_admin_contracts::{
    AdminRoute, PlainRouteHandler, Registrar, RouteHandler, RouteName,
};
use speedyspec_rest_contracts::RestMethod;

pub use builders::{
    AnswerBuilders, BuilderEntry, BuilderFamily, PluginsList, ScreenPartBuilder, ThemesRead,
    builder_for, import_part, plugin_install_card, plugin_install_part, plugins_list, plugins_part,
    theme_card, theme_install_part, themes_broken, themes_cards, themes_part, themes_read,
};
pub use credentials::{
    Answer, CREDENTIAL_FIELDS, CredentialsForm, FormError, FormLabels, Submitted,
    credentials_required, form, redact, resolve,
};

pub use directory::str_field;
pub use errors::{
    ExtError, PHP_ERROR_CODE, PHP_EXCEPTION_CODE, ParamRefusal, check_capability, checked, failed,
    invalid_params, missing_params, not_logged_in, require,
};
pub use locations::plugin_list_location;
pub use operations::{
    FILESYSTEM_CREDENTIALS, PLUGINS_ACTIVATE, PLUGINS_AUTO_UPDATES, PLUGINS_BULK, PLUGINS_DELETE,
    PLUGINS_INSTALL, PLUGINS_UPDATE, PLUGINS_UPLOAD, PLUGINS_UPLOAD_PACKAGE, THEMES_DELETE,
    THEMES_DIRECTORY, THEMES_INSTALL, THEMES_UPDATE, THEMES_UPLOAD, THEMES_UPLOAD_PACKAGE,
    extensions_operations,
};
pub use package_write::{PackageWrite, PackageWriteFn};
pub use pages::{
    PageAnswer, ThemeInstallPage, ThemesPage, page_query, theme_install_page, themes_page,
};
pub use paths::{list_query, scalar_query, validate_file};
pub use ports::{
    BulkActions, BulkOutcome, ExtensionGuard, ExtensionHelpers, ExtensionPorts,
    ExtensionPortsFactory, GuardContext, GuardEnding, GuardExitAnswer, Guarded, KsesList,
    LoopbackCookies, RequestFiles, SubmenuItem, WriteRunner,
};
pub use skin::{PackageResult, RestUpgraderSkin, package_error};
pub use uploads::{
    ComparisonRow, OverwriteComparison, plugin_comparison, plugin_install_actions,
    theme_comparison, theme_install_actions,
};
pub use value::php_value;

/// Save a theme or plugin file (`POST file-editor/save`), a plain route.
pub const FILE_EDITOR_SAVE: &str = "ss-admin-api/file-editor-save";

/// Dismiss a file editor's warning (`POST file-editor/warning`), a plain route.
pub const FILE_EDITOR_WARNING: &str = "ss-admin-api/file-editor-warning";

/// Deactivate a plugin (`POST plugins/deactivate`), a plain route.
pub const PLUGINS_DEACTIVATE: &str = "ss-admin-api/plugins-deactivate";

/// Save the Favorites tab's WordPress.org username (`POST plugins/favorites-user`), a plain route.
pub const PLUGINS_FAVORITES_USER: &str = "ss-admin-api/plugins-favorites-user";

/// Read the plugin information dialog (`GET plugins/information`), a plain route.
pub const PLUGINS_INFORMATION: &str = "ss-admin-api/plugins-information";

/// Empty the recently active plugins (`DELETE plugins/recent`), a plain route.
pub const PLUGINS_RECENT: &str = "ss-admin-api/plugins-recent";

/// Cancel an uploaded plugin's install and delete its package (`DELETE plugins/upload/{package}`), a plain route.
pub const PLUGINS_UPLOAD_CANCEL: &str = "ss-admin-api/plugins-upload-cancel";

/// Resume a paused plugin (`POST plugins/resume`), a plain route.
pub const PLUGINS_RESUME: &str = "ss-admin-api/plugins-resume";

/// Activate a theme (`POST themes/activate`), a plain route.
pub const THEMES_ACTIVATE: &str = "ss-admin-api/themes-activate";

/// Enable or disable a theme's auto-updates (`POST themes/auto-updates`), a plain route.
pub const THEMES_AUTO_UPDATES: &str = "ss-admin-api/themes-auto-updates";

/// Save the Favorites browse's WordPress.org username (`POST themes/favorites-user`), a plain route.
pub const THEMES_FAVORITES_USER: &str = "ss-admin-api/themes-favorites-user";

/// Resume a paused theme (`POST themes/resume`), a plain route.
pub const THEMES_RESUME: &str = "ss-admin-api/themes-resume";

/// Cancel an uploaded theme's install and delete its package (`DELETE themes/upload/{package}`), a plain route.
pub const THEMES_UPLOAD_CANCEL: &str = "ss-admin-api/themes-upload-cancel";

/// The extension routes, registered at the start of every request. The operation routes are answered by
/// [`extensions_operations`]' handlers, which the runtime binds; `ports` serves the plain routes' handlers.
pub fn extensions_registrar(ports: ExtensionPortsFactory) -> Registrar {
    Rc::new(move |pages, routes| {
        pages::register_page_data(pages, &ports);
        let filesystem_credentials = AdminRoute {
            name: route_name(FILESYSTEM_CREDENTIALS),
            route: "/filesystem-credentials".into(),
            methods: vec![RestMethod::Get],
            handler: RouteHandler::Operation(FILESYSTEM_CREDENTIALS.into()),
            capability: None,
            hooks: vec![
                "request_filesystem_credentials".into(),
                "fs_ftp_connection_types".into(),
            ],
        };
        let plugins_activate = AdminRoute {
            name: route_name(PLUGINS_ACTIVATE),
            route: "/plugins/activate".into(),
            methods: vec![RestMethod::Post],
            handler: RouteHandler::Operation(PLUGINS_ACTIVATE.into()),
            capability: None,
            hooks: vec!["wp_admin_plugin_answer_builders".into()],
        };
        let plugins_deactivate = AdminRoute {
            name: route_name(PLUGINS_DEACTIVATE),
            route: "/plugins/deactivate".into(),
            methods: vec![RestMethod::Post],
            handler: RouteHandler::Plain(Rc::new(crate::routes::plugins::DeactivateRoute {
                ports: ports.clone(),
            })),
            capability: None,
            hooks: Vec::new(),
        };
        let plugins_bulk = AdminRoute {
            name: route_name(PLUGINS_BULK),
            route: "/plugins/bulk".into(),
            methods: vec![RestMethod::Post],
            handler: RouteHandler::Operation(PLUGINS_BULK.into()),
            capability: None,
            hooks: vec!["all_plugins".into(), "handle_bulk_actions-plugins".into()],
        };
        let plugins_recent = AdminRoute {
            name: route_name(PLUGINS_RECENT),
            route: "/plugins/recent".into(),
            methods: vec![RestMethod::Delete],
            handler: RouteHandler::Plain(Rc::new(crate::routes::plugins::RecentRoute {
                ports: ports.clone(),
            })),
            capability: None,
            hooks: Vec::new(),
        };
        let plugins_resume = AdminRoute {
            name: route_name(PLUGINS_RESUME),
            route: "/plugins/resume".into(),
            methods: vec![RestMethod::Post],
            handler: RouteHandler::Plain(Rc::new(crate::routes::plugins::ResumeRoute {
                ports: ports.clone(),
            })),
            capability: None,
            hooks: Vec::new(),
        };
        let plugins_auto_updates = AdminRoute {
            name: route_name(PLUGINS_AUTO_UPDATES),
            route: "/plugins/auto-updates".into(),
            methods: vec![RestMethod::Post],
            handler: RouteHandler::Operation(PLUGINS_AUTO_UPDATES.into()),
            capability: None,
            hooks: vec!["all_plugins".into()],
        };
        let themes_activate = AdminRoute {
            name: route_name(THEMES_ACTIVATE),
            route: "/themes/activate".into(),
            methods: vec![RestMethod::Post],
            handler: RouteHandler::Plain(Rc::new(crate::routes::themes::ActivateRoute {
                ports: ports.clone(),
            })),
            capability: None,
            hooks: Vec::new(),
        };
        let themes_auto_updates = AdminRoute {
            name: route_name(THEMES_AUTO_UPDATES),
            route: "/themes/auto-updates".into(),
            methods: vec![RestMethod::Post],
            handler: RouteHandler::Plain(Rc::new(crate::routes::auto_updates::ThemesRoute {
                ports: ports.clone(),
            })),
            capability: None,
            hooks: Vec::new(),
        };
        let package_route = |name: &str, route: &str, hooks: &[&str]| AdminRoute {
            name: route_name(name),
            route: route.into(),
            methods: vec![RestMethod::Post],
            handler: RouteHandler::Operation(name.into()),
            capability: None,
            hooks: hooks.iter().map(|hook| (*hook).to_owned()).collect(),
        };
        let plugins_update = package_route(
            PLUGINS_UPDATE,
            "/plugins/update",
            &[
                "wp_admin_plugin_answer_builders",
                "request_filesystem_credentials",
                "fs_ftp_connection_types",
            ],
        );
        let plugins_delete = package_route(
            PLUGINS_DELETE,
            "/plugins/delete",
            &[
                "wp_admin_plugin_answer_builders",
                "wp_plugin_dependencies_slug",
                "request_filesystem_credentials",
                "fs_ftp_connection_types",
            ],
        );
        let themes_update = package_route(
            THEMES_UPDATE,
            "/themes/update",
            &[
                "wp_admin_theme_answer_builders",
                "request_filesystem_credentials",
                "fs_ftp_connection_types",
            ],
        );
        let themes_delete = package_route(
            THEMES_DELETE,
            "/themes/delete",
            &[
                "wp_admin_theme_answer_builders",
                "request_filesystem_credentials",
                "fs_ftp_connection_types",
            ],
        );
        let plugins_install = package_route(
            PLUGINS_INSTALL,
            "/plugins/install",
            &[
                "wp_admin_plugin_answer_builders",
                "wp_plugin_dependencies_slug",
                "request_filesystem_credentials",
                "fs_ftp_connection_types",
            ],
        );
        let plugins_information = AdminRoute {
            name: route_name(PLUGINS_INFORMATION),
            route: "/plugins/information".into(),
            methods: vec![RestMethod::Get],
            handler: RouteHandler::Plain(Rc::new(
                crate::routes::plugin_install::InformationRoute {
                    ports: ports.clone(),
                },
            )),
            capability: None,
            hooks: Vec::new(),
        };
        let plugins_favorites_user = AdminRoute {
            name: route_name(PLUGINS_FAVORITES_USER),
            route: "/plugins/favorites-user".into(),
            methods: vec![RestMethod::Post],
            handler: RouteHandler::Plain(Rc::new(crate::routes::plugin_install::FavoritesRoute {
                ports: ports.clone(),
            })),
            capability: None,
            hooks: Vec::new(),
        };
        let themes_resume = AdminRoute {
            name: route_name(THEMES_RESUME),
            route: "/themes/resume".into(),
            methods: vec![RestMethod::Post],
            handler: RouteHandler::Plain(Rc::new(crate::routes::themes::ResumeRoute {
                ports: ports.clone(),
            })),
            capability: None,
            hooks: Vec::new(),
        };
        let themes_directory = AdminRoute {
            name: route_name(THEMES_DIRECTORY),
            route: "/themes/directory".into(),
            methods: vec![RestMethod::Get],
            handler: RouteHandler::Operation(THEMES_DIRECTORY.into()),
            capability: None,
            hooks: vec!["install_themes_table_api_args_{browse}".into()],
        };
        let themes_install = package_route(
            THEMES_INSTALL,
            "/themes/install",
            &[
                "wp_admin_theme_answer_builders",
                "request_filesystem_credentials",
                "fs_ftp_connection_types",
            ],
        );
        let themes_favorites_user = AdminRoute {
            name: route_name(THEMES_FAVORITES_USER),
            route: "/themes/favorites-user".into(),
            methods: vec![RestMethod::Post],
            handler: RouteHandler::Plain(Rc::new(crate::routes::theme_install::FavoritesRoute {
                ports: ports.clone(),
            })),
            capability: None,
            hooks: Vec::new(),
        };
        let upload_hooks = |kind: &str| {
            vec![
                format!("install_{kind}_overwrite_comparison"),
                format!("install_{kind}_overwrite_actions"),
                format!("install_{kind}_complete_actions"),
                "request_filesystem_credentials".to_owned(),
                "fs_ftp_connection_types".to_owned(),
            ]
        };
        let upload_route = |name: &str, route: &str, kind: &str| AdminRoute {
            name: route_name(name),
            route: route.into(),
            methods: vec![RestMethod::Post],
            handler: RouteHandler::Operation(name.into()),
            capability: None,
            hooks: upload_hooks(kind),
        };
        let cancel_route =
            |name: &str, route: &str, routes: &'static crate::routes::uploads::UploadRoutes| {
                AdminRoute {
                    name: route_name(name),
                    route: route.into(),
                    methods: vec![RestMethod::Delete],
                    handler: RouteHandler::Plain(Rc::new(crate::routes::uploads::CancelRoute {
                        ports: ports.clone(),
                        routes,
                    })),
                    capability: None,
                    hooks: Vec::new(),
                }
            };
        let plugins_upload = upload_route(PLUGINS_UPLOAD, "/plugins/upload", "plugin");
        let plugins_upload_package = upload_route(
            PLUGINS_UPLOAD_PACKAGE,
            r"/plugins/upload/(?P<package>\d+)",
            "plugin",
        );
        let plugins_upload_cancel = cancel_route(
            PLUGINS_UPLOAD_CANCEL,
            r"/plugins/upload/(?P<package>\d+)",
            &crate::routes::uploads::PLUGIN_UPLOADS,
        );
        let themes_upload = upload_route(THEMES_UPLOAD, "/themes/upload", "theme");
        let themes_upload_package = upload_route(
            THEMES_UPLOAD_PACKAGE,
            r"/themes/upload/(?P<package>\d+)",
            "theme",
        );
        let themes_upload_cancel = cancel_route(
            THEMES_UPLOAD_CANCEL,
            r"/themes/upload/(?P<package>\d+)",
            &crate::routes::uploads::THEME_UPLOADS,
        );
        let plain_post = |name: &str, route: &str, handler: Rc<dyn PlainRouteHandler>| AdminRoute {
            name: route_name(name),
            route: route.into(),
            methods: vec![RestMethod::Post],
            handler: RouteHandler::Plain(handler),
            capability: None,
            hooks: Vec::new(),
        };
        let file_editor_save = plain_post(
            FILE_EDITOR_SAVE,
            "/file-editor/save",
            Rc::new(crate::routes::file_editor::SaveRoute {
                ports: ports.clone(),
            }),
        );
        let file_editor_warning = plain_post(
            FILE_EDITOR_WARNING,
            "/file-editor/warning",
            Rc::new(crate::routes::file_editor::WarningRoute {
                ports: ports.clone(),
            }),
        );
        for route in [
            filesystem_credentials,
            file_editor_save,
            file_editor_warning,
            plugins_activate,
            plugins_deactivate,
            plugins_resume,
            plugins_bulk,
            plugins_auto_updates,
            plugins_recent,
            plugins_update,
            plugins_delete,
            plugins_install,
            plugins_information,
            plugins_favorites_user,
            plugins_upload,
            plugins_upload_package,
            plugins_upload_cancel,
            themes_activate,
            themes_resume,
            themes_auto_updates,
            themes_update,
            themes_delete,
            themes_directory,
            themes_install,
            themes_favorites_user,
            themes_upload,
            themes_upload_package,
            themes_upload_cancel,
        ] {
            // The extension routes' own patterns always compile.
            let _ = routes.register(route);
        }
    })
}

fn route_name(name: &str) -> RouteName {
    RouteName::new(name).expect("the extension route names are valid")
}
