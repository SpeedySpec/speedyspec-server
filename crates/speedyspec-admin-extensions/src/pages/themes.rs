//! The data of `themes.php` (`wp_admin_get_themes()`, `_wp_admin_themes_build()`, `_wp_admin_themes_messages()` and
//! `_wp_admin_themes_current_actions()`, `wp-includes/admin/themes-page.php`), over the cards and broken themes of
//! the `themes` builder ([`themes_cards`], [`themes_broken`]) read in the same entered `themes` screen.
//!
//! Drifts: the Visit site link's `home_url( '/' )` is `home_url()` with `/` appended (its filter sees no path); the
//! current actions' addresses are decoded with `ENT_QUOTES | ENT_HTML5`, as the extension helpers decode.

use std::collections::BTreeMap;

use speedyspec_admin::redirect_target;
use speedyspec_admin_contracts::with_unavailable;
use speedyspec_operation_contracts::Value;
use speedyspec_wp_themes_contracts::Themes;

use crate::builders::{INLINE_MARKUP, InScreen, can, confirm_delete, in_themes_screen};
use crate::value::is_empty;
use crate::{ExtError, ExtensionPorts, checked, failed, themes_broken, themes_cards};

use super::failed_page;

/// The Appearance submenu items that are no button of the current theme (with every `customize.php…`).
const NOT_ACTIONS: &[&str] = &[
    "themes.php",
    "theme-editor.php",
    "site-editor.php",
    "edit.php?post_type=wp_navigation",
];

/// `_wp_admin_themes_page_data()`: Themes as `themes.php` shows it for the current user and `query` (the page's
/// query, see [`super::page_query`]).
///
/// - Without `switch_themes` and `edit_theme_options`: `{context, refusal, title}`, the refusal `themes.php` dies
///   with.
/// - Else, in the entered `themes` screen (the query, without `rest_route`, as its GET), after the update check
///   (`wp_update_themes()`, as `load-themes.php`): `{context, refusal, title, count, bodyClasses, heading, messages,
///   currentActions, themes, broken, open, search, labels}`. `{failed: true}` when the screen could not be entered.
///
/// An unbound area empties its part and is listed in `unavailable`: `themes` (no messages, themes or broken
/// themes), `screen` (nothing read in the screen: no messages, actions, themes or broken themes) and `updates` (no
/// update check, and the cards have no update or auto-update parts).
pub fn themes_page(p: &ExtensionPorts, query: &[(String, String)]) -> Result<Value, ExtError> {
    let h = p.helpers.as_ref();
    // As themes.php.
    if !can(p, "switch_themes") && !can(p, "edit_theme_options") {
        let refusal = Value::map([
            ("status", Value::Int(403)),
            (
                "heading",
                Value::from(h.translate("You need a higher level of permission.", None)),
            ),
            (
                "message",
                Value::from(h.translate(
                    "Sorry, you are not allowed to edit theme options on this site.",
                    None,
                )),
            ),
        ]);
        let page = Value::map([
            ("context", Value::from("site")),
            ("refusal", refusal),
            ("title", Value::from(h.translate("Themes", None))),
        ]);
        return checked(p, Ok(page));
    }
    let mut query: BTreeMap<String, String> = query.iter().cloned().collect();
    query.remove("rest_route");
    let themes = p.themes.as_deref();
    let mut unavailable: Vec<&'static str> = Vec::new();
    if themes.is_none() {
        unavailable.push("themes");
    }
    let built = in_themes_screen(p, &query, || {
        // As load-themes.php.
        if let Some(checks) = &p.update_checks {
            checks.check_themes();
        }
        build(p, &query, themes, true)
    })?;
    let page = match built {
        InScreen::Built(page) => page,
        InScreen::Unavailable => {
            unavailable.push("screen");
            build(p, &query, None, false)?
        }
        InScreen::Failed => return Ok(failed_page()),
    };
    if p.update_checks.is_none() || p.auto_updates.is_none() {
        unavailable.push("updates");
    }
    let page = if unavailable.is_empty() {
        page
    } else {
        with_unavailable(page, &unavailable)
    };
    checked(p, Ok(page))
}

