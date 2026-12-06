//! The data of `theme-install.php` (`wp_admin_get_theme_install()`, `_wp_admin_theme_install_build()` and the
//! upload form, feature filter, labels and tab of `wp-includes/admin/theme-install-page.php`).
//!
//! Drifts: the Favorites user is read from the user's meta as `get_user_option( 'wporg_favorites' )` reads it,
//! without its `get_user_option_wporg_favorites` filter (its `WP_User` argument cannot travel as an operation value);
//! a plugin's tab (`install_themes_{$tab}`) gets `null` as its page, as on the REST path, where `$paged` is not set.

use std::collections::BTreeMap;

use speedyspec_admin::redirect_target;
use speedyspec_admin_contracts::{AdminError, ScreenEntry, ScreenScope, with_unavailable};
use speedyspec_operation_contracts::Value;
use speedyspec_wp_meta_contracts::{MetaKey, MetaType, ObjectId};

use crate::builders::{INLINE_MARKUP, can};
use crate::value::{is_empty, php_value, scalar_string};
use crate::{ExtError, ExtensionPorts, checked, failed};

use super::{PageAnswer, failed_page};

/// The query arguments Add Themes reads, as `wp_admin_get_theme_install()` keeps them.
const OWN: &[&str] = &["browse", "search", "theme", "upload", "tab"];

/// `_wp_admin_theme_install_page_data()`: Add Themes as `theme-install.php` shows it for the current user and
/// `query` (the page's query, see [`super::page_query`]).
///
/// - Without `install_themes`: `{context, query, refusal, title}`, the refusal `theme-install.php` dies with.
/// - On a network: the network's Add Themes (`network_admin_url()`) as a redirect, or, on another host,
///   `{context, query, refusal, title, location}`.
/// - Else, in the entered `theme-install` screen: `{context, query, refusal, title, bodyClasses, upload, tabs,
///   browse, search, features, favorites, labels, open, tabHtml}`. `{failed: true}` when the screen could not be
///   entered.
///
/// With the `screen` area unbound, the parts read in the screen (`upload`, from the `install_themes_tabs` filter, and
/// `tabHtml`) are `null` and `unavailable` is `["screen"]`.
pub fn theme_install_page(
    p: &ExtensionPorts,
    query: &[(String, String)],
) -> Result<PageAnswer, ExtError> {
    let h = p.helpers.as_ref();
    let own: Vec<(String, String)> = query
        .iter()
        .filter(|(key, _)| OWN.contains(&key.as_str()))
        .cloned()
        .collect();
    let own_value = Value::Map(
        own.iter()
            .map(|(key, value)| (key.clone(), Value::from(value.as_str())))
            .collect(),
    );
    let title = h.translate("Add Themes", None);
    // As theme-install.php.
    if !can(p, "install_themes") {
        let refusal = Value::map([
            ("status", Value::Int(403)),
            ("heading", Value::Null),
            (
                "message",
                Value::from(h.translate(
                    "Sorry, you are not allowed to install themes on this site.",
                    None,
                )),
            ),
        ]);
        let page = Value::map([
            ("context", Value::from("site")),
            ("query", own_value),
            ("refusal", refusal),
            ("title", Value::from(title)),
        ]);
        return checked(p, Ok(PageAnswer::Data(page)));
    }
    // The REST path is never the network admin (R11).
    if p.multisite {
        let target = redirect_target(
            &h.network_admin_url_to("theme-install.php"),
            &h.admin_url_to("theme-install.php"),
            h,
        );
        let answer = match target.redirect {
            Some(to) => PageAnswer::Redirect(to),
            None => PageAnswer::Data(Value::map([
                ("context", Value::from("site")),
                ("query", own_value),
                ("refusal", Value::Null),
                ("title", Value::from(title)),
                ("location", target.location.map_or(Value::Null, Value::from)),
            ])),
        };
        return checked(p, Ok(answer));
    }
    let own_query: BTreeMap<String, String> = own.iter().cloned().collect();
    let entry = ScreenEntry {
        screen_id: "theme-install".into(),
        query: own_query.clone(),
        pagenow: Some("theme-install.php".into()),
        hook_suffix: Some("theme-install.php".into()),
        plugin_page: None,
        title: None,
        parent_file: None,
        submenu_file: None,
        typenow: None,
        page_hook: None,
    };
    let page = match p.classic.enter_screen(&entry, None) {
        Ok(scope) => build(p, &own_query, own_value, &title, Some(scope.as_ref()))?,
        Err(AdminError::Unavailable { .. }) => {
            with_unavailable(build(p, &own_query, own_value, &title, None)?, &["screen"])
        }
        Err(_) => failed_page(),
    };
    checked(p, Ok(PageAnswer::Data(page)))
}

