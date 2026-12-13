//! Themes (`wp-includes/admin/themes-page.php`: `_wp_admin_themes_cards()` over `wp_prepare_themes_for_js()`,
//! `_wp_admin_themes_broken()`, `_wp_admin_in_themes_screen()`) and the `themes` part of a theme route's answer
//! (`_wp_admin_themes_answer()`).
//!
//! The themes are read in the entered `themes` screen, as `wp_prepare_themes_for_js()` prepares them, its hooks fired
//! with its arguments (`pre_prepare_themes_for_js`, `auto_update_theme`, `wp_prepare_themes_for_js`). The functions
//! here take no route type, so the page data of `themes.php` reads the same cards (Q1).
//!
//! Drifts: `pre_prepare_themes_for_js` gets the stylesheets of the themes it prepares (the `WP_Theme` objects cannot
//! travel as operation values), `auto_update_theme` its item as an array; a theme's `update` (the
//! `get_theme_update_available()` markup the card does not read) is `false`; the Customize address returns to
//! `themes.php` without the request's query.

use std::collections::BTreeMap;

use indexmap::IndexMap;
use speedyspec_admin::redirect_target;
use speedyspec_admin_contracts::{AdminError, ScreenEntry, with_unavailable};
use speedyspec_operation_contracts::Value;
use speedyspec_php_serialize::PhpValue;
use speedyspec_wp_themes_contracts::{ThemeData, Themes};
use speedyspec_wp_updates_contracts::ExtensionKind;

use super::theme_card::{INLINE_MARKUP, incompatible_message, list_table_text, relative_url};
use crate::credentials::{hook_of, value_of};
use crate::query_args::add_query_arg;
use crate::value::{is_empty, scalar_string, urlencode};
use crate::{ExtError, ExtensionHelpers, ExtensionPorts, checked, failed};

/// The `themes` builder (`_wp_admin_themes_answer()`): the written theme's card, read again (`null` when the theme is
/// gone or not shown to the user), the number of themes, the Themes menu's update bubble and the broken themes. It runs
/// no update check and asks `themes_api()` nothing.
///
/// `{card, count, menuCounts: {"themes.php": n}, broken}`, with `unavailable` listing the areas not bound (`themes`,
/// `screen`, `updates`).
pub fn themes_part(
    p: &ExtensionPorts,
    stylesheet: &str,
    query: &BTreeMap<String, String>,
) -> Result<IndexMap<String, Value>, ExtError> {
    let mut unavailable: Vec<&'static str> = Vec::new();
    // The themes as the write left them.
    if let Some(themes) = &p.themes {
        themes.clean_cache(false);
    }
    // As wp-admin/menu.php counts the bubble of Themes.
    let bubble = match &p.update_checks {
        Some(checks) if !p.multisite && can(p, "update_themes") => {
            i64::try_from(checks.counts().themes).unwrap_or(i64::MAX)
        }
        _ => 0,
    };
    let mut card = Value::Null;
    let mut count = 0;
    let mut broken = Value::Null;
    match themes_read(p, query, false)? {
        ThemesRead::Read {
            cards,
            broken: read_broken,
        } => {
            card = cards
                .iter()
                .find(|card| card.get("id") == Some(&Value::from(stylesheet)))
                .cloned()
                .unwrap_or(Value::Null);
            count = cards.len() as i64;
            broken = read_broken;
        }
        ThemesRead::Unavailable(area) => unavailable.push(area),
        ThemesRead::Failed => {}
    }
    if p.update_checks.is_none() || p.auto_updates.is_none() {
        unavailable.push("updates");
    }
    let part = Value::map([
        ("card", card),
        ("count", Value::Int(count)),
        (
            "menuCounts",
            Value::map([("themes.php", Value::Int(bubble))]),
        ),
        ("broken", broken),
    ]);
    let part = if unavailable.is_empty() {
        part
    } else {
        with_unavailable(part, &unavailable)
    };
    let Value::Map(part) = part else {
        unreachable!("the part is a map")
    };
    checked(p, Ok(part))
}

