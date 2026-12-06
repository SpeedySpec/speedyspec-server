//! The package writes (`WP_REST_Admin_Plugins_Controller` and `WP_REST_Admin_Themes_Controller`'s `update_package()`
//! and `delete_package()`), each run by [`PackageWrite`] with the request's credentials:
//!
//! - `POST plugins/update` (operation `ss-admin-api/plugins-update`): `wp_admin_update_plugin()`
//!   (`AD/package-actions.php:434,524`): the update check, then `Plugin_Upgrader::bulk_upgrade()` with the REST skin.
//! - `POST plugins/delete` (`ss-admin-api/plugins-delete`): `wp_admin_delete_plugin()` (`:580,699`): an active
//!   plugin, or one an active plugin requires, is refused; the credentials are resolved and connected before
//!   `delete_plugins()`.
//! - `POST themes/update` (`ss-admin-api/themes-update`): `wp_admin_update_theme()` (`:945,1030`).
//! - `POST themes/delete` (`ss-admin-api/themes-delete`): `wp_admin_delete_theme()` (`:1082,1186`): the active theme
//!   and the active child theme's parent are refused, and so is every theme on a multisite.
//!
//! The checks come in this order: the arguments, as the REST server checks them; the signed-in user and the route's
//! capability; the path ([`validate_file`], no area needed); the screen's builder ([`PackageWrite`]); then, in the
//! write, the areas in the order the write first needs them (`plugins` or `themes`, then `updates` and `upgrader`
//! for an update, `filesystem` for a delete), each before anything is changed.

use indexmap::IndexMap;
use speedyspec_admin_contracts::{AdminCall, AdminError, AdminReply, PlainRouteHandler};
use speedyspec_operation_contracts::Value;
use speedyspec_wp_filesystem_contracts::{Filesystem, FsContext, FsError, Resolved};
use speedyspec_wp_plugins_contracts::{DeleteOutcome, PluginData, PluginFile, Plugins};
use speedyspec_wp_themes_contracts::ThemeDeleteOutcome;
use speedyspec_wp_upgrader_contracts::{ExtensionKind, ItemOutcome};

use super::plugins::{
    Arg, ArgKind, Given, PREFIX as PLUGIN_PREFIX, answered, check_args, check_path, string_param,
    valid_plugin,
};
use super::themes::{PREFIX as THEME_PREFIX, check_stylesheet, check_theme};
use crate::credentials::{Answer, FormError, php_empty, route_form};
use crate::value::urlencode;
use crate::{
    BuilderFamily, ExtError, ExtensionPorts, ExtensionPortsFactory, PackageResult, PackageWrite,
    RestUpgraderSkin, Submitted, check_capability, credentials_required, failed, package_error,
    redact, require, resolve,
};

/// The Connection Information heading on the Plugins pages.
const PLUGIN_HEADING: u8 = 1;

/// The Connection Information heading on the Themes pages.
const THEME_HEADING: u8 = 2;

/// The text of a connection that failed without an error of its own.
const UNABLE_TO_CONNECT: &str =
    "Unable to connect to the filesystem. Please confirm your credentials.";

/// The arguments of a plugin's package write.
const PLUGIN_ARGS: [Arg; 4] = [
    Arg {
        name: "plugin",
        kind: ArgKind::String,
        required: true,
    },
    Arg {
        name: "credentials",
        kind: ArgKind::Credentials,
        required: false,
    },
    Arg {
        name: "screen",
        kind: ArgKind::String,
        required: false,
    },
    Arg {
        name: "query",
        kind: ArgKind::Object,
        required: false,
    },
];

/// The arguments of a theme's package write.
const THEME_ARGS: [Arg; 4] = [
    Arg {
        name: "stylesheet",
        kind: ArgKind::String,
        required: true,
    },
    Arg {
        name: "credentials",
        kind: ArgKind::Credentials,
        required: false,
    },
    Arg {
        name: "screen",
        kind: ArgKind::String,
        required: false,
    },
    Arg {
        name: "query",
        kind: ArgKind::Object,
        required: false,
    },
];

/// The handler of `ss-admin-api/plugins-update`.
pub(crate) struct PluginUpdateRoute {
    pub ports: ExtensionPortsFactory,
}

