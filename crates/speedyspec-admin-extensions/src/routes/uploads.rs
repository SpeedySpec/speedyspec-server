//! The upload routes of Add Plugins and Add Themes (`upload_package()`, `install_stored_package()`,
//! `cancel_package()` of `EP/class-wp-rest-admin-{plugin,theme}-install-controller.php`, with the package controller's
//! `install_stored()`, `EP/class-wp-rest-admin-package-controller.php:135`):
//!
//! - `POST {plugins,themes}/upload` (operations `ss-admin-api/{plugins,themes}-upload`): Install Now of the upload
//!   form: the multipart file (`pluginzip`, `themezip`, read through [`crate::RequestFiles`], R3) stored, then
//!   installed; the answer adds `package`.
//! - `POST {plugins,themes}/upload/{package}` (operations `ss-admin-api/{plugins,themes}-upload-package`): the same
//!   install of a stored package, a credentials retry or the overwrite the comparison offered.
//! - `DELETE {plugins,themes}/upload/{package}` (plain): Cancel and go back: the package deleted, and the answer is
//!   Add Plugins or Add Themes.
//!
//! The checks come in this order: the arguments, as the REST server checks them; the signed-in user and the upload
//! and install capabilities; the `upgrader` area (the upgrader and the uploaded packages); for a `{package}` route the
//! package, only the current user's private upgrader package; then the family's area (`plugins`, `themes`) for an
//! install; each before anything is stored, installed or deleted.

use speedyspec_admin::redirect_target;
use speedyspec_admin_contracts::{AdminCall, AdminError, AdminReply, PlainRouteHandler};
use speedyspec_operation_contracts::Value;
use speedyspec_wp_upgrader_contracts::{InstallOutcome, UpgraderError};

use super::plugins::{
    Arg, ArgKind, Given, PREFIX as PLUGIN_PREFIX, answered, check_args, param, string_param,
};
use super::themes::PREFIX as THEME_PREFIX;
use crate::builders::list_table_text;
use crate::uploads::install::{
    InstallRequest, PLUGIN_UPLOAD, THEME_UPLOAD, UploadFamily, install_uploaded_plugin,
    install_uploaded_theme, store_uploaded_package, uploaded_package,
};
use crate::value::int_value;
use crate::{
    BuilderFamily, ExtError, ExtensionPorts, ExtensionPortsFactory, PackageWrite, Submitted,
    check_capability, require,
};

/// The upgrader's codes for an uploaded package whose requirements this site does not meet (`BLOCKED_CODES`).
const BLOCKED_CODES: [&str; 2] = [
    "incompatible_php_required_version",
    "incompatible_wp_required_version",
];

/// A family's upload routes: its upload step, its controller's codes and capabilities, its area and its install.
pub(crate) struct UploadRoutes {
    upload: UploadFamily,
    builders: BuilderFamily,
    prefix: &'static str,
    /// The install capability (`install_plugins`, `install_themes`).
    install_cap: &'static str,
    /// The permission checks' code (`plugin_forbidden`, `theme_install_forbidden`).
    forbidden: &'static str,
    /// Where Cancel and go back goes (`plugin-install.php`, `theme-install.php`).
    install_page: &'static str,
    install: fn(&ExtensionPorts, Option<u64>, &InstallRequest<'_>) -> InstallResult,
}

type InstallResult = Result<indexmap::IndexMap<String, Value>, ExtError>;

/// The plugin uploads (`WP_REST_Admin_Plugin_Install_Controller`).
pub(crate) static PLUGIN_UPLOADS: UploadRoutes = UploadRoutes {
    upload: PLUGIN_UPLOAD,
    builders: BuilderFamily::Plugin,
    prefix: PLUGIN_PREFIX,
    install_cap: "install_plugins",
    forbidden: "plugin_forbidden",
    install_page: "plugin-install.php",
    install: install_uploaded_plugin,
};

/// The theme uploads (`WP_REST_Admin_Theme_Install_Controller`).
pub(crate) static THEME_UPLOADS: UploadRoutes = UploadRoutes {
    upload: THEME_UPLOAD,
    builders: BuilderFamily::Theme,
    prefix: THEME_PREFIX,
    install_cap: "install_themes",
    forbidden: "theme_install_forbidden",
    install_page: "theme-install.php",
    install: install_uploaded_theme,
};

/// `{family}/upload`'s arguments.
const UPLOAD_ARGS: [Arg; 1] = [Arg {
    name: "credentials",
    kind: ArgKind::Credentials,
    required: false,
}];

/// `DELETE {family}/upload/{package}`'s arguments.
const CANCEL_ARGS: [Arg; 1] = [Arg {
    name: "package",
    kind: ArgKind::Integer { minimum: i64::MIN },
    required: true,
}];

impl UploadRoutes {
    /// `POST {family}/upload/{package}`'s arguments.
    fn stored_args(&self) -> [Arg; 3] {
        [
            Arg {
                name: "package",
                kind: ArgKind::Integer { minimum: i64::MIN },
                required: true,
            },
            Arg {
                name: "overwrite",
                kind: ArgKind::Enum(match self.builders {
                    BuilderFamily::Plugin => &["", "update-plugin", "downgrade-plugin"],
                    BuilderFamily::Theme => &["", "update-theme", "downgrade-theme"],
                }),
                required: false,
            },
            Arg {
                name: "credentials",
                kind: ArgKind::Credentials,
                required: false,
            },
        ]
    }

