//! The extension routes' operations: their contracts, for the REST transport to register, and their handlers, for the
//! runtime to bind (as the shell's are, `speedyspec-admin-shell`'s `operations.rs`). Each takes the `AdminCall` built
//! from the request, declares only the `rest` transport, and checks its own permission as its reference does.
//!
//! The input schema is an open object: the handler reads and checks the request's parameters itself, so a refused
//! argument answers WordPress's error, not the operation API's.
//!
//! [`operation`], `Neutral` and `Everyone` copy the shell's private builder of the same names (ruling A10); the Q3
//! follow-up moves both copies into one shared place.

use std::any::Any;
use std::collections::BTreeSet;
use std::rc::Rc;

use indexmap::IndexMap;
use speedyspec_admin_contracts::{PlainRouteHandler, RouteName};
use speedyspec_admin_shell::ShellOperation;
use speedyspec_operation_contracts::{
    Caller, Category, ContractMapper, ContractSpec, Kind, Labels, OperationError, OperationName,
    OperationSpec, PermissionCheck, Property, Schema, SchemaKind, Value,
};

use crate::ExtensionPortsFactory;
use crate::routes::auto_updates::PluginsRoute as PluginsAutoUpdatesRoute;
use crate::routes::fs_credentials::FsCredentialsRoute;
use crate::routes::packages::{
    PluginDeleteRoute, PluginUpdateRoute, ThemeDeleteRoute, ThemeUpdateRoute,
};
use crate::routes::plugin_bulk::BulkRoute;
use crate::routes::plugin_install::InstallRoute;
use crate::routes::plugins::ActivateRoute;
use crate::routes::theme_install::{
    DirectoryRoute as ThemesDirectoryRoute, InstallRoute as ThemesInstallRoute,
};
use crate::routes::uploads::{PLUGIN_UPLOADS, StoredRoute, THEME_UPLOADS, UploadRoute};

/// The Connection Information form of the package pages (`GET filesystem-credentials`).
pub const FILESYSTEM_CREDENTIALS: &str = "ss-admin-api/filesystem-credentials";

/// Activate a plugin (`POST plugins/activate`).
pub const PLUGINS_ACTIVATE: &str = "ss-admin-api/plugins-activate";

/// Enable or disable a plugin's auto-updates (`POST plugins/auto-updates`).
pub const PLUGINS_AUTO_UPDATES: &str = "ss-admin-api/plugins-auto-updates";

/// Run a bulk action of the Plugins list (`POST plugins/bulk`).
pub const PLUGINS_BULK: &str = "ss-admin-api/plugins-bulk";

/// Install a plugin from WordPress.org (`POST plugins/install`).
pub const PLUGINS_INSTALL: &str = "ss-admin-api/plugins-install";

/// Install an uploaded plugin package (`POST plugins/upload`, multipart `pluginzip`).
pub const PLUGINS_UPLOAD: &str = "ss-admin-api/plugins-upload";

/// Install a stored plugin package again: a credentials retry or the overwrite (`POST plugins/upload/{package}`).
pub const PLUGINS_UPLOAD_PACKAGE: &str = "ss-admin-api/plugins-upload-package";

/// Install an uploaded theme package (`POST themes/upload`, multipart `themezip`).
pub const THEMES_UPLOAD: &str = "ss-admin-api/themes-upload";

/// Install a stored theme package again: a credentials retry or the overwrite (`POST themes/upload/{package}`).
pub const THEMES_UPLOAD_PACKAGE: &str = "ss-admin-api/themes-upload-package";

/// Update a plugin (`POST plugins/update`).
pub const PLUGINS_UPDATE: &str = "ss-admin-api/plugins-update";

/// Delete a plugin (`POST plugins/delete`).
pub const PLUGINS_DELETE: &str = "ss-admin-api/plugins-delete";

/// Update a theme (`POST themes/update`).
pub const THEMES_UPDATE: &str = "ss-admin-api/themes-update";

/// Delete a theme (`POST themes/delete`).
pub const THEMES_DELETE: &str = "ss-admin-api/themes-delete";

/// Read a page of the theme directory (`GET themes/directory`).
pub const THEMES_DIRECTORY: &str = "ss-admin-api/themes-directory";

/// Install a theme from WordPress.org (`POST themes/install`).
pub const THEMES_INSTALL: &str = "ss-admin-api/themes-install";

