//! The actions shown after an uploaded package is installed: the links `Plugin_Installer_Skin::after()` and
//! `Theme_Installer_Skin::after()` print (`_wp_admin_plugin_install_actions()`, `_wp_admin_theme_install_actions()`,
//! `AD/package-uploads.php:383,996`), as data (`_wp_admin_plugin_install_action_data()`,
//! `_wp_admin_theme_install_action_data()`, `:654,1115`), and their filtered markup when a plugin filters them
//! (`wp_admin_install_uploaded_plugin()`, `_wp_admin_uploaded_theme_actions()`, `:552,1288`).
//!
//! Drift: the installed theme reaches `install_theme_complete_actions` as its stylesheet (a `WP_Theme` cannot travel
//! as an operation value).

use indexmap::IndexMap;
use speedyspec_admin::redirect_target;
use speedyspec_operation_contracts::Value;
use speedyspec_wp_themes_contracts::ThemeData;

use super::comparison::{hook_error, implode};
use crate::builders::{add_query_arg, as_map, display_name};
use crate::credentials::value_of;
use crate::value::urlencode;
use crate::{ExtError, ExtensionHelpers, ExtensionPorts, checked};

/// The callbacks `Theme_Upgrader` adds to `install_theme_complete_actions` itself while it installs a child theme's
/// parent: they do not make the actions "filtered" (`_wp_admin_theme_actions_filtered()`).
const THEME_UPGRADER_CALLBACKS: &[(&str, i64)] = &[
    ("__return_false", 999),
    ("Theme_Upgrader::hide_activate_preview_actions", 10),
];

/// An uploaded plugin's complete actions (`wp_admin_install_uploaded_plugin()`, `:549-561`): the links of
/// `_wp_admin_plugin_install_actions( $file, $result, 'plugins', 'upload' )`, filtered by
/// `install_plugin_complete_actions` (`$links, array(), $file`) only when it has callbacks, and then also given as
/// markup (joined with a space, `""` when none is left); the data keeps the core links still there, in order.
///
/// `file` is the installed plugin file (`Plugin_Upgrader::plugin_info()`, empty when none); `failed`, that the
/// install did not succeed. A callback that throws or dies ends it with its error ([`hook_error`]), as it propagates
/// in the reference; so does a helper that failed. Without the `plugins` area the plugin is taken as inactive.
pub fn plugin_install_actions(
    p: &ExtensionPorts,
    file: &str,
    failed: bool,
) -> Result<(Vec<Value>, Option<String>), ExtError> {
    let h = p.helpers.as_ref();
    let mut links = plugin_links(p, file, failed);
    let mut html = None;
    if h.has_filter("install_plugin_complete_actions") {
        let filtered = p
            .hooks
            .apply_filters(
                "install_plugin_complete_actions",
                &[
                    Value::Map(links.clone()),
                    Value::List(Vec::new()),
                    Value::from(file),
                ],
            )
            .map_err(|failure| hook_error(p, failure))?;
        links = as_map(filtered);
        html = Some(implode(" ", Value::Map(links.clone())));
    }
    checked(p, Ok((plugin_action_data(h, links.keys(), file), html)))
}

/// `_wp_admin_plugin_install_actions( $file, $result, 'plugins', 'upload' )`.
fn plugin_links(p: &ExtensionPorts, file: &str, failed: bool) -> IndexMap<String, Value> {
    let h = p.helpers.as_ref();
    let t = |text: &str| h.translate(text, None);
    let activate = |extra: &str| {
        h.nonce_url(
            &format!(
                "plugins.php?action=activate{extra}&amp;plugin={}",
                urlencode(file)
            ),
            &format!("activate-plugin_{file}"),
        )
    };
    let mut links = IndexMap::new();
    links.insert(
        "activate_plugin".to_owned(),
        Value::from(format!(
            "<a class=\"button button-primary\" href=\"{}\" target=\"_parent\">{}</a>",
            activate(""),
            t("Activate Plugin")
        )),
    );
    if p.multisite && can(p, "manage_network_plugins", &[]) {
        links.insert(
            "network_activate".to_owned(),
            Value::from(format!(
                "<a class=\"button button-primary\" href=\"{}\" target=\"_parent\">{}</a>",
                activate("&amp;networkwide=1"),
                h.translate("Network Activate", Some("plugin"))
            )),
        );
        links.shift_remove("activate_plugin");
    }
    links.insert(
        "plugins_page".to_owned(),
        Value::from(format!(
            "<a href=\"{}\">{}</a>",
            h.admin_url_to("plugin-install.php"),
            t("Go to Plugin Installer")
        )),
    );
    if failed {
        links.shift_remove("activate_plugin");
        links.shift_remove("network_activate");
    } else if !can(p, "activate_plugin", &[Value::from(file)]) || is_active(p, file) {
        links.shift_remove("activate_plugin");
    }
    links
}

