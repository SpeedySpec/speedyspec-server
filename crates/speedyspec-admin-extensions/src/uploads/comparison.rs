//! The overwrite comparison an upload answers when its package is already installed
//! (`wp_admin_plugin_overwrite_comparison()`, `wp_admin_theme_overwrite_comparison()`,
//! `AD/package-uploads.php:215,730`), with the table and the action links `do_overwrite()` prints, captured only when
//! their filters have callbacks (`_wp_admin_uploaded_plugin_comparison()`, `_wp_admin_uploaded_theme_comparison()`,
//! `:583,1340`).
//!
//! Drift: the installed theme reaches `install_theme_overwrite_comparison` as its stylesheet (a `WP_Theme` cannot
//! travel as an operation value), as `pre_prepare_themes_for_js` gets it in the themes list.

use std::cmp::Ordering;

use indexmap::IndexMap;
use speedyspec_operation_contracts::Value;
use speedyspec_wp_plugins_contracts::PluginData;
use speedyspec_wp_themes_contracts::ThemeData;

use crate::builders::{add_query_arg, header, inline_markup, php_string};
use crate::value::{is_empty, version_compare};
use speedyspec_admin_shell::ShellFailure;

use crate::{ExtError, ExtensionHelpers, ExtensionPorts, checked, failed};

/// The backup documentation both notices link to (translated: a locale may point to its own).
const BACKUP_URL: &str = "https://developer.wordpress.org/advanced-administration/security/backup/";

/// A row of the comparison: the field's label, the installed and the uploaded value (texts, `-` when empty), and
/// whether the uploaded value is marked.
#[derive(Clone, Debug, PartialEq, Eq, Default)]
pub struct ComparisonRow {
    pub label: String,
    pub current: String,
    pub uploaded: String,
    /// A changed field, an older version, or a parent theme not found.
    pub differs: bool,
}

/// An installed package compared with an uploaded one, as `do_overwrite()` decides it (Value Object).
#[derive(Clone, Debug, PartialEq, Eq, Default)]
pub struct OverwriteComparison {
    /// "This plugin is already installed." / "This theme is already installed."
    pub heading: String,
    /// The column headings: the installed one, then the uploaded one.
    pub columns: (String, String),
    pub rows: Vec<ComparisonRow>,
    /// The uploaded package's PHP or WordPress requirement is not met.
    pub blocked: bool,
    /// The text before the reasons when blocked.
    pub blocked_intro: String,
    /// When blocked, the reasons (text); else the backup notice (inline markup).
    pub warnings: Vec<String>,
    /// `update-plugin`, `downgrade-plugin`, `update-theme` or `downgrade-theme`.
    pub action: String,
    /// "Replace current with uploaded" / "Replace installed with uploaded".
    pub label: String,
    /// "Cancel and go back".
    pub cancel_label: String,
    /// The text shown when the package has expired.
    pub expired: String,
    /// The table, filtered by `install_{plugin,theme}_overwrite_comparison`, when that filter has callbacks.
    pub table_html: Option<String>,
    /// The action links, filtered by `install_{plugin,theme}_overwrite_actions`, when that filter has callbacks.
    pub actions_html: Option<String>,
}

impl OverwriteComparison {
    /// The answer's `overwrite`, its keys in the reference's order.
    pub fn to_value(&self) -> Value {
        let text = |s: &str| Value::from(s);
        let optional = |s: &Option<String>| s.as_deref().map_or(Value::Null, Value::from);
        Value::map([
            ("heading", text(&self.heading)),
            (
                "columns",
                Value::map([
                    ("current", text(&self.columns.0)),
                    ("uploaded", text(&self.columns.1)),
                ]),
            ),
            (
                "rows",
                Value::List(
                    self.rows
                        .iter()
                        .map(|row| {
                            Value::map([
                                ("label", text(&row.label)),
                                ("current", text(&row.current)),
                                ("uploaded", text(&row.uploaded)),
                                ("differs", Value::Bool(row.differs)),
                            ])
                        })
                        .collect(),
                ),
            ),
            ("blocked", Value::Bool(self.blocked)),
            ("blockedIntro", text(&self.blocked_intro)),
            (
                "warnings",
                Value::List(self.warnings.iter().map(|w| text(w)).collect()),
            ),
            ("action", text(&self.action)),
            ("label", text(&self.label)),
            ("cancelLabel", text(&self.cancel_label)),
            ("expired", text(&self.expired)),
            ("tableHtml", optional(&self.table_html)),
            ("actionsHtml", optional(&self.actions_html)),
        ])
    }
}