impl PlainRouteHandler for PluginUpdateRoute {
    fn handle(&self, call: &AdminCall) -> Result<AdminReply, AdminError> {
        let p = (self.ports)();
        let checked = check_plugin_write(
            &p,
            call,
            "update_plugins",
            "Sorry, you are not allowed to update plugins for this site.",
        );
        match checked {
            Ok(file) => plugin_write(&p).run(call, &file, &|submitted| {
                update_plugin(&p, &file, submitted)
            }),
            Err(error) => Ok(answered(&p, Given::Checked(Err(error)))),
        }
    }
}

/// The handler of `ss-admin-api/plugins-delete`.
pub(crate) struct PluginDeleteRoute {
    pub ports: ExtensionPortsFactory,
}

impl PlainRouteHandler for PluginDeleteRoute {
    fn handle(&self, call: &AdminCall) -> Result<AdminReply, AdminError> {
        let p = (self.ports)();
        let checked = check_plugin_write(
            &p,
            call,
            "delete_plugins",
            "Sorry, you are not allowed to delete plugins for this site.",
        );
        match checked {
            Ok(file) => plugin_write(&p).run(call, &file, &|submitted| {
                delete_plugin(&p, &file, submitted)
            }),
            Err(error) => Ok(answered(&p, Given::Checked(Err(error)))),
        }
    }
}

/// The handler of `ss-admin-api/themes-update`.
pub(crate) struct ThemeUpdateRoute {
    pub ports: ExtensionPortsFactory,
}

impl PlainRouteHandler for ThemeUpdateRoute {
    fn handle(&self, call: &AdminCall) -> Result<AdminReply, AdminError> {
        let p = (self.ports)();
        let checked = (|| {
            check_args(&p, call, &THEME_ARGS)?;
            check_capability(
                &p,
                call.user.filter(|u| *u > 0),
                "update_themes",
                &[],
                "Sorry, you are not allowed to update themes for this site.",
                "theme_update_forbidden",
            )?;
            let stylesheet = string_param(call, "stylesheet", "");
            check_stylesheet(&p, &stylesheet)?;
            Ok(stylesheet)
        })();
        match checked {
            Ok(stylesheet) => theme_write(&p).run(call, &stylesheet, &|submitted| {
                update_theme(&p, &stylesheet, submitted)
            }),
            Err(error) => Ok(answered(&p, Given::Checked(Err(error)))),
        }
    }
}

/// The handler of `ss-admin-api/themes-delete`.
pub(crate) struct ThemeDeleteRoute {
    pub ports: ExtensionPortsFactory,
}

impl PlainRouteHandler for ThemeDeleteRoute {
    fn handle(&self, call: &AdminCall) -> Result<AdminReply, AdminError> {
        let p = (self.ports)();
        let checked = (|| {
            check_args(&p, call, &THEME_ARGS)?;
            let message = "Sorry, you are not allowed to delete themes on this site.";
            check_capability(
                &p,
                call.user.filter(|u| *u > 0),
                "delete_themes",
                &[],
                message,
                "theme_delete_forbidden",
            )?;
            if p.multisite {
                return Err(ExtError::new(
                    "theme_delete_multisite",
                    p.helpers.translate(message, None),
                    403,
                ));
            }
            let stylesheet = string_param(call, "stylesheet", "");
            check_stylesheet(&p, &stylesheet)?;
            Ok(stylesheet)
        })();
        match checked {
            Ok(stylesheet) => theme_write(&p).run(call, &stylesheet, &|submitted| {
                delete_theme(&p, &stylesheet, submitted)
            }),
            Err(error) => Ok(answered(&p, Given::Checked(Err(error)))),
        }
    }
}

/// The Plugins routes' package write.
fn plugin_write(p: &ExtensionPorts) -> PackageWrite<'_> {
    PackageWrite {
        family: BuilderFamily::Plugin,
        prefix: PLUGIN_PREFIX,
        heading_level: PLUGIN_HEADING,
        ports: p,
    }
}

/// The Themes routes' package write.
fn theme_write(p: &ExtensionPorts) -> PackageWrite<'_> {
    PackageWrite {
        family: BuilderFamily::Theme,
        prefix: THEME_PREFIX,
        heading_level: THEME_HEADING,
        ports: p,
    }
}