/// What a read of Themes in its screen gave.
#[derive(Clone, Debug, PartialEq)]
pub enum ThemesRead {
    /// The cards (`wp_admin_theme_card()`, the active theme first) and the broken themes (`_wp_admin_themes_broken()`).
    Read { cards: Vec<Value>, broken: Value },
    /// An area was not bound: `themes` or `screen`.
    Unavailable(&'static str),
    /// The screen could not be entered (`admin_themes_failed`).
    Failed,
}

/// `_wp_admin_in_themes_screen( $query, … )` over `_wp_admin_themes_cards()` and `_wp_admin_themes_broken( $lookup )`:
/// the cards and the broken themes, read in the entered `themes` screen (the query, without `rest_route`, as its GET).
/// A write's answer passes `lookup` false: the missing parents are not looked up, so `installParent` is `null` and
/// `installParentChecked` false.
pub fn themes_read(
    p: &ExtensionPorts,
    query: &BTreeMap<String, String>,
    lookup: bool,
) -> Result<ThemesRead, ExtError> {
    let Some(themes) = p.themes.clone() else {
        return Ok(ThemesRead::Unavailable("themes"));
    };
    let read = in_themes_screen(p, query, || {
        let cards = themes_cards(p, themes.as_ref())?;
        let broken = themes_broken(p, themes.as_ref(), lookup);
        Ok((cards, broken))
    })?;
    Ok(match read {
        InScreen::Built((cards, broken)) => ThemesRead::Read { cards, broken },
        InScreen::Unavailable => ThemesRead::Unavailable("screen"),
        InScreen::Failed => ThemesRead::Failed,
    })
}

/// What a build in the entered `themes` screen gave.
pub(crate) enum InScreen<T> {
    Built(T),
    /// The `screen` area is not bound.
    Unavailable,
    /// The screen could not be entered (`admin_themes_failed`).
    Failed,
}

/// `_wp_admin_in_themes_screen( $query, $build, … )` without the update check: `build` run in the entered `themes`
/// screen (the query, without `rest_route`, as its GET), which is left again after it.
pub(crate) fn in_themes_screen<T>(
    p: &ExtensionPorts,
    query: &BTreeMap<String, String>,
    build: impl FnOnce() -> Result<T, ExtError>,
) -> Result<InScreen<T>, ExtError> {
    let mut query = query.clone();
    query.remove("rest_route");
    let entry = ScreenEntry {
        screen_id: "themes".into(),
        query,
        pagenow: Some("themes.php".into()),
        hook_suffix: Some("themes.php".into()),
        plugin_page: None,
        title: None,
        parent_file: None,
        submenu_file: None,
        typenow: None,
        page_hook: None,
    };
    let scope = match p.classic.enter_screen(&entry, None) {
        Ok(scope) => scope,
        Err(AdminError::Unavailable { .. }) => return Ok(InScreen::Unavailable),
        Err(_) => return Ok(InScreen::Failed),
    };
    let built = build()?;
    drop(scope);
    Ok(InScreen::Built(built))
}

/// The capability check for the current user.
pub(crate) fn can(p: &ExtensionPorts, cap: &str) -> bool {
    let user = Some(p.helpers.current_user()).filter(|user| *user > 0);
    p.identity.can(user, cap, &[])
}

/// A filter of `wp_prepare_themes_for_js()`: a callback that fails fails the read.
fn filter(p: &ExtensionPorts, hook: &str, args: &[Value]) -> Result<Value, ExtError> {
    p.hooks
        .apply_filters(hook, args)
        .map_err(|failure| failed(p, failure))
}

/// `_wp_admin_inline_markup()`.
fn inline_markup(h: &dyn ExtensionHelpers, html: &str) -> String {
    h.kses(html, &INLINE_MARKUP)
}

/// `(string) $value[ $key ]`; empty when missing or not a scalar.
fn text(value: &Value, key: &str) -> String {
    value.get(key).and_then(scalar_string).unwrap_or_default()
}

/// `! empty( $value[ $key ] )`.
fn filled(value: &Value, key: &str) -> bool {
    value.get(key).is_some_and(|v| !is_empty(v))
}

/// The value at `path` of maps, `null` when missing.
fn at(value: &Value, path: &[&str]) -> Value {
    path.iter()
        .try_fold(value, |value, key| value.get(key))
        .cloned()
        .unwrap_or(Value::Null)
}

/// `_wp_admin_themes_cards()`: every allowed theme with `switch_themes`, else only the active theme, as
/// `wp_prepare_themes_for_js()` prepares them; the cards, the active theme first.
pub fn themes_cards(p: &ExtensionPorts, themes: &dyn Themes) -> Result<Vec<Value>, ExtError> {
    let selected = if can(p, "switch_themes") {
        None
    } else {
        Some(themes.get(&themes.stylesheet()).into_iter().collect())
    };
    let prepared = prepare_themes_for_js(p, themes, selected)?;
    Ok(prepared
        .iter()
        .filter_map(|entry| {
            let Some(Value::String(id)) = entry.get("id") else {
                return None;
            };
            Some(theme_card(p, entry, themes.get(id).as_ref()))
        })
        .collect())
}

/// `wp_prepare_themes_for_js( $themes )`: the entries of the themes (all allowed ones for `None`), the active theme
/// first, the others by name, after `wp_prepare_themes_for_js`; or what `pre_prepare_themes_for_js` answered.
fn prepare_themes_for_js(
    p: &ExtensionPorts,
    themes: &dyn Themes,
    selected: Option<Vec<ThemeData>>,
) -> Result<Vec<Value>, ExtError> {
    let h = p.helpers.as_ref();
    let current = themes.stylesheet();
    let given = selected.as_ref().map_or(Value::Null, |selected| {
        Value::List(
            selected
                .iter()
                .map(|theme| Value::from(theme.stylesheet.as_str()))
                .collect(),
        )
    });
    let pre = filter(
        p,
        "pre_prepare_themes_for_js",
        &[
            Value::List(Vec::new()),
            given,
            Value::from(current.as_str()),
        ],
    )?;
    if !is_empty(&pre) {
        return Ok(values(pre));
    }
    let mut list = match selected {
        Some(selected) => selected,
        None => {
            let mut all: Vec<ThemeData> = themes
                .all()
                .into_iter()
                .filter(|theme| !p.multisite || theme.is_allowed)
                .collect();
            if !all.iter().any(|theme| theme.stylesheet == current)
                && let Some(active) = themes.get(&current)
            {
                all.push(active);
            }
            all
        }
    };
    let (updates, no_updates) = if !p.multisite && can(p, "update_themes") {
        let transient = p
            .update_checks
            .as_ref()
            .and_then(|checks| checks.theme_updates())
            .map(|t| crate::php_value(&t))
            .unwrap_or(Value::Null);
        (
            at(&transient, &["response"]),
            at(&transient, &["no_update"]),
        )
    } else {
        (Value::Null, Value::Null)
    };
    // WP_Theme::sort_by_name().
    list.sort_by_key(|theme| display_name(h, theme).to_lowercase());
    let auto_updates: Vec<Value> = p
        .network_options
        .get_network_option(
            None,
            "auto_update_themes",
            Some(hook_of(&Value::List(Vec::new()))),
        )
        .map(|v| match value_of(&v) {
            Value::List(items) => items,
            Value::Map(map) => map.into_values().collect(),
            _ => Vec::new(),
        })
        .unwrap_or_default();
    let auto_updates_on = p
        .auto_updates
        .as_ref()
        .is_some_and(|auto| auto.enabled_for(ExtensionKind::Theme));
    let can_edit_theme_options = can(p, "edit_theme_options");
    let can_customize = can(p, "customize");
    let can_switch = can(p, "switch_themes");
    let can_delete = can(p, "delete_themes");
    let can_update = can(p, "update_themes");

    // Make sure the active theme is listed first.
    let mut prepared: IndexMap<String, Value> =
        IndexMap::from([(current.clone(), Value::List(Vec::new()))]);
    let mut parents: IndexMap<String, String> = IndexMap::new();
    for theme in &list {
        let slug = theme.stylesheet.clone();
        let encoded = urlencode(&slug);
        let parent = match theme.parent.as_ref().and_then(|parent| themes.get(parent)) {
            Some(parent) => {
                parents.insert(slug.clone(), parent.stylesheet.clone());
                Value::from(display_name(h, &parent))
            }
            None => Value::Bool(false),
        };
        let customize_base = if theme.is_block_theme && can_edit_theme_options {
            let editor = h.admin_url_to("site-editor.php");
            Some(if current != slug {
                add_query_arg(&editor, "wp_theme_preview", &slug)
            } else {
                editor
            })
        } else if !theme.is_block_theme && can_customize && can_edit_theme_options {
            Some(h.customize_url(&slug))
        } else {
            None
        };
        let customize = customize_base.map(|base| {
            let back = relative_url(&h.admin_url_to("themes.php"));
            h.esc_url(&add_query_arg(&base, "return", &urlencode(&back)))
        });
        let update = updates.get(&slug).cloned();
        let no_update = no_updates.get(&slug).cloned();
        let auto_update = auto_updates.contains(&Value::from(slug.as_str()));
        let auto_update_action = if auto_update {
            "disable-auto-update"
        } else {
            "enable-auto-update"
        };
        let (supported, payload) = match update.as_ref().or(no_update.as_ref()) {
            Some(known) => (true, known.clone()),
            None => (
                false,
                Value::map([
                    ("theme", Value::from(slug.as_str())),
                    ("new_version", Value::from(theme.version.as_str())),
                    ("url", Value::from("")),
                    ("package", Value::from("")),
                    ("requires", Value::from(theme.requires_wp.as_str())),
                    ("requires_php", Value::from(theme.requires_php.as_str())),
                ]),
            ),
        };
        // wp_is_auto_update_forced_for_item( 'theme', null, $payload ).
        let forced = filter(p, "auto_update_theme", &[Value::Null, payload])?;
        let update_requires = |key: &str| update.as_ref().map(|u| text(u, key)).unwrap_or_default();
        let nonce = |action: &str, nonce: &str| {
            Value::from(h.nonce_url(
                &h.admin_url_to(&format!(
                    "themes.php?action={action}&amp;stylesheet={encoded}"
                )),
                nonce,
            ))
        };
        let author_and_uri = if theme.author_uri.is_empty() {
            theme.author.clone()
        } else {
            format!(
                r#"<a href="{}">{}</a>"#,
                h.esc_url(&theme.author_uri),
                theme.author
            )
        };
        let entry = Value::map([
            ("id", Value::from(slug.as_str())),
            ("name", Value::from(display_name(h, theme))),
            (
                "screenshot",
                Value::List(vec![
                    theme
                        .screenshot
                        .as_deref()
                        .map_or(Value::Bool(false), Value::from),
                ]),
            ),
            ("description", Value::from(theme.description.as_str())),
            ("author", Value::from(theme.author.as_str())),
            ("authorAndUri", Value::from(author_and_uri)),
            (
                "tags",
                Value::from(theme.tags.join(&h.translate(", ", None))),
            ),
            ("version", Value::from(theme.version.as_str())),
            (
                "compatibleWP",
                Value::Bool(h.wp_version_compatible(&theme.requires_wp)),
            ),
            (
                "compatiblePHP",
                Value::Bool(h.php_version_compatible(&theme.requires_php)),
            ),
            (
                "updateResponse",
                Value::map([
                    (
                        "compatibleWP",
                        Value::Bool(h.wp_version_compatible(&update_requires("requires"))),
                    ),
                    (
                        "compatiblePHP",
                        Value::Bool(h.php_version_compatible(&update_requires("requires_php"))),
                    ),
                ]),
            ),
            ("parent", parent),
            ("active", Value::Bool(slug == current)),
            ("hasUpdate", Value::Bool(update.is_some())),
            (
                "hasPackage",
                Value::Bool(update.as_ref().is_some_and(|u| filled(u, "package"))),
            ),
            ("update", Value::Bool(false)),
            (
                "autoupdate",
                Value::map([
                    ("enabled", Value::Bool(auto_update || !is_empty(&forced))),
                    ("supported", Value::Bool(supported)),
                    ("forced", forced),
                ]),
            ),
            (
                "actions",
                Value::map([
                    (
                        "activate",
                        if can_switch {
                            nonce("activate", &format!("switch-theme_{slug}"))
                        } else {
                            Value::Null
                        },
                    ),
                    ("customize", customize.map_or(Value::Null, Value::from)),
                    (
                        "delete",
                        if !p.multisite && can_delete {
                            nonce("delete", &format!("delete-theme_{slug}"))
                        } else {
                            Value::Null
                        },
                    ),
                    (
                        "autoupdate",
                        if auto_updates_on && !p.multisite && can_update {
                            nonce(auto_update_action, "updates")
                        } else {
                            Value::Null
                        },
                    ),
                ]),
            ),
            ("blockTheme", Value::Bool(theme.is_block_theme)),
        ]);
        prepared.insert(slug, entry);
    }
    // Remove 'delete' action if theme has an active child.
    if let Some(parent) = parents.get(&current)
        && let Some(Value::Map(entry)) = prepared.get_mut(parent)
        && let Some(Value::Map(actions)) = entry.get_mut("actions")
    {
        actions.shift_remove("delete");
    }
    let filtered = filter(p, "wp_prepare_themes_for_js", &[Value::Map(prepared)])?;
    Ok(values(filtered)
        .into_iter()
        .filter(|entry| !is_empty(entry))
        .collect())
}

/// `array_values( (array) $value )`.
fn values(value: Value) -> Vec<Value> {
    match value {
        Value::Map(map) => map.into_values().collect(),
        Value::List(items) => items,
        Value::Null => Vec::new(),
        other => vec![other],
    }
}

/// `$theme->display( 'Name' )`: the name, or the stylesheet escaped when it has none.
pub(crate) fn display_name(h: &dyn ExtensionHelpers, theme: &ThemeData) -> String {
    if theme.name.is_empty() {
        h.esc_html(&theme.stylesheet)
    } else {
        theme.name.clone()
    }
}

/// `wp_admin_theme_card( $prepared, $theme )`.
fn theme_card(p: &ExtensionPorts, prepared: &Value, theme: Option<&ThemeData>) -> Value {
    let h = p.helpers.as_ref();
    let id = text(prepared, "id");
    let name = inline_markup(h, &text(prepared, "name"));
    let plain = list_table_text(h, &name);
    let active = filled(prepared, "active");
    let block = filled(prepared, "blockTheme");
    let compatible = filled(prepared, "compatibleWP") && filled(prepared, "compatiblePHP");
    let actions = match prepared.get("actions") {
        Some(actions @ Value::Map(_)) => actions.clone(),
        _ => Value::Map(IndexMap::new()),
    };
    let parent = match prepared.get("parent") {
        Some(Value::String(parent)) if !parent.is_empty() => Value::from(inline_markup(h, parent)),
        _ => Value::Null,
    };
    let version = match prepared.get("version") {
        Some(Value::Null) | None => theme.map(|t| t.version.clone()).unwrap_or_default(),
        Some(version) => scalar_string(version).unwrap_or_default(),
    };
    let named = |text: &str| h.translate(text, Some("theme")).replacen("%s", &plain, 1);
    Value::map([
        ("id", Value::from(id.as_str())),
        ("name", Value::from(name.as_str())),
        (
            "screenshot",
            screenshot(h, prepared).map_or(Value::Null, Value::from),
        ),
        ("version", Value::from(version)),
        (
            "author",
            Value::from(inline_markup(h, &text(prepared, "author"))),
        ),
        (
            "authorAndUri",
            Value::from(inline_markup(h, &text(prepared, "authorAndUri"))),
        ),
        (
            "description",
            Value::from(inline_markup(h, &text(prepared, "description"))),
        ),
        (
            "tags",
            Value::from(inline_markup(h, &text(prepared, "tags"))),
        ),
        ("parent", parent),
        ("active", Value::Bool(active)),
        ("blockTheme", Value::Bool(block)),
        (
            "compatibility",
            Value::map([
                ("ok", Value::Bool(compatible)),
                (
                    "message",
                    if compatible {
                        Value::Null
                    } else {
                        Value::from(incompatible_message(
                            p,
                            filled(prepared, "compatibleWP"),
                            filled(prepared, "compatiblePHP"),
                        ))
                    },
                ),
            ]),
        ),
        ("update", card_update(p, prepared)),
        ("autoUpdate", card_auto_update(p, prepared)),
        (
            "actions",
            Value::map([
                (
                    "activate",
                    card_activate(h, &id, &actions, active, compatible),
                ),
                (
                    "customize",
                    card_customize(p, &actions, active, compatible, block),
                ),
                ("delete", card_delete(h, &id, &actions, active)),
            ]),
        ),
        (
            "ariaLabels",
            Value::map([
                ("details", Value::from(named("View Theme Details for %s"))),
                (
                    "activate",
                    Value::from(if compatible {
                        named("Activate %s")
                    } else {
                        named("Cannot Activate %s")
                    }),
                ),
                (
                    "customize",
                    Value::from(if active {
                        named("Customize %s")
                    } else {
                        named("Live Preview %s")
                    }),
                ),
                ("delete", Value::from(named("Delete %s"))),
            ]),
        ),
    ])
}

/// `_wp_admin_theme_card_screenshot()`: the screenshot with `?ver=` and the version, when it is http(s) or
/// root-relative.
fn screenshot(h: &dyn ExtensionHelpers, prepared: &Value) -> Option<String> {
    let shot = match prepared.get("screenshot") {
        Some(Value::List(shots)) => shots.first().cloned(),
        Some(Value::Map(shots)) => shots.get("0").cloned(),
        _ => None,
    };
    let Some(Value::String(shot)) = shot else {
        return None;
    };
    if shot.is_empty() {
        return None;
    }
    let url = h.esc_url_raw(
        &format!("{shot}?ver={}", text(prepared, "version")),
        &["http", "https"],
    );
    let lower = url.to_ascii_lowercase();
    let ok = lower.starts_with("http://")
        || lower.starts_with("https://")
        || (url.starts_with('/') && !url.starts_with("//"));
    ok.then_some(url)
}

/// `_wp_admin_theme_card_link()`: a request when the entry's address is core's own, else a link, admin-relative where
/// it can be.
fn card_link(h: &dyn ExtensionHelpers, url: &str, core: &str, request: Value) -> (Value, Value) {
    if url == core {
        return (request, Value::Null);
    }
    let target = redirect_target(&h.html_entity_decode(url), &h.admin_url_to("themes.php"), h);
    (
        Value::Null,
        target
            .redirect
            .or(target.location)
            .map_or(Value::Null, Value::from),
    )
}

/// The request of a theme route on `stylesheet`.
fn theme_request(route: &str, stylesheet: &str) -> Value {
    Value::map([
        ("method", Value::from("POST")),
        ("route", Value::from(route)),
        (
            "body",
            Value::map([("stylesheet", Value::from(stylesheet))]),
        ),
    ])
}

/// `_wp_admin_theme_card_activate()`.
fn card_activate(
    h: &dyn ExtensionHelpers,
    id: &str,
    actions: &Value,
    active: bool,
    compatible: bool,
) -> Value {
    let url = match actions.get("activate") {
        Some(Value::String(url)) if !url.is_empty() && url != "0" => url.clone(),
        _ => return Value::Null,
    };
    if active {
        return Value::Null;
    }
    if !compatible {
        return Value::map([
            ("request", Value::Null),
            ("href", Value::Null),
            (
                "label",
                Value::from(h.translate("Cannot Activate", Some("theme"))),
            ),
            ("disabled", Value::Bool(true)),
        ]);
    }
    let core = h.nonce_url(
        &h.admin_url_to(&format!(
            "themes.php?action=activate&amp;stylesheet={}",
            urlencode(id)
        )),
        &format!("switch-theme_{id}"),
    );
    let (request, href) = card_link(h, &url, &core, theme_request("themes/activate", id));
    Value::map([
        ("request", request),
        ("href", href),
        ("label", Value::from(h.translate("Activate", None))),
        ("disabled", Value::Bool(false)),
    ])
}

/// `_wp_admin_theme_card_customize()`.
fn card_customize(
    p: &ExtensionPorts,
    actions: &Value,
    active: bool,
    compatible: bool,
    block: bool,
) -> Value {
    let h = p.helpers.as_ref();
    let path = match actions.get("customize") {
        Some(Value::String(url)) if !url.is_empty() => {
            let target =
                redirect_target(&h.html_entity_decode(url), &h.admin_url_to("themes.php"), h);
            target.redirect.or(target.location)
        }
        _ => None,
    };
    let edit = can(p, "edit_theme_options");
    let customize = can(p, "customize");
    let link = |path: Option<String>, label: &str, disabled: bool| {
        Value::map([
            ("path", path.map_or(Value::Null, Value::from)),
            ("label", Value::from(h.translate(label, None))),
            ("disabled", Value::Bool(disabled)),
        ])
    };
    if active {
        return match path {
            Some(path) if edit && customize => link(Some(path), "Customize", false),
            _ => Value::Null,
        };
    }
    if !compatible {
        return if edit && customize {
            link(None, "Live Preview", true)
        } else {
            Value::Null
        };
    }
    // Only classic themes require the "customize" capability.
    match path {
        Some(path) if edit && (block || customize) => link(Some(path), "Live Preview", false),
        _ => Value::Null,
    }
}

/// `_wp_admin_theme_card_delete()`.
fn card_delete(h: &dyn ExtensionHelpers, id: &str, actions: &Value, active: bool) -> Value {
    let url = match actions.get("delete") {
        Some(Value::String(url)) if !url.is_empty() && url != "0" => url.clone(),
        _ => return Value::Null,
    };
    if active {
        return Value::Null;
    }
    let core = h.nonce_url(
        &h.admin_url_to(&format!(
            "themes.php?action=delete&amp;stylesheet={}",
            urlencode(id)
        )),
        &format!("delete-theme_{id}"),
    );
    let (request, href) = card_link(h, &url, &core, theme_request("themes/delete", id));
    Value::map([
        ("request", request),
        ("href", href),
        ("confirm", Value::from(confirm_delete(h))),
    ])
}

/// `_wp_admin_themes_confirm_delete()`.
pub(crate) fn confirm_delete(h: &dyn ExtensionHelpers) -> String {
    h.translate(
        "Are you sure you want to delete this theme?\n\nClick 'Cancel' to go back, 'OK' to confirm the delete.",
        None,
    )
}

/// `_wp_admin_theme_card_update()`.
fn card_update(p: &ExtensionPorts, prepared: &Value) -> Value {
    if !filled(prepared, "hasUpdate") {
        return Value::Null;
    }
    let h = p.helpers.as_ref();
    let id = text(prepared, "id");
    let response = p
        .update_checks
        .as_ref()
        .and_then(|checks| checks.theme_updates())
        .map(|t| at(&crate::php_value(&t), &["response", &id]))
        .unwrap_or(Value::Null);
    let wp = !is_empty(&at(prepared, &["updateResponse", "compatibleWP"]));
    let php = !is_empty(&at(prepared, &["updateResponse", "compatiblePHP"]));
    let name = text(prepared, "name");
    let update_core = || h.admin_url_to("update-core.php");
    let update_php = || h.esc_url(&h.update_php_url());
    let mut request = Value::Null;
    let message = if wp && php {
        if filled(prepared, "hasPackage") {
            if can(p, "update_themes") {
                request = theme_request("themes/update", &id);
            }
            h.translate(
                r#"New version available. <button class="button-link" type="button">Update now</button>"#,
                None,
            )
            .replace(r#"<button class="button-link" type="button">"#, r##"<a href="#">"##)
            .replace("</button>", "</a>")
        } else {
            h.translate("New version available.", None)
        }
    } else {
        let mut message;
        if !wp && !php {
            message = h
                .translate(
                    "There is a new version of %s available, but it does not work with your versions of WordPress and PHP.",
                    None,
                )
                .replacen("%s", &name, 1);
            if can(p, "update_core") && can(p, "update_php") {
                message.push(' ');
                message.push_str(
                    &h.translate(
                        r#"<a href="%1$s">Please update WordPress</a>, and then <a href="%2$s">learn more about updating PHP</a>."#,
                        None,
                    )
                    .replacen("%1$s", &update_core(), 1)
                    .replacen("%2$s", &update_php(), 1),
                );
            } else if can(p, "update_core") {
                message.push(' ');
                message.push_str(
                    &h.translate(r#"<a href="%s">Please update WordPress</a>."#, None)
                        .replacen("%s", &update_core(), 1),
                );
            } else if can(p, "update_php") {
                message.push(' ');
                message.push_str(
                    &h.translate(r#"<a href="%s">Learn more about updating PHP</a>."#, None)
                        .replacen("%s", &update_php(), 1),
                );
            }
        } else if !wp {
            message = h
                .translate(
                    "There is a new version of %s available, but it does not work with your version of WordPress.",
                    None,
                )
                .replacen("%s", &name, 1);
            if can(p, "update_core") {
                message.push(' ');
                message.push_str(
                    &h.translate(r#"<a href="%s">Please update WordPress</a>."#, None)
                        .replacen("%s", &update_core(), 1),
                );
            }
        } else {
            message = h
                .translate(
                    "There is a new version of %s available, but it does not work with your version of PHP.",
                    None,
                )
                .replacen("%s", &name, 1);
            if can(p, "update_php") {
                message.push(' ');
                message.push_str(
                    &h.translate(r#"<a href="%s">Learn more about updating PHP</a>."#, None)
                        .replacen("%s", &update_php(), 1),
                );
            }
        }
        message
    };
    Value::map([
        ("message", Value::from(inline_markup(h, &message))),
        ("version", Value::from(text(&response, "new_version"))),
        ("compatible", Value::Bool(wp && php)),
        ("request", request),
    ])
}

/// `_wp_admin_theme_card_auto_update()`.
fn card_auto_update(p: &ExtensionPorts, prepared: &Value) -> Value {
    if is_empty(&at(prepared, &["actions", "autoupdate"])) {
        return Value::Null;
    }
    let h = p.helpers.as_ref();
    let supported = !is_empty(&at(prepared, &["autoupdate", "supported"]));
    let enabled = !is_empty(&at(prepared, &["autoupdate", "enabled"]));
    let forced = at(prepared, &["autoupdate", "forced"]);
    let mut text_ = Value::Null;
    let mut request = Value::Null;
    if supported {
        if forced == Value::Bool(false) {
            text_ = Value::from(h.translate("Auto-updates disabled", None));
        } else if !is_empty(&forced) {
            text_ = Value::from(h.translate("Auto-updates enabled", None));
        } else {
            text_ = Value::from(if enabled {
                h.translate("Disable auto-updates", None)
            } else {
                h.translate("Enable auto-updates", None)
            });
            request = Value::map([
                ("method", Value::from("POST")),
                ("route", Value::from("themes/auto-updates")),
                (
                    "body",
                    Value::map([
                        ("stylesheet", Value::from(text(prepared, "id"))),
                        (
                            "state",
                            Value::from(if enabled { "disable" } else { "enable" }),
                        ),
                    ]),
                ),
            ]);
        }
    }
    let has_update = filled(prepared, "hasUpdate");
    let next_update = match (&p.auto_updates, has_update) {
        (Some(auto), true) => Value::from(inline_markup(h, &auto.message(ExtensionKind::Theme))),
        _ => Value::Null,
    };
    Value::map([
        ("supported", Value::Bool(supported)),
        ("enabled", Value::Bool(enabled)),
        ("forced", forced),
        ("text", text_),
        ("request", request),
        ("nextUpdate", next_update),
        (
            "nextUpdateShown",
            Value::Bool(has_update && supported && enabled),
        ),
        (
            "templateFiltered",
            Value::Bool(h.has_callbacks_except("theme_auto_update_setting_template", &[])),
        ),
    ])
}

/// `_wp_admin_themes_broken( $lookup )`: the broken themes on a single site, each with its error and the actions the
/// user may take; `null` on a network or when there is none. Without `lookup` (a write's answer) the missing parent is
/// not looked up: `installParent` is `null` and `installParentChecked` false.
pub fn themes_broken(p: &ExtensionPorts, themes: &dyn Themes, lookup: bool) -> Value {
    let broken = themes.broken();
    if p.multisite || broken.is_empty() {
        return Value::Null;
    }
    let h = p.helpers.as_ref();
    let can_resume = can(p, "resume_themes");
    let can_delete = can(p, "delete_themes");
    let can_install = can(p, "install_themes");
    let rows = broken
        .iter()
        .map(|theme| {
            let stylesheet = theme.stylesheet.as_str();
            let code = theme.errors.as_ref().map_or("", |e| e.code.as_str());
            let name = if theme.name.is_empty() {
                h.esc_html(stylesheet)
            } else {
                theme.name.clone()
            };
            let resume = if can_resume && code == "theme_paused" {
                Value::map([
                    ("request", theme_request("themes/resume", stylesheet)),
                    ("label", Value::from(h.translate("Resume", None))),
                ])
            } else {
                Value::Null
            };
            let delete = if can_delete {
                Value::map([
                    ("request", theme_request("themes/delete", stylesheet)),
                    ("confirm", Value::from(confirm_delete(h))),
                    ("label", Value::from(h.translate("Delete", None))),
                ])
            } else {
                Value::Null
            };
            let mut install_parent = Value::Null;
            if can_install
                && code == "theme_no_parent"
                && lookup
                && let Some(directory) = &p.directory
                && directory
                    .theme_information(&urlencode(&theme.template), &PhpValue::Array(Vec::new()))
                    .is_ok()
            {
                install_parent = Value::map([
                    (
                        "request",
                        Value::map([
                            ("method", Value::from("POST")),
                            ("route", Value::from("themes/install")),
                            (
                                "body",
                                Value::map([
                                    ("slug", Value::from(theme.template.as_str())),
                                    ("screen", Value::from("themes")),
                                ]),
                            ),
                        ]),
                    ),
                    (
                        "label",
                        Value::from(h.translate("Install Parent Theme", None)),
                    ),
                ]);
            }
            Value::map([
                ("stylesheet", Value::from(stylesheet)),
                ("name", Value::from(inline_markup(h, &name))),
                (
                    "description",
                    Value::from(inline_markup(
                        h,
                        theme.errors.as_ref().map_or("", |e| e.message.as_str()),
                    )),
                ),
                ("resume", resume),
                ("delete", delete),
                ("installParent", install_parent),
                ("installParentChecked", Value::Bool(lookup)),
            ])
        })
        .collect();
    Value::map([
        ("heading", Value::from(h.translate("Broken Themes", None))),
        (
            "intro",
            Value::from(h.translate("The following themes are installed but incomplete.", None)),
        ),
        (
            "columns",
            Value::map([
                ("name", Value::from(h.translate("Name", Some("theme name")))),
                ("description", Value::from(h.translate("Description", None))),
            ]),
        ),
        ("rows", Value::List(rows)),
    ])
}
