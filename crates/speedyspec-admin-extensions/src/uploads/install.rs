//! The upload step of `update.php` for a route (`AD/package-uploads.php`): the uploaded package stored as a private
//! `upgrader` attachment ([`store_uploaded_package`], `:131`), only the current user's own package given back
//! ([`uploaded_package`], `:164`), and its install ([`install_uploaded_plugin`], [`install_uploaded_theme`], `:493,
//! 1199`) with the request's credentials, answering the overwrite comparison when the package is already installed.
//!
//! Drift: the installed package of the folder the upgrader names (`folder_exists`) is found by the folder's name, the
//! last segment of its path (`_wp_admin_installed_plugin_in_folder()` takes the path below `WP_PLUGIN_DIR`,
//! `_wp_admin_installed_theme_in_folder()` compares each theme's directory): the contracts give no plugins or theme
//! root. The upgrader always installs directly below that root, so only a theme of the same name under a second
//! theme root could answer differently.

use indexmap::IndexMap;
use speedyspec_operation_contracts::Value;
use speedyspec_php_serialize::PhpValue;
use speedyspec_wp_plugins_contracts::PluginData;
use speedyspec_wp_themes_contracts::ThemeData;
use speedyspec_wp_upgrader_contracts::{
    InstallOutcome, PackageSource, StoredPackage, UploadedFile,
};

use super::{plugin_comparison, plugin_install_actions, theme_comparison, theme_install_actions};
use crate::builders::{add_query_arg, inline_markup};
use crate::credentials::php_empty;
use crate::value::is_empty;
use crate::{ExtError, ExtensionPorts, RestUpgraderSkin, Submitted, php_value, require};

/// The text of `package_forbidden` and `upload_missing`.
const SELECT_A_FILE: &str = "Please select a file";

