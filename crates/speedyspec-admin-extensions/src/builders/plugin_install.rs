//! Add Plugins' card and its part of a plugin route's answer (`wp-includes/admin/plugin-install-page.php`), with the
//! classic decisions behind them that `wp-includes/admin/plugin-install.php` keeps: the install status
//! (`install_plugin_install_status()`) and the action button (`wp_get_plugin_action_button()`).
//!
//! [`plugin_install_card`] is the card of one plugin of the Plugin Installation API; the `plugin-install` builder
//! ([`plugin_install_part`]) and Add Plugins' page data both build on it. The plugin information dialog reads the
//! same button, stars and addresses ([`install_button`], [`star_rating`], [`http_url`]).

use std::cmp::Ordering;
use std::collections::BTreeMap;

use indexmap::IndexMap;
use speedyspec_operation_contracts::Value;
use speedyspec_php_serialize::{PhpKey, PhpValue};

use super::{INLINE_MARKUP, as_map, list_table_text, plugin_incompatible};
use crate::routes::packages::plugin_slug;
use crate::value::{float_of, int_value, is_empty, scalar_string, version_compare};
use crate::{ExtError, ExtensionHelpers, ExtensionPorts, KsesList, checked, failed, php_value};

/// The tags `WP_Plugin_Install_List_Table::display_rows()` keeps in a card's texts.
const CARD_MARKUP: KsesList<'static> = KsesList::Tags(&[
    ("a", &["href", "title", "target"]),
    ("abbr", &["title"]),
    ("acronym", &["title"]),
    ("code", &[]),
    ("pre", &[]),
    ("em", &[]),
    ("strong", &[]),
    ("ul", &[]),
    ("ol", &[]),
    ("li", &[]),
    ("p", &[]),
    ("br", &[]),
]);

/// The `plugin-install` builder (`_wp_admin_plugin_install_answer( $plugin_file, $query )`): the fresh card of the
/// plugin's slug from `plugins_api( 'plugin_information' )`, after the plugins cache is cleaned (the plugins as the
/// write left them). The query is not used: a card is the same on every tab.
///
/// `{card}`, `card` `null` when the API does not know the plugin. With the `extension-directory` area unbound,
/// `{card: null, unavailable: ["extension-directory"]}`; a card read without `plugins` (no button) or `updates` (no
/// update check) lists those in `unavailable`.
pub fn plugin_install_part(
    p: &ExtensionPorts,
    file: &str,
    _query: &BTreeMap<String, String>,
) -> Result<IndexMap<String, Value>, ExtError> {
    let Some(directory) = p.directory.as_ref() else {
        return Ok(IndexMap::from([
            ("card".to_owned(), Value::Null),
            (
                "unavailable".to_owned(),
                Value::List(vec![Value::from("extension-directory")]),
            ),
        ]));
    };
    if let Some(plugins) = p.plugins.as_ref() {
        plugins.clean_cache(false);
    }
    let fields = php_fields(&[
        ("sections", false),
        ("short_description", true),
        ("icons", true),
        ("active_installs", true),
    ]);
    let card = match directory.plugin_information(plugin_slug(file), &fields) {
        Ok(api @ (PhpValue::Array(_) | PhpValue::Object { .. })) => {
            plugin_install_card(p, &Value::Map(as_map(php_value(&api))), &IndexMap::new())?
        }
        _ => Value::Null,
    };
    let mut part = IndexMap::from([("card".to_owned(), card)]);
    let unavailable = card_unavailable(p);
    if !unavailable.is_empty() {
        part.insert(
            "unavailable".to_owned(),
            Value::List(unavailable.into_iter().map(Value::from).collect()),
        );
    }
    checked(p, Ok(part))
}

/// The areas a card reads without: `plugins` (the button) and `updates` (the update check).
pub(crate) fn card_unavailable(p: &ExtensionPorts) -> Vec<&'static str> {
    let mut unavailable = Vec::new();
    if p.plugins.is_none() {
        unavailable.push("plugins");
    }
    if p.update_checks.is_none() {
        unavailable.push("updates");
    }
    unavailable
}