/// `_wp_admin_theme_install_build( $query, $title )`, in the entered screen (`None`: no screen, so nothing that runs
/// a hook in it).
fn build(
    p: &ExtensionPorts,
    query: &BTreeMap<String, String>,
    query_value: Value,
    title: &str,
    scope: Option<&dyn ScreenScope>,
) -> Result<Value, ExtError> {
    let h = p.helpers.as_ref();
    let x = |text: &str, context: &str| h.translate(text, Some(context));
    let browse_tabs = [
        ("popular", x("Popular", "themes")),
        ("new", x("Latest", "themes")),
        ("block-themes", x("Block Themes", "themes")),
        ("favorites", x("Favorites", "themes")),
    ];
    let tabs = browse_tabs
        .iter()
        .map(|(key, label)| {
            Value::map([
                ("key", Value::from(*key)),
                ("label", Value::from(label.as_str())),
            ])
        })
        .collect();
    let browse = query
        .get("browse")
        .filter(|browse| browse_tabs.iter().any(|(key, _)| key == browse))
        .map_or("popular", String::as_str);
    let tab = query
        .get("tab")
        .map(|tab| h.sanitize_text_field(tab))
        .unwrap_or_default();
    let open = query
        .get("theme")
        .map(|theme| h.sanitize_key(theme))
        .unwrap_or_default();
    let upload = match scope {
        Some(_) => upload(p, query, &tab)?,
        None => Value::Null,
    };
    let search = Value::map([
        (
            "term",
            Value::from(
                query
                    .get("search")
                    .map(|search| h.sanitize_text_field(search))
                    .unwrap_or_default(),
            ),
        ),
        ("label", Value::from(h.translate("Search Themes", None))),
        (
            "typeLabel",
            Value::from(h.translate("The search results will be updated as you type.", None)),
        ),
    ]);
    let features = features(p);
    let favorites = Value::map([
        ("user", Value::from(favorites_user(p))),
        (
            "help",
            Value::from(h.translate(
                "If you have marked themes as favorites on WordPress.org, you can browse them here.",
                None,
            )),
        ),
        (
            "label",
            Value::from(h.translate("Your WordPress.org username:", None)),
        ),
        ("button", Value::from(h.translate("Get Favorites", None))),
    ]);
    let labels = labels(p);
    // A plugin's tab; never the theme information's, whose core callback ends the request.
    let tab_html = match scope {
        Some(scope) if !tab.is_empty() && tab != "theme-information" => tab_html(p, scope, &tab),
        _ => Value::Null,
    };
    Ok(Value::map([
        ("context", Value::from("site")),
        ("query", query_value),
        ("refusal", Value::Null),
        ("title", Value::from(title)),
        (
            "bodyClasses",
            Value::List(vec![Value::from("theme-install-php")]),
        ),
        ("upload", upload),
        ("tabs", Value::List(tabs)),
        ("browse", Value::from(browse)),
        ("search", search),
        ("features", Value::List(features)),
        ("favorites", favorites),
        ("labels", labels),
        (
            "open",
            if open.is_empty() {
                Value::Null
            } else {
                Value::from(open)
            },
        ),
        ("tabHtml", tab_html),
    ]))
}

/// `_wp_admin_theme_install_upload( $query, $tab )`: the upload form, with `upload_themes` and the upload tab kept by
/// the `install_themes_tabs` filter; else `null`.
fn upload(
    p: &ExtensionPorts,
    query: &BTreeMap<String, String>,
    tab: &str,
) -> Result<Value, ExtError> {
    let h = p.helpers.as_ref();
    let tabs = p
        .hooks
        .apply_filters(
            "install_themes_tabs",
            &[Value::map([(
                "upload",
                Value::from(h.translate("Upload Theme", None)),
            )])],
        )
        .map_err(|failure| failed(p, failure))?;
    let upload_tab = match &tabs {
        Value::Map(tabs) => tabs.get("upload").cloned().unwrap_or(Value::Null),
        _ => Value::Null,
    };
    if is_empty(&upload_tab) || !can(p, "upload_themes") {
        return Ok(Value::Null);
    }
    Ok(Value::map([
        ("label", Value::from(h.translate("Upload Theme", None))),
        (
            "help",
            Value::from(h.translate(
                "If you have a theme in a .zip format, you may install or update it by uploading it here.",
                None,
            )),
        ),
        ("browseLabel", Value::from(h.translate("Browse Themes", None))),
        ("fileLabel", Value::from(h.translate("Theme zip file", None))),
        (
            "submitLabel",
            Value::from(h.translate("Install Now", Some("theme"))),
        ),
        (
            "open",
            Value::Bool(query.contains_key("upload") || tab == "upload"),
        ),
    ]))
}