/// What differs between the plugin and the theme uploads.
#[derive(Clone, Copy, Debug)]
pub(crate) struct UploadFamily {
    /// The form field (`pluginzip`, `themezip`).
    pub form: &'static str,
    /// `upload_plugins`, `upload_themes`.
    pub upload_cap: &'static str,
    /// The refusal's text without the upload capability.
    pub cannot: &'static str,
    /// The two overwrites the comparison offers (`update-plugin`, `downgrade-plugin`, …).
    pub overwrites: [&'static str; 2],
    /// The upload step's action (`upload-plugin`, `upload-theme`).
    pub action: &'static str,
    /// "Installing plugin from uploaded file: %s" / "Installing theme from uploaded file: %s".
    pub heading: &'static str,
    /// The Connection Information heading's level (1 on the Plugins pages, 2 on the Themes ones).
    pub heading_level: u8,
}

/// The plugin upload (`pluginzip`).
pub(crate) const PLUGIN_UPLOAD: UploadFamily = UploadFamily {
    form: "pluginzip",
    upload_cap: "upload_plugins",
    cannot: "Sorry, you are not allowed to install plugins on this site.",
    overwrites: ["update-plugin", "downgrade-plugin"],
    action: "upload-plugin",
    heading: "Installing plugin from uploaded file: %s",
    heading_level: 1,
};

/// The theme upload (`themezip`).
pub(crate) const THEME_UPLOAD: UploadFamily = UploadFamily {
    form: "themezip",
    upload_cap: "upload_themes",
    cannot: "Sorry, you are not allowed to install themes on this site.",
    overwrites: ["update-theme", "downgrade-theme"],
    action: "upload-theme",
    heading: "Installing theme from uploaded file: %s",
    heading_level: 2,
};

/// `upload_forbidden` (403) without the family's upload capability, as the shared functions check it again.
fn check_upload_cap(
    p: &ExtensionPorts,
    user: Option<u64>,
    family: &UploadFamily,
) -> Result<(), ExtError> {
    if p.identity.can(user, family.upload_cap, &[]) {
        return Ok(());
    }
    Err(ExtError::new(
        "upload_forbidden",
        p.helpers.translate(family.cannot, None),
        403,
    ))
}

/// `wp_admin_store_uploaded_package( $file, $form )`: the capability, then `upload_missing` (400, "Please select a
/// file") without a file name or temporary file, `upload_not_zip` (400) for a name not ending in `.zip` (ASCII case
/// folded), then `UploadedPackages::store()` for `user`, its error (`upload_error`, `incompatible_archive`, …) 400.
pub(crate) fn store_uploaded_package(
    p: &ExtensionPorts,
    user: Option<u64>,
    family: &UploadFamily,
    file: Option<&UploadedFile>,
) -> Result<StoredPackage, ExtError> {
    let packages = require(&p.packages, "upgrader")?;
    let t = |text: &str| p.helpers.translate(text, None);
    check_upload_cap(p, user, family)?;
    let Some(file) =
        file.filter(|file| !php_empty(&file.name) && !php_empty(&file.tmp_path.to_string_lossy()))
    else {
        return Err(ExtError::new("upload_missing", t(SELECT_A_FILE), 400));
    };
    if !file.name.to_ascii_lowercase().ends_with(".zip") {
        return Err(ExtError::new(
            "upload_not_zip",
            t("Only .zip archives may be uploaded."),
            400,
        ));
    }
    packages
        .store(file, user.unwrap_or(0))
        .map_err(|error| ExtError::new(&error.code, error.message, 400))
}

/// `wp_admin_uploaded_package( $id )`: only a private `upgrader` attachment of `user` (signed in); anything else
/// (an ID of 0 or below, an unknown ID, a public or non-upgrader attachment, another user's) is `package_forbidden`
/// (403, "Please select a file").
pub(crate) fn uploaded_package(
    p: &ExtensionPorts,
    user: Option<u64>,
    id: i64,
) -> Result<StoredPackage, ExtError> {
    let packages = require(&p.packages, "upgrader")?;
    let user = user.unwrap_or(0);
    let found = u64::try_from(id)
        .ok()
        .filter(|id| *id > 0)
        .and_then(|id| packages.find(id));
    match found {
        Some(package)
            if package.private
                && package.upgrader_context
                && user != 0
                && package.owner == user =>
        {
            Ok(package)
        }
        _ => Err(ExtError::new(
            "package_forbidden",
            p.helpers.translate(SELECT_A_FILE, None),
            403,
        )),
    }
}

/// An install of a stored package as a route asks it: the package's ID, the overwrite asked (empty to install only),
/// the request's credentials, and what watches the upgrader's outcome (the controller's `upgrader_source_selection`
/// watch).
pub(crate) struct InstallRequest<'a> {
    pub package: i64,
    pub overwrite: &'a str,
    pub submitted: &'a Submitted,
    pub watch: &'a dyn Fn(&InstallOutcome),
}

/// What both installs share up to the upgrader's run: the capability, the package, the overwrite kept only when it is
/// one of the family's, the upload step's address, the skin and the outcome (handed to `watch` first, as the
/// controller's `upgrader_source_selection` watch sees it), then the credentials the run stopped for.
struct Run {
    package: StoredPackage,
    overwrite: String,
    url: String,
    skin: RestUpgraderSkin,
    outcome: InstallOutcome,
}

fn run(
    p: &ExtensionPorts,
    user: Option<u64>,
    family: &UploadFamily,
    request: &InstallRequest<'_>,
    install: &dyn Fn(&PackageSource, &str, &RestUpgraderSkin) -> InstallOutcome,
) -> Result<Run, ExtError> {
    check_upload_cap(p, user, family)?;
    let package = uploaded_package(p, user, request.package)?;
    let overwrite = if family.overwrites.contains(&request.overwrite) {
        request.overwrite.to_owned()
    } else {
        String::new()
    };
    let url = add_query_arg(
        &format!("update.php?action={}", family.action),
        "package",
        &package.id.to_string(),
    );
    let skin = RestUpgraderSkin::new(
        p,
        request.submitted.clone(),
        &url,
        &overwrite,
        true,
        None,
        family.heading_level,
    );
    let outcome = install(
        &PackageSource::Local(package.path.clone()),
        &overwrite,
        &skin,
    );
    (request.watch)(&outcome);
    if let Some(error) = skin.credentials_error() {
        return Err(error);
    }
    Ok(Run {
        package,
        overwrite,
        url,
        skin,
        outcome,
    })
}

