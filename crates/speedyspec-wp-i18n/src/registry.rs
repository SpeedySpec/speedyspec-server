//! `WP_Textdomain_Registry`'s rules as plain state and decisions.
//!
//! The adapter reads the PHP object's protected arrays into a [`RegistryState`], applies one rule, and writes the
//! arrays back. PHP arrays keep insertion order, so the maps are `IndexMap`s, and a stored `false` path is `None`.
//! Listing a directory is the caller's effect (`files_in`), so the rules stay free of the file system and the cache.

use indexmap::IndexMap;

use crate::gettext::I18nError;

/// The registry's three arrays.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct RegistryState {
    /// `$all`: domain, then locale, to the languages directory (`None` is a stored `false`).
    pub all: IndexMap<String, IndexMap<String, Option<String>>>,
    /// `$current`: domain to the directory for the most recent locale.
    pub current: IndexMap<String, Option<String>>,
    /// `$custom_paths`: domain to the directory `load_plugin_textdomain()` or `load_theme_textdomain()` registered.
    pub custom_paths: IndexMap<String, String>,
}

/// PHP's `rtrim( $path, '/' )`.
fn rtrim_slash(path: &str) -> &str {
    path.trim_end_matches('/')
}

impl RegistryState {
    /// `has()`: whether any MO file paths are available for the domain (a `current` entry, even a failed one,
    /// no information stored yet, or a custom path).
    pub fn has(&self, domain: &str) -> bool {
        self.current.contains_key(domain)
            || self.all.get(domain).is_none_or(IndexMap::is_empty)
            || self.custom_paths.contains_key(domain)
    }

    /// `set()`: records the directory for a locale, ending in exactly one slash; none, `""` and `"0"` (PHP-falsy)
    /// record a failed lookup. Also sets `current`.
    pub fn set(&mut self, domain: &str, locale: &str, path: Option<&str>) {
        let stored = match path {
            Some(p) if !p.is_empty() && p != "0" => Some(format!("{}/", rtrim_slash(p))),
            _ => None,
        };
        self.all
            .entry(domain.to_owned())
            .or_default()
            .insert(locale.to_owned(), stored.clone());
        self.current.insert(domain.to_owned(), stored);
    }

    /// `set_custom_path()`: forgets failed lookups so they can be tried again, then registers the path without its
    /// trailing slashes.
    pub fn set_custom_path(&mut self, domain: &str, path: &str) {
        if let Some(locales) = self.all.get_mut(domain) {
            // array_filter() keeps the entries that are not falsy, in order.
            locales.retain(|_, p| p.as_deref().is_some_and(|p| !p.is_empty() && p != "0"));
        }
        if self
            .current
            .get(domain)
            .is_none_or(|p| p.as_deref().is_none_or(|p| p.is_empty() || p == "0"))
        {
            self.current.shift_remove(domain);
        }
        self.custom_paths
            .insert(domain.to_owned(), rtrim_slash(path).to_owned());
    }

    /// `get_paths_for_domain()`: where to look for the domain's translation files, in order.
    pub fn paths_for_domain(&self, domain: &str, lang_dir: &str) -> Vec<String> {
        let mut locations = vec![format!("{lang_dir}/plugins"), format!("{lang_dir}/themes")];
        if let Some(custom) = self.custom_paths.get(domain) {
            locations.push(custom.clone());
        }
        locations
    }

    /// `get_path_from_lang_dir()`: the directory holding `{domain}-{locale}.mo` or `.l10n.php` (the first of
    /// `paths_for_domain` in which one is listed), else the custom path, else a failed lookup (`None`). Records
    /// the answer with `set()`.
    ///
    /// `files_in` lists a directory's translation files (`get_language_files_from_path()`); it is called per
    /// location in order and not again once a file is found.
    pub fn resolve(
        &mut self,
        domain: &str,
        locale: &str,
        lang_dir: &str,
        mut files_in: impl FnMut(&str) -> Result<Vec<String>, I18nError>,
    ) -> Result<Option<String>, I18nError> {
        let mut found = None;
        for location in self.paths_for_domain(domain, lang_dir) {
            let files = files_in(&location)?;
            let mo = format!("{location}/{domain}-{locale}.mo");
            let php = format!("{location}/{domain}-{locale}.l10n.php");
            if files.iter().any(|f| *f == mo || *f == php) {
                found = Some(format!("{}/", rtrim_slash(&location)));
                break;
            }
        }
        let path = found.or_else(|| {
            self.custom_paths
                .get(domain)
                .map(|custom| format!("{}/", rtrim_slash(custom)))
        });
        self.set(domain, locale, path.as_deref());
        Ok(path)
    }
}

/// `get_language_files_from_path()`'s list: the `.mo` files, then the `.l10n.php` files (`array_merge`).
pub fn language_file_list(mut mo: Vec<String>, php: Vec<String>) -> Vec<String> {
    mo.extend(php);
    mo
}