/// `_wp_admin_themes_build( $query )`, with `themes` (`None`: the area unbound, or no screen) and whether it runs in
/// the entered screen (the current actions are read there).
fn build(
    p: &ExtensionPorts,
    query: &BTreeMap<String, String>,
    themes: Option<&dyn Themes>,
    in_screen: bool,
) -> Result<Value, ExtError> {
    let h = p.helpers.as_ref();
    let messages = match themes {
        Some(themes) => messages(p, themes, query),
        None => Vec::new(),
    };
    let cards = match themes {
        Some(themes) => themes_cards(p, themes)?,
        None => Vec::new(),
    };
    let sanitized = |key: &str| {
        query
            .get(key)
            .map(|value| h.sanitize_text_field(value))
            .filter(|value| !value.is_empty())
            .map_or(Value::Null, Value::from)
    };
    let open = sanitized("theme");
    let search = sanitized("search");
    let install = !p.multisite && can(p, "install_themes");
    let add_new = if install {
        Value::map([
            ("label", Value::from(h.translate("Add Theme", None))),
            ("path", Value::from("theme-install.php")),
        ])
    } else {
        Value::Null
    };
    let heading = Value::map([
        ("addNew", add_new),
        (
            "searchLabel",
            Value::from(h.translate("Search installed themes", None)),
        ),
    ]);
    let current_actions = if in_screen {
        current_actions(p)?
    } else {
        Vec::new()
    };
    let broken = match themes {
        Some(themes) => themes_broken(p, themes, true),
        None => Value::Null,
    };
    let labels = Value::map([
        ("confirmDelete", Value::from(confirm_delete(h))),
        (
            "themesFound",
            Value::from(h.translate("Number of Themes found: %d", None)),
        ),
        (
            "noThemesFound",
            Value::from(h.translate("No themes found. Try a different search.", None)),
        ),
        (
            "themeViewed",
            Value::from(h.translate("Theme details: %s", None)),
        ),
        (
            "autoUpdates",
            Value::map([
                (
                    "disabled",
                    Value::from(h.translate("Auto-updates disabled", None)),
                ),
                (
                    "enabled",
                    Value::from(h.translate("Auto-updates enabled", None)),
                ),
                (
                    "disable",
                    Value::from(h.translate("Disable auto-updates", None)),
                ),
                (
                    "enable",
                    Value::from(h.translate("Enable auto-updates", None)),
                ),
            ]),
        ),
    ]);
    Ok(Value::map([
        ("context", Value::from("site")),
        ("refusal", Value::Null),
        ("title", Value::from(h.translate("Themes", None))),
        ("count", Value::Int(cards.len() as i64)),
        ("bodyClasses", Value::List(vec![Value::from("themes-php")])),
        ("heading", heading),
        ("messages", Value::List(messages)),
        ("currentActions", Value::List(current_actions)),
        ("themes", Value::List(cards)),
        ("broken", broken),
        ("open", open),
        ("search", search),
        ("labels", labels),
    ]))
}