/// The answer's start: the heading with the package's file name, the log, and the result (`installed` or `failed`).
fn answer(p: &ExtensionPorts, family: &UploadFamily, run: &Run) -> IndexMap<String, Value> {
    let h = p.helpers.as_ref();
    let heading =
        h.translate(family.heading, None)
            .replacen("%s", basename(&run.package.filename), 1);
    let log = run
        .skin
        .messages()
        .iter()
        .map(|line| Value::from(inline_markup(h, line)))
        .collect();
    IndexMap::from([
        ("heading".to_owned(), Value::from(heading)),
        ("log".to_owned(), Value::List(log)),
        (
            "result".to_owned(),
            Value::from(if run.outcome.installed {
                "installed"
            } else {
                "failed"
            }),
        ),
        ("overwrite".to_owned(), Value::Null),
        ("actions".to_owned(), Value::List(Vec::new())),
        ("actionsHtml".to_owned(), Value::Null),
    ])
}

/// The answer of an install that found its package installed: `exists` with the comparison, the package kept.
fn exists(mut answer: IndexMap<String, Value>, comparison: Value) -> IndexMap<String, Value> {
    answer.insert("result".to_owned(), Value::from("exists"));
    answer.insert("overwrite".to_owned(), comparison);
    answer
}

/// The installed folder an upload without an overwrite found (`$skin->result` is `folder_exists`), and the uploaded
/// package's data (`new_plugin_data`, `new_theme_data`), when both are there.
fn found_installed(run: &Run) -> Option<(String, Value)> {
    if !run.overwrite.is_empty() {
        return None;
    }
    let error = run.outcome.skin_result.as_ref()?;
    if error.code != "folder_exists" {
        return None;
    }
    let folder = match &error.data {
        PhpValue::Str(bytes) => String::from_utf8_lossy(bytes).into_owned(),
        _ => String::new(),
    };
    let new = run.outcome.new_data.as_ref().map(php_value)?;
    (!is_empty(&new)).then_some((folder, new))
}

/// The install failed: `! $skin->result || is_wp_error( $skin->result )`.
fn failed(outcome: &InstallOutcome) -> bool {
    !outcome.installed || outcome.skin_result.is_some()
}

/// `wp_admin_install_uploaded_plugin( $package, $overwrite, $credentials )`: `Plugin_Upgrader::install()` of the
/// stored package with the request's credentials; `exists` with the comparison (`plugin_comparison()`) when the
/// plugin is installed and no overwrite was asked, the package kept; else the complete actions
/// (`plugin_install_actions()`) and the package deleted (installed or failed).
pub(crate) fn install_uploaded_plugin(
    p: &ExtensionPorts,
    user: Option<u64>,
    request: &InstallRequest<'_>,
) -> Result<IndexMap<String, Value>, ExtError> {
    let upgrader = require(&p.upgrader, "upgrader")?;
    let packages = require(&p.packages, "upgrader")?;
    let plugins = require(&p.plugins, "plugins")?;
    let run = run(
        p,
        user,
        &PLUGIN_UPLOAD,
        request,
        &|source, overwrite, skin| upgrader.install_plugin(source, overwrite, skin),
    )?;
    let mut answer = answer(p, &PLUGIN_UPLOAD, &run);

    if let Some((folder, new)) = found_installed(&run)
        && let Some(current) = installed_plugin_in_folder(&plugins.all(), &folder)
    {
        let comparison = plugin_comparison(p, &current, &new, &run.url)?;
        return Ok(exists(answer, comparison.to_value()));
    }

    let file = run.outcome.item.clone().unwrap_or_default();
    let (actions, html) = plugin_install_actions(p, &file, failed(&run.outcome))?;
    answer.insert("actions".to_owned(), Value::List(actions));
    answer.insert(
        "actionsHtml".to_owned(),
        html.map_or(Value::Null, Value::from),
    );
    packages.delete(run.package.id);
    Ok(answer)
}