/// `plugins_api()`'s `fields`: each field asked for or not.
pub(crate) fn php_fields(fields: &[(&str, bool)]) -> PhpValue {
    PhpValue::Array(
        fields
            .iter()
            .map(|(name, on)| (PhpKey::Str(name.as_bytes().to_vec()), PhpValue::Bool(*on)))
            .collect(),
    )
}

/// `wp_admin_plugin_install_card( $plugin, $groups )`: one card of Add Plugins as data, the decisions
/// `WP_Plugin_Install_List_Table::display_rows()` makes for a plugin of the Plugin Installation API (`plugin`, the
/// API's item as a map; `groups`, the API's group names by group).
///
/// It fires `plugin_install_description` and, only when it has callbacks, `plugin_install_action_links` (a failing
/// callback of the latter leaves the links as they were). Without the `plugins` area the card has no button.
pub fn plugin_install_card(
    p: &ExtensionPorts,
    plugin: &Value,
    groups: &IndexMap<String, String>,
) -> Result<Value, ExtError> {
    let h = p.helpers.as_ref();
    let t = |text: &str, context: Option<&str>| h.translate(text, context);
    let slug = text(plugin, "slug");
    let title = h.kses(&text(plugin, "name"), &CARD_MARKUP);
    let description = h.strip_tags(&text(plugin, "short_description"));
    let description = p
        .hooks
        .apply_filters(
            "plugin_install_description",
            &[Value::from(description), plugin.clone()],
        )
        .map_err(|failure| failed(p, failure))?;
    let version = h.kses(&text(plugin, "version"), &CARD_MARKUP);
    let name = h.strip_tags(&format!("{title} {version}"));
    let author = h.kses(&text(plugin, "author"), &CARD_MARKUP);

    let compatible_php = h.php_version_compatible(&text(plugin, "requires_php"));
    let compatible_wp = h.wp_version_compatible(&text(plugin, "requires"));
    let tested_wp = tested(h, plugin);

    let button = action_button(p, &name, plugin, compatible_php, compatible_wp);
    let details_link = h.admin_url_to(&format!(
        "plugin-install.php?tab=plugin-information&amp;plugin={slug}&amp;TB_iframe=true&amp;width=600&amp;height=550"
    ));
    let details_html = format!(
        r#"<a href="{}" class="thickbox open-plugin-details-modal" aria-label="{}" data-title="{}">{}</a>"#,
        h.esc_url(&details_link),
        h.esc_attr(&t("More information about %s", None).replacen("%s", &name, 1)),
        h.esc_attr(&name),
        t("More Details", None),
    );

    let (button_html, details_html) =
        (Value::from(button.html.as_str()), Value::from(details_html));
    let mut links = vec![button_html.clone(), details_html.clone()];
    let mut extras = Vec::new();
    if h.has_filter("plugin_install_action_links") {
        // `_wp_admin_capture_value()`: a failing callback leaves the links as they were.
        let filtered = p
            .hooks
            .apply_filters(
                "plugin_install_action_links",
                &[Value::List(links.clone()), plugin.clone()],
            )
            .unwrap_or_else(|_| Value::List(links.clone()));
        links = as_map(filtered).into_values().collect();
        for link in &links {
            if *link != button_html && *link != details_html {
                extras.push(format!("<li>{}</li>", php_string(link)));
            }
        }
    }

    let icons = plugin.get("icons").cloned().unwrap_or(Value::Null);
    let icon = ["svg", "2x", "1x"]
        .iter()
        .find_map(|size| icons.get(size).filter(|icon| !is_empty(icon)))
        .or_else(|| icons.get("default"))
        .map(php_string)
        .unwrap_or_default();

    let installs = plugin
        .get("active_installs")
        .cloned()
        .unwrap_or(Value::Int(0));
    let installs_text = if php_number(&installs) >= 1_000_000.0 {
        let millions = (php_number(&installs) / 1_000_000.0).floor();
        h.translate_plural(
            "%s+ Million",
            "%s+ Million",
            millions as i64,
            Some("Active plugin installations"),
        )
        .replacen("%s", &h.number_format_i18n(millions), 1)
    } else if installs == Value::Int(0) {
        t("Less Than 10", Some("Active plugin installations"))
    } else {
        format!("{}+", h.number_format_i18n(php_number(&installs)))
    };

    let (status, compatibility_text) = if !tested_wp {
        (
            "untested",
            t("Untested with your version of WordPress", None),
        )
    } else if !compatible_wp {
        (
            "incompatible",
            t(
                "<strong>Incompatible</strong> with your version of WordPress",
                None,
            ),
        )
    } else {
        (
            "compatible",
            t(
                "<strong>Compatible</strong> with your version of WordPress",
                None,
            ),
        )
    };

    let group = plugin
        .get("group")
        .filter(|g| **g != Value::Null)
        .map(|group| {
            let group = php_string(group);
            let group = groups.get(&group).cloned().unwrap_or(group);
            match group.as_str() {
                "Performance" | "Social" | "Tools" => {
                    t(&group, Some("Plugin installer group title"))
                }
                _ => group,
            }
        });

    let num_ratings = plugin.get("num_ratings").map_or(0, int_value);
    let mut rating = star_rating(
        h,
        plugin.get("rating").unwrap_or(&Value::Int(0)),
        num_ratings,
    );
    rating.insert("count".into(), Value::Int(num_ratings));
    rating.insert(
        "countText".into(),
        Value::from(h.number_format_i18n(num_ratings as f64)),
    );
    let last_updated = h.strtotime(&text(plugin, "last_updated"));

    let card = Value::map([
        ("slug", Value::from(slug.as_str())),
        ("name", Value::from(list_table_text(h, &title))),
        ("icon", http_url(h, &icon)),
        (
            "description",
            Value::from(h.html_entity_decode(&h.strip_tags(&php_string(&description)))),
        ),
        (
            "author",
            Value::from(if author.is_empty() {
                String::new()
            } else {
                inline_markup(h, &t("By %s", None).replacen("%s", &author, 1))
            }),
        ),
        ("rating", Value::Map(rating)),
        (
            "activeInstalls",
            Value::from(t("%s Active Installations", None).replacen("%s", &installs_text, 1)),
        ),
        (
            "lastUpdated",
            Value::from(t("%s ago", None).replacen("%s", &h.human_time_diff(last_updated), 1)),
        ),
        (
            "compatibility",
            Value::map([
                ("wordpress", Value::Bool(compatible_wp)),
                ("php", Value::Bool(compatible_php)),
                ("tested", Value::Bool(tested_wp)),
                ("status", Value::from(status)),
                ("text", Value::from(inline_markup(h, &compatibility_text))),
                (
                    "notice",
                    plugin_incompatible(p, compatible_php, compatible_wp)
                        .map_or(Value::Null, Value::from),
                ),
            ]),
        ),
        (
            "button",
            if links.contains(&button_html) {
                install_button(h, &button, compatible_php && compatible_wp)
            } else {
                Value::Null
            },
        ),
        ("detailsAction", Value::Bool(links.contains(&details_html))),
        ("dependencies", card_dependencies(p, plugin)),
        ("detailsSlug", Value::from(slug.as_str())),
        ("group", group.map_or(Value::Null, Value::from)),
        (
            "actionsHtml",
            if extras.is_empty() {
                Value::Null
            } else {
                Value::from(extras.concat())
            },
        ),
    ]);
    Ok(card)
}