/// `_wp_admin_themes_messages( $query )`: the notices `themes.php` prints for its query, then the active theme's
/// error; each `{markup, type, dismissible}`, the markup kses'd to the inline subset.
fn messages(
    p: &ExtensionPorts,
    themes: &dyn Themes,
    query: &BTreeMap<String, String>,
) -> Vec<Value> {
    let h = p.helpers.as_ref();
    let mut messages = Vec::new();
    let mut add = |markup: &str, kind: &str, dismissible: bool| {
        messages.push(Value::map([
            ("markup", Value::from(h.kses(markup, &INLINE_MARKUP))),
            ("type", Value::from(kind)),
            ("dismissible", Value::Bool(dismissible)),
        ]));
    };
    let given = |key: &str| query.contains_key(key);
    let t = |text: &str| h.translate(text, None);
    let home = format!("{}/", h.home_url());
    let visit = format!(" <a href=\"{}\">{}</a>", h.esc_url(&home), t("Visit site"));
    if !h.validate_current_theme() || given("broken") {
        add(
            &t("The active theme is broken. Reverting to the default theme."),
            "updated",
            true,
        );
    } else if given("activated") {
        let text = if given("previewed") {
            t("Settings saved and theme activated.")
        } else {
            t("New theme activated.")
        };
        add(&format!("{text}{visit}"), "updated", true);
    } else if given("deleted") {
        add(&t("Theme deleted."), "updated", true);
    } else if given("delete-active-child") {
        add(
            &t("You cannot delete a theme while it has an active child theme."),
            "error",
            false,
        );
    } else if given("resumed") {
        add(&t("Theme resumed."), "updated", true);
    } else if query.get("error").map(String::as_str) == Some("resuming") {
        add(
            &t("Theme could not be resumed because it triggered a <strong>fatal error</strong>."),
            "error",
            false,
        );
    } else if given("enabled-auto-update") {
        add(&t("Theme will be auto-updated."), "updated", true);
    } else if given("disabled-auto-update") {
        add(&t("Theme will no longer be auto-updated."), "updated", true);
    }
    let error = themes
        .get(&themes.stylesheet())
        .and_then(|theme| theme.errors);
    if let Some(error) = error
        && (!p.multisite || can(p, "manage_network_themes"))
    {
        add(
            &format!("<strong>{}</strong> {}", t("Error:"), error.message),
            "error",
            false,
        );
    }
    messages
}

/// `_wp_admin_themes_current_actions()`: the current theme's buttons, from the Appearance submenu of the classic menu
/// the router loaded; each `{label, path, current}`.
fn current_actions(p: &ExtensionPorts) -> Result<Vec<Value>, ExtError> {
    let h = p.helpers.as_ref();
    let mut actions = Vec::new();
    let Some(items) = h.classic_submenu("themes.php") else {
        return Ok(actions);
    };
    let parent_file = p
        .hooks
        .apply_filters("parent_file", &[Value::from("themes.php")])
        .map_err(|failure| failed(p, failure))?;
    let no_parent = is_empty(&parent_file);
    let fallback = h.admin_url_to("themes.php");
    let mut add = |label: &str, href: &str, current: bool| {
        let target = redirect_target(&h.admin_url_to(&h.html_entity_decode(href)), &fallback, h);
        actions.push(Value::map([
            ("label", Value::from(h.menu_label(label))),
            (
                "path",
                Value::from(target.redirect.or(target.location).unwrap_or_default()),
            ),
            ("current", Value::Bool(current)),
        ]));
    };
    for item in items {
        if NOT_ACTIONS.contains(&item.file.as_str()) || item.file.starts_with("customize.php") {
            continue;
        }
        // 0 = name, 1 = capability, 2 = file.
        let current = ("themes.php" == item.file && no_parent)
            || (!no_parent && parent_file == Value::from(item.file.as_str()));
        let children = h
            .classic_submenu(&item.file)
            .filter(|children| !children.is_empty());
        if let Some(children) = children {
            let first = &children[0];
            let hooked = h.plugin_page_hook(&first.file, &item.file).is_some();
            if h.plugin_file_exists(&first.file) || hooked {
                add(
                    &item.label,
                    &format!("admin.php?page={}", first.file),
                    current,
                );
            } else {
                add(&item.label, &first.file, current);
            }
        } else if !item.file.is_empty() && can(p, &item.capability) {
            if can(p, "customize") {
                if item.file == "custom-header" {
                    add(
                        &item.label,
                        "customize.php?autofocus[control]=header_image",
                        current,
                    );
                } else if item.file == "custom-background" {
                    add(
                        &item.label,
                        "customize.php?autofocus[control]=background_image",
                        current,
                    );
                }
            }
            let menu_file = item
                .file
                .split_once('?')
                .map_or(item.file.as_str(), |(file, _)| file);
            if h.admin_file_exists(menu_file) {
                add(&item.label, &item.file, current);
            } else {
                add(
                    &item.label,
                    &format!("themes.php?page={}", item.file),
                    current,
                );
            }
        }
    }
    Ok(actions)
}