    /// `upload_permissions_check()`: the upload capability, then the install one, each `{forbidden}` (403).
    fn upload_permission(&self, p: &ExtensionPorts, user: Option<u64>) -> Result<(), ExtError> {
        for cap in [self.upload.upload_cap, self.install_cap] {
            check_capability(p, user, cap, &[], self.upload.cannot, self.forbidden)?;
        }
        Ok(())
    }

    /// The `upgrader` area: the upgrader and the uploaded packages, both bound.
    fn upgrader_area(p: &ExtensionPorts) -> Result<(), ExtError> {
        require(&p.upgrader, "upgrader")?;
        require(&p.packages, "upgrader")?;
        Ok(())
    }

    /// `package_permissions_check()`: [`UploadRoutes::upload_permission`], the `upgrader` area, then the package
    /// (`wp_admin_uploaded_package()`), its refusal as text.
    fn package_permission(
        &self,
        p: &ExtensionPorts,
        user: Option<u64>,
        package: i64,
    ) -> Result<(), ExtError> {
        self.upload_permission(p, user)?;
        UploadRoutes::upgrader_area(p)?;
        uploaded_package(p, user, package)
            .map(|_| ())
            .map_err(|error| error.text(p.helpers.as_ref()))
    }

    /// The controller's error mapping (`error()`): the credentials form at the family's heading level.
    fn error(&self, p: &ExtensionPorts, error: ExtError) -> ExtError {
        PackageWrite {
            family: self.builders,
            prefix: self.prefix,
            heading_level: self.upload.heading_level,
            ports: p,
        }
        .error(error)
    }

    /// `upload_package()`: the file stored under the write runner, then [`UploadRoutes::install_stored`].
    fn upload(&self, p: &ExtensionPorts, call: &AdminCall) -> Result<AdminReply, ExtError> {
        let user = call.user.filter(|u| *u > 0);
        check_args(p, call, &UPLOAD_ARGS)?;
        self.upload_permission(p, user)?;
        UploadRoutes::upgrader_area(p)?;
        self.family_area(p)?;
        let file = p.files.file(self.upload.form);
        let stored = p.writes.run(self.prefix, true, &mut || {
            store_uploaded_package(p, user, &self.upload, file.as_ref())
                .map(|package| Value::Int(i64::try_from(package.id).unwrap_or(0)))
        });
        let package = match stored {
            Ok(id) => int_value(&id),
            Err(error) => return Err(self.error(p, error)),
        };
        self.install_stored(p, user, package, "", call)
    }

    /// `install_stored_package()`: [`UploadRoutes::install_stored`] with the request's overwrite.
    fn install(&self, p: &ExtensionPorts, call: &AdminCall) -> Result<AdminReply, ExtError> {
        let user = call.user.filter(|u| *u > 0);
        let call = with_url_params(call);
        check_args(p, &call, &self.stored_args())?;
        let package = package_param(&call);
        self.package_permission(p, user, package)?;
        self.family_area(p)?;
        let overwrite = string_param(&call, "overwrite", "");
        self.install_stored(p, user, package, &overwrite, &call)
    }

    /// `install_stored( $package, $overwrite, $credentials, $install )`: the family's install under the write runner,
    /// the upgrader's outcome watched for an overwrite; an overwrite whose requirements the upgrader refused answers
    /// `{prefix}_overwrite_blocked` (400) with the reason as text; a credentials error carries the package; the
    /// answer gains `package`.
    fn install_stored(
        &self,
        p: &ExtensionPorts,
        user: Option<u64>,
        package: i64,
        overwrite: &str,
        call: &AdminCall,
    ) -> Result<AdminReply, ExtError> {
        let submitted = Submitted::from_body(param(call, "credentials"));
        let blocked: std::cell::RefCell<Option<UpgraderError>> = std::cell::RefCell::new(None);
        let watch = |outcome: &InstallOutcome| {
            if overwrite.is_empty() {
                return;
            }
            if let Some(error) = &outcome.source_selection_error
                && BLOCKED_CODES.contains(&error.code.as_str())
            {
                *blocked.borrow_mut() = Some(error.clone());
            }
        };
        let request = InstallRequest {
            package,
            overwrite,
            submitted: &submitted,
            watch: &watch,
        };
        let result = p.writes.run(self.prefix, true, &mut || {
            (self.install)(p, user, &request).map(Value::Map)
        });

        if let Some(blocked) = blocked.take() {
            let reason = match &blocked.data {
                speedyspec_php_serialize::PhpValue::Str(bytes) if !bytes.is_empty() => {
                    String::from_utf8_lossy(bytes).into_owned()
                }
                _ => blocked.message.clone(),
            };
            return Err(ExtError::new(
                &format!("{}_overwrite_blocked", self.prefix),
                list_table_text(p.helpers.as_ref(), &reason),
                400,
            ));
        }

        let mut answer = match result {
            Ok(Value::Map(answer)) => answer,
            Ok(_) => indexmap::IndexMap::new(),
            Err(error) => {
                let error = self.error(p, error);
                if error.code == "fs_credentials_required" {
                    return Err(error.with("package", Value::Int(package)));
                }
                return Err(error);
            }
        };
        answer.insert("package".to_owned(), Value::Int(package));
        Ok(AdminReply::ok(Value::Map(answer)))
    }