/// The transport the extension operations are served on.
const REST: &str = "rest";

/// The extension routes' operations, answering through the ports `ports` builds.
pub fn extensions_operations(ports: ExtensionPortsFactory) -> Vec<ShellOperation> {
    vec![
        operation(
            FILESYSTEM_CREDENTIALS,
            Kind::Query,
            "Filesystem credentials form",
            "The Connection Information form a package page asks with before a write: whether credentials are needed, and the fields it shows or locks.",
            Rc::new(FsCredentialsRoute {
                ports: ports.clone(),
            }),
        ),
        operation(
            PLUGINS_ACTIVATE,
            Kind::Command,
            "Activate a plugin",
            "Activates an installed plugin as the Plugins screen does, its code guarded, and answers where the screen goes next, or a card's status with the screen's part.",
            Rc::new(ActivateRoute {
                ports: ports.clone(),
            }),
        ),
        operation(
            PLUGINS_BULK,
            Kind::Command,
            "Run a bulk action on plugins",
            "Runs a bulk action of the Plugins screen on the selected plugins (activate, deactivate, the automatic updates, or a plugin's own action in the Plugins screen) and answers where the screen goes next.",
            Rc::new(BulkRoute {
                ports: ports.clone(),
            }),
        ),
        operation(
            PLUGINS_AUTO_UPDATES,
            Kind::Command,
            "Toggle a plugin's automatic updates",
            "Enables or disables a plugin's automatic updates as the Plugins screen's toggle does, and answers the toggle's new state and when the next automatic update runs.",
            Rc::new(PluginsAutoUpdatesRoute {
                ports: ports.clone(),
            }),
        ),
        operation(
            PLUGINS_INSTALL,
            Kind::Command,
            "Install a plugin",
            "Installs a plugin from WordPress.org by its slug with the request's filesystem credentials, as Add Plugins' Install Now does, and answers the installed file and whether it may be activated, with the screen's part.",
            Rc::new(InstallRoute {
                ports: ports.clone(),
            }),
        ),
        operation(
            PLUGINS_UPDATE,
            Kind::Command,
            "Update a plugin",
            "Updates a plugin to its available version with the request's filesystem credentials, as the Plugins screen does, and answers its versions with the screen's part.",
            Rc::new(PluginUpdateRoute {
                ports: ports.clone(),
            }),
        ),
        operation(
            PLUGINS_DELETE,
            Kind::Command,
            "Delete a plugin",
            "Deletes an inactive plugin that no active plugin requires, with the request's filesystem credentials, as the Plugins screen does, and answers with the screen's part.",
            Rc::new(PluginDeleteRoute {
                ports: ports.clone(),
            }),
        )
        .destructive(),
        operation(
            THEMES_UPDATE,
            Kind::Command,
            "Update a theme",
            "Updates a theme to its available version with the request's filesystem credentials, as the Themes screen does, and answers its versions with the screen's part.",
            Rc::new(ThemeUpdateRoute {
                ports: ports.clone(),
            }),
        ),
        operation(
            THEMES_DELETE,
            Kind::Command,
            "Delete a theme",
            "Deletes a theme that is neither active nor the active theme's parent, with the request's filesystem credentials, as the Themes screen does, and answers with the screen's part.",
            Rc::new(ThemeDeleteRoute {
                ports: ports.clone(),
            }),
        )
        .destructive(),
        operation(
            THEMES_DIRECTORY,
            Kind::Query,
            "Read the theme directory",
            "Reads a page of the WordPress.org theme directory as Add Themes asks for it, 100 themes per page, each theme as the card the screen shows.",
            Rc::new(ThemesDirectoryRoute {
                ports: ports.clone(),
            }),
        ),
        operation(
            THEMES_INSTALL,
            Kind::Command,
            "Install a theme",
            "Installs a theme from WordPress.org by its slug with the request's filesystem credentials, as Add Themes' Install does, and answers its name, whether it may be activated or customized, with the screen's part.",
            Rc::new(ThemesInstallRoute {
                ports: ports.clone(),
            }),
        ),
        operation(
            PLUGINS_UPLOAD,
            Kind::Command,
            "Upload a plugin",
            "Stores an uploaded plugin package and installs it with the request's filesystem credentials, as Add Plugins' upload form does, and answers the install's log and actions, or the comparison with the installed plugin, with the package's ID.",
            Rc::new(UploadRoute {
                ports: ports.clone(),
                routes: &PLUGIN_UPLOADS,
            }),
        ),
        package_arg(operation(
            PLUGINS_UPLOAD_PACKAGE,
            Kind::Command,
            "Install an uploaded plugin",
            "Installs the current user's uploaded plugin package again, with the request's filesystem credentials or replacing the installed plugin as the comparison offered, and answers as the upload does.",
            Rc::new(StoredRoute {
                ports: ports.clone(),
                routes: &PLUGIN_UPLOADS,
            }),
        )),
        operation(
            THEMES_UPLOAD,
            Kind::Command,
            "Upload a theme",
            "Stores an uploaded theme package and installs it with the request's filesystem credentials, as Add Themes' upload form does, and answers the install's log and actions, or the comparison with the installed theme, with the package's ID.",
            Rc::new(UploadRoute {
                ports: ports.clone(),
                routes: &THEME_UPLOADS,
            }),
        ),
        package_arg(operation(
            THEMES_UPLOAD_PACKAGE,
            Kind::Command,
            "Install an uploaded theme",
            "Installs the current user's uploaded theme package again, with the request's filesystem credentials or replacing the installed theme as the comparison offered, and answers as the upload does.",
            Rc::new(StoredRoute {
                ports,
                routes: &THEME_UPLOADS,
            }),
        )),
    ]
}