/// `is_plugin_active( $file )`; false without the `plugins` area, and for a file `validate_plugin()` refuses (no such
/// file is in the active plugins).
fn is_active(p: &ExtensionPorts, file: &str) -> bool {
    p.plugins.as_ref().is_some_and(|plugins| {
        plugins
            .validate(file)
            .is_ok_and(|file| plugins.is_active(&file))
    })
}

/// `_wp_admin_plugin_install_action_data( $keys, $file )`.
fn plugin_action_data<'a>(
    h: &dyn ExtensionHelpers,
    keys: impl Iterator<Item = &'a String>,
    file: &str,
) -> Vec<Value> {
    keys.filter_map(|key| match key.as_str() {
        "activate_plugin" => Some(action(
            key,
            h.translate("Activate Plugin", None),
            Value::Null,
            request("plugins/activate", "plugin", file),
        )),
        "network_activate" => Some(action(
            key,
            h.translate("Network Activate", Some("plugin")),
            Value::from(h.nonce_url(
                &h.network_admin_url_to(&format!(
                    "plugins.php?action=activate&networkwide=1&plugin={}",
                    urlencode(file)
                )),
                &format!("activate-plugin_{file}"),
            )),
            Value::Null,
        )),
        "plugins_page" => Some(action(
            key,
            h.translate("Go to Plugin Installer", None),
            Value::from("plugin-install.php"),
            Value::Null,
        )),
        _ => None,
    })
    .collect()
}

/// An uploaded theme's complete actions (`_wp_admin_uploaded_theme_actions()` past its checks): the links of
/// `_wp_admin_theme_install_actions( $theme, $stylesheet, $result, 'upload' )` filtered by
/// `install_theme_complete_actions` (`$links, $api, $stylesheet, $theme`), which fires always; the markup (joined
/// with ` | `, `""` when none is left) only when the filter has a callback other than `Theme_Upgrader`'s own; the
/// data keeps the core links still there, in order.
///
/// `failed`: the install did not succeed. `api`: the skin's WordPress.org data (`null` for an upload). A callback
/// that throws or dies ends it with its error ([`hook_error`]), as it propagates in the reference; so does a helper
/// that failed.
pub fn theme_install_actions(
    p: &ExtensionPorts,
    theme: &ThemeData,
    failed: bool,
    api: Option<&Value>,
) -> Result<(Vec<Value>, Option<String>), ExtError> {
    let h = p.helpers.as_ref();
    let stylesheet = theme.stylesheet.as_str();
    let links = theme_links(p, theme, failed);
    let filtered = p
        .hooks
        .apply_filters(
            "install_theme_complete_actions",
            &[
                Value::Map(links.clone()),
                api.cloned().unwrap_or(Value::Null),
                Value::from(stylesheet),
                Value::from(stylesheet),
            ],
        )
        .map_err(|failure| hook_error(p, failure))?;
    let filtered = as_map(filtered);
    let html = h
        .has_callbacks_except("install_theme_complete_actions", THEME_UPGRADER_CALLBACKS)
        .then(|| implode(" | ", Value::Map(filtered.clone())));
    checked(p, Ok((theme_action_data(h, filtered.keys(), theme), html)))
}

