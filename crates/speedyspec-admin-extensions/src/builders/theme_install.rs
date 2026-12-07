//! Add Themes' part of a theme route's answer (`_wp_admin_theme_install_answer()`,
//! `wp-includes/admin/theme-install-page.php`).

use std::collections::BTreeMap;

use indexmap::IndexMap;
use speedyspec_operation_contracts::Value;

use super::theme_card;
use crate::{ExtError, ExtensionPorts, checked};

/// The card fields the part keeps, in the card's order.
const KEPT: &[&str] = &[
    "installed",
    "active",
    "blockTheme",
    "button",
    "customize",
    "preview",
];

/// The `theme-install` builder: the decisions about the slug that do not need WordPress.org, computed as
/// [`theme_card`] computes them, which the page merges into the card it already shows. It never asks
/// `themes_api()`: the requirements are the installed theme's own headers, and a theme no longer installed (after a
/// delete) is offered for install again, as a compatible theme. The query is not used.
///
/// `{card: {installed, active, blockTheme, button, customize, preview}}`; with the `themes` area unbound,
/// `{card: null, unavailable: ["themes"]}`.
pub fn theme_install_part(
    p: &ExtensionPorts,
    stylesheet: &str,
    _query: &BTreeMap<String, String>,
) -> Result<IndexMap<String, Value>, ExtError> {
    let Some(themes) = p.themes.as_ref() else {
        return Ok(IndexMap::from([
            ("card".to_owned(), Value::Null),
            (
                "unavailable".to_owned(),
                Value::List(vec![Value::from("themes")]),
            ),
        ]));
    };
    // The themes as the write left them.
    themes.clean_cache(false);
    let slug = p.helpers.sanitize_key(stylesheet);
    let installed = themes.installed_folders();
    let mut local = IndexMap::from([
        ("slug".to_owned(), Value::from(slug.as_str())),
        ("name".to_owned(), Value::from(slug.as_str())),
    ]);
    if installed.contains(&slug)
        && let Some(theme) = themes.get(&slug)
    {
        local.insert("name".into(), Value::from(theme.name));
        local.insert("requires".into(), Value::from(theme.requires_wp));
        local.insert("requires_php".into(), Value::from(theme.requires_php));
    }
    let card = match theme_card(p, &Value::Map(local), &installed) {
        Value::Map(card) => card
            .into_iter()
            .filter(|(key, _)| KEPT.contains(&key.as_str()))
            .collect(),
        _ => IndexMap::new(),
    };
    checked(
        p,
        Ok(IndexMap::from([("card".to_owned(), Value::Map(card))])),
    )
}