    /// `cancel_package()`: the package deleted under the write runner; `package_delete_failed` (500) when it was not,
    /// else where classic goes next (`wp_admin_redirect_target()` of the install page).
    fn cancel(&self, p: &ExtensionPorts, call: &AdminCall) -> Result<AdminReply, ExtError> {
        let user = call.user.filter(|u| *u > 0);
        let call = with_url_params(call);
        check_args(p, &call, &CANCEL_ARGS)?;
        let package = package_param(&call);
        self.package_permission(p, user, package)?;
        let packages = require(&p.packages, "upgrader")?;
        let deleted = p.writes.run(self.prefix, true, &mut || {
            let id = u64::try_from(package).unwrap_or(0);
            Ok(Value::Bool(packages.delete(id)))
        });
        match deleted {
            Err(error) => Err(self.error(p, error)),
            Ok(Value::Bool(true)) => {
                let h = p.helpers.as_ref();
                let page = h.admin_url_to(self.install_page);
                Ok(AdminReply::ok(redirect_target(&page, &page, h).to_value()))
            }
            Ok(_) => Err(ExtError::new(
                "package_delete_failed",
                p.helpers.translate(
                    "An error has occurred. Please reload the page and try again.",
                    None,
                ),
                500,
            )),
        }
    }

    /// The family's area (`plugins`, `themes`), bound.
    fn family_area(&self, p: &ExtensionPorts) -> Result<(), ExtError> {
        match self.builders {
            BuilderFamily::Plugin => require(&p.plugins, "plugins").map(|_| ()),
            BuilderFamily::Theme => require(&p.themes, "themes").map(|_| ()),
        }
        .map_err(ExtError::from)
    }
}

/// `$request['package']` as `WP_REST_Request` reads it: the body, the query, then the route's own (URL) parameters.
fn with_url_params(call: &AdminCall) -> AdminCall {
    let mut call = call.clone();
    for (name, value) in &call.path_params.clone() {
        call.query
            .entry(name.clone())
            .or_insert_with(|| value.clone());
    }
    call
}

/// The `package` argument, `(int)`.
fn package_param(call: &AdminCall) -> i64 {
    param(call, "package").map_or(0, int_value)
}

/// What a handler answers: the reply, or the error, unless a helper failed meanwhile.
fn reply(
    p: &ExtensionPorts,
    answer: Result<AdminReply, ExtError>,
) -> Result<AdminReply, AdminError> {
    Ok(answered(p, Given::Checked(answer)))
}

/// The handler of `ss-admin-api/{plugins,themes}-upload`.
pub(crate) struct UploadRoute {
    pub ports: ExtensionPortsFactory,
    pub routes: &'static UploadRoutes,
}

impl PlainRouteHandler for UploadRoute {
    fn handle(&self, call: &AdminCall) -> Result<AdminReply, AdminError> {
        let p = (self.ports)();
        reply(&p, self.routes.upload(&p, call))
    }
}

/// The handler of `ss-admin-api/{plugins,themes}-upload-package`.
pub(crate) struct StoredRoute {
    pub ports: ExtensionPortsFactory,
    pub routes: &'static UploadRoutes,
}

impl PlainRouteHandler for StoredRoute {
    fn handle(&self, call: &AdminCall) -> Result<AdminReply, AdminError> {
        let p = (self.ports)();
        reply(&p, self.routes.install(&p, call))
    }
}

/// The handler of `ss-admin-api/{plugins,themes}-upload-cancel`.
pub(crate) struct CancelRoute {
    pub ports: ExtensionPortsFactory,
    pub routes: &'static UploadRoutes,
}

impl PlainRouteHandler for CancelRoute {
    fn handle(&self, call: &AdminCall) -> Result<AdminReply, AdminError> {
        let p = (self.ports)();
        reply(&p, self.routes.cancel(&p, call))
    }
}
