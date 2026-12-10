//! The Plugins list (`wp_admin_get_plugins_list()` and its rows, `wp-includes/admin/plugins-page.php`, over
//! `WP_Plugins_List_Table`) and the `plugins` part of a plugin route's answer (`_wp_admin_plugins_answer()`).
//!
//! The list is read as the classic table prepares it, in the entered `plugins` screen, each list table hook fired with
//! the table's arguments: `manage_plugins_columns`, `all_plugins`, `show_advanced_plugins`,
//! `show_network_active_plugins`, `auto_update_plugin`, `plugins_list`, `plugins_per_page`, `plugins_list_status_text`
//! and, when they have callbacks, `views_plugins`, `plugin_action_links`, `plugin_action_links_{file}`,
//! `plugin_row_meta`, `plugin_auto_update_setting_html`; the actions that print (`after_plugin_row_meta`,
//! `in_plugin_update_message-{file}`, `after_plugin_row`, `after_plugin_row_{file}`, `manage_plugins_custom_column`)
//! are captured in the screen. The functions here take no route type, so the page data of `plugins.php` reads the
//! same list (Q1).
//!
//! What the contracts do not carry reads as absent: no must-use plugins or drop-ins (`get_mu_plugins()`,
//! `get_dropins()`), no paused plugin (`is_plugin_paused()`), no plugin dependencies (`WP_Plugin_Dependencies`), an
//! uninstallable plugin only through the `uninstall_plugins` option (not an `uninstall.php`), the headers untranslated,
//! and the per page count without the user's screen option.

use std::collections::BTreeMap;
use std::time::{SystemTime, UNIX_EPOCH};

use indexmap::IndexMap;
use speedyspec_admin_contracts::{AdminError, ScreenEntry, ScreenScope, with_unavailable};
use speedyspec_admin_shell::ShellFailure;
use speedyspec_operation_contracts::Value;
use speedyspec_wp_plugins_contracts::{PluginData, Plugins};
use speedyspec_wp_updates_contracts::ExtensionKind;

use super::importer::plugin_slug;
use super::theme_card::{INLINE_MARKUP, list_table_text};
use crate::credentials::{hook_of, value_of};
use crate::value::{int_of, is_empty, scalar_string, urlencode};
use crate::{ExtError, ExtensionHelpers, ExtensionPorts, KsesList, checked, failed};

/// `_wp_admin_plugins_transient_args()`: the query arguments of a Plugins list URL that are not the list's own.
const TRANSIENT_ARGS: &[&str] = &[
    "error",
    "main",
    "charsout",
    "_error_nonce",
    "plugin",
    "deleted",
    "activate",
    "activate-multi",
    "deactivate",
    "deactivate-multi",
    "resume",
    "enabled-auto-update",
    "disabled-auto-update",
    "enabled-auto-update-multi",
    "disabled-auto-update-multi",
    "action",
    "action2",
    "_wpnonce",
    "rest_route",
];

/// `WEEK_IN_SECONDS`.
const WEEK_IN_SECONDS: i64 = 604_800;

/// The tags a plugin's name keeps (`_get_plugin_data_markup_translate()`'s `$allowed_tags_in_links`).
const TAGS_IN_LINKS: KsesList<'static> = KsesList::Tags(&[
    ("abbr", &["title"]),
    ("acronym", &["title"]),
    ("code", &[]),
    ("em", &[]),
    ("strong", &[]),
]);

/// The tags a plugin's author, description and version keep (`$allowed_tags`).
const TAGS: KsesList<'static> = KsesList::Tags(&[
    ("abbr", &["title"]),
    ("acronym", &["title"]),
    ("code", &[]),
    ("em", &[]),
    ("strong", &[]),
    ("a", &["href", "title"]),
]);

/// The tags a plugin's name keeps in its update row (`wp_plugin_update_row()`'s `$plugins_allowedtags`).
const UPDATE_ROW_TAGS: KsesList<'static> = KsesList::Tags(&[
    ("a", &["href", "title"]),
    ("abbr", &["title"]),
    ("acronym", &["title"]),
    ("code", &[]),
    ("em", &[]),
    ("strong", &[]),
]);

/// The Plugins list, as `wp_admin_get_plugins_list()` reads it, as far as a write's answer and the page's data share it.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct PluginsList {
    /// The list's query: the scalar arguments given, without the messages, nonce and action.
    pub query: BTreeMap<String, String>,
    /// What `plugins.php` dies with instead of the list (`status`, `heading`, `message`), or `None`.
    pub refusal: Option<Value>,
    /// The current view, as the table left it.
    pub status: String,
    /// The current page.
    pub page: i64,
    /// The number of pages.
    pub total_pages: i64,
    /// The number of plugins by view, in the table's order.
    pub totals: IndexMap<String, i64>,
    /// See `_wp_admin_plugins_list_views()`: `key`, `label`, `labelHtml`, `count`, `url`, `current`.
    pub views: Vec<Value>,
    /// The rows, in order, see `wp_admin_plugins_list_row()`.
    pub rows: Vec<Value>,
    /// The areas that were not bound, in the order they were needed.
    pub unavailable: Vec<&'static str>,
}