/// A delete: its operation is destructive.
trait Destructive {
    fn destructive(self) -> Self;
}

impl Destructive for ShellOperation {
    fn destructive(mut self) -> Self {
        self.spec.destructive = true;
        self
    }
}

fn operation(
    name: &str,
    kind: Kind,
    title: &str,
    description: &str,
    handler: Rc<dyn PlainRouteHandler>,
) -> ShellOperation {
    let open = || ContractSpec {
        schema: Schema::of(SchemaKind::Object {
            properties: IndexMap::new(),
            additional_properties: true,
        }),
        mapper: Rc::new(Neutral),
    };
    ShellOperation {
        spec: OperationSpec {
            name: OperationName::parse(name).expect("the extension operation names are valid"),
            kind,
            resource: None,
            idempotent: kind == Kind::Query,
            destructive: false,
            pagination: None,
            input: open(),
            output: ContractSpec {
                schema: Schema::of(SchemaKind::Any),
                mapper: Rc::new(Neutral),
            },
            errors: Vec::new(),
            labels: Labels {
                title: title.to_owned(),
                description: description.to_owned(),
            },
            deprecated: None,
            transports: Some(BTreeSet::from([REST.to_owned()])),
            permission: Rc::new(Everyone),
        },
        route: RouteName::new(name).expect("the extension route names are valid"),
        handler,
    }
}

/// Declares the stored-package installs' route parameter, `package` (the uploaded package's attachment ID; the route
/// always has it), on their input, so the REST transport accepts the `(?P<package>\d+)` route. Declared, not
/// constrained (`Any`, not required): the handler reads and checks it.
fn package_arg(mut operation: ShellOperation) -> ShellOperation {
    operation.spec.input.schema = Schema::of(SchemaKind::Object {
        properties: IndexMap::from([(
            "package".to_owned(),
            Property {
                schema: Schema {
                    description: Some("The uploaded package's ID.".to_owned()),
                    ..Schema::of(SchemaKind::Any)
                },
                required: false,
            },
        )]),
        additional_properties: true,
    });
    operation
}

/// The neutral value as its own value object: the handler reads the request, not a typed input.
struct Neutral;

impl ContractMapper for Neutral {
    fn type_name(&self) -> &str {
        "Value"
    }

    fn hydrate(&self, value: &Value) -> Result<Box<dyn Any>, OperationError> {
        Ok(Box::new(value.clone()))
    }

    fn extract(&self, object: &dyn Any) -> Result<Value, OperationError> {
        object.downcast_ref::<Value>().cloned().ok_or_else(|| {
            OperationError::new(
                "invalid_output",
                Category::Internal,
                "the output is not a neutral value",
            )
        })
    }
}

/// Everyone may call: the handler checks who may, as its reference's permission callback does.
struct Everyone;

impl PermissionCheck for Everyone {
    fn check(&self, _: &Caller, _: &dyn Any) -> Result<(), OperationError> {
        Ok(())
    }
}