/// `_wp_admin_plugin_install_card_dependencies( $plugin )`: the plugins a card's plugin requires, named from
/// `WP_Plugin_Dependencies`' data, else `plugins_api()`, else by slug; `null` without any.
fn card_dependencies(p: &ExtensionPorts, plugin: &Value) -> Value {
    let requires: Vec<String> = match plugin.get("requires_plugins") {
        Some(requires) if !is_empty(requires) => {
            as_map(requires.clone()).values().map(php_string).collect()
        }
        _ => return Value::Null,
    };
    let h = p.helpers.as_ref();
    let filled = |s: &str| !s.is_empty() && s != "0";
    let names = requires
        .iter()
        .map(|dependency| {
            if let Some((name, slug, version)) = h.plugin_dependency(dependency)
                && filled(&name)
                && filled(&slug)
                && filled(&version)
            {
                return Value::map([
                    ("name", Value::from(name)),
                    ("detailsSlug", Value::from(slug)),
                ]);
            }
            let api = p.directory.as_ref().and_then(|directory| {
                directory
                    .plugin_information(dependency, &PhpValue::Array(Vec::new()))
                    .ok()
            });
            if let Some(api) = api.map(|api| php_value(&api))
                && api.get("name").is_some_and(|name| !is_empty(name))
            {
                return Value::map([
                    ("name", Value::from(text(&api, "name"))),
                    ("detailsSlug", Value::from(text(&api, "slug"))),
                ]);
            }
            Value::map([
                ("name", Value::from(dependency.as_str())),
                ("detailsSlug", Value::Null),
            ])
        })
        .collect();
    Value::map([
        (
            "text",
            Value::from(h.translate("Additional plugins are required", None)),
        ),
        ("names", Value::List(names)),
    ])
}