/// Which package a comparison is for: its texts, as the reference writes each family's.
struct Family {
    kind: &'static str,
    fields: &'static [(&'static str, &'static str)],
    heading: &'static str,
    columns: (&'static str, &'static str),
    php_reason: &'static str,
    wp_reason: &'static str,
    downgrade_notice: &'static str,
    update_notice: &'static str,
    blocked_intro: &'static str,
    label: &'static str,
    /// The overwrite link's nonce action (`plugin-upload`, `theme-upload`).
    upload_nonce: &'static str,
    /// The Cancel link's `target="_parent"`: only the theme's has it.
    cancel_target: &'static str,
}

const PLUGIN: Family = Family {
    kind: "plugin",
    fields: &[
        ("Name", "Plugin name"),
        ("Version", "Version"),
        ("Author", "Author"),
        ("RequiresWP", "Required WordPress version"),
        ("RequiresPHP", "Required PHP version"),
    ],
    heading: "This plugin is already installed.",
    columns: ("Current", "Uploaded"),
    php_reason: "The PHP version on your server is %1$s, however the uploaded plugin requires %2$s.",
    wp_reason: "Your WordPress version is %1$s, however the uploaded plugin requires %2$s.",
    downgrade_notice: "You are uploading an older version of a current plugin. You can continue to install the older version, but be sure to <a href=\"%s\">back up your database and files</a> first.",
    update_notice: "You are updating a plugin. Be sure to <a href=\"%s\">back up your database and files</a> first.",
    blocked_intro: "The plugin cannot be updated due to the following:",
    label: "Replace current with uploaded",
    upload_nonce: "plugin-upload",
    cancel_target: "",
};

const THEME: Family = Family {
    kind: "theme",
    fields: &[
        ("Name", "Theme name"),
        ("Version", "Version"),
        ("Author", "Author"),
        ("RequiresWP", "Required WordPress version"),
        ("RequiresPHP", "Required PHP version"),
        ("Template", "Parent theme"),
    ],
    heading: "This theme is already installed.",
    columns: ("Installed", "Uploaded"),
    php_reason: "The PHP version on your server is %1$s, however the uploaded theme requires %2$s.",
    wp_reason: "Your WordPress version is %1$s, however the uploaded theme requires %2$s.",
    downgrade_notice: "You are uploading an older version of the installed theme. You can continue to install the older version, but be sure to <a href=\"%s\">back up your database and files</a> first.",
    update_notice: "You are updating a theme. Be sure to <a href=\"%s\">back up your database and files</a> first.",
    blocked_intro: "The theme cannot be updated due to the following:",
    label: "Replace installed with uploaded",
    upload_nonce: "theme-upload",
    cancel_target: " target=\"_parent\"",
};

/// `_wp_admin_uploaded_plugin_comparison()` past its checks: `wp_admin_plugin_overwrite_comparison( $current, $new )`,
/// its warnings as the answer gives them, then, each only when it has callbacks, the table filtered by
/// `install_plugin_overwrite_comparison` (`$table, $current, $new`) and the action links filtered by
/// `install_plugin_overwrite_actions` (`$links, array(), $new`), joined with a space.
///
/// `current` is the installed plugin's data, `new` the uploaded plugin's (`Plugin_Upgrader::$new_plugin_data`), `url`
/// the upload step's address (`update.php?action=upload-plugin&package=<id>`). A callback that throws or dies ends
/// the comparison with its error ([`hook_error`]), as it propagates in the reference; so does a helper that failed.
pub fn plugin_comparison(
    p: &ExtensionPorts,
    current: &PluginData,
    new: &Value,
    url: &str,
) -> Result<OverwriteComparison, ExtError> {
    let installed = header(current);
    let comparison = compare(p, &PLUGIN, &installed, new, false);
    captured(
        p,
        &PLUGIN,
        comparison,
        &installed,
        new,
        url,
        Value::List(Vec::new()),
    )
}