/// `update_permissions_check()` and `delete_permissions_check()`: the arguments, a signed-in user with `cap`
/// (`plugin_forbidden` with `refusal`), then the plugin's path. The plugin file.
fn check_plugin_write(
    p: &ExtensionPorts,
    call: &AdminCall,
    cap: &str,
    refusal: &str,
) -> Result<String, ExtError> {
    check_args(p, call, &PLUGIN_ARGS)?;
    let user = call.user.filter(|u| *u > 0);
    check_capability(p, user, cap, &[], refusal, "plugin_forbidden")?;
    let file = string_param(call, "plugin", "");
    check_path(p, user, &file, None)?;
    Ok(file)
}

/// `_wp_admin_plugin_slug( $plugin )`: the plugin's folder, or its file name without `.php` for a single-file plugin.
pub(crate) fn plugin_slug(file: &str) -> &str {
    match file.rsplit_once('/') {
        Some((folder, _)) => folder,
        None => file.strip_suffix(".php").unwrap_or(file),
    }
}

/// `sprintf( __( 'Version %s' ), $version )`, or empty for a version PHP finds empty.
fn version_text(p: &ExtensionPorts, version: &str) -> String {
    if php_empty(version) {
        return String::new();
    }
    p.helpers
        .translate("Version %s", None)
        .replacen("%s", version, 1)
}

/// `wp_admin_update_plugin( $plugin, $credentials )`: `{plugin, slug, pluginName, oldVersion, newVersion}`.
fn update_plugin(
    p: &ExtensionPorts,
    file: &str,
    submitted: &Submitted,
) -> Result<IndexMap<String, Value>, ExtError> {
    let file = valid_plugin(p, file)?;
    let plugins = require(&p.plugins, "plugins")?;
    let checks = require(&p.update_checks, "updates")?;
    let upgrader = require(&p.upgrader, "upgrader")?;
    let data = plugins.data(&file);
    let slug = plugin_slug(file.as_str());
    let mut status = IndexMap::from([
        ("update".to_owned(), Value::from("plugin")),
        ("slug".to_owned(), Value::from(slug)),
        (
            "oldVersion".to_owned(),
            Value::from(version_text(p, &data.version)),
        ),
        ("newVersion".to_owned(), Value::from("")),
        ("plugin".to_owned(), Value::from(file.as_str())),
        ("pluginName".to_owned(), Value::from(data.name.as_str())),
    ]);

    checks.check_plugins();
    let skin = RestUpgraderSkin::new(p, submitted.clone(), "", "", false, None, PLUGIN_HEADING);
    let outcome = upgrader.upgrade_plugins(&[file.as_str().to_owned()], &skin);
    let result = if outcome.connected {
        PackageResult::Ok
    } else {
        PackageResult::NotConnected
    };
    if let Some(error) = package_error(&skin, result, outcome.skin_result.as_ref(), status.clone())
    {
        return Err(error);
    }
    match outcome.items.get(file.as_str()) {
        Some(ItemOutcome::UpToDate) => Err(ExtError::new(
            "up_to_date",
            upgrader.strings_up_to_date(ExtensionKind::Plugin),
            400,
        )),
        Some(ItemOutcome::Updated { destination_name }) => {
            let updated = plugins.in_folder(&format!("/{destination_name}"));
            let version = updated.first().map_or("", |data| data.version.as_str());
            status.insert(
                "newVersion".to_owned(),
                Value::from(version_text(p, version)),
            );
            Ok(answer_of(
                &status,
                &["plugin", "slug", "pluginName", "oldVersion", "newVersion"],
            ))
        }
        _ => Err(ExtError::new(
            "plugin_update_failed",
            p.helpers.translate("Plugin update failed.", None),
            500,
        )),
    }
}

/// The keys of the Ajax handler's status array a route answers, in that order.
fn answer_of(status: &IndexMap<String, Value>, keys: &[&str]) -> IndexMap<String, Value> {
    keys.iter()
        .map(|key| {
            (
                (*key).to_owned(),
                status.get(*key).cloned().unwrap_or(Value::Null),
            )
        })
        .collect()
}