/// What `install_plugin_install_status( $api )` gives: `install`, `update_available`, `latest_installed` or
/// `newer_installed`, the classic action's address (`None` for `false`), and the installed plugin file.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct InstallStatus {
    pub status: &'static str,
    pub url: Option<String>,
    pub file: Option<String>,
}

/// `install_plugin_install_status( $api )`: an update the `update_plugins` transient holds for the slug, else the
/// plugins in the slug's folder against the API's version. When the API's version is newer than the installed one,
/// the update check is out of date: the transient is deleted, the plugins are checked again, and the status is read
/// once more. Without the `updates` area there is no transient and no second check; without `plugins`, nothing is
/// installed. `$_GET['from']` is not read: a REST request has no classic screen to come back to.
pub(crate) fn install_status(p: &ExtensionPorts, api: &Value, looped: bool) -> InstallStatus {
    let h = p.helpers.as_ref();
    let user = Some(h.current_user()).filter(|user| *user > 0);
    let can = |cap: &str| p.identity.can(user, cap, &[]);
    let slug = api.get("slug").cloned().unwrap_or(Value::Null);
    let slug_text = php_string(&slug);
    let install_url = || {
        can("install_plugins").then(|| {
            h.nonce_url(
                &h.admin_url_to(&format!(
                    "update.php?action=install-plugin&plugin={slug_text}"
                )),
                &format!("install-plugin_{slug_text}"),
            )
        })
    };

    let updates = p
        .update_checks
        .as_ref()
        .and_then(|checks| checks.plugin_updates())
        .map(|updates| php_value(&updates));
    if let Some(response) = updates.as_ref().and_then(|updates| updates.get("response")) {
        for (file, update) in as_map(response.clone()) {
            if update.get("slug").is_some_and(|s| *s == slug) {
                let url = can("update_plugins").then(|| {
                    h.nonce_url(
                        &h.admin_url_to(&format!("update.php?action=upgrade-plugin&plugin={file}")),
                        &format!("upgrade-plugin_{file}"),
                    )
                });
                return InstallStatus {
                    status: "update_available",
                    url,
                    file: Some(file),
                };
            }
        }
    }

    let installed = p
        .plugins
        .as_ref()
        .map(|plugins| plugins.in_folder(&format!("/{slug_text}")))
        .unwrap_or_default();
    let Some(first) = installed.first() else {
        return InstallStatus {
            status: "install",
            url: install_url(),
            file: None,
        };
    };
    // Use the first plugin regardless of the name.
    let key = first
        .file
        .strip_prefix(&format!("{slug_text}/"))
        .unwrap_or(&first.file);
    let file = format!("{slug_text}/{key}");
    let latest = text(api, "version");
    match version_compare(&latest, &first.version) {
        Ordering::Equal => InstallStatus {
            status: "latest_installed",
            url: None,
            file: Some(file),
        },
        Ordering::Less => InstallStatus {
            status: "newer_installed",
            url: None,
            file: Some(file),
        },
        Ordering::Greater => match p.update_checks.as_ref() {
            Some(checks) if !looped => {
                checks.forget_plugin_updates();
                checks.check_plugins();
                install_status(p, api, true)
            }
            _ => InstallStatus {
                status: "install",
                url: None,
                file: Some(file),
            },
        },
    }
}