/// `_wp_admin_uploaded_theme_comparison()` past its checks (the installed theme's errors line is the skin's, the
/// route's): `wp_admin_theme_overwrite_comparison()` of the installed theme's values and `new`
/// (`Theme_Upgrader::$new_theme_data`), its warnings as the answer gives them, then, each only when it has callbacks,
/// the table filtered by `install_theme_overwrite_comparison` (`$table, $current, $new`; the installed theme as its
/// stylesheet) and the action links filtered by `install_theme_overwrite_actions` (`$links, $api, $new`; the upload
/// skin's `api` is `null`), joined with a space.
///
/// An uploaded parent theme that no installed theme (broken ones included) answers to is marked `(not found)`; with
/// the `themes` area unbound none is. A callback that throws or dies ends the comparison with its error
/// ([`hook_error`]), as it propagates in the reference; so does a helper that failed.
pub fn theme_comparison(
    p: &ExtensionPorts,
    current: &ThemeData,
    new: &Value,
    url: &str,
) -> Result<OverwriteComparison, ExtError> {
    let installed = Value::map([
        ("Name", Value::from(current.name.as_str())),
        ("Version", Value::from(current.version.as_str())),
        ("Author", Value::from(current.author.as_str())),
        ("RequiresWP", Value::from(current.requires_wp.as_str())),
        ("RequiresPHP", Value::from(current.requires_php.as_str())),
        (
            "Template",
            Value::from(current.parent.as_deref().unwrap_or_default()),
        ),
    ]);
    let parent = new.get("Template").filter(|t| !is_empty(t)).map(php_string);
    let invalid_parent = match (parent, p.themes.as_ref()) {
        (Some(parent), Some(themes)) => !themes
            .all()
            .into_iter()
            .chain(themes.broken())
            .any(|theme| theme.stylesheet == parent),
        _ => false,
    };
    let comparison = compare(p, &THEME, &installed, new, invalid_parent);
    captured(
        p,
        &THEME,
        comparison,
        &Value::from(current.stylesheet.as_str()),
        new,
        url,
        Value::Null,
    )
}

/// `wp_admin_{plugin,theme}_overwrite_comparison( $current, $uploaded )`, with the warnings mapped as the answer maps
/// them (`strval` when blocked, else the inline markup).
fn compare(
    p: &ExtensionPorts,
    family: &Family,
    current: &Value,
    uploaded: &Value,
    invalid_parent: bool,
) -> OverwriteComparison {
    let h = p.helpers.as_ref();
    let t = |text: &str| h.translate(text, None);
    let field = |data: &Value, key: &str| data.get(key).map(php_string).unwrap_or_default();
    let is_downgrading = version_compare(&field(current, "Version"), &field(uploaded, "Version"))
        == Ordering::Greater;

    let mut rows = Vec::new();
    for (key, label) in family.fields {
        let value = |data: &Value| match data.get(key) {
            Some(v) if !is_empty(v) => php_string(v),
            _ => "-".to_owned(),
        };
        let old_value = value(current);
        let mut new_value = value(uploaded);
        if *key == "Template" && old_value == new_value && new_value == "-" {
            continue;
        }
        let diff_field = *key != "Version" && new_value != old_value;
        let diff_version = *key == "Version" && is_downgrading;
        let parent_missing = *key == "Template" && invalid_parent;
        if parent_missing {
            new_value = format!("{new_value} {}", t("(not found)"));
        }
        rows.push(ComparisonRow {
            label: t(label),
            current: h.strip_all_tags(&old_value),
            uploaded: h.strip_all_tags(&new_value),
            differs: diff_field || diff_version || parent_missing,
        });
    }

    let requirement = |key: &str| uploaded.get(key).map(php_string).unwrap_or_default();
    let (requires_php, requires_wp) = (requirement("RequiresPHP"), requirement("RequiresWP"));
    let mut reasons = Vec::new();
    if !h.php_version_compatible(&requires_php) {
        reasons.push(versions(
            &t(family.php_reason),
            &h.php_version(),
            &requires_php,
        ));
    }
    if !h.wp_version_compatible(&requires_wp) {
        reasons.push(versions(
            &t(family.wp_reason),
            &h.esc_html(&h.wp_version()),
            &requires_wp,
        ));
    }

    let notice = if is_downgrading {
        family.downgrade_notice
    } else {
        family.update_notice
    };
    let warning = t(notice).replacen("%s", &t(BACKUP_URL), 1);
    let blocked = !reasons.is_empty();
    let warnings = if blocked {
        reasons
    } else {
        vec![inline_markup(h, &warning)]
    };

    OverwriteComparison {
        heading: t(family.heading),
        columns: (
            h.translate(family.columns.0, Some(family.kind)),
            h.translate(family.columns.1, Some(family.kind)),
        ),
        rows,
        blocked,
        blocked_intro: t(family.blocked_intro),
        warnings,
        action: format!(
            "{}-{}",
            if is_downgrading {
                "downgrade"
            } else {
                "update"
            },
            family.kind
        ),
        label: h.translate(family.label, Some(family.kind)),
        cancel_label: t("Cancel and go back"),
        expired: t("The uploaded file has expired. Please go back and upload it again."),
        table_html: None,
        actions_html: None,
    }
}

/// `sprintf( $format, $current, $required )` of a `%1$s` / `%2$s` reason.
fn versions(format: &str, current: &str, required: &str) -> String {
    format
        .replacen("%1$s", current, 1)
        .replacen("%2$s", required, 1)
}