/// `wp_admin_delete_plugin( $plugin, $credentials )`: `{plugin, slug, pluginName}`.
fn delete_plugin(
    p: &ExtensionPorts,
    file: &str,
    submitted: &Submitted,
) -> Result<IndexMap<String, Value>, ExtError> {
    let t = |text: &str| p.helpers.translate(text, None);
    let file = valid_plugin(p, file)?;
    let plugins = require(&p.plugins, "plugins")?;
    let data = plugins.data(&file);
    if plugins.is_active(&file) {
        return Err(ExtError::new(
            "plugin_active",
            t("You cannot delete a plugin while it is active on the main site."),
            400,
        ));
    }
    if has_active_dependents(p, plugins.as_ref(), &file)? {
        return Err(ExtError::new(
            "plugin_required",
            t("You cannot delete this plugin as other plugins require it."),
            400,
        ));
    }

    let fs = require(&p.filesystem, "filesystem")?;
    let form_post = p.helpers.nonce_url(
        &format!(
            "plugins.php?action=delete-selected&verify-delete=1&checked[]={}",
            file.as_str()
        ),
        "bulk-plugins",
    );
    let resolved = connect(p, fs.as_ref(), submitted, &form_post, PLUGIN_HEADING)?;
    match plugins.delete(std::slice::from_ref(&file), &resolved) {
        DeleteOutcome::Deleted => Ok(IndexMap::from([
            ("plugin".to_owned(), Value::from(file.as_str())),
            ("slug".to_owned(), Value::from(plugin_slug(file.as_str()))),
            ("pluginName".to_owned(), Value::from(data.name.as_str())),
        ])),
        DeleteOutcome::CredentialsNeeded => Err(ask_again(
            p,
            submitted,
            &FormError::Generic,
            PLUGIN_HEADING,
        )?),
        DeleteOutcome::Error(error) => Err(delete_error(
            p,
            fs.as_ref(),
            submitted,
            &error.code,
            &error.message,
        )),
        DeleteOutcome::Failed => Err(ExtError::new(
            "plugin_delete_failed",
            t("Plugin could not be deleted."),
            500,
        )),
    }
}

/// `_wp_admin_plugin_has_active_dependents( $plugin )`: whether an active plugin names the plugin's slug (by the
/// Plugins list's rule, `hello.php` being `hello-dolly`) among the slugs it requires.
fn has_active_dependents(
    p: &ExtensionPorts,
    plugins: &dyn Plugins,
    file: &PluginFile,
) -> Result<bool, ExtError> {
    let installed = plugins.all();
    let slugs = installed_plugin_slugs(&installed);
    let Some(slug) = slugs
        .iter()
        .find(|(_, installed)| **installed == file.as_str())
        .map(|(slug, _)| *slug)
    else {
        return Ok(false);
    };
    for data in &installed {
        if data.requires_plugins.is_empty() {
            continue;
        }
        let active = plugins
            .validate(&data.file)
            .is_ok_and(|dependent| plugins.is_active(&dependent));
        if active
            && required_slugs(p, &data.requires_plugins)?
                .iter()
                .any(|s| s == slug)
        {
            return Ok(true);
        }
    }
    Ok(false)
}

/// `_wp_admin_installed_plugin_slugs()`: each installed plugin's file by its slug (by the Plugins list's rule,
/// `hello.php` being `hello-dolly`); a later plugin with the same slug wins it.
pub(crate) fn installed_plugin_slugs(installed: &[PluginData]) -> IndexMap<&str, &str> {
    let mut slugs: IndexMap<&str, &str> = IndexMap::new();
    for data in installed {
        let slug = if data.file == "hello.php" {
            "hello-dolly"
        } else {
            plugin_slug(&data.file)
        };
        slugs.insert(slug, &data.file);
    }
    slugs
}

/// `_wp_admin_plugin_required_slugs()`: each slug trimmed and filtered through `wp_plugin_dependencies_slug`, kept
/// when it is a string in WordPress.org's slug format; without duplicates, sorted.
pub(crate) fn required_slugs(
    p: &ExtensionPorts,
    requires: &[String],
) -> Result<Vec<String>, ExtError> {
    let mut slugs = Vec::new();
    for slug in requires {
        let filtered = p
            .hooks
            .apply_filters("wp_plugin_dependencies_slug", &[Value::from(slug.trim())])
            .map_err(|failure| failed(p, failure))?;
        if let Value::String(slug) = filtered
            && wporg_slug(&slug)
            && !slugs.contains(&slug)
        {
            slugs.push(slug);
        }
    }
    slugs.sort();
    Ok(slugs)
}