/// `wp_get_plugin_action_button()`'s button: its markup and what `_wp_admin_plugin_install_button()` reads back
/// from it (its classes, whether it is disabled, and its `aria-label`, `data-plugin` and `data-slug` as the tag
/// processor decodes them).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct ActionButton {
    pub html: String,
    pub classes: Vec<&'static str>,
    pub disabled: bool,
    pub aria: Option<String>,
    pub file: Option<String>,
    pub slug: Option<String>,
}

/// `wp_get_plugin_action_button( $name, $data, $compatible_php, $compatible_wp )`: Install, Update, Activate, or a
/// disabled button saying why not; no button without `install_plugins` or `update_plugins`, or without the `plugins`
/// area.
pub(crate) fn action_button(
    p: &ExtensionPorts,
    name: &str,
    data: &Value,
    compatible_php: bool,
    compatible_wp: bool,
) -> ActionButton {
    let Some(plugins) = p.plugins.as_ref() else {
        return ActionButton::default();
    };
    let h = p.helpers.as_ref();
    let user = Some(h.current_user()).filter(|user| *user > 0);
    let can = |cap: &str, args: &[Value]| p.identity.can(user, cap, args);
    let status = install_status(p, data, false);
    let requires: Vec<String> = data
        .get("requires_plugins")
        .map(|r| as_map(r.clone()).values().map(php_string).collect())
        .unwrap_or_default();

    // Determine the status of plugin dependencies.
    let installed: Vec<String> = plugins.all().into_iter().map(|data| data.file).collect();
    let active: Vec<String> = p
        .options
        .get_option("active_plugins", None)
        .map(|value| {
            as_map(crate::credentials::value_of(&value))
                .values()
                .map(php_string)
                .collect()
        })
        .unwrap_or_default();
    let in_folder = |files: &[String], dependency: &str| {
        files
            .iter()
            .filter(|file| file.contains('/') && file.split('/').next() == Some(dependency))
            .count()
    };
    let installed_count: usize = requires.iter().map(|d| in_folder(&installed, d)).sum();
    let active_count: usize = requires.iter().map(|d| in_folder(&active, d)).sum();
    let all_installed = installed_count == requires.len();
    let all_active = active_count == requires.len();

    if !can("install_plugins", &[]) && !can("update_plugins", &[]) {
        return ActionButton::default();
    }
    let slug = text(data, "slug");
    let disabled = |classes: Vec<&'static str>, label: String| ActionButton {
        html: format!(
            r#"<button type="button" class="{}" disabled="disabled">{label}</button>"#,
            classes.join(" ")
        ),
        classes,
        disabled: true,
        ..ActionButton::default()
    };
    let t = |text: &str| h.translate(text, Some("plugin"));
    let file = status.file.clone().unwrap_or_default();
    match status.status {
        "install" => match status.url {
            None => ActionButton::default(),
            Some(url)
                if compatible_php
                    && compatible_wp
                    && all_installed
                    && data.get("download_link").is_some_and(|l| !is_empty(l)) =>
            {
                let aria = t("Install %s now").replacen("%s", name, 1);
                ActionButton {
                    html: format!(
                        r#"<a class="install-now button button-compact" data-slug="{}" href="{}" aria-label="{}" data-name="{}" role="button">{}</a>"#,
                        h.esc_attr(&slug),
                        h.esc_url(&url),
                        h.esc_attr(&aria),
                        h.esc_attr(name),
                        t("Install Now"),
                    ),
                    classes: vec!["install-now", "button", "button-compact"],
                    disabled: false,
                    aria: Some(attribute_value(h, &aria)),
                    file: None,
                    slug: Some(slug),
                }
            }
            Some(_) => disabled(
                vec!["install-now", "button", "button-compact", "button-disabled"],
                t("Install Now"),
            ),
        },
        "update_available" => match status.url {
            None => ActionButton::default(),
            Some(url) if compatible_php && compatible_wp => {
                let aria = t("Update %s now").replacen("%s", name, 1);
                ActionButton {
                    html: format!(
                        r#"<a class="update-now button button-compact aria-button-if-js" data-plugin="{}" data-slug="{}" href="{}" aria-label="{}" data-name="{}" role="button">{}</a>"#,
                        h.esc_attr(&file),
                        h.esc_attr(&slug),
                        h.esc_url(&url),
                        h.esc_attr(&aria),
                        h.esc_attr(name),
                        t("Update Now"),
                    ),
                    classes: vec![
                        "update-now",
                        "button",
                        "button-compact",
                        "aria-button-if-js",
                    ],
                    disabled: false,
                    aria: Some(attribute_value(h, &aria)),
                    file: Some(file),
                    slug: Some(slug),
                }
            }
            Some(_) => disabled(
                vec!["button", "button-compact", "button-disabled"],
                t("Update Now"),
            ),
        },
        _ => {
            let is_active = plugins
                .validate(&file)
                .is_ok_and(|plugin| plugins.is_active(&plugin));
            if is_active {
                disabled(
                    vec!["button", "button-compact", "button-disabled"],
                    t("Active"),
                )
            } else if can("activate_plugin", &[Value::from(file.as_str())]) {
                if compatible_php && compatible_wp && all_active {
                    let action = format!("activate-plugin_{file}");
                    let activate_url = format!(
                        "{}?_wpnonce={}&action=activate&plugin={file}",
                        h.network_admin_url_to("plugins.php"),
                        create_nonce(h, &action),
                    );
                    let aria = t("Activate %s").replacen("%s", name, 1);
                    ActionButton {
                        html: format!(
                            r#"<a href="{}" data-name="{}" data-slug="{}" data-plugin="{}" class="button button-compact button-primary activate-now" aria-label="{}" role="button">{}</a>"#,
                            h.esc_url(&activate_url),
                            h.esc_attr(name),
                            h.esc_attr(&slug),
                            h.esc_attr(&file),
                            h.esc_attr(&aria),
                            t("Activate"),
                        ),
                        classes: vec!["button", "button-compact", "button-primary", "activate-now"],
                        disabled: false,
                        aria: Some(attribute_value(h, &aria)),
                        file: Some(file),
                        slug: Some(slug),
                    }
                } else {
                    disabled(
                        vec!["button", "button-compact", "button-disabled"],
                        t("Activate"),
                    )
                }
            } else {
                disabled(
                    vec!["button", "button-compact", "button-disabled"],
                    t("Installed"),
                )
            }
        }
    }
}