/// `_wp_admin_theme_install_features()`: the core feature list (`get_theme_feature_list( false )`), each group
/// `{group, features: [{value, label}]}`.
fn features(p: &ExtensionPorts) -> Vec<Value> {
    p.helpers
        .theme_feature_list()
        .into_iter()
        .map(|(group, features)| {
            let features = features
                .into_iter()
                .map(|(value, label)| {
                    Value::map([("value", Value::from(value)), ("label", Value::from(label))])
                })
                .collect();
            Value::map([
                ("group", Value::from(group)),
                ("features", Value::List(features)),
            ])
        })
        .collect()
}

/// `(string) get_user_option( 'wporg_favorites' )`: the site's own option (the blog-prefixed key) before the global
/// one; `""` for none.
fn favorites_user(p: &ExtensionPorts) -> String {
    let user = p.helpers.current_user();
    if user == 0 {
        return String::new();
    }
    let user_type = MetaType::new("user").expect("the user meta type has a name");
    let prefixed = p.helpers.user_option_name("wporg_favorites");
    for key in [prefixed.as_str(), "wporg_favorites"] {
        let key = MetaKey::from(key);
        if p.meta
            .exists(&user_type, ObjectId(user), &key)
            .unwrap_or(false)
        {
            return p
                .meta
                .get(&user_type, ObjectId(user), Some(&key), true)
                .ok()
                .and_then(|value| scalar_string(&php_value(&value)))
                .unwrap_or_default();
        }
    }
    String::new()
}

/// `_wp_admin_theme_install_labels()`: `_wpThemeSettings.l10n` and the texts of the screen and its templates.
fn labels(p: &ExtensionPorts) -> Value {
    let h = p.helpers.as_ref();
    let t = |text: &str| Value::from(h.translate(text, None));
    let x = |text: &str, context: &str| Value::from(h.translate(text, Some(context)));
    let error = h.translate(
        "An unexpected error occurred. Something may be wrong with WordPress.org or this server&#8217;s configuration. If you continue to have problems, please try the <a href=\"%s\">support forums</a>.",
        None,
    );
    let forums = h.translate("https://wordpress.org/support/forums/", None);
    let error = h.kses(&error.replacen("%s", &forums, 1), &INLINE_MARKUP);
    Value::map([
        ("addNew", t("Add Theme")),
        ("search", t("Search Themes")),
        ("upload", t("Upload Theme")),
        ("back", t("Back")),
        ("error", Value::from(error)),
        ("tryAgain", t("Try Again")),
        ("themesFound", t("Number of Themes found: %d")),
        (
            "noThemesFound",
            t("No themes found. Try a different search."),
        ),
        ("themeViewed", t("Theme details: %s")),
        ("collapseSidebar", t("Collapse Sidebar")),
        ("expandSidebar", t("Expand Sidebar")),
        (
            "selectFeatureFilter",
            t("Select one or more Theme features to filter by"),
        ),
        ("noJs", t("The Theme Installer screen requires JavaScript.")),
        ("filterHeading", t("Filter themes list")),
        ("listHeading", t("Themes list")),
        ("featureFilter", t("Feature Filter")),
        ("applyFilters", t("Apply Filters")),
        ("clear", t("Clear")),
        ("clearFilters", t("Clear current filters")),
        ("filteringBy", t("Filtering by:")),
        ("editFilters", t("Edit Filters")),
        ("overlay", t("Browse Themes")),
        ("installed", x("Installed", "theme")),
        ("details", x("Details &amp; Preview", "theme")),
        ("by", t("By %s")),
        ("close", t("Close")),
        ("previous", x("Previous", "theme")),
        ("next", x("Next", "theme")),
        ("version", t("Version: %s")),
        ("collapse", t("Collapse")),
        ("previewFrame", x("Preview", "noun")),
    ])
}

/// `_wp_admin_theme_install_tab_html( $tab )`: what the callbacks of `install_themes_{$tab}` print, each captured on
/// its own in the screen; `null` without callbacks.
fn tab_html(p: &ExtensionPorts, scope: &dyn ScreenScope, tab: &str) -> Value {
    let hook = format!("install_themes_{tab}");
    if !p.helpers.has_callbacks_except(&hook, &[]) {
        return Value::Null;
    }
    let html: String = scope
        .capture_action(&hook, &[Value::Null], &[])
        .into_iter()
        .map(|capture| capture.html)
        .collect();
    Value::from(html)
}