/// `preg_match( '/^[a-z0-9]+(-[a-z0-9]+)*$/mu', $slug )`: a line of `slug` is lowercase words joined by single dashes.
fn wporg_slug(slug: &str) -> bool {
    slug.split('\n').any(|line| {
        !line.is_empty()
            && line.split('-').all(|word| {
                !word.is_empty()
                    && word
                        .chars()
                        .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit())
            })
    })
}

/// The credentials of a delete, resolved (`wp_admin_filesystem_credentials( $credentials, $form_post )`) and
/// connected (`WP_Filesystem()`) before anything is deleted. Missing, or given and failing, they answer
/// `fs_credentials_required` with the retry form; with none needed and failing, `unable_to_connect_to_filesystem`
/// (500), the filesystem's error escaped. Every message loses the request's secrets.
fn connect(
    p: &ExtensionPorts,
    fs: &dyn Filesystem,
    submitted: &Submitted,
    form_post: &str,
    heading_level: u8,
) -> Result<Resolved, ExtError> {
    let h = p.helpers.as_ref();
    let context = FsContext::Path(String::new());
    let resolved = match resolve(p, submitted, form_post, None, &context, false)? {
        Answer::Resolved(resolved) => resolved,
        Answer::Incomplete(_) => {
            return Err(ask_again(p, submitted, &FormError::None, heading_level)?);
        }
    };
    let Err(error) = fs.connect(&resolved, &context, false) else {
        return Ok(resolved);
    };
    let constants = fs.constants();
    let error = error.map(|error| FsError {
        code: error.code,
        message: redact(h, &error.message, submitted, &constants),
    });
    match resolved {
        Resolved::Credentials(_) => {
            let error = error.map_or(FormError::Generic, FormError::Fs);
            Err(ask_again(p, submitted, &error, heading_level)?)
        }
        Resolved::Direct => {
            let message = match error {
                Some(error) => redact(h, &h.esc_html(&error.message), submitted, &constants),
                None => h.translate(UNABLE_TO_CONNECT, None),
            };
            Err(ExtError::new(
                "unable_to_connect_to_filesystem",
                message,
                500,
            ))
        }
    }
}

/// `_wp_admin_credentials_required( _wp_admin_filesystem_credentials_retry_form( $credentials, $resolved ) )`.
fn ask_again(
    p: &ExtensionPorts,
    submitted: &Submitted,
    error: &FormError,
    heading_level: u8,
) -> Result<ExtError, ExtError> {
    let form = route_form(p, submitted, error, "", false, heading_level)?;
    Ok(credentials_required(p, form))
}

/// A delete's `WP_Error`: its code and its message without the request's secrets, 500.
fn delete_error(
    p: &ExtensionPorts,
    fs: &dyn Filesystem,
    submitted: &Submitted,
    code: &str,
    message: &str,
) -> ExtError {
    let message = redact(p.helpers.as_ref(), message, submitted, &fs.constants());
    ExtError::new(code, message, 500)
}

/// `wp_admin_update_theme( $stylesheet, $credentials )`: `{slug, themeName, oldVersion, newVersion}`, the versions
/// as the theme's headers give them.
fn update_theme(
    p: &ExtensionPorts,
    stylesheet: &str,
    submitted: &Submitted,
) -> Result<IndexMap<String, Value>, ExtError> {
    let theme = check_theme(p, stylesheet)?;
    let themes = require(&p.themes, "themes")?;
    let checks = require(&p.update_checks, "updates")?;
    let upgrader = require(&p.upgrader, "upgrader")?;
    let stylesheet = theme.stylesheet.clone();
    let mut status = IndexMap::from([
        ("update".to_owned(), Value::from("theme")),
        ("slug".to_owned(), Value::from(stylesheet.as_str())),
        ("oldVersion".to_owned(), Value::from(theme.version.as_str())),
        ("newVersion".to_owned(), Value::from("")),
    ]);

    if checks.theme_updates().is_none() {
        checks.check_themes();
    }
    let skin = RestUpgraderSkin::new(p, submitted.clone(), "", "", false, None, THEME_HEADING);
    let outcome = upgrader.upgrade_themes(std::slice::from_ref(&stylesheet), &skin);
    // The Ajax handler's order: the skin's errors first.
    if let Some(error) = package_error(
        &skin,
        PackageResult::Ok,
        outcome.skin_result.as_ref(),
        status.clone(),
    ) {
        return Err(error);
    }
    match (outcome.connected, outcome.items.get(&stylesheet)) {
        (true, Some(ItemOutcome::UpToDate)) => Err(ExtError::new(
            "up_to_date",
            upgrader.strings_up_to_date(ExtensionKind::Theme),
            400,
        )),
        (true, Some(ItemOutcome::Updated { .. })) => {
            let updated = themes.get(&stylesheet);
            let version = updated.as_ref().map_or("", |theme| theme.version.as_str());
            status.insert("newVersion".to_owned(), Value::from(version));
            let name = updated.as_ref().map_or("", |theme| theme.name.as_str());
            status.insert("themeName".to_owned(), Value::from(name));
            Ok(answer_of(
                &status,
                &["slug", "themeName", "oldVersion", "newVersion"],
            ))
        }
        (false, _) => Err(package_error(
            &skin,
            PackageResult::NotConnected,
            outcome.skin_result.as_ref(),
            status,
        )
        .unwrap_or_else(|| {
            ExtError::new(
                "unable_to_connect_to_filesystem",
                p.helpers.translate(UNABLE_TO_CONNECT, None),
                500,
            )
        })),
        _ => Err(ExtError::new(
            "theme_update_failed",
            p.helpers.translate("Theme update failed.", None),
            500,
        )),
    }
}