/// The value an attribute escaped with `esc_attr()` holds as `WP_HTML_Tag_Processor::get_attribute()` reads it back:
/// its character references decoded (`Hello &amp; Co` reads as `Hello & Co`).
fn attribute_value(h: &dyn ExtensionHelpers, text: &str) -> String {
    h.html_entity_decode(&h.esc_attr(text))
}

/// `wp_create_nonce( $action )`, as `wp_nonce_url()` adds it to an address.
fn create_nonce(h: &dyn ExtensionHelpers, action: &str) -> String {
    let url = h.nonce_url("", action);
    url.rsplit_once("_wpnonce=")
        .map_or("", |(_, nonce)| nonce)
        .to_owned()
}

/// `_wp_admin_plugin_install_button( $html, $compatible )`: what the button does (`install`, `update`, `activate`,
/// or a disabled `active`, `installed` or `incompatible`), its texts, whether it is disabled, the plugin file, and
/// the request pressing it sends; `null` without a button.
pub(crate) fn install_button(
    h: &dyn ExtensionHelpers,
    button: &ActionButton,
    compatible: bool,
) -> Value {
    if button.html.trim().is_empty() {
        return Value::Null;
    }
    let label = list_table_text(h, &button.html).trim().to_owned();
    let t = |text: &str| h.translate(text, Some("plugin"));
    let has = |class: &str| button.classes.contains(&class);
    let mut action = if has("install-now") {
        "install"
    } else if has("update-now") || label == t("Update Now") {
        "update"
    } else if has("activate-now") || label == t("Activate") || label == t("Network Activate") {
        "activate"
    } else if label == t("Active") {
        "active"
    } else {
        "installed"
    };
    if button.disabled && !compatible && matches!(action, "install" | "update" | "activate") {
        action = "incompatible";
    }
    let request = if button.disabled {
        Value::Null
    } else {
        let request = |path: &str, field: &str, value: &Option<String>| {
            Value::map([
                ("method", Value::from("POST")),
                ("path", Value::from(path)),
                (
                    "body",
                    Value::map([(field, Value::from(value.clone().unwrap_or_default()))]),
                ),
            ])
        };
        match action {
            "install" => request("plugins/install", "slug", &button.slug),
            "update" => request("plugins/update", "plugin", &button.file),
            "activate" => request("plugins/activate", "plugin", &button.file),
            _ => Value::Null,
        }
    };
    Value::map([
        ("action", Value::from(action)),
        ("label", Value::from(label)),
        (
            "ariaLabel",
            button.aria.clone().map_or(Value::Null, Value::from),
        ),
        ("disabled", Value::Bool(button.disabled)),
        (
            "file",
            button
                .file
                .clone()
                .filter(|file| !file.is_empty())
                .map_or(Value::Null, Value::from),
        ),
        ("request", request),
    ])
}