/// `_wp_admin_theme_install_actions( $theme, $stylesheet, $result, 'upload' )` (never in the network admin, R11).
fn theme_links(p: &ExtensionPorts, theme: &ThemeData, failed: bool) -> IndexMap<String, Value> {
    let h = p.helpers.as_ref();
    let t = |text: &str| h.translate(text, None);
    let stylesheet = theme.stylesheet.as_str();
    let name = display_name(h, theme);
    let activate_link = add_query_arg(
        &add_query_arg(
            &add_query_arg(&h.admin_url_to("themes.php"), "action", "activate"),
            "template",
            &urlencode(&theme.template),
        ),
        "stylesheet",
        &urlencode(stylesheet),
    );
    let activate_link = h.nonce_url(&activate_link, &format!("switch-theme_{stylesheet}"));

    let mut links = IndexMap::new();
    if can(p, "edit_theme_options", &[]) && (theme.is_block_theme || can(p, "customize", &[])) {
        links.insert(
            "preview".to_owned(),
            Value::from(format!(
                "<a href=\"{}\" class=\"hide-if-no-customize load-customize\"><span aria-hidden=\"true\">{}</span><span class=\"screen-reader-text\">{}</span></a>",
                h.esc_url(&preview_url(h, theme)),
                t("Live Preview"),
                t("Live Preview &#8220;%s&#8221;").replacen("%s", &name, 1)
            )),
        );
    }
    links.insert(
        "activate".to_owned(),
        Value::from(format!(
            "<a href=\"{}\" class=\"activatelink\"><span aria-hidden=\"true\">{}</span><span class=\"screen-reader-text\">{}</span></a>",
            h.esc_url(&activate_link),
            h.translate("Activate", Some("theme")),
            h.translate("Activate &#8220;%s&#8221;", Some("theme"))
                .replacen("%s", &name, 1)
        )),
    );
    if can(p, "switch_themes", &[]) || can(p, "edit_theme_options", &[]) {
        links.insert(
            "themes_page".to_owned(),
            Value::from(format!(
                "<a href=\"{}\" target=\"_parent\">{}</a>",
                h.admin_url_to("themes.php"),
                t("Go to Themes page")
            )),
        );
    }
    if failed || !can(p, "switch_themes", &[]) {
        links.shift_remove("activate");
        links.shift_remove("preview");
    } else if active_template(p) == stylesheet {
        links.shift_remove("activate");
    }
    links
}

/// `get_option( 'template' )`, when it is a string.
fn active_template(p: &ExtensionPorts) -> String {
    match p.options.get_option("template", None).map(|v| value_of(&v)) {
        Ok(Value::String(template)) => template,
        _ => String::new(),
    }
}

/// `_wp_admin_theme_preview_url( $theme, $stylesheet, 'upload' )`: the Site Editor's preview for a block theme, else
/// the Customizer, each returning to Themes.
fn preview_url(h: &dyn ExtensionHelpers, theme: &ThemeData) -> String {
    let back = urlencode(&h.admin_url_to("themes.php"));
    let stylesheet = urlencode(&theme.stylesheet);
    let (base, key) = if theme.is_block_theme {
        ("site-editor.php", "wp_theme_preview")
    } else {
        ("customize.php", "theme")
    };
    add_query_arg(
        &add_query_arg(&h.admin_url_to(base), key, &stylesheet),
        "return",
        &back,
    )
}

/// `_wp_admin_theme_install_action_data( $keys, $theme, $stylesheet )`.
fn theme_action_data<'a>(
    h: &dyn ExtensionHelpers,
    keys: impl Iterator<Item = &'a String>,
    theme: &ThemeData,
) -> Vec<Value> {
    keys.filter_map(|key| match key.as_str() {
        "preview" => {
            let target = redirect_target(&preview_url(h, theme), &h.admin_url(), h);
            let path = target
                .redirect
                .or(target.location)
                .map_or(Value::Null, Value::from);
            Some(action(
                key,
                h.translate("Live Preview", None),
                path,
                Value::Null,
            ))
        }
        "activate" => Some(action(
            key,
            h.translate("Activate", Some("theme")),
            Value::Null,
            request("themes/activate", "stylesheet", &theme.stylesheet),
        )),
        "themes_page" => Some(action(
            key,
            h.translate("Go to Themes page", None),
            Value::from("themes.php"),
            Value::Null,
        )),
        _ => None,
    })
    .collect()
}

/// `{ key, label, path, request }`.
fn action(key: &str, label: String, path: Value, request: Value) -> Value {
    Value::map([
        ("key", Value::from(key)),
        ("label", Value::from(label)),
        ("path", path),
        ("request", request),
    ])
}

/// `{ method: 'POST', route, body: { field: value } }`.
fn request(route: &str, field: &str, value: &str) -> Value {
    Value::map([
        ("method", Value::from("POST")),
        ("route", Value::from(route)),
        ("body", Value::map([(field, Value::from(value))])),
    ])
}

/// `current_user_can( $cap, ...$args )`.
fn can(p: &ExtensionPorts, cap: &str, args: &[Value]) -> bool {
    let user = Some(p.helpers.current_user()).filter(|user| *user > 0);
    p.identity.can(user, cap, args)
}