/// `wp_admin_delete_theme( $stylesheet, $credentials )`: `{slug, themeName}`.
fn delete_theme(
    p: &ExtensionPorts,
    stylesheet: &str,
    submitted: &Submitted,
) -> Result<IndexMap<String, Value>, ExtError> {
    let t = |text: &str| p.helpers.translate(text, None);
    let theme = check_theme(p, stylesheet)?;
    let themes = require(&p.themes, "themes")?;
    let stylesheet = theme.stylesheet.as_str();
    let active = themes.stylesheet();
    if active == stylesheet {
        return Err(ExtError::new(
            "theme_delete_active",
            t("You cannot delete a theme while it is active on the main site."),
            400,
        ));
    }
    // wp_admin_theme_delete_refusal(): the active theme's `Template` header.
    if themes
        .get(&active)
        .and_then(|active| active.parent)
        .as_deref()
        == Some(stylesheet)
    {
        return Err(ExtError::new(
            "theme_delete_active_parent",
            t("You cannot delete a theme while it has an active child theme."),
            400,
        ));
    }

    let fs = require(&p.filesystem, "filesystem")?;
    let form_post = p.helpers.nonce_url(
        &format!(
            "themes.php?action=delete&stylesheet={}",
            urlencode(stylesheet)
        ),
        &format!("delete-theme_{stylesheet}"),
    );
    let resolved = connect(p, fs.as_ref(), submitted, &form_post, THEME_HEADING)?;
    match themes.delete(stylesheet, &resolved) {
        ThemeDeleteOutcome::Deleted => Ok(IndexMap::from([
            ("slug".to_owned(), Value::from(stylesheet)),
            ("themeName".to_owned(), Value::from(theme.name.as_str())),
        ])),
        ThemeDeleteOutcome::CredentialsNeeded => {
            Err(ask_again(p, submitted, &FormError::Generic, THEME_HEADING)?)
        }
        ThemeDeleteOutcome::Error(error) => Err(delete_error(
            p,
            fs.as_ref(),
            submitted,
            &error.code,
            &error.message,
        )),
        ThemeDeleteOutcome::Failed => Err(ExtError::new(
            "theme_delete_failed",
            t("Theme could not be deleted."),
            500,
        )),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn slugs_follow_wordpress_org() {
        assert!(wporg_slug("hello-dolly"));
        assert!(wporg_slug("a1"));
        assert!(!wporg_slug("Hello"));
        assert!(!wporg_slug("-hello"));
        assert!(!wporg_slug("hello--dolly"));
        assert!(!wporg_slug("hello-"));
        assert!(!wporg_slug(""));
        // `/m`: a line of it is enough.
        assert!(wporg_slug("Bad!\nhello"));
    }

    #[test]
    fn a_plugin_slug_is_its_folder_or_its_file() {
        assert_eq!(plugin_slug("akismet/akismet.php"), "akismet");
        assert_eq!(plugin_slug("hello.php"), "hello");
    }
}
