//! Import's part of a plugin route's answer (`_wp_admin_import_answer()`, `wp-includes/admin/import-page.php`).

use std::collections::BTreeMap;

use indexmap::IndexMap;
use speedyspec_admin_contracts::with_unavailable;
use speedyspec_operation_contracts::Value;

use crate::{ExtError, ExtensionPorts, checked};

/// The `import` builder: after Install Now, the importer's row runs the importer by activating it from Import, as
/// `import.php` offers for an installed importer. It reads only the installed plugin's name (never the popular
/// importers or `plugins_api()`); the query is not used.
///
/// `{importer: {slug, action: {kind: "activate", label, ariaLabel, request: {method, route, body: {plugin, from,
/// screen}}}}}`. With the `plugins` area unbound the name is the plugin file and the part lists
/// `"unavailable": ["plugins"]`.
pub fn import_part(
    p: &ExtensionPorts,
    plugin_file: &str,
    _query: &BTreeMap<String, String>,
) -> Result<IndexMap<String, Value>, ExtError> {
    let name = p.plugins.as_ref().map(|plugins| {
        // The plugins as the write left them.
        plugins.clean_cache(false);
        plugins
            .all()
            .into_iter()
            .find(|plugin| plugin.file == plugin_file)
            .map_or_else(|| plugin_file.to_owned(), |plugin| plugin.name)
    });
    let h = p.helpers.as_ref();
    let label = h.translate("Run Importer", None);
    let aria =
        h.translate("Run %s", None)
            .replacen("%s", name.as_deref().unwrap_or(plugin_file), 1);
    let part = Value::map([(
        "importer",
        Value::map([
            ("slug", Value::from(plugin_slug(plugin_file))),
            (
                "action",
                Value::map([
                    ("kind", Value::from("activate")),
                    ("label", Value::from(label)),
                    ("ariaLabel", Value::from(aria)),
                    (
                        "request",
                        Value::map([
                            ("method", Value::from("POST")),
                            ("route", Value::from("plugins/activate")),
                            (
                                "body",
                                Value::map([
                                    ("plugin", Value::from(plugin_file)),
                                    ("from", Value::from("import")),
                                    ("screen", Value::from("plugins")),
                                ]),
                            ),
                        ]),
                    ),
                ]),
            ),
        ]),
    )]);
    let part = if name.is_none() {
        with_unavailable(part, &["plugins"])
    } else {
        part
    };
    let Value::Map(part) = part else {
        unreachable!("the part is a map")
    };
    checked(p, Ok(part))
}

/// `_wp_admin_plugin_slug()`: the plugin's folder (`dirname()`), or for a single-file plugin its file name without
/// `.php` (`basename( $plugin, '.php' )`).
pub(crate) fn plugin_slug(plugin: &str) -> &str {
    match plugin.rsplit_once('/') {
        Some((folder, _)) if !folder.is_empty() => folder,
        Some(_) => "/",
        None => match plugin.strip_suffix(".php") {
            Some(stem) if !stem.is_empty() => stem,
            _ => plugin,
        },
    }
}

#[cfg(test)]
mod tests {
    use super::plugin_slug;

    #[test]
    fn slugs_as_wordpress_reads_them() {
        assert_eq!(plugin_slug("akismet/akismet.php"), "akismet");
        assert_eq!(plugin_slug("hello.php"), "hello");
        assert_eq!(plugin_slug("a/b/c.php"), "a/b");
        assert_eq!(plugin_slug(".php"), ".php");
    }
}