/// The `plugins` builder (`_wp_admin_plugins_answer()`): the written plugin's row, read again for the list's query
/// (`null` when it left the list), the views and their counts, the Plugins menu's update bubble and the title.
///
/// `{row, views, counts, menuCounts: {"plugins.php": n}, title: "Plugins"}`, with `unavailable` listing the areas not
/// bound (`plugins`, `screen`, `updates`); without the list (a refusal, or an area unbound) the row is `null` and the
/// views and counts empty.
pub fn plugins_part(
    p: &ExtensionPorts,
    plugin_file: &str,
    query: &BTreeMap<String, String>,
) -> Result<IndexMap<String, Value>, ExtError> {
    // The plugins as the write left them: delete_plugins() leaves the cached list.
    if let Some(plugins) = &p.plugins {
        plugins.clean_cache(false);
    }
    let mut list = plugins_list(p, query)?;
    // A page that no longer exists: the last.
    if past_the_last(&list, query) {
        let mut last = list.query.clone();
        last.insert("paged".into(), list.total_pages.to_string());
        list = plugins_list(p, &last)?;
    }
    let h = p.helpers.as_ref();
    let mut unavailable = list.unavailable.clone();
    // As wp-admin/menu.php counts the bubble of Plugins.
    let bubble = match &p.update_checks {
        Some(checks) if !p.multisite && can(p, "update_plugins", &[]) => {
            i64::try_from(checks.counts().plugins).unwrap_or(i64::MAX)
        }
        Some(_) => 0,
        None => {
            unavailable.push("updates");
            0
        }
    };
    let row = list
        .rows
        .iter()
        .find(|row| row.get("file") == Some(&Value::from(plugin_file)))
        .cloned()
        .unwrap_or(Value::Null);
    let counts = list
        .views
        .iter()
        .filter_map(|view| {
            let key = view.get("key").and_then(scalar_string)?;
            Some((key, view.get("count").cloned().unwrap_or(Value::Int(0))))
        })
        .collect();
    let part = Value::map([
        ("row", row),
        ("views", Value::List(list.views)),
        // `wp_list_pluck( $list['views'], 'count', 'key' )`: `[]` without views.
        ("counts", speedyspec_admin_shell::php_array(counts)),
        (
            "menuCounts",
            Value::map([("plugins.php", Value::Int(bubble))]),
        ),
        ("title", Value::from(h.translate("Plugins", None))),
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

/// Whether the query asks for a page past the last (`absint( paged ) > total_pages > 0`).
fn past_the_last(list: &PluginsList, query: &BTreeMap<String, String>) -> bool {
    query.get("paged").is_some_and(|paged| {
        int_of(paged).saturating_abs() > list.total_pages && list.total_pages > 0
    })
}

/// `wp_admin_get_plugins_list( $query )`: the Plugins list for the current user and the query, as the classic screen
/// shows it, read in the entered `plugins` screen after the update check (`load-plugins.php`). A user without
/// `activate_plugins` gets the refusal and no plugin; an unbound `plugins` or `screen` area leaves the list empty, an
/// unbound `updates` area reads no update. As the classic screen on load, the read forgets the recently active plugins
/// older than a week.
pub fn plugins_list(
    p: &ExtensionPorts,
    query: &BTreeMap<String, String>,
) -> Result<PluginsList, ExtError> {
    let h = p.helpers.as_ref();
    let list_query: BTreeMap<String, String> = query
        .iter()
        .filter(|(key, _)| !TRANSIENT_ARGS.contains(&key.as_str()))
        .map(|(key, value)| (key.clone(), value.clone()))
        .collect();
    let mut list = PluginsList {
        query: list_query,
        status: "all".into(),
        page: 1,
        ..PluginsList::default()
    };
    // As plugins.php.
    if !can(p, "activate_plugins", &[]) {
        list.refusal = Some(Value::map([
            ("status", Value::Int(403)),
            ("heading", Value::Null),
            (
                "message",
                Value::from(h.translate(
                    "Sorry, you are not allowed to manage plugins for this site.",
                    None,
                )),
            ),
        ]));
        return Ok(list);
    }
    let Some(plugins) = p.plugins.clone() else {
        list.unavailable.push("plugins");
        return Ok(list);
    };
    // As load-plugins.php: the update check.
    if let Some(checks) = &p.update_checks {
        checks.check_plugins();
    }
    let entry = ScreenEntry {
        screen_id: "plugins".into(),
        query: query.clone(),
        pagenow: Some("plugins.php".into()),
        hook_suffix: Some("plugins.php".into()),
        plugin_page: None,
        title: None,
        parent_file: None,
        submenu_file: None,
        typenow: None,
        page_hook: None,
    };
    let scope = match p.classic.enter_screen(&entry, None) {
        Ok(scope) => scope,
        Err(AdminError::Unavailable { .. }) => {
            list.unavailable.push("screen");
            return Ok(list);
        }
        // The screen could not be prepared: the list is not there.
        Err(_) => return Ok(list),
    };
    if p.update_checks.is_none() || p.auto_updates.is_none() {
        list.unavailable.push("updates");
    }
    let table = Table::new(p, query);
    let columns = table.columns(p);
    // As _wp_admin_prepare_list_table(): prepare_items() runs isolated (_wp_admin_capture_value()); a callback that
    // fails leaves no table, and the list is not there.
    let Ok(prepared) = table.prepare(p, plugins.as_ref()) else {
        return Ok(list);
    };
    list.status = prepared.status.clone();
    list.page = table.page;
    list.total_pages = prepared.total_pages;
    list.totals = prepared.totals.clone();
    list.views = views(p, &prepared);
    let mut html_ids = Vec::new();
    for (file, data) in &prepared.items {
        if scope.exited() {
            // The script is ending: nothing calls into PHP any more.
            break;
        }
        let row = Row {
            p,
            scope: scope.as_ref(),
            plugins: plugins.as_ref(),
            table: &table,
            prepared: &prepared,
            columns: &columns,
            file,
            data,
        };
        list.rows.push(row.build(&mut html_ids));
    }
    drop(scope);
    Ok(list)
}

/// `_wp_admin_plugins_row_incompatible()`: the notice of a plugin that does not work with this WordPress or PHP,
/// for the current user (`update_core`, `update_php`), inline markup; `None` for a compatible plugin.
pub(crate) fn incompatible(
    p: &ExtensionPorts,
    compatible_php: bool,
    compatible_wp: bool,
) -> Option<String> {
    if compatible_php && compatible_wp {
        return None;
    }
    let h = p.helpers.as_ref();
    let update_core = || h.admin_url_to("update-core.php");
    let update_php = || h.esc_url(&h.update_php_url());
    let annotation = || h.update_php_annotation(" ", "");
    let mut message;
    if !compatible_php && !compatible_wp {
        message = h.translate(
            "This plugin does not work with your versions of WordPress and PHP.",
            None,
        );
        if can(p, "update_core", &[]) && can(p, "update_php", &[]) {
            message.push(' ');
            message.push_str(
                &h.translate(
                    r#"<a href="%1$s">Please update WordPress</a>, and then <a href="%2$s">learn more about updating PHP</a>."#,
                    None,
                )
                .replacen("%1$s", &update_core(), 1)
                .replacen("%2$s", &update_php(), 1),
            );
            message.push_str(&annotation());
        } else if can(p, "update_core", &[]) {
            message.push(' ');
            message.push_str(
                &h.translate(r#"<a href="%s">Please update WordPress</a>."#, None)
                    .replacen("%s", &update_core(), 1),
            );
        } else if can(p, "update_php", &[]) {
            message.push(' ');
            message.push_str(
                &h.translate(r#"<a href="%s">Learn more about updating PHP</a>."#, None)
                    .replacen("%s", &update_php(), 1),
            );
            message.push_str(&annotation());
        }
    } else if !compatible_wp {
        message = h.translate(
            "This plugin does not work with your version of WordPress.",
            None,
        );
        if can(p, "update_core", &[]) {
            message.push(' ');
            message.push_str(
                &h.translate(r#"<a href="%s">Please update WordPress</a>."#, None)
                    .replacen("%s", &update_core(), 1),
            );
        }
    } else {
        message = h.translate("This plugin does not work with your version of PHP.", None);
        if can(p, "update_php", &[]) {
            message.push(' ');
            message.push_str(
                &h.translate(r#"<a href="%s">Learn more about updating PHP</a>."#, None)
                    .replacen("%s", &update_php(), 1),
            );
            message.push_str(&annotation());
        }
    }
    Some(inline_markup(h, &message))
}

/// The capability check for the current user.
fn can(p: &ExtensionPorts, cap: &str, args: &[Value]) -> bool {
    let user = Some(p.helpers.current_user()).filter(|user| *user > 0);
    p.identity.can(user, cap, args)
}

/// A filter's answer, or `fallback` when a callback failed (`_wp_admin_capture_value()`).
fn filter_or(p: &ExtensionPorts, hook: &str, args: &[Value], fallback: Value) -> Value {
    p.hooks.apply_filters(hook, args).unwrap_or(fallback)
}

/// A filter of the classic table that is not isolated: a callback that fails fails the read.
fn filter(p: &ExtensionPorts, hook: &str, args: &[Value]) -> Result<Value, ExtError> {
    p.hooks
        .apply_filters(hook, args)
        .map_err(|failure: ShellFailure| failed(p, failure))
}

/// `(array) $value`: a map as it is, a list with its indexes as keys, `null` empty, a scalar as `[0 => $value]`.
pub(crate) fn as_map(value: Value) -> IndexMap<String, Value> {
    match value {
        Value::Map(map) => map,
        Value::List(items) => items
            .into_iter()
            .enumerate()
            .map(|(i, v)| (i.to_string(), v))
            .collect(),
        Value::Null => IndexMap::new(),
        other => IndexMap::from([("0".to_owned(), other)]),
    }
}

/// `(string) $data[ $key ]` of a plugin's data; empty when missing or not a scalar.
fn text(data: &Value, key: &str) -> String {
    data.get(key).and_then(scalar_string).unwrap_or_default()
}

/// `! empty( $data[ $key ] )`.
fn filled(data: &Value, key: &str) -> bool {
    data.get(key).is_some_and(|v| !is_empty(v))
}

/// `_wp_admin_inline_markup()`.
fn inline_markup(h: &dyn ExtensionHelpers, html: &str) -> String {
    h.kses(html, &INLINE_MARKUP)
}

/// `_wp_admin_dashboard_text()`: character references decoded.
fn dashboard_text(h: &dyn ExtensionHelpers, text: &str) -> String {
    h.html_entity_decode(text)
}

/// `$response->{field}` of an update transient (an object read as a map): `response` or `no_update`, by plugin file.
fn transient_field(transient: &Option<Value>, field: &str, file: &str) -> Option<Value> {
    transient
        .as_ref()
        .and_then(|t| t.get(field))
        .and_then(|entries| entries.get(file))
        .cloned()
}

/// A plugin's header as `get_plugins()` keys it.
pub(crate) fn header(data: &PluginData) -> Value {
    Value::map([
        ("Name", Value::from(data.name.as_str())),
        ("PluginURI", Value::from(data.plugin_uri.as_str())),
        ("Version", Value::from(data.version.as_str())),
        ("Description", Value::from(data.description.as_str())),
        ("Author", Value::from(data.author.as_str())),
        ("AuthorURI", Value::from(data.author_uri.as_str())),
        ("TextDomain", Value::from(data.text_domain.as_str())),
        ("DomainPath", Value::from(data.domain_path.as_str())),
        ("Network", Value::Bool(data.network)),
        ("RequiresWP", Value::from(data.requires_wp.as_str())),
        ("RequiresPHP", Value::from(data.requires_php.as_str())),
        ("UpdateURI", Value::from(data.update_uri.as_str())),
        (
            "RequiresPlugins",
            Value::from(data.requires_plugins.join(", ")),
        ),
        ("Title", Value::from(data.title.as_str())),
        ("AuthorName", Value::from(data.author_name.as_str())),
    ])
}

/// `array_merge( $first, $second )` of two string-keyed arrays: `second` wins, a key keeps its first place.
fn merge(
    first: IndexMap<String, Value>,
    second: IndexMap<String, Value>,
) -> IndexMap<String, Value> {
    let mut merged = first;
    for (key, value) in second {
        merged.insert(key, value);
    }
    merged
}

/// `strcasecmp()`: bytes compared with ASCII letters folded to lower case.
fn strcasecmp(a: &str, b: &str) -> std::cmp::Ordering {
    a.bytes()
        .map(|c| c.to_ascii_lowercase())
        .cmp(b.bytes().map(|c| c.to_ascii_lowercase()))
}

/// The classic table's globals as its constructor sets them from the request.
struct Table {
    /// `$status`, before the search.
    status: String,
    /// `$page`.
    page: i64,
    /// `$s`: the search, URL-encoded.
    s: String,
    /// The search as given.
    search: String,
    orderby: String,
    order: String,
    /// `$this->show_autoupdates`.
    show_autoupdates: bool,
}

impl Table {
    fn new(p: &ExtensionPorts, query: &BTreeMap<String, String>) -> Table {
        let h = p.helpers.as_ref();
        let status = query
            .get("plugin_status")
            .map_or_else(|| "all".to_owned(), |status| h.sanitize_key(status));
        let search = query.get("s").cloned().unwrap_or_default();
        let given = |key: &str| {
            query
                .get(key)
                .filter(|v| !v.is_empty() && v.as_str() != "0")
                .map(|v| h.sanitize_text_field(v))
                .unwrap_or_default()
        };
        let show_autoupdates = p
            .auto_updates
            .as_ref()
            .is_some_and(|auto| auto.enabled_for(ExtensionKind::Plugin))
            && can(p, "update_plugins", &[])
            && !p.multisite;
        Table {
            status,
            page: query
                .get("paged")
                .map_or(0, |paged| int_of(paged).saturating_abs())
                .max(1),
            s: urlencode(&search),
            orderby: given("orderby"),
            order: given("order"),
            search,
            show_autoupdates,
        }
    }

    /// Whether the view is Must-Use or Drop-ins.
    fn special(status: &str) -> bool {
        matches!(status, "mustuse" | "dropins")
    }

    /// `get_column_info()`'s columns: `get_columns()` through `manage_plugins_columns` (a failing callback leaves the
    /// table's own), and the table's own keys.
    fn columns(&self, p: &ExtensionPorts) -> Columns {
        let h = p.helpers.as_ref();
        let special = Self::special(&self.status);
        let mut core = IndexMap::from([
            (
                "cb".to_owned(),
                Value::from(if special {
                    ""
                } else {
                    "<input type=\"checkbox\" />"
                }),
            ),
            ("name".to_owned(), Value::from(h.translate("Plugin", None))),
            (
                "description".to_owned(),
                Value::from(h.translate("Description", None)),
            ),
        ]);
        if self.show_autoupdates && !special {
            core.insert(
                "auto-updates".into(),
                Value::from(h.translate("Automatic Updates", None)),
            );
        }
        let own: Vec<String> = core.keys().cloned().collect();
        let filtered = as_map(filter_or(
            p,
            "manage_plugins_columns",
            &[Value::Map(core.clone())],
            Value::Map(core),
        ));
        Columns {
            keys: filtered.keys().cloned().collect(),
            own,
        }
    }

    /// `WP_Plugins_List_Table::prepare_items()`.
    fn prepare(&self, p: &ExtensionPorts, plugins: &dyn Plugins) -> Result<Prepared, ExtError> {
        let h = p.helpers.as_ref();
        let installed: IndexMap<String, Value> = plugins
            .all()
            .iter()
            .map(|plugin| (plugin.file.clone(), header(plugin)))
            .collect();
        let all = as_map(filter(p, "all_plugins", &[Value::Map(installed)])?);
        let mut lists: IndexMap<String, IndexMap<String, Value>> = [
            "all",
            "search",
            "active",
            "inactive",
            "recently_activated",
            "upgrade",
            "mustuse",
            "dropins",
            "paused",
        ]
        .into_iter()
        .map(|key| (key.to_owned(), IndexMap::new()))
        .collect();
        lists.insert("all".into(), all);
        let auto_updates: Vec<String> = if self.show_autoupdates {
            lists.insert("auto-update-enabled".into(), IndexMap::new());
            lists.insert("auto-update-disabled".into(), IndexMap::new());
            p.network_options
                .get_network_option(
                    None,
                    "auto_update_plugins",
                    Some(hook_of(&Value::List(Vec::new()))),
                )
                .map(|v| as_map(value_of(&v)))
                .unwrap_or_default()
                .values()
                .filter_map(|v| match v {
                    Value::String(s) => Some(s.clone()),
                    _ => None,
                })
                .collect()
        } else {
            Vec::new()
        };
        let can_update = can(p, "update_plugins", &[]);
        let transient = p
            .update_checks
            .as_ref()
            .and_then(|checks| checks.plugin_updates())
            .map(|t| crate::php_value(&t));
        if !p.multisite {
            // No must-use plugins or drop-ins: the contracts do not list them.
            filter(
                p,
                "show_advanced_plugins",
                &[Value::Bool(true), Value::from("mustuse")],
            )?;
            filter(
                p,
                "show_advanced_plugins",
                &[Value::Bool(true), Value::from("dropins")],
            )?;
            if can_update {
                let files: Vec<String> = lists["all"].keys().cloned().collect();
                for file in files {
                    if transient_field(&transient, "response", &file).is_some() {
                        let mut data = as_map(lists["all"][&file].clone());
                        data.insert("update".into(), Value::Bool(true));
                        lists["all"].insert(file.clone(), Value::Map(data.clone()));
                        lists["upgrade"].insert(file, Value::Map(data));
                    }
                }
            }
        }
        let show_network_active = !is_empty(&filter(
            p,
            "show_network_active_plugins",
            &[Value::Bool(can(p, "manage_network_plugins", &[]))],
        )?);
        let recently_activated = self.recently_activated(p);

        let files: Vec<String> = lists["all"].keys().cloned().collect();
        for file in files {
            let mut data = as_map(lists["all"][&file].clone());
            // Extra info if known: the plugin's own data wins.
            if let Some(info) = transient_field(&transient, "response", &file)
                .or_else(|| transient_field(&transient, "no_update", &file))
            {
                let mut first = as_map(info);
                first.insert("update-supported".into(), Value::Bool(true));
                data = merge(first, data);
            } else if !filled(&Value::Map(data.clone()), "update-supported") {
                data.insert("update-supported".into(), Value::Bool(false));
            }
            let mut payload = IndexMap::from([
                ("id".to_owned(), Value::from(file.as_str())),
                ("slug".to_owned(), Value::from("")),
                ("plugin".to_owned(), Value::from(file.as_str())),
                ("new_version".to_owned(), Value::from("")),
                ("url".to_owned(), Value::from("")),
                ("package".to_owned(), Value::from("")),
                ("icons".to_owned(), Value::List(Vec::new())),
                ("banners".to_owned(), Value::List(Vec::new())),
                ("banners_rtl".to_owned(), Value::List(Vec::new())),
                ("tested".to_owned(), Value::from("")),
                ("requires_php".to_owned(), Value::from("")),
                ("compatibility".to_owned(), Value::Map(IndexMap::new())),
            ]);
            for (key, value) in &data {
                payload.insert(key.clone(), value.clone());
            }
            // wp_is_auto_update_forced_for_item( 'plugin', null, $payload ).
            let forced = filter(p, "auto_update_plugin", &[Value::Null, Value::Map(payload)])?;
            if forced != Value::Null {
                data.insert("auto-update-forced".into(), forced);
            }
            let data_value = Value::Map(data.clone());
            lists["all"].insert(file.clone(), data_value.clone());
            if lists["upgrade"].contains_key(&file) {
                lists["upgrade"].insert(file.clone(), data_value.clone());
            }
            let validated = plugins.validate(&file).ok();
            let active = validated.as_ref().is_some_and(|f| plugins.is_active(f));
            let network_active = p.multisite
                && validated
                    .as_ref()
                    .is_some_and(|f| plugins.is_active_for_network(f));
            let network_only = p.multisite
                && validated
                    .as_ref()
                    .is_some_and(|f| plugins.is_network_only(f));
            if network_only && !active {
                if show_network_active {
                    lists["inactive"].insert(file.clone(), data_value.clone());
                } else {
                    lists["all"].shift_remove(&file);
                }
            } else if network_active {
                if show_network_active {
                    lists["active"].insert(file.clone(), data_value.clone());
                } else {
                    lists["all"].shift_remove(&file);
                }
            } else if active {
                // No paused plugin: the contracts do not report them.
                lists["active"].insert(file.clone(), data_value.clone());
            } else {
                if recently_activated.contains_key(&file) {
                    lists["recently_activated"].insert(file.clone(), data_value.clone());
                }
                lists["inactive"].insert(file.clone(), data_value.clone());
            }
            if self.show_autoupdates {
                let mut enabled = auto_updates.contains(&file)
                    && data.get("update-supported").is_some_and(|v| !is_empty(v));
                if let Some(forced) = data.get("auto-update-forced") {
                    enabled = !is_empty(forced);
                }
                let list = if enabled {
                    "auto-update-enabled"
                } else {
                    "auto-update-disabled"
                };
                lists[list].insert(file.clone(), data_value);
            }
        }

        let mut status = self.status.clone();
        if !self.s.is_empty() {
            status = "search".into();
            let needle = self.search.to_lowercase();
            let found: IndexMap<String, Value> = lists["all"]
                .iter()
                .filter(|(_, data)| {
                    as_map((*data).clone()).values().any(|value| match value {
                        Value::String(value) => {
                            h.strip_all_tags(value).to_lowercase().contains(&needle)
                        }
                        _ => false,
                    })
                })
                .map(|(file, data)| (file.clone(), data.clone()))
                .collect();
            lists.insert("search".into(), found);
        }

        let filtered = filter(
            p,
            "plugins_list",
            &[Value::Map(
                lists
                    .into_iter()
                    .map(|(key, list)| (key, Value::Map(list)))
                    .collect(),
            )],
        )?;
        let lists: IndexMap<String, IndexMap<String, Value>> = as_map(filtered)
            .into_iter()
            .map(|(key, list)| (key, as_map(list)))
            .collect();
        let totals: IndexMap<String, i64> = lists
            .iter()
            .map(|(key, list)| (key.clone(), list.len() as i64))
            .collect();
        if lists.get(&status).is_none_or(IndexMap::is_empty)
            && !matches!(status.as_str(), "all" | "search")
        {
            status = "all".into();
        }
        let mut items: Vec<(String, Value)> = lists
            .get(&status)
            .map(|list| {
                list.iter()
                    .map(|(file, data)| (file.clone(), markup_translate(h, data)))
                    .collect()
            })
            .unwrap_or_default();
        let total = totals.get(&status).copied().unwrap_or(0);
        let orderby = if self.orderby.is_empty() {
            "Name".to_owned()
        } else {
            let mut chars = self.orderby.chars();
            chars
                .next()
                .map(|first| first.to_ascii_uppercase().to_string() + chars.as_str())
                .unwrap_or_default()
        };
        let descending = self.order.to_uppercase() == "DESC";
        items.sort_by(|(_, a), (_, b)| {
            let (a, b) = (
                a.get(&orderby).cloned().unwrap_or_default(),
                b.get(&orderby).cloned().unwrap_or_default(),
            );
            if a == b {
                return std::cmp::Ordering::Equal;
            }
            let (a, b) = (
                scalar_string(&a).unwrap_or_default(),
                scalar_string(&b).unwrap_or_default(),
            );
            if descending {
                strcasecmp(&b, &a)
            } else {
                strcasecmp(&a, &b)
            }
        });
        // get_items_per_page( 'plugins_per_page', 999 ), without the user's screen option.
        let per_page = crate::value::int_value(&filter(p, "plugins_per_page", &[Value::Int(999)])?);
        let per_page = per_page.max(1);
        if total > per_page {
            let start =
                usize::try_from((self.page - 1).saturating_mul(per_page)).unwrap_or(usize::MAX);
            items = items
                .into_iter()
                .skip(start)
                .take(usize::try_from(per_page).unwrap_or(usize::MAX))
                .collect();
        }
        Ok(Prepared {
            status,
            totals,
            items,
            total_pages: total / per_page + i64::from(total % per_page != 0),
        })
    }

    /// The `recently_activated` option without what is older than a week, written back as the table does.
    fn recently_activated(&self, p: &ExtensionPorts) -> IndexMap<String, Value> {
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |d| i64::try_from(d.as_secs()).unwrap_or(i64::MAX));
        let stored = p
            .options
            .get_option(
                "recently_activated",
                Some(hook_of(&Value::List(Vec::new()))),
            )
            .map(|v| as_map(value_of(&v)))
            .unwrap_or_default();
        let kept: IndexMap<String, Value> = stored
            .into_iter()
            .filter(|(_, time)| matches!(time, Value::Int(t) if t.saturating_add(WEEK_IN_SECONDS) >= now))
            .collect();
        let _ = p.options.update_option(
            "recently_activated",
            hook_of(&Value::Map(kept.clone())),
            hook_of(&Value::Bool(false)),
        );
        kept
    }
}

/// The table's columns after the filter, and its own.
struct Columns {
    keys: Vec<String>,
    own: Vec<String>,
}

impl Columns {
    /// The plugin columns: those the table does not declare, without `cb`.
    fn custom(&self) -> impl Iterator<Item = &String> {
        self.keys
            .iter()
            .filter(|key| !self.own.contains(key) && key.as_str() != "cb")
    }
}

/// What `prepare_items()` left: the view, the totals, the page's items.
struct Prepared {
    status: String,
    totals: IndexMap<String, i64>,
    items: Vec<(String, Value)>,
    total_pages: i64,
}

/// `_get_plugin_data_markup_translate( $file, $data, false, true )`: the headers sanitized (not translated).
fn markup_translate(h: &dyn ExtensionHelpers, data: &Value) -> Value {
    let mut data = as_map(data.clone());
    let get = |data: &IndexMap<String, Value>, key: &str| {
        data.get(key).and_then(scalar_string).unwrap_or_default()
    };
    let name = h.kses(&get(&data, "Name"), &TAGS_IN_LINKS);
    let author = h.kses(&get(&data, "Author"), &TAGS);
    data.insert("Name".into(), Value::from(name.as_str()));
    data.insert("Author".into(), Value::from(author.as_str()));
    let description = h.kses(&get(&data, "Description"), &TAGS);
    data.insert("Description".into(), Value::from(description));
    let version = h.kses(&get(&data, "Version"), &TAGS);
    data.insert("Version".into(), Value::from(version));
    let plugin_uri = h.esc_url(&get(&data, "PluginURI"));
    data.insert("PluginURI".into(), Value::from(plugin_uri));
    let author_uri = h.esc_url(&get(&data, "AuthorURI"));
    data.insert("AuthorURI".into(), Value::from(author_uri));
    data.insert("Title".into(), Value::from(name));
    data.insert("AuthorName".into(), Value::from(author));
    Value::Map(data)
}

/// `_wp_admin_plugins_list_views()`: the views of `get_views()` (each view with plugins, not the search), after
/// `views_plugins` when it has callbacks.
fn views(p: &ExtensionPorts, prepared: &Prepared) -> Vec<Value> {
    let h = p.helpers.as_ref();
    let mut links: Vec<(String, String, String)> = Vec::new();
    for (kind, count) in &prepared.totals {
        if *count == 0 {
            continue;
        }
        let plural = |single: &str, plural: &str| h.translate_plural(single, plural, *count, None);
        let text = match kind.as_str() {
            "all" => h.translate_plural(
                r#"All <span class="count">(%s)</span>"#,
                r#"All <span class="count">(%s)</span>"#,
                *count,
                Some("plugins"),
            ),
            "active" => plural(
                r#"Active <span class="count">(%s)</span>"#,
                r#"Active <span class="count">(%s)</span>"#,
            ),
            "recently_activated" => plural(
                r#"Recently Active <span class="count">(%s)</span>"#,
                r#"Recently Active <span class="count">(%s)</span>"#,
            ),
            "inactive" => plural(
                r#"Inactive <span class="count">(%s)</span>"#,
                r#"Inactive <span class="count">(%s)</span>"#,
            ),
            "mustuse" => plural(
                r#"Must-Use <span class="count">(%s)</span>"#,
                r#"Must-Use <span class="count">(%s)</span>"#,
            ),
            "dropins" => plural(
                r#"Drop-in <span class="count">(%s)</span>"#,
                r#"Drop-ins <span class="count">(%s)</span>"#,
            ),
            "paused" => plural(
                r#"Paused <span class="count">(%s)</span>"#,
                r#"Paused <span class="count">(%s)</span>"#,
            ),
            "upgrade" => plural(
                r#"Update Available <span class="count">(%s)</span>"#,
                r#"Update Available <span class="count">(%s)</span>"#,
            ),
            "auto-update-enabled" => plural(
                r#"Auto-updates Enabled <span class="count">(%s)</span>"#,
                r#"Auto-updates Enabled <span class="count">(%s)</span>"#,
            ),
            "auto-update-disabled" => plural(
                r#"Auto-updates Disabled <span class="count">(%s)</span>"#,
                r#"Auto-updates Disabled <span class="count">(%s)</span>"#,
            ),
            _ => {
                let filtered = filter_or(
                    p,
                    "plugins_list_status_text",
                    &[
                        Value::from(""),
                        Value::Int(*count),
                        Value::from(kind.as_str()),
                    ],
                    Value::from(""),
                );
                let text = match filtered {
                    Value::String(text) if !text.is_empty() && text != "0" => text,
                    _ => kind.clone(),
                };
                format!(
                    r#"{} <span class="count">({})</span>"#,
                    h.esc_html(&text),
                    h.number_format_i18n(*count as f64)
                )
            }
        };
        if kind != "search" {
            let label = text.replacen("%s", &h.number_format_i18n(*count as f64), 1);
            links.push((
                kind.clone(),
                format!("plugins.php?plugin_status={kind}"),
                label,
            ));
        }
    }
    if h.has_callbacks_except("views_plugins", &[]) {
        // get_views_links(), for the filter; what it answers is the page's to show.
        let html: IndexMap<String, Value> = links
            .iter()
            .filter(|(_, _, label)| !label.trim().is_empty())
            .map(|(kind, url, label)| {
                let current = if *kind == prepared.status {
                    r#" class="current" aria-current="page""#
                } else {
                    ""
                };
                (
                    kind.clone(),
                    Value::from(format!(
                        r#"<a href="{}"{current}>{label}</a>"#,
                        h.esc_url(url)
                    )),
                )
            })
            .collect();
        let _ = p.hooks.apply_filters("views_plugins", &[Value::Map(html)]);
    }
    links
        .into_iter()
        .map(|(kind, url, label)| {
            Value::map([
                ("key", Value::from(kind.as_str())),
                ("label", Value::from(list_table_text(h, &label))),
                ("labelHtml", Value::from(label)),
                (
                    "count",
                    Value::Int(prepared.totals.get(&kind).copied().unwrap_or(0)),
                ),
                ("url", Value::from(url)),
                ("current", Value::Bool(kind == prepared.status)),
            ])
        })
        .collect()
}

/// One row being built (`wp_admin_plugins_list_row()`).
struct Row<'a> {
    p: &'a ExtensionPorts,
    scope: &'a dyn ScreenScope,
    plugins: &'a dyn Plugins,
    table: &'a Table,
    prepared: &'a Prepared,
    columns: &'a Columns,
    file: &'a str,
    data: &'a Value,
}

/// An action of a row: its data, and its classic link (what `plugin_action_links` gets).
struct Action {
    key: &'static str,
    data: Value,
    html: String,
}

impl Row<'_> {
    fn h(&self) -> &dyn ExtensionHelpers {
        self.p.helpers.as_ref()
    }

    fn context(&self) -> &str {
        &self.prepared.status
    }

    fn file_arg(&self) -> Value {
        Value::from(self.file)
    }

    /// `( $plugin_file, $plugin_data, $context )`, as the row's hooks get them.
    fn hook_args(&self) -> [Value; 3] {
        [
            self.file_arg(),
            self.data.clone(),
            Value::from(self.context()),
        ]
    }

    fn build(&self, html_ids: &mut Vec<String>) -> Value {
        let h = self.h();
        let plugin_slug_or_name = match self.data.get("slug").and_then(scalar_string) {
            Some(slug) => slug,
            None => h.sanitize_title(&text(self.data, "Name")),
        };
        // As single_row(): the HTML id is unique.
        let mut html_id = plugin_slug_or_name.clone();
        let mut suffix = 2;
        while html_ids.contains(&html_id) {
            html_id = format!("{plugin_slug_or_name}-{suffix}");
            suffix += 1;
        }
        html_ids.push(html_id.clone());

        let compatible_php = h.php_version_compatible(&text(self.data, "RequiresPHP"));
        let compatible_wp = h.wp_version_compatible(&text(self.data, "RequiresWP"));
        let validated = self.plugins.validate(self.file).ok();
        let (is_active, network_active, network_only) = if self.context() == "mustuse" {
            (true, false, false)
        } else {
            let active = validated
                .as_ref()
                .is_some_and(|f| self.plugins.is_active(f));
            let network_active = self.p.multisite
                && validated
                    .as_ref()
                    .is_some_and(|f| self.plugins.is_active_for_network(f));
            let network_only = self.p.multisite
                && validated
                    .as_ref()
                    .is_some_and(|f| self.plugins.is_network_only(f))
                && !active;
            (active, network_active, network_only)
        };
        let plugin_name = text(self.data, "Name");
        let description = format!(
            "<p>{}</p>",
            if filled(self.data, "Description") {
                text(self.data, "Description")
            } else {
                "&nbsp;".to_owned()
            }
        );
        let actions = self.actions(&html_id, is_active, network_active, network_only);
        let actions_html = if h.has_callbacks_except("plugin_action_links", &[])
            || h.has_callbacks_except(&format!("plugin_action_links_{}", self.file), &[])
        {
            self.actions_html(&actions)
        } else {
            None
        };
        let mut classes = vec![Value::from(if is_active { "active" } else { "inactive" })];
        let upgrade = self.prepared.totals.get("upgrade").copied().unwrap_or(0);
        if (upgrade > 0 && filled(self.data, "update")) || !compatible_php || !compatible_wp {
            classes.push(Value::from("update"));
        }
        if self.uninstallable() {
            classes.push(Value::from("is-uninstallable"));
        }
        let selectable =
            !(network_active || network_only || Table::special(self.context()) || !compatible_php);
        let (meta, meta_html) = self.meta(&plugin_name);
        let after_meta = self.hook_html(
            "after_plugin_row_meta",
            &[self.file_arg(), self.data.clone()],
            &[],
        );
        let author = filled(self.data, "Author").then(|| {
            Value::map([
                (
                    "name",
                    Value::from(list_table_text(h, &text(self.data, "Author"))),
                ),
                (
                    "url",
                    if filled(self.data, "AuthorURI") {
                        Value::from(dashboard_text(h, &text(self.data, "AuthorURI")))
                    } else {
                        Value::Null
                    },
                ),
            ])
        });
        let checkbox_label = list_table_text(
            h,
            &h.translate("Select %s", None)
                .replacen("%s", &plugin_name, 1),
        );
        Value::map([
            ("id", Value::from(plugin_slug_or_name)),
            ("file", self.file_arg()),
            ("slug", Value::from(plugin_slug(self.file))),
            ("classes", Value::List(classes)),
            ("selectable", Value::Bool(selectable)),
            // No plugin dependencies: the contracts do not report them.
            ("checkboxDisabled", Value::Bool(false)),
            ("checkboxLabel", Value::from(checkbox_label)),
            ("rowHeaderLabel", Value::from(plugin_name.as_str())),
            (
                "name",
                Value::from(list_table_text(h, &plugin_name.replace("<br />", "\n"))),
            ),
            ("description", Value::from(inline_markup(h, &description))),
            (
                "version",
                Value::from(list_table_text(h, &text(self.data, "Version"))),
            ),
            ("author", author.unwrap_or(Value::Null)),
            (
                "actions",
                Value::List(actions.iter().map(|a| a.data.clone()).collect()),
            ),
            ("actionsHtml", actions_html.map_or(Value::Null, Value::from)),
            ("meta", Value::List(meta)),
            ("metaHtml", meta_html.map_or(Value::Null, Value::from)),
            (
                "afterMetaHtml",
                after_meta.map_or(Value::Null, |(html, _)| Value::from(html)),
            ),
            (
                "dependencies",
                Value::map([
                    ("requires", Value::Null),
                    ("requiredBy", Value::Null),
                    ("error", Value::Null),
                ]),
            ),
            ("autoUpdate", self.auto_update()),
            ("update", self.update()),
            (
                "incompatible",
                incompatible(self.p, compatible_php, compatible_wp)
                    .map_or(Value::Null, Value::from),
            ),
            // No paused plugin: the contracts do not report them.
            ("paused", Value::Null),
            (
                "afterHtml",
                self.after_html().map_or(Value::Null, Value::from),
            ),
            ("cells", self.cells()),
        ])
    }

    /// `is_uninstallable_plugin()`, as far as the `uninstall_plugins` option tells it.
    fn uninstallable(&self) -> bool {
        self.p
            .options
            .get_option("uninstall_plugins", Some(hook_of(&Value::List(Vec::new()))))
            .map(|v| as_map(value_of(&v)).contains_key(self.file))
            .unwrap_or(false)
    }

    /// `_wp_admin_plugins_row_actions()`.
    fn actions(
        &self,
        html_id: &str,
        is_active: bool,
        network_active: bool,
        network_only: bool,
    ) -> Vec<Action> {
        let h = self.h();
        let name = text(self.data, "Name");
        let file = self.file;
        let context = self.context().to_owned();
        let shown =
            |key: &'static str, text: String, html: String, reason: Option<String>| Action {
                key,
                data: Value::map([
                    ("action", Value::from(key)),
                    ("text", Value::from(text)),
                    ("ariaLabel", Value::Null),
                    ("htmlId", Value::Null),
                    ("request", Value::Null),
                    ("disabled", Value::Bool(true)),
                    ("reason", reason.map_or(Value::Null, Value::from)),
                    ("confirm", Value::Null),
                ]),
                html,
            };
        let linked = |key: &'static str,
                      text: String,
                      aria_label: String,
                      link_class: &str,
                      url: String,
                      route: &str,
                      confirm: Option<String>| {
            let id = format!("{key}-{html_id}");
            let class = if link_class.is_empty() {
                String::new()
            } else {
                format!(r#" class="{link_class}""#)
            };
            Action {
                key,
                html: format!(
                    r#"<a href="{url}" id="{}"{class} aria-label="{}">{text}</a>"#,
                    h.esc_attr(&id),
                    h.esc_attr(&aria_label)
                ),
                data: Value::map([
                    ("action", Value::from(key)),
                    ("text", Value::from(text)),
                    ("ariaLabel", Value::from(aria_label)),
                    ("htmlId", Value::from(id)),
                    (
                        "request",
                        Value::map([
                            ("method", Value::from("POST")),
                            ("path", Value::from(route)),
                            ("body", Value::map([("plugin", Value::from(file))])),
                        ]),
                    ),
                    ("disabled", Value::Bool(false)),
                    ("reason", Value::Null),
                    ("confirm", confirm.map_or(Value::Null, Value::from)),
                ]),
            }
        };
        let url = |action: &str, extra: &str| {
            let plugin = if extra.is_empty() {
                format!("&amp;plugin={}", urlencode(file))
            } else {
                extra.to_owned()
            };
            format!(
                "plugins.php?action={action}{plugin}&amp;plugin_status={context}&amp;paged={}&amp;s={}",
                self.table.page, self.table.s
            )
        };
        let named = |text: &str| h.translate(text, Some("plugin")).replacen("%s", &name, 1);

        if Table::special(&context) {
            return Vec::new();
        }
        if network_active {
            let text = h.translate("Network Active", None);
            return vec![shown("network_active", text.clone(), text, None)];
        }
        if network_only {
            let text = h.translate("Network Only", None);
            return vec![shown("network_only", text.clone(), text, None)];
        }
        let file_arg = [Value::from(file)];
        // As single_row(): deactivate, activate, delete (then resume, for a paused plugin: the contracts report none).
        let mut deactivate = None;
        let mut activate = None;
        let mut delete = None;
        if is_active {
            if can(self.p, "deactivate_plugin", &file_arg) {
                deactivate = Some(linked(
                    "deactivate",
                    h.translate("Deactivate", None),
                    named("Deactivate %s"),
                    "",
                    h.nonce_url(&url("deactivate", ""), &format!("deactivate-plugin_{file}")),
                    "plugins/deactivate",
                    None,
                ));
            }
        } else {
            if can(self.p, "activate_plugin", &file_arg) {
                let compatible = h.php_version_compatible(&text(self.data, "RequiresPHP"))
                    && h.wp_version_compatible(&text(self.data, "RequiresWP"));
                activate = Some(if compatible {
                    linked(
                        "activate",
                        h.translate("Activate", Some("plugin")),
                        named("Activate %s"),
                        "edit",
                        h.nonce_url(&url("activate", ""), &format!("activate-plugin_{file}")),
                        "plugins/activate",
                        None,
                    )
                } else {
                    let text = h.translate("Cannot Activate", Some("plugin"));
                    shown(
                        "activate",
                        text.clone(),
                        format!("<span>{text}</span>"),
                        None,
                    )
                });
            }
            if !self.p.multisite && can(self.p, "delete_plugins", &[]) {
                let plain = list_table_text(h, &name);
                // As updates.js asks before it deletes.
                let confirm = if self.uninstallable() {
                    h.translate("Are you sure you want to delete %s and its data?", None)
                } else {
                    h.translate("Are you sure you want to delete %s?", None)
                }
                .replacen("%s", &plain, 1);
                delete = Some(linked(
                    "delete",
                    h.translate("Delete", None),
                    named("Delete %s"),
                    "delete",
                    h.nonce_url(
                        &url(
                            "delete-selected",
                            &format!("&amp;checked[]={}", urlencode(file)),
                        ),
                        "bulk-plugins",
                    ),
                    "plugins/delete",
                    Some(confirm),
                ));
            }
        }
        [deactivate, activate, delete]
            .into_iter()
            .flatten()
            .collect()
    }

    /// `_wp_admin_plugins_row_actions_html()`: the actions after `plugin_action_links` and
    /// `plugin_action_links_{file}` (a failing filter leaves them as they were), as `row_actions()` prints them inside
    /// `div.row-actions`; `None` when none is left.
    fn actions_html(&self, actions: &[Action]) -> Option<String> {
        let links: IndexMap<String, Value> = actions
            .iter()
            .map(|a| (a.key.to_owned(), Value::from(a.html.as_str())))
            .collect();
        let [file, data, context] = self.hook_args();
        let filtered = self
            .p
            .hooks
            .apply_filters(
                "plugin_action_links",
                &[
                    Value::Map(links.clone()),
                    file.clone(),
                    data.clone(),
                    context.clone(),
                ],
            )
            .and_then(|links| {
                self.p.hooks.apply_filters(
                    &format!("plugin_action_links_{}", self.file),
                    &[links, file, data, context],
                )
            })
            .map(as_map)
            .unwrap_or(links);
        if filtered.is_empty() {
            return None;
        }
        let count = filtered.len();
        Some(
            filtered
                .iter()
                .enumerate()
                .map(|(i, (key, link))| {
                    let separator = if i + 1 < count { " | " } else { "" };
                    let link = scalar_string(link).unwrap_or_else(|| "Array".into());
                    format!("<span class='{key}'>{link}{separator}</span>")
                })
                .collect(),
        )
    }

    /// `_wp_admin_plugins_row_meta()`: the meta line, and the line after `plugin_row_meta` when it has callbacks.
    fn meta(&self, plugin_name: &str) -> (Vec<Value>, Option<String>) {
        let h = self.h();
        let mut meta = Vec::new();
        let mut links = Vec::new();
        let mut item = |kind: &str,
                        text: String,
                        html: String,
                        url: Option<String>,
                        slug: Option<String>,
                        aria_label: Option<String>| {
            meta.push(Value::map([
                ("kind", Value::from(kind)),
                ("text", Value::from(text)),
                ("url", url.map_or(Value::Null, Value::from)),
                ("slug", slug.map_or(Value::Null, Value::from)),
                ("ariaLabel", aria_label.map_or(Value::Null, Value::from)),
            ]));
            links.push(Value::from(html));
        };
        if filled(self.data, "Version") {
            let version =
                h.translate("Version %s", None)
                    .replacen("%s", &text(self.data, "Version"), 1);
            item(
                "version",
                list_table_text(h, &version),
                version,
                None,
                None,
                None,
            );
        }
        if filled(self.data, "Author") {
            let mut author = text(self.data, "Author");
            if filled(self.data, "AuthorURI") {
                author = format!(r#"<a href="{}">{author}</a>"#, text(self.data, "AuthorURI"));
            }
            let by = h.translate("By %s", None).replacen("%s", &author, 1);
            let url = filled(self.data, "AuthorURI")
                .then(|| dashboard_text(h, &text(self.data, "AuthorURI")));
            item("author", list_table_text(h, &by), by, url, None, None);
        }
        if self.data.get("slug").is_some_and(|v| *v != Value::Null)
            && can(self.p, "install_plugins", &[])
        {
            let slug = text(self.data, "slug");
            let aria_label =
                h.translate("More information about %s", None)
                    .replacen("%s", plugin_name, 1);
            let label = h.translate("View details", None);
            let html = format!(
                r#"<a href="{}" class="thickbox open-plugin-details-modal" aria-label="{}" data-title="{}">{label}</a>"#,
                h.esc_url(&h.admin_url_to(&format!(
                    "plugin-install.php?tab=plugin-information&plugin={slug}&TB_iframe=true&width=600&height=550"
                ))),
                h.esc_attr(&aria_label),
                h.esc_attr(plugin_name),
            );
            item(
                "details",
                label,
                html,
                Some(format!(
                    "plugin-install.php?tab=plugin-information&plugin={}",
                    crate::value::rawurlencode(&slug)
                )),
                Some(slug),
                Some(aria_label),
            );
        } else if filled(self.data, "PluginURI") {
            let aria_label =
                h.translate("Visit plugin site for %s", None)
                    .replacen("%s", plugin_name, 1);
            let label = h.translate("Visit plugin site", None);
            let site = h.esc_url(&text(self.data, "PluginURI"));
            let html = format!(
                r#"<a href="{site}" aria-label="{}">{label}</a>"#,
                h.esc_attr(&aria_label)
            );
            item(
                "site",
                label,
                html,
                Some(dashboard_text(h, &site)),
                None,
                Some(aria_label),
            );
        }
        if !h.has_callbacks_except("plugin_row_meta", &[]) {
            return (meta, None);
        }
        let [file, data, context] = self.hook_args();
        let filtered = filter_or(
            self.p,
            "plugin_row_meta",
            &[Value::List(links.clone()), file, data, context],
            Value::List(links),
        );
        let line: Vec<String> = as_map(filtered)
            .values()
            .map(|link| scalar_string(link).unwrap_or_else(|| "Array".into()))
            .collect();
        (meta, Some(line.join(" | ")))
    }

    /// `_wp_admin_plugins_row_auto_update()`: the auto-updates cell, where the table shows the column.
    fn auto_update(&self) -> Value {
        let h = self.h();
        let Some(auto_updates) = &self.p.auto_updates else {
            return Value::Null;
        };
        if !self.table.show_autoupdates
            || Table::special(self.context())
            || !self.columns.keys.iter().any(|key| key == "auto-updates")
        {
            return Value::Null;
        }
        let enabled_files: Vec<Value> = self
            .p
            .network_options
            .get_network_option(
                None,
                "auto_update_plugins",
                Some(hook_of(&Value::List(Vec::new()))),
            )
            .map(|v| as_map(value_of(&v)).into_values().collect())
            .unwrap_or_default();
        let forced = self.data.get("auto-update-forced");
        let (enabled, text_, action) = if let Some(forced) = forced {
            let enabled = !is_empty(forced);
            let text = if enabled {
                h.translate("Auto-updates enabled", None)
            } else {
                h.translate("Auto-updates disabled", None)
            };
            (enabled, text, "unavailable")
        } else if !filled(self.data, "update-supported") {
            (false, String::new(), "unavailable")
        } else if enabled_files.contains(&Value::from(self.file)) {
            (true, h.translate("Disable auto-updates", None), "disable")
        } else {
            (false, h.translate("Enable auto-updates", None), "enable")
        };
        let message =
            filled(self.data, "update").then(|| auto_updates.message(ExtensionKind::Plugin));
        let mut html = None;
        if h.has_callbacks_except("plugin_auto_update_setting_html", &[]) {
            // As single_row() builds the cell for the filter.
            let mut parts = Vec::new();
            if action == "unavailable" {
                parts.push(format!(r#"<span class="label">{text_}</span>"#));
            } else {
                let url = format!(
                    "plugins.php?action={action}-auto-update&plugin={}&paged={}&plugin_status={}",
                    self.file,
                    self.table.page,
                    self.context()
                );
                parts.push(format!(
                    r#"<a href="{}" class="toggle-auto-update aria-button-if-js" data-wp-action="{action}">"#,
                    h.nonce_url(&url, "updates")
                ));
                parts.push(
                    r#"<span class="dashicons dashicons-update spin hidden" aria-hidden="true"></span>"#
                        .to_owned(),
                );
                parts.push(format!(r#"<span class="label">{text_}</span>"#));
                parts.push("</a>".to_owned());
            }
            if let Some(message) = &message {
                let hidden = if action == "disable" { "" } else { " hidden" };
                parts.push(format!(
                    r#"<div class="auto-update-time{hidden}">{message}</div>"#
                ));
            }
            let default = parts.concat();
            let filtered = filter_or(
                self.p,
                "plugin_auto_update_setting_html",
                &[
                    Value::from(default.as_str()),
                    self.file_arg(),
                    self.data.clone(),
                ],
                Value::from(default.as_str()),
            );
            html = Some(scalar_string(&filtered).unwrap_or_default());
        }
        let request = if action == "unavailable" {
            Value::Null
        } else {
            Value::map([
                ("method", Value::from("POST")),
                ("path", Value::from("plugins/auto-updates")),
                (
                    "body",
                    Value::map([("plugin", self.file_arg()), ("state", Value::from(action))]),
                ),
            ])
        };
        Value::map([
            ("enabled", Value::Bool(enabled)),
            ("forced", Value::Bool(forced.is_some())),
            ("text", Value::from(text_)),
            ("request", request),
            (
                "nextUpdate",
                message
                    .as_deref()
                    .map_or(Value::Null, |m| Value::from(inline_markup(h, m))),
            ),
            (
                "nextUpdateShown",
                Value::Bool(message.is_some() && action == "disable"),
            ),
            ("html", html.map_or(Value::Null, Value::from)),
        ])
    }

    /// `_wp_admin_plugins_row_update()`: the update row, when core's is hooked for the plugin (the user may update
    /// plugins and the plugin has an update), on a single site.
    fn update(&self) -> Value {
        let h = self.h();
        let transient = self
            .p
            .update_checks
            .as_ref()
            .and_then(|checks| checks.plugin_updates())
            .map(|t| crate::php_value(&t));
        let Some(response) = transient_field(&transient, "response", self.file) else {
            return Value::Null;
        };
        if self.p.multisite || !can(self.p, "update_plugins", &[]) {
            return Value::Null;
        }
        let plugin_name = h.kses(&text(self.data, "Name"), &UPDATE_ROW_TAGS);
        let version = text(&response, "new_version");
        let slug = response.get("slug").and_then(scalar_string);
        let (details_url, details) = match &slug {
            Some(slug) => (
                format!(
                    "plugin-install.php?tab=plugin-information&plugin={}&section=changelog",
                    crate::value::rawurlencode(slug)
                ),
                None,
            ),
            None => {
                let details = response
                    .get("url")
                    .and_then(scalar_string)
                    .unwrap_or_else(|| text(self.data, "PluginURI"));
                (details.clone(), Some(details))
            }
        };
        let compatible_php = h.php_version_compatible(&text(&response, "requires_php"));
        let link_attrs = "";
        let mut request = Value::Null;
        let fill = |message: String, extra: &[&str]| {
            let mut message = message
                .replacen("%1$s", &plugin_name, 1)
                .replacen("%2$s", &h.esc_url(&details_url), 1)
                .replacen("%3$s", link_attrs, 1)
                .replacen("%4$s", &h.esc_attr(&version), 1);
            for (i, value) in extra.iter().enumerate() {
                message = message.replacen(&format!("%{}$s", i + 5), value, 1);
            }
            message
        };
        let message = if !can(self.p, "update_plugins", &[]) {
            fill(
                h.translate(
                    r#"There is a new version of %1$s available. <a href="%2$s" %3$s>View version %4$s details</a>."#,
                    None,
                ),
                &[],
            )
        } else if !filled(&response, "package") {
            fill(
                h.translate(
                    r#"There is a new version of %1$s available. <a href="%2$s" %3$s>View version %4$s details</a>. <em>Automatic update is unavailable for this plugin.</em>"#,
                    None,
                ),
                &[],
            )
        } else if compatible_php {
            request = Value::map([
                ("method", Value::from("POST")),
                ("path", Value::from("plugins/update")),
                ("body", Value::map([("plugin", self.file_arg())])),
            ]);
            fill(
                h.translate(
                    r#"There is a new version of %1$s available. <a href="%2$s" %3$s>View version %4$s details</a> or <a href="%5$s" %6$s>update now</a>."#,
                    None,
                ),
                &["#", link_attrs],
            )
        } else {
            let mut message = fill(
                h.translate(
                    r#"There is a new version of %1$s available, but it does not work with your version of PHP. <a href="%2$s" %3$s>View version %4$s details</a> or <a href="%5$s">learn more about updating PHP</a>."#,
                    None,
                ),
                &[&h.esc_url(&h.update_php_url())],
            );
            message.push_str(&h.update_php_annotation("<br><em>", "</em>"));
            message
        };
        let extra = self.hook_html(
            &format!("in_plugin_update_message-{}", self.file),
            &[self.data.clone(), response.clone()],
            &[],
        );
        Value::map([
            ("message", Value::from(inline_markup(h, &message))),
            ("detailsSlug", slug.map_or(Value::Null, Value::from)),
            ("detailsUrl", details.map_or(Value::Null, Value::from)),
            ("version", Value::from(version)),
            ("request", request),
            ("compatible", Value::Bool(compatible_php)),
            (
                "extraHtml",
                extra.map_or(Value::Null, |(html, _)| Value::from(html)),
            ),
        ])
    }

    /// `_wp_admin_plugins_row_after_html()`: what `after_plugin_row` and `after_plugin_row_{file}` print beyond core's
    /// update row, when they have callbacks.
    fn after_html(&self) -> Option<String> {
        let h = self.h();
        let hook = format!("after_plugin_row_{}", self.file);
        if !h.has_callbacks_except("after_plugin_row", &[])
            && !h.has_callbacks_except(&hook, &[("wp_plugin_update_row", 10)])
        {
            return None;
        }
        let args = self.hook_args();
        let mut html = String::new();
        for name in ["after_plugin_row", hook.as_str()] {
            if self.scope.exited() {
                break;
            }
            for capture in self
                .scope
                .capture_action(name, &args, &["wp_plugin_update_row"])
            {
                html.push_str(&capture.html);
            }
        }
        Some(html)
    }

    /// `wp_admin_list_table_hook_html()`: what `hook` prints, and whether a callback failed, when it has callbacks
    /// beyond `core`.
    fn hook_html(
        &self,
        hook: &str,
        args: &[Value],
        core: &[(&str, i64)],
    ) -> Option<(String, bool)> {
        if self.scope.exited() || !self.h().has_callbacks_except(hook, core) {
            return None;
        }
        let mut html = String::new();
        let mut error = false;
        for capture in self.scope.capture_action(hook, args, &[]) {
            html.push_str(&capture.html);
            error = error || capture.error;
        }
        Some((html, error))
    }

    /// `_wp_admin_plugins_row_cells()`: each plugin column's cell, from `manage_plugins_custom_column`, captured on its
    /// own.
    fn cells(&self) -> Value {
        let mut cells = IndexMap::new();
        for key in self.columns.custom() {
            if self.scope.exited() {
                break;
            }
            let mut html = String::new();
            let mut error = false;
            for capture in self.scope.capture_action(
                "manage_plugins_custom_column",
                &[
                    Value::from(key.as_str()),
                    self.file_arg(),
                    self.data.clone(),
                ],
                &[],
            ) {
                html.push_str(&capture.html);
                error = error || capture.error;
            }
            cells.insert(
                key.clone(),
                Value::map([("html", Value::from(html)), ("error", Value::Bool(error))]),
            );
        }
        // `$cells = array()`, one per plugin column: `[]` when the table has none.
        speedyspec_admin_shell::php_array(cells)
    }
}