/// The filters' output `do_overwrite()` prints, each captured only when it has callbacks.
fn captured(
    p: &ExtensionPorts,
    family: &Family,
    mut comparison: OverwriteComparison,
    current: &Value,
    new: &Value,
    url: &str,
    api: Value,
) -> Result<OverwriteComparison, ExtError> {
    let h = p.helpers.as_ref();
    let comparison_hook = format!("install_{}_overwrite_comparison", family.kind);
    if h.has_filter(&comparison_hook) {
        comparison.table_html = p
            .hooks
            .apply_filters(
                &comparison_hook,
                &[
                    Value::from(table(h, &comparison)),
                    current.clone(),
                    new.clone(),
                ],
            )
            .map(|table| php_string(&table))
            .map_err(|failure| hook_error(p, failure))?
            .into();
    }
    let actions_hook = format!("install_{}_overwrite_actions", family.kind);
    if h.has_filter(&actions_hook) {
        let links = overwrite_links(h, family, &comparison, url);
        comparison.actions_html = p
            .hooks
            .apply_filters(&actions_hook, &[Value::Map(links), api, new.clone()])
            .map(|links| implode(" ", links))
            .map_err(|failure| hook_error(p, failure))?
            .into();
    }
    checked(p, Ok(comparison))
}

/// A filter callback that did not return, as it leaves the reference's install: a PHP throwable as
/// [`ExtError::php_exception`] (the hooks port does not tell an `Error` from an `Exception`; the message is the
/// port's detail, which the write runner keeps out of the answer), a `wp_die()` as `wp_die` with its message and
/// status.
pub(super) fn hook_error(p: &ExtensionPorts, failure: ShellFailure) -> ExtError {
    match failure {
        ShellFailure::Thrown { detail } => ExtError::php_exception(detail),
        died @ ShellFailure::Died { .. } => failed(p, died),
    }
}

/// `_wp_admin_{plugin,theme}_overwrite_table( $comparison )`: the table `do_overwrite()` prints.
fn table(h: &dyn ExtensionHelpers, comparison: &OverwriteComparison) -> String {
    let mut table = String::from("<table class=\"update-from-upload-comparison\"><tbody>");
    table.push_str(&format!(
        "<tr><th></th><th>{}</th><th>{}</th></tr>",
        h.esc_html(&comparison.columns.0),
        h.esc_html(&comparison.columns.1)
    ));
    for row in &comparison.rows {
        table.push_str(&format!(
            "<tr><td class=\"name-label\">{}</td><td>{}</td>{}{}</td></tr>",
            row.label,
            row.current,
            if row.differs {
                "<td class=\"warning\">"
            } else {
                "<td>"
            },
            row.uploaded
        ));
    }
    table.push_str("</tbody></table>");
    table
}

/// `_wp_admin_{plugin,theme}_overwrite_actions()`'s links before their filter: Replace (unless blocked) and Cancel.
fn overwrite_links(
    h: &dyn ExtensionHelpers,
    family: &Family,
    comparison: &OverwriteComparison,
    url: &str,
) -> IndexMap<String, Value> {
    let mut links = IndexMap::new();
    if !comparison.blocked {
        links.insert(
            format!("overwrite_{}", family.kind),
            Value::from(format!(
                "<a class=\"button button-primary update-from-upload-overwrite\" href=\"{}\" target=\"_parent\">{}</a>",
                h.nonce_url(
                    &add_query_arg(url, "overwrite", &comparison.action),
                    family.upload_nonce
                ),
                comparison.label
            )),
        );
    }
    let cancel_url = set_query_arg(
        url,
        "action",
        &format!("upload-{}-cancel-overwrite", family.kind),
    );
    links.insert(
        format!("{}s_page", family.kind),
        Value::from(format!(
            "<a class=\"button\" href=\"{}\"{}>{}</a>",
            h.nonce_url(
                &cancel_url,
                &format!("{}-cancel-overwrite", family.upload_nonce)
            ),
            family.cancel_target,
            comparison.cancel_label
        )),
    );
    links
}

/// `add_query_arg( $key, $value, $url )` for an address that may already have `key`: its value replaced in place,
/// else the argument appended.
fn set_query_arg(url: &str, key: &str, value: &str) -> String {
    let Some((base, query)) = url.split_once('?') else {
        return add_query_arg(url, key, value);
    };
    let mut found = false;
    let pairs: Vec<String> = query
        .split('&')
        .map(|pair| match pair.split_once('=') {
            Some((name, _)) if name == key => {
                found = true;
                format!("{key}={value}")
            }
            _ => pair.to_owned(),
        })
        .collect();
    if found {
        format!("{base}?{}", pairs.join("&"))
    } else {
        add_query_arg(url, key, value)
    }
}

/// `implode( $glue, (array) $links )`.
pub(super) fn implode(glue: &str, links: Value) -> String {
    crate::builders::as_map(links)
        .values()
        .map(php_string)
        .collect::<Vec<_>>()
        .join(glue)
}