/// `wp_admin_install_uploaded_theme( $package, $overwrite, $credentials )`: `Theme_Upgrader::install()` of the
/// stored package with the request's credentials; `exists` with the comparison (`theme_comparison()`, after the
/// installed theme's error is added to the log) when the theme is installed and no overwrite was asked, the package
/// kept; else the complete actions (`theme_install_actions()`, none without an installed theme) and the package
/// deleted (installed or failed).
pub(crate) fn install_uploaded_theme(
    p: &ExtensionPorts,
    user: Option<u64>,
    request: &InstallRequest<'_>,
) -> Result<IndexMap<String, Value>, ExtError> {
    let upgrader = require(&p.upgrader, "upgrader")?;
    let packages = require(&p.packages, "upgrader")?;
    let themes = require(&p.themes, "themes")?;
    let run = run(
        p,
        user,
        &THEME_UPLOAD,
        request,
        &|source, overwrite, skin| upgrader.install_theme(source, overwrite, skin),
    )?;

    // Before the log is read: the comparison adds `do_overwrite()`'s line on the installed theme's error.
    let mut comparison = None;
    if let Some((folder, new)) = found_installed(&run) {
        let installed = themes.all().into_iter().chain(themes.broken());
        if let Some(current) = installed_theme_in_folder(installed, &folder) {
            if let Some(error) = &current.errors {
                use speedyspec_wp_upgrader_contracts::UpgraderSkin;
                let line = p
                    .helpers
                    .translate("The active theme has the following error: \"%s\".", None)
                    .replacen("%s", &error.message, 1);
                run.skin.feedback(&line);
            }
            comparison = Some(theme_comparison(p, &current, &new, &run.url)?);
        }
    }

    let mut answer = answer(p, &THEME_UPLOAD, &run);
    if let Some(comparison) = comparison {
        return Ok(exists(answer, comparison.to_value()));
    }

    let installed = run
        .outcome
        .destination_name
        .as_deref()
        .filter(|name| !php_empty(name))
        .and(run.outcome.item.as_deref())
        .filter(|item| !item.is_empty())
        .and_then(|item| themes.get(item));
    if let Some(theme) = installed {
        let (actions, html) = theme_install_actions(p, &theme, failed(&run.outcome), None)?;
        answer.insert("actions".to_owned(), Value::List(actions));
        answer.insert(
            "actionsHtml".to_owned(),
            html.map_or(Value::Null, Value::from),
        );
    }
    packages.delete(run.package.id);
    Ok(answer)
}

/// `_wp_admin_installed_plugin_in_folder( $folder )`: the last installed plugin whose file starts with the folder's
/// name and a slash (`strrpos( $plugin, $folder ) === 0`).
fn installed_plugin_in_folder(installed: &[PluginData], folder: &str) -> Option<PluginData> {
    let folder = format!("{}/", basename(folder));
    installed
        .iter()
        .rfind(|plugin| plugin.file.rfind(&folder) == Some(0))
        .cloned()
}

/// `_wp_admin_installed_theme_in_folder( $folder )`: the last installed theme (broken ones included) whose folder
/// is the folder's name.
fn installed_theme_in_folder(
    installed: impl Iterator<Item = ThemeData>,
    folder: &str,
) -> Option<ThemeData> {
    let folder = basename(folder);
    installed.filter(|theme| theme.stylesheet == folder).last()
}

/// PHP's `basename()` (the path's last segment, trailing slashes ignored).
fn basename(path: &str) -> &str {
    let path = path.trim_end_matches('/');
    path.rsplit('/').next().unwrap_or(path)
}