/// `_wp_admin_plugin_star_rating( $rating, $number )`: the stars `wp_star_rating()` draws for a rating in percent,
/// `value` (0 to 5 in halves), `full`, `half`, `empty` and `label` (text).
pub(crate) fn star_rating(
    h: &dyn ExtensionHelpers,
    rating: &Value,
    number: i64,
) -> IndexMap<String, Value> {
    let rating_text = php_string(rating).replace(',', ".");
    let html = h.star_rating(
        float_of(&rating_text),
        "percent",
        u64::try_from(number).unwrap_or(0),
    );
    let label = html
        .split_once(r#"<span class="screen-reader-text">"#)
        .and_then(|(_, rest)| rest.split_once("</span>"))
        .map_or("", |(label, _)| label);
    let count = |class: &str| html.matches(class).count() as i64;
    IndexMap::from([
        (
            "value".to_owned(),
            Value::Float((float_of(&rating_text) / 10.0).round() / 2.0),
        ),
        ("full".to_owned(), Value::Int(count("star star-full"))),
        ("half".to_owned(), Value::Int(count("star star-half"))),
        ("empty".to_owned(), Value::Int(count("star star-empty"))),
        ("label".to_owned(), Value::from(list_table_text(h, label))),
    ])
}

/// `_wp_admin_plugin_install_http_url( $url )`: an address of WordPress.org content when it is http(s), else `null`.
pub(crate) fn http_url(h: &dyn ExtensionHelpers, url: &str) -> Value {
    let safe = h.esc_url_raw(url, &["http", "https"]);
    if safe.is_empty() {
        Value::Null
    } else {
        Value::from(safe)
    }
}

/// `empty( $api->tested ) || version_compare( get_bloginfo( 'version' ), $api->tested, '<=' )`.
pub(crate) fn tested(h: &dyn ExtensionHelpers, api: &Value) -> bool {
    match api.get("tested") {
        Some(tested) if !is_empty(tested) => {
            version_compare(&h.wp_version(), &php_string(tested)) != Ordering::Greater
        }
        _ => true,
    }
}

/// `_wp_admin_inline_markup()`.
pub(crate) fn inline_markup(h: &dyn ExtensionHelpers, html: &str) -> String {
    h.kses(html, &INLINE_MARKUP)
}

/// `(string) ( $data[ $key ] ?? '' )`.
pub(crate) fn text(data: &Value, key: &str) -> String {
    data.get(key).map(php_string).unwrap_or_default()
}

/// `(string) $value`: a scalar as PHP casts it, `null` empty, an array `Array`.
pub(crate) fn php_string(value: &Value) -> String {
    match value {
        Value::Null => String::new(),
        Value::List(_) | Value::Map(_) => "Array".into(),
        other => scalar_string(other).unwrap_or_default(),
    }
}

/// A number as PHP compares it (`$installs >= 1000000`, `$installs / 1000000`).
pub(crate) fn php_number(value: &Value) -> f64 {
    crate::value::float_value(value)
}
